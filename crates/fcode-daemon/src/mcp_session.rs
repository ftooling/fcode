// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Per-session external MCP server registry for the agent loop.
//!
//! Sessions connect the static `mcp.json` in the unified data folder (issue
//! #114: `$XDG_DATA_HOME/fcode`, else `~/.local/share/fcode`;
//! `%LOCALAPPDATA%\fcode` on Windows) plus any ephemeral host-injected
//! `mcp_servers` config. Discovered tools are exposed
//! under collision-free `mcp__<server>__<tool>` names and invoked through the
//! shared dispatcher. Every session tears down its clients when it ends.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use fcode_mcp::{ExternalMcpTool, McpClient, McpClientError, McpServerConfig};
use fcode_protocol::SessionId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, Semaphore};
use tokio_util::sync::CancellationToken;

/// Maximum connection attempts for one background or lazy reconnect operation.
pub const MAX_CONNECT_ATTEMPTS: usize = 3;
/// Per-registry limit on concurrent background MCP connections.
const MAX_CONCURRENT_CONNECTIONS: usize = 8;
/// Cached MCP manifests older than this are ignored on startup.
const MANIFEST_CACHE_TTL_SECONDS: i64 = 30 * 24 * 60 * 60;
/// Maximum tolerated clock skew for cached manifest timestamps.
const MANIFEST_CACHE_FUTURE_SKEW_SECONDS: i64 = 5 * 60;
/// Bound on waiting for pending background discovery before retrying a
/// namespaced tool lookup.
const PENDING_DISCOVERY_WAIT_TIMEOUT: Duration = Duration::from_secs(30);
/// Bound on waiting for initial background discovery before the first model
/// step of a session builds its provider tool list.
const INITIAL_DISCOVERY_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
/// Poll interval while waiting for pending background MCP discovery.
const PENDING_DISCOVERY_POLL_INTERVAL: Duration = Duration::from_millis(20);
/// Serializes read-modify-write cycles for the shared manifest cache file.
static MANIFEST_CACHE_WRITE_LOCK: StdMutex<()> = StdMutex::new(());

/// One tool descriptor exposed to the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolDescriptor {
    /// Collision-free namespaced tool name.
    pub name: String,
    /// Description including the source server.
    pub description: String,
    /// JSON Schema for arguments.
    pub parameters: Value,
}

#[derive(Debug, Clone)]
struct NamespacedTool {
    namespaced: String,
    original: String,
    description: String,
    parameters: Value,
}

#[derive(Debug, Clone)]
struct AdvertisedTool {
    server: String,
    original: String,
    schema_sha256: String,
}

#[derive(Clone, Copy)]
enum ToolCallOrigin {
    Model,
    Direct,
}

enum LiveToolProblem {
    Stale(String),
    Disabled(String),
}

struct ServerEntry {
    config: McpServerConfig,
    trusted: AtomicBool,
    ephemeral: bool,
    client: Mutex<Option<McpClient>>,
    connect_gate: Mutex<()>,
    connected: AtomicBool,
    tools: std::sync::RwLock<Vec<NamespacedTool>>,
    reconnect_error: std::sync::RwLock<Option<String>>,
    cancel: CancellationToken,
}

impl Drop for ServerEntry {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

fn is_tool_disabled(config: &McpServerConfig, tool: &NamespacedTool) -> bool {
    config
        .disabled_tools
        .iter()
        .any(|name| name == &tool.original || name == &tool.namespaced)
}

/// Cached manifest record for one MCP server persisted between daemon restarts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CachedMcpManifest {
    /// Server name.
    pub server: String,
    /// RFC3339 update timestamp.
    pub updated_at: String,
    /// SHA-256 fingerprint of the server connection settings (never secrets in plain text).
    #[serde(default)]
    pub server_fingerprint: String,
    /// Tool descriptors (`name`, `description`, `schema_sha256`, `input_schema`).
    pub tools: Vec<CachedMcpTool>,
}

/// One cached MCP tool descriptor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CachedMcpTool {
    /// Original server-local tool name.
    pub name: String,
    /// Tool description.
    pub description: String,
    /// SHA-256 hex digest of the canonicalized JSON input schema.
    pub schema_sha256: String,
    /// Complete JSON input schema advertised by the server.
    #[serde(default)]
    pub input_schema: Value,
}

fn schema_digest(value: &Value) -> String {
    use sha2::{Digest, Sha256};
    let encoded = serde_json::to_vec(value).unwrap_or_default();
    let digest = Sha256::digest(&encoded);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Compute the stable manifest-cache fingerprint for one server connection.
///
/// Only connection settings participate, so toggling `enabled`, `trusted`, or
/// `disabled_tools` keeps cached manifests reusable. Secret values are hashed
/// with the rest of the settings and never stored in plain text.
#[must_use]
pub fn server_fingerprint(config: &McpServerConfig) -> String {
    let mut env = BTreeMap::new();
    for (key, value) in &config.env {
        env.insert(key.clone(), schema_digest(&json!(value)));
    }
    let mut headers = BTreeMap::new();
    for (key, value) in &config.headers {
        headers.insert(key.clone(), schema_digest(&json!(value)));
    }
    let body = json!({
        "name": config.name,
        "transport": config.transport,
        "command": config.command,
        "args": config.args,
        "cwd": config.cwd,
        "env": env,
        "url": config.url,
        "headers": headers,
        "bearer_token_sha256": config.bearer_token.as_deref().map(|token| sha256_hex(token.as_bytes())),
    });
    schema_digest(&body)
}

/// Cache file next to the static `mcp.json` path.
#[must_use]
pub fn manifest_cache_path_for(mcp_config_file: &Path) -> PathBuf {
    mcp_config_file.with_file_name("mcp_manifest_cache.json")
}

fn cached_tool_is_valid(tool: &CachedMcpTool) -> bool {
    !tool.name.trim().is_empty()
        && tool.schema_sha256.len() == 64
        && tool
            .schema_sha256
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        && tool.input_schema.is_object()
        && tool.schema_sha256 == schema_digest(&tool.input_schema)
}

fn cached_manifest_is_valid(server: &str, manifest: &CachedMcpManifest) -> bool {
    if server.trim().is_empty() || manifest.server != server {
        return false;
    }
    if manifest.server_fingerprint.is_empty() {
        return false;
    }
    let Ok(updated_at) = manifest.updated_at.parse::<jiff::Timestamp>() else {
        return false;
    };
    let now = jiff::Timestamp::now().as_second();
    let updated = updated_at.as_second();
    if updated > now + MANIFEST_CACHE_FUTURE_SKEW_SECONDS {
        return false;
    }
    if now.saturating_sub(updated) > MANIFEST_CACHE_TTL_SECONDS {
        return false;
    }
    let mut names = HashSet::new();
    manifest
        .tools
        .iter()
        .all(|tool| names.insert(tool.name.clone()) && cached_tool_is_valid(tool))
}

fn write_manifest_cache_entry(
    cache_path: &Path,
    server: &str,
    server_fingerprint: String,
    tools: Vec<CachedMcpTool>,
) -> Result<(), String> {
    let _guard = MANIFEST_CACHE_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut entries = load_manifest_cache(cache_path);
    entries.insert(
        server.to_string(),
        CachedMcpManifest {
            server: server.to_string(),
            updated_at: jiff::Timestamp::now().to_string(),
            server_fingerprint,
            tools,
        },
    );
    if let Some(parent) = cache_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let file_name = cache_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("mcp_manifest_cache.json");
    let tmp = cache_path.with_file_name(format!(
        ".{file_name}.{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    let body = serde_json::to_vec_pretty(&entries).map_err(|error| error.to_string())?;
    if let Err(error) = std::fs::write(&tmp, body) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error.to_string());
    }
    if let Err(error) = std::fs::rename(&tmp, cache_path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(error.to_string());
    }
    Ok(())
}

/// Persist discovered MCP tool metadata under `cache_path` atomically.
///
/// # Errors
///
/// Returns an error if reading, serializing, or atomically writing fails.
pub fn persist_manifest_cache(
    cache_path: &Path,
    server: &str,
    tools: &[McpToolDescriptor],
) -> Result<(), String> {
    let legacy_fingerprint = schema_digest(&json!({"legacy_server": server}));
    write_manifest_cache_entry(
        cache_path,
        server,
        legacy_fingerprint,
        tools
            .iter()
            .map(|tool| CachedMcpTool {
                name: tool.name.clone(),
                description: tool.description.clone(),
                schema_sha256: schema_digest(&tool.parameters),
                input_schema: tool.parameters.clone(),
            })
            .collect(),
    )
}

fn persist_namespaced_manifest_cache(
    cache_path: &Path,
    config: &McpServerConfig,
    tools: &[NamespacedTool],
) -> Result<(), String> {
    write_manifest_cache_entry(
        cache_path,
        &config.name,
        server_fingerprint(config),
        tools
            .iter()
            .map(|tool| CachedMcpTool {
                name: tool.original.clone(),
                description: tool.description.clone(),
                schema_sha256: schema_digest(&tool.parameters),
                input_schema: tool.parameters.clone(),
            })
            .collect(),
    )
}

/// Load persisted MCP tool manifests, dropping stale or corrupt entries.
#[must_use]
pub fn load_manifest_cache(cache_path: &Path) -> BTreeMap<String, CachedMcpManifest> {
    let Ok(raw) = std::fs::read_to_string(cache_path) else {
        return BTreeMap::new();
    };
    let parsed: BTreeMap<String, CachedMcpManifest> =
        serde_json::from_str(&raw).unwrap_or_default();
    parsed
        .into_iter()
        .filter(|(server, manifest)| cached_manifest_is_valid(server, manifest))
        .collect()
}

struct SessionEntry {
    servers: Vec<Arc<ServerEntry>>,
    failed_servers: BTreeMap<String, String>,
    advertised_tools: StdMutex<HashMap<String, AdvertisedTool>>,
    initial_discovery_waited: AtomicBool,
}

impl Default for SessionEntry {
    fn default() -> Self {
        Self {
            servers: Vec::new(),
            failed_servers: BTreeMap::new(),
            advertised_tools: StdMutex::new(HashMap::new()),
            initial_discovery_waited: AtomicBool::new(false),
        }
    }
}

/// Snapshot of one session's connected MCP servers and tools.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMcpView {
    /// Connected server summaries.
    pub servers: Vec<Value>,
    /// Total discovered tool count.
    pub tool_count: usize,
}

/// Thread-safe registry of per-session external MCP clients.
pub struct McpSessionRegistry {
    sessions: Arc<RwLock<HashMap<SessionId, SessionEntry>>>,
    manifest_cache_path: RwLock<Option<PathBuf>>,
    connect_limiter: Arc<Semaphore>,
    publish_lock: Arc<StdMutex<()>>,
    finished_background_connections: Arc<AtomicUsize>,
}

impl Default for McpSessionRegistry {
    fn default() -> Self {
        Self {
            sessions: Arc::new(RwLock::new(HashMap::new())),
            manifest_cache_path: RwLock::new(None),
            connect_limiter: Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS)),
            publish_lock: Arc::new(StdMutex::new(())),
            finished_background_connections: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl std::fmt::Debug for McpSessionRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sessions = self.sessions.read().map(|guard| guard.len()).unwrap_or(0);
        formatter
            .debug_struct("McpSessionRegistry")
            .field("sessions", &sessions)
            .finish()
    }
}

impl McpSessionRegistry {
    /// Create an empty registry.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Configure where discovered tool manifests are cached across sessions.
    pub fn set_manifest_cache_path(&self, path: PathBuf) {
        *self
            .manifest_cache_path
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(path);
    }

    /// Configure where discovered tool manifests are cached across sessions.
    #[must_use]
    pub fn with_manifest_cache_path(self: Arc<Self>, path: PathBuf) -> Arc<Self> {
        self.set_manifest_cache_path(path);
        self
    }

    fn manifest_cache_path(&self) -> Option<PathBuf> {
        self.manifest_cache_path
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Connect servers for a session.
    ///
    /// When `fail_fast` is true the first failure rolls back newly connected
    /// servers and returns an error. Otherwise (static `mcp.json` entries and
    /// vertical bridges) cached manifests are exposed immediately and live
    /// connections run in the background so offline servers never block
    /// session creation.
    ///
    /// # Errors
    ///
    /// Returns the first connection failure when `fail_fast` is true.
    pub async fn connect_servers(
        &self,
        session_id: SessionId,
        configs: &[McpServerConfig],
        default_trusted: bool,
        fail_fast: bool,
    ) -> Result<SessionMcpView, String> {
        let cache_path = self.manifest_cache_path();
        if fail_fast {
            return self
                .connect_servers_fail_fast(
                    session_id,
                    configs,
                    default_trusted,
                    cache_path.as_deref(),
                )
                .await;
        }
        let cached = cache_path
            .as_deref()
            .map(load_manifest_cache)
            .unwrap_or_default();
        let replacing_names: HashSet<String> = configs
            .iter()
            .filter(|config| config.enabled)
            .map(|config| config.name.clone())
            .collect();
        let mut newly_connected: Vec<Arc<ServerEntry>> = Vec::new();
        let replaced = {
            let _publish = self
                .publish_lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for config in configs {
                if !config.enabled {
                    continue;
                }
                let trusted = config.trusted.unwrap_or(default_trusted);
                let expected_fingerprint = server_fingerprint(config);
                let cached_tools: Vec<ExternalMcpTool> = cached
                    .get(&config.name)
                    .filter(|manifest| manifest.server_fingerprint == expected_fingerprint)
                    .map(|manifest| {
                        manifest
                            .tools
                            .iter()
                            .map(|tool| ExternalMcpTool {
                                name: tool.name.clone(),
                                description: tool.description.clone(),
                                input_schema: tool.input_schema.clone(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let tools = namespace_tools(
                    &config.name,
                    &cached_tools,
                    &self.existing_tool_names(session_id, &newly_connected, &replacing_names),
                );
                let entry = Arc::new(ServerEntry {
                    config: config.clone(),
                    trusted: AtomicBool::new(trusted),
                    ephemeral: false,
                    client: Mutex::new(None),
                    connect_gate: Mutex::new(()),
                    connected: AtomicBool::new(false),
                    tools: std::sync::RwLock::new(tools),
                    reconnect_error: std::sync::RwLock::new(None),
                    cancel: CancellationToken::new(),
                });
                newly_connected.push(entry);
            }
            self.insert_entries(session_id, &newly_connected)
        };
        self.dispose_entries(replaced).await;
        for entry in newly_connected {
            let sessions = Arc::clone(&self.sessions);
            let cache_path = cache_path.clone();
            let limiter = Arc::clone(&self.connect_limiter);
            let publish_lock = Arc::clone(&self.publish_lock);
            let finished = Arc::clone(&self.finished_background_connections);
            tokio::spawn(async move {
                run_background_connect(
                    sessions,
                    cache_path,
                    limiter,
                    publish_lock,
                    finished,
                    session_id,
                    entry,
                )
                .await;
            });
        }
        Ok(self.session_view(session_id).unwrap_or(SessionMcpView {
            servers: Vec::new(),
            tool_count: 0,
        }))
    }

    async fn connect_servers_fail_fast(
        &self,
        session_id: SessionId,
        configs: &[McpServerConfig],
        default_trusted: bool,
        cache_path: Option<&Path>,
    ) -> Result<SessionMcpView, String> {
        let mut connected: Vec<(McpServerConfig, McpClient)> = Vec::new();
        for config in configs {
            if !config.enabled {
                continue;
            }
            let client = match McpClient::connect(config.clone()).await {
                Ok(client) => client,
                Err(error) => {
                    for (_, mut client) in connected {
                        client.close().await;
                    }
                    return Err(format!(
                        "MCP server `{}` failed to connect: {error}",
                        config.name
                    ));
                }
            };
            connected.push((config.clone(), client));
        }
        if connected.is_empty() {
            return Ok(self.session_view(session_id).unwrap_or(SessionMcpView {
                servers: Vec::new(),
                tool_count: 0,
            }));
        }
        let mut newly_connected: Vec<Arc<ServerEntry>> = Vec::new();
        let replacing_names: HashSet<String> = configs
            .iter()
            .filter(|config| config.enabled)
            .map(|config| config.name.clone())
            .collect();
        let replaced = {
            let _publish = self
                .publish_lock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for (config, client) in connected {
                let trusted = config.trusted.unwrap_or(default_trusted);
                let tools = namespace_tools(
                    &config.name,
                    client.tools(),
                    &self.existing_tool_names(session_id, &newly_connected, &replacing_names),
                );
                if let Some(path) = cache_path
                    && let Err(error) = persist_namespaced_manifest_cache(path, &config, &tools)
                {
                    tracing::warn!(
                        server = config.name.as_str(),
                        %error,
                        "failed to persist MCP manifest cache"
                    );
                }
                let entry = Arc::new(ServerEntry {
                    config: config.clone(),
                    trusted: AtomicBool::new(trusted),
                    ephemeral: true,
                    client: Mutex::new(Some(client)),
                    connect_gate: Mutex::new(()),
                    connected: AtomicBool::new(true),
                    tools: std::sync::RwLock::new(tools),
                    reconnect_error: std::sync::RwLock::new(None),
                    cancel: CancellationToken::new(),
                });
                newly_connected.push(entry);
            }
            self.insert_entries(session_id, &newly_connected)
        };
        self.dispose_entries(replaced).await;
        Ok(self.session_view(session_id).unwrap_or(SessionMcpView {
            servers: Vec::new(),
            tool_count: 0,
        }))
    }

    fn insert_entries(
        &self,
        session_id: SessionId,
        new_entries: &[Arc<ServerEntry>],
    ) -> Vec<Arc<ServerEntry>> {
        if new_entries.is_empty() {
            return Vec::new();
        }
        let mut replaced = Vec::new();
        let mut sessions = self
            .sessions
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = sessions.entry(session_id).or_default();
        for new_entry in new_entries {
            entry.failed_servers.remove(&new_entry.config.name);
            if let Some(index) = entry
                .servers
                .iter()
                .position(|existing| existing.config.name == new_entry.config.name)
            {
                replaced.push(entry.servers.remove(index));
            }
            entry.servers.push(Arc::clone(new_entry));
        }
        replaced
    }

    async fn dispose_entries(&self, entries: Vec<Arc<ServerEntry>>) {
        for old in entries {
            old.cancel.cancel();
            let mut guard = old.client.lock().await;
            if let Some(mut client) = guard.take() {
                client.close().await;
            }
            old.connected.store(false, Ordering::SeqCst);
        }
    }

    fn existing_tool_names(
        &self,
        session_id: SessionId,
        pending: &[Arc<ServerEntry>],
        replacing_names: &HashSet<String>,
    ) -> HashSet<String> {
        let mut names = HashSet::new();
        if let Ok(sessions) = self.sessions.read()
            && let Some(entry) = sessions.get(&session_id)
        {
            for server in &entry.servers {
                if replacing_names.contains(&server.config.name) {
                    continue;
                }
                let guard = server.tools.read().unwrap_or_else(|p| p.into_inner());
                for tool in guard.iter() {
                    names.insert(tool.namespaced.clone());
                }
            }
        }
        for server in pending {
            let guard = server.tools.read().unwrap_or_else(|p| p.into_inner());
            for tool in guard.iter() {
                names.insert(tool.namespaced.clone());
            }
        }
        names
    }

    /// Disconnect and tear down specific servers for a session while keeping
    /// all other connected servers untouched.
    pub async fn disconnect_server_names(&self, session_id: SessionId, names: &[String]) {
        if names.is_empty() {
            return;
        }
        let removed = {
            let mut sessions = self
                .sessions
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(entry) = sessions.get_mut(&session_id) else {
                return;
            };
            let mut removed = Vec::new();
            entry.servers.retain(|server| {
                if names.iter().any(|name| name == &server.config.name) {
                    removed.push(Arc::clone(server));
                    false
                } else {
                    true
                }
            });
            for name in names {
                entry.failed_servers.remove(name);
            }
            let mut advertised = entry
                .advertised_tools
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            advertised.retain(|_, tool| !names.iter().any(|name| name == &tool.server));
            drop(advertised);
            if entry.servers.is_empty() && entry.failed_servers.is_empty() {
                sessions.remove(&session_id);
            }
            removed
        };
        for server in removed {
            server.cancel.cancel();
            let mut guard = server.client.lock().await;
            if let Some(mut client) = guard.take() {
                client.close().await;
            }
            server.connected.store(false, Ordering::SeqCst);
        }
    }

    /// Disconnect and tear down every external server for a session.
    pub async fn disconnect_session(&self, session_id: SessionId) {
        let removed = self
            .sessions
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&session_id);
        if let Some(entry) = removed {
            for server in entry.servers {
                server.cancel.cancel();
                let mut guard = server.client.lock().await;
                if let Some(mut client) = guard.take() {
                    client.close().await;
                }
                server.connected.store(false, Ordering::SeqCst);
            }
        }
    }

    /// Tool definitions exposed to the provider for one session.
    #[must_use]
    pub fn tool_definitions(&self, session_id: SessionId) -> Vec<McpToolDescriptor> {
        let sessions = self
            .sessions
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(entry) = sessions.get(&session_id) else {
            return Vec::new();
        };
        let mut tools = Vec::new();
        let mut advertised = HashMap::new();
        for server in &entry.servers {
            let guard = server.tools.read().unwrap_or_else(|p| p.into_inner());
            for tool in guard.iter() {
                if is_tool_disabled(&server.config, tool) {
                    continue;
                }
                advertised.insert(
                    tool.namespaced.clone(),
                    AdvertisedTool {
                        server: server.config.name.clone(),
                        original: tool.original.clone(),
                        schema_sha256: schema_digest(&tool.parameters),
                    },
                );
                tools.push(McpToolDescriptor {
                    name: tool.namespaced.clone(),
                    description: format!("[mcp:{}] {}", server.config.name, tool.description),
                    parameters: tool.parameters.clone(),
                });
            }
        }
        *entry
            .advertised_tools
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = advertised;
        tools
    }

    /// Whether a session marks the server owning `namespaced_tool` as trusted
    /// for headless auto-approval.
    #[must_use]
    pub fn is_tool_trusted(&self, session_id: SessionId, namespaced_tool: &str) -> bool {
        let sessions = self
            .sessions
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(entry) = sessions.get(&session_id) else {
            return false;
        };
        for server in &entry.servers {
            let guard = server.tools.read().unwrap_or_else(|p| p.into_inner());
            if guard.iter().any(|tool| {
                !is_tool_disabled(&server.config, tool) && tool.namespaced == namespaced_tool
            }) {
                return server.trusted.load(Ordering::SeqCst);
            }
        }
        false
    }

    /// Whether a session marks the server owning `namespaced_tool` as trusted
    /// for headless auto-approval, waiting bounded for pending background
    /// discovery when the tool is not advertised yet.
    pub async fn is_tool_trusted_after_discovery(
        &self,
        session_id: SessionId,
        namespaced_tool: &str,
    ) -> bool {
        if !self.session_advertises_tool(session_id, namespaced_tool) {
            self.wait_for_pending_discovery(session_id, namespaced_tool)
                .await;
        }
        self.is_tool_trusted(session_id, namespaced_tool)
    }

    /// Wait once per session, up to a bounded duration, for background MCP
    /// discovery before the first model step builds its provider tool list.
    ///
    /// Session creation stays non-blocking for offline servers. Waiting only
    /// on the first model step gives a healthy uncached server the chance to
    /// contribute its tools to the initial provider request while keeping the
    /// delay bounded for servers that remain offline or unresponsive.
    pub async fn wait_for_initial_discovery(&self, session_id: SessionId) {
        let should_wait = {
            let sessions = self
                .sessions
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            sessions
                .get(&session_id)
                .is_some_and(|entry| !entry.initial_discovery_waited.swap(true, Ordering::SeqCst))
        };
        if !should_wait {
            return;
        }
        let deadline = Instant::now() + INITIAL_DISCOVERY_WAIT_TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match tokio::time::timeout(remaining, self.has_pending_discovery(session_id)).await {
                Ok(true) => {}
                Ok(false) | Err(_) => break,
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            tokio::time::sleep(PENDING_DISCOVERY_POLL_INTERVAL.min(remaining)).await;
        }
    }

    /// Number of background MCP connection tasks that have finished since this
    /// registry was created.
    #[must_use]
    pub fn finished_background_connections(&self) -> usize {
        self.finished_background_connections.load(Ordering::SeqCst)
    }

    /// Update the default trust policy for ephemeral host-injected servers
    /// (configs with an explicit `trusted` flag keep their declared value).
    pub fn set_session_trust(&self, session_id: SessionId, default_trusted: bool) {
        let sessions = self
            .sessions
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = sessions.get(&session_id) {
            for server in &entry.servers {
                if server.ephemeral {
                    server.trusted.store(
                        server.config.trusted.unwrap_or(default_trusted),
                        Ordering::SeqCst,
                    );
                }
            }
        }
    }

    /// Invoke one namespaced external MCP tool for a session.
    ///
    /// # Errors
    ///
    /// Returns an error when the tool is unknown or the MCP call fails.
    pub async fn call_tool(
        &self,
        session_id: SessionId,
        namespaced: &str,
        arguments: Value,
    ) -> Result<String, String> {
        self.call_tool_with_origin(session_id, namespaced, arguments, ToolCallOrigin::Model)
            .await
    }

    /// Invoke one namespaced external MCP tool for a direct panel request.
    ///
    /// Unlike model-generated calls, direct calls validate against the lookup
    /// snapshot captured for this call instead of the last model-advertised
    /// tool digest, so a panel can recover after a manifest refresh.
    ///
    /// # Errors
    ///
    /// Returns an error when the tool is unknown or the MCP call fails.
    pub async fn call_tool_direct(
        &self,
        session_id: SessionId,
        namespaced: &str,
        arguments: Value,
    ) -> Result<String, String> {
        self.call_tool_with_origin(session_id, namespaced, arguments, ToolCallOrigin::Direct)
            .await
    }

    async fn call_tool_with_origin(
        &self,
        session_id: SessionId,
        namespaced: &str,
        arguments: Value,
        origin: ToolCallOrigin,
    ) -> Result<String, String> {
        let mut target = self.lookup_tool_target(session_id, namespaced)?;
        if target.is_none()
            && self
                .wait_for_pending_discovery(session_id, namespaced)
                .await
        {
            target = self.lookup_tool_target(session_id, namespaced)?;
        }
        let Some((server, original, lookup_schema)) = target else {
            return Err(format!("unknown external MCP tool `{namespaced}`"));
        };
        let expected_schema = match origin {
            ToolCallOrigin::Model => {
                let advertised = self.advertised_tool(session_id, namespaced);
                if let Some(advertised) = &advertised {
                    if advertised.server != server.config.name {
                        return Err(format!(
                            "MCP server `{}` tool `{original}`: cached manifest is stale because the tool was advertised by server `{}`; the manifest was refreshed, retry with the updated tool definitions",
                            server.config.name, advertised.server
                        ));
                    }
                    if advertised.original != original {
                        return Err(format!(
                            "MCP server `{}` tool `{original}`: cached manifest is stale because advertised alias `{namespaced}` no longer maps to tool `{}`; the manifest was refreshed, retry with the updated tool definitions",
                            server.config.name, advertised.original
                        ));
                    }
                }
                advertised
                    .map(|tool| tool.schema_sha256)
                    .unwrap_or(lookup_schema)
            }
            ToolCallOrigin::Direct => lookup_schema,
        };
        let mut setup_attempts = 0u8;
        let mut client_guard = loop {
            if let Err(error) = self.ensure_server_connected(session_id, &server).await {
                return Err(format!(
                    "MCP server `{}` tool `{original}`: {error}",
                    server.config.name
                ));
            }
            let guard = server.client.lock().await;
            if guard.is_none() {
                drop(guard);
                if setup_attempts >= 2 {
                    return Err(format!(
                        "MCP server `{}` tool `{original}`: connection is not available",
                        server.config.name
                    ));
                }
                setup_attempts += 1;
                continue;
            }
            // If the live manifest no longer contains this tool, or its schema
            // changed relative to the descriptor that was advertised or
            // captured at lookup, refresh has already happened; refuse to
            // dispatch against a mismatch. The client lock keeps this check
            // consistent with the client that will receive the call because
            // install_fresh_client updates server.tools under the same lock.
            let live_tool_check = {
                let guard = server.tools.read().unwrap_or_else(|p| p.into_inner());
                match guard.iter().find(|tool| tool.original == original) {
                    None => Err(LiveToolProblem::Stale(
                        "the tool is no longer advertised".to_string(),
                    )),
                    Some(tool) if is_tool_disabled(&server.config, tool) => {
                        Err(LiveToolProblem::Disabled(format!(
                            "MCP tool `{namespaced}` is disabled for server `{}`",
                            server.config.name
                        )))
                    }
                    Some(tool) if schema_digest(&tool.parameters) != expected_schema => Err(
                        LiveToolProblem::Stale("the tool input schema changed".to_string()),
                    ),
                    Some(_) => Ok(()),
                }
            };
            match live_tool_check {
                Ok(()) => {}
                Err(LiveToolProblem::Stale(reason)) => {
                    drop(guard);
                    return Err(format!(
                        "MCP server `{}` tool `{original}`: cached manifest is stale because {reason}; the manifest was refreshed, retry with the updated tool definitions",
                        server.config.name
                    ));
                }
                Err(LiveToolProblem::Disabled(message)) => {
                    drop(guard);
                    return Err(message);
                }
            }
            break guard;
        };
        let Some(client) = client_guard.as_mut() else {
            return Err(format!(
                "MCP server `{}` tool `{original}`: connection is not available",
                server.config.name
            ));
        };
        let first_err = match client.call_tool(&original, arguments).await {
            Ok(output) => {
                *server
                    .reconnect_error
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
                return Ok(output);
            }
            Err(error) => error,
        };
        let is_transport_failure = matches!(
            first_err,
            McpClientError::Transport(_) | McpClientError::SessionExpired
        );
        if !is_transport_failure {
            return Err(format!(
                "MCP server `{}` tool `{original}`: {first_err}",
                server.config.name
            ));
        }
        // Only reconnect if this exact ServerEntry is still attached to the
        // session (never reopen a server torn down concurrently).
        let still_attached = entry_attached(&self.sessions, session_id, &server);
        let stale = client_guard.take();
        server.connected.store(false, Ordering::SeqCst);
        let message = format!("{first_err}; connection will be retried on the next tool call");
        if still_attached && let Ok(mut err_slot) = server.reconnect_error.write() {
            *err_slot = Some(message.clone());
        }
        drop(client_guard);
        if let Some(mut stale) = stale {
            stale.close().await;
        }
        if !still_attached {
            return Err(format!(
                "MCP server `{}` tool `{original}`: {first_err} (server detached during call)",
                server.config.name
            ));
        }
        tracing::warn!(
            server = server.config.name.as_str(),
            tool = original.as_str(),
            error = %first_err,
            "MCP transport dropped; connection cleared for lazy reconnect without replaying"
        );
        // Never replay an in-flight tool invocation automatically after a
        // transport drop: external tools may have side effects and the server
        // may have executed the call before disconnecting.
        Err(format!(
            "MCP server `{}` tool `{original}` failed due to transport drop ({message}). Execution result is unknown and was NOT replayed.",
            server.config.name
        ))
    }

    fn lookup_tool_target(
        &self,
        session_id: SessionId,
        namespaced: &str,
    ) -> Result<Option<(Arc<ServerEntry>, String, String)>, String> {
        let sessions = self
            .sessions
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(entry) = sessions.get(&session_id) else {
            return Err("no external MCP servers connected for the session".to_string());
        };
        for server in &entry.servers {
            let guard = server.tools.read().unwrap_or_else(|p| p.into_inner());
            if let Some(tool) = guard.iter().find(|tool| tool.namespaced == namespaced) {
                if is_tool_disabled(&server.config, tool) {
                    return Err(format!(
                        "MCP tool `{namespaced}` is disabled for server `{}`",
                        server.config.name
                    ));
                }
                return Ok(Some((
                    Arc::clone(server),
                    tool.original.clone(),
                    schema_digest(&tool.parameters),
                )));
            }
        }
        Ok(None)
    }

    fn advertised_tool(&self, session_id: SessionId, namespaced: &str) -> Option<AdvertisedTool> {
        let sessions = self
            .sessions
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = sessions.get(&session_id)?;
        let advertised = entry
            .advertised_tools
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        advertised.get(namespaced).cloned()
    }

    fn session_advertises_tool(&self, session_id: SessionId, namespaced: &str) -> bool {
        let sessions = self
            .sessions
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(entry) = sessions.get(&session_id) else {
            return false;
        };
        entry.servers.iter().any(|server| {
            let guard = server.tools.read().unwrap_or_else(|p| p.into_inner());
            guard.iter().any(|tool| tool.namespaced == namespaced)
        })
    }

    async fn has_pending_discovery(&self, session_id: SessionId) -> bool {
        let candidates: Vec<Arc<ServerEntry>> = {
            let sessions = self
                .sessions
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(entry) = sessions.get(&session_id) else {
                return false;
            };
            entry
                .servers
                .iter()
                .filter(|server| {
                    if server.cancel.is_cancelled() || server.connected.load(Ordering::SeqCst) {
                        return false;
                    }
                    server
                        .reconnect_error
                        .read()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .is_none()
                })
                .cloned()
                .collect()
        };
        for server in candidates {
            let guard = server.client.lock().await;
            if guard.is_none() {
                return true;
            }
        }
        false
    }

    async fn wait_for_pending_discovery(&self, session_id: SessionId, namespaced: &str) -> bool {
        let deadline = Instant::now() + PENDING_DISCOVERY_WAIT_TIMEOUT;
        let mut saw_pending = false;
        loop {
            if self.session_advertises_tool(session_id, namespaced) {
                return true;
            }
            if !self.has_pending_discovery(session_id).await {
                return saw_pending;
            }
            saw_pending = true;
            if Instant::now() >= deadline {
                return true;
            }
            tokio::time::sleep(PENDING_DISCOVERY_POLL_INTERVAL).await;
        }
    }

    async fn ensure_server_connected(
        &self,
        session_id: SessionId,
        server: &Arc<ServerEntry>,
    ) -> Result<(), String> {
        {
            let guard = server.client.lock().await;
            if guard.is_some() {
                return Ok(());
            }
        }
        let _gate = tokio::select! {
            biased;
            _ = server.cancel.cancelled() => return Err("server detached".to_string()),
            guard = server.connect_gate.lock() => guard,
        };
        {
            let guard = server.client.lock().await;
            if guard.is_some() {
                return Ok(());
            }
        }
        if server.cancel.is_cancelled() || !entry_attached(&self.sessions, session_id, server) {
            return Err("server detached during connection".to_string());
        }
        match connect_with_retries(&server.config, &server.cancel).await {
            Ok(fresh) => {
                let cache_path = self.manifest_cache_path();
                if install_fresh_client(
                    &self.sessions,
                    &self.publish_lock,
                    cache_path.as_deref(),
                    session_id,
                    server,
                    fresh,
                )
                .await
                {
                    Ok(())
                } else {
                    Err("server detached during connection".to_string())
                }
            }
            Err(error) => {
                let message = format!("MCP server `{}` {error}", server.config.name);
                if !server.cancel.is_cancelled()
                    && entry_attached(&self.sessions, session_id, server)
                    && let Ok(mut err_slot) = server.reconnect_error.write()
                {
                    *err_slot = Some(message);
                }
                Err(error)
            }
        }
    }

    /// Snapshot of one session's connected servers and tools.
    #[must_use]
    pub fn session_view(&self, session_id: SessionId) -> Option<SessionMcpView> {
        let sessions = self
            .sessions
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = sessions.get(&session_id)?;
        let mut servers = Vec::new();
        let mut tool_count = 0usize;
        for server in &entry.servers {
            let guard = server.tools.read().unwrap_or_else(|p| p.into_inner());
            let active_tools: Vec<&NamespacedTool> = guard
                .iter()
                .filter(|tool| !is_tool_disabled(&server.config, tool))
                .collect();
            let names: Vec<&str> = active_tools
                .iter()
                .map(|tool| tool.original.as_str())
                .collect();
            let namespaced_names: Vec<String> = active_tools
                .iter()
                .map(|tool| tool.namespaced.clone())
                .collect();
            let disabled_count = guard.len().saturating_sub(active_tools.len());
            tool_count += active_tools.len();
            let reconnect_error = server
                .reconnect_error
                .read()
                .ok()
                .and_then(|guard| guard.clone());
            let (status, error_field) = match reconnect_error {
                Some(reason) => ("error", json!(reason)),
                None if server.connected.load(Ordering::SeqCst) => ("connected", Value::Null),
                None => ("connecting", Value::Null),
            };
            let mut row = json!({
                "name": server.config.name,
                "transport": server.config.transport,
                "trusted": server.trusted.load(Ordering::SeqCst),
                "status": status,
                "tools": names,
                "namespaced_tools": namespaced_names,
                "disabled_tools": server.config.disabled_tools,
                "disabled_count": disabled_count,
            });
            if !error_field.is_null() {
                row["error"] = error_field;
            }
            servers.push(row);
        }
        for (name, error) in &entry.failed_servers {
            servers.push(json!({
                "name": name,
                "status": "error",
                "error": error,
                "tools": [],
                "namespaced_tools": [],
            }));
        }
        Some(SessionMcpView {
            servers,
            tool_count,
        })
    }

    /// Overview of every session with connected external MCP tools.
    #[must_use]
    pub fn overview(&self) -> Value {
        let sessions = self
            .sessions
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut rows = Vec::new();
        for (session_id, entry) in sessions.iter() {
            let tools: Vec<Value> = entry
                .servers
                .iter()
                .flat_map(|server| {
                    let guard = server.tools.read().unwrap_or_else(|p| p.into_inner());
                    guard
                        .iter()
                        .filter(|tool| !is_tool_disabled(&server.config, tool))
                        .map(|tool| {
                            json!({
                                "name": tool.namespaced,
                                "server": server.config.name,
                                "tool": tool.original,
                                "description": tool.description,
                                "trusted": server.trusted.load(Ordering::SeqCst),
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .collect();
            rows.push(json!({
                "session_id": session_id,
                "servers": entry.servers.iter().map(|server| json!({
                    "name": server.config.name,
                    "transport": server.config.transport,
                    "trusted": server.trusted.load(Ordering::SeqCst),
                })).collect::<Vec<_>>(),
                "tools": tools,
            }));
        }
        json!({"sessions": rows})
    }
}

fn entry_attached(
    sessions: &RwLock<HashMap<SessionId, SessionEntry>>,
    session_id: SessionId,
    entry: &Arc<ServerEntry>,
) -> bool {
    let sessions = sessions.read().unwrap_or_else(|issued| issued.into_inner());
    sessions.get(&session_id).is_some_and(|session| {
        session
            .servers
            .iter()
            .any(|current| Arc::ptr_eq(current, entry))
    })
}

async fn connect_with_retries(
    config: &McpServerConfig,
    cancel: &CancellationToken,
) -> Result<McpClient, String> {
    let mut last_error = String::new();
    for attempt in 1..=MAX_CONNECT_ATTEMPTS {
        if cancel.is_cancelled() {
            return Err("connection cancelled".to_string());
        }
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("connection cancelled".to_string()),
            result = McpClient::connect(config.clone()) => result,
        };
        match result {
            Ok(client) => return Ok(client),
            Err(error) => last_error = error.to_string(),
        }
        if attempt < MAX_CONNECT_ATTEMPTS {
            let backoff = Duration::from_millis(100 * attempt as u64);
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return Err("connection cancelled".to_string()),
                () = tokio::time::sleep(backoff) => {}
            }
        }
    }
    Err(format!(
        "failed to connect after {MAX_CONNECT_ATTEMPTS} attempts: {last_error}"
    ))
}

async fn install_fresh_client(
    sessions: &RwLock<HashMap<SessionId, SessionEntry>>,
    publish_lock: &StdMutex<()>,
    cache_path: Option<&Path>,
    session_id: SessionId,
    server: &Arc<ServerEntry>,
    mut fresh: McpClient,
) -> bool {
    let mut guard = server.client.lock().await;
    if server.cancel.is_cancelled() {
        drop(guard);
        fresh.close().await;
        return false;
    }
    let tools = {
        let publish_guard = publish_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let other_names = {
            let sessions = sessions
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            sessions.get(&session_id).and_then(|session| {
                if !session
                    .servers
                    .iter()
                    .any(|current| Arc::ptr_eq(current, server))
                {
                    return None;
                }
                let mut other_names = HashSet::new();
                for other in &session.servers {
                    if Arc::ptr_eq(other, server) {
                        continue;
                    }
                    let guard = other.tools.read().unwrap_or_else(|p| p.into_inner());
                    for tool in guard.iter() {
                        other_names.insert(tool.namespaced.clone());
                    }
                }
                Some(other_names)
            })
        };
        let result = other_names.map(|other_names| {
            let tools = namespace_tools(&server.config.name, fresh.tools(), &other_names);
            *server.tools.write().unwrap_or_else(|p| p.into_inner()) = tools.clone();
            tools
        });
        drop(publish_guard);
        result
    };
    let Some(tools) = tools else {
        drop(guard);
        fresh.close().await;
        return false;
    };
    if let Some(path) = cache_path
        && let Err(error) = persist_namespaced_manifest_cache(path, &server.config, &tools)
    {
        tracing::warn!(
            server = server.config.name.as_str(),
            %error,
            "failed to persist MCP manifest cache"
        );
    }
    *guard = Some(fresh);
    server.connected.store(true, Ordering::SeqCst);
    if let Ok(mut slot) = server.reconnect_error.write() {
        *slot = None;
    }
    true
}

struct FinishedBackgroundConnect(Arc<AtomicUsize>);

impl Drop for FinishedBackgroundConnect {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

async fn run_background_connect(
    sessions: Arc<RwLock<HashMap<SessionId, SessionEntry>>>,
    cache_path: Option<PathBuf>,
    limiter: Arc<Semaphore>,
    publish_lock: Arc<StdMutex<()>>,
    finished: Arc<AtomicUsize>,
    session_id: SessionId,
    server: Arc<ServerEntry>,
) {
    let _finished = FinishedBackgroundConnect(finished);
    let Ok(_permit) = limiter.acquire_owned().await else {
        return;
    };
    if server.cancel.is_cancelled() {
        return;
    }
    let gate = tokio::select! {
        biased;
        _ = server.cancel.cancelled() => return,
        guard = server.connect_gate.lock() => guard,
    };
    {
        let guard = server.client.lock().await;
        if guard.is_some() {
            return;
        }
    }
    match connect_with_retries(&server.config, &server.cancel).await {
        Ok(fresh) => {
            let _ = install_fresh_client(
                &sessions,
                &publish_lock,
                cache_path.as_deref(),
                session_id,
                &server,
                fresh,
            )
            .await;
            drop(gate);
        }
        Err(error) => {
            if !server.cancel.is_cancelled() && entry_attached(&sessions, session_id, &server) {
                let message = format!("MCP server `{}` {error}", server.config.name);
                tracing::warn!(
                    server = server.config.name.as_str(),
                    error = %message,
                    "background MCP connection failed"
                );
                if let Ok(mut slot) = server.reconnect_error.write() {
                    *slot = Some(message);
                }
            }
            drop(gate);
        }
    }
}

fn sanitize_segment(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "tool".to_string()
    } else {
        out
    }
}

fn short_hash(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    digest[..4]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn namespace_tools(
    server: &str,
    tools: &[ExternalMcpTool],
    used: &HashSet<String>,
) -> Vec<NamespacedTool> {
    let mut used = used.clone();
    let mut result = Vec::new();
    let server_segment = sanitize_segment(server);
    for tool in tools {
        let tool_segment = sanitize_segment(&tool.name);
        let mut candidate = format!("mcp__{server_segment}__{tool_segment}");
        if candidate.len() > 64 {
            let suffix = short_hash(&format!("{server}/{}", tool.name));
            let prefix_len = 63usize.saturating_sub(suffix.len());
            candidate = format!("{}_", &candidate[..prefix_len.min(candidate.len())]);
            candidate.push_str(&suffix);
        }
        if used.contains(&candidate) {
            let suffix = short_hash(&format!("{server}/{}/{}", tool.name, result.len()));
            let prefix_len = 63usize.saturating_sub(suffix.len());
            let mut base = candidate[..prefix_len.min(candidate.len())].to_string();
            base.push('_');
            base.push_str(&suffix);
            candidate = base;
        }
        used.insert(candidate.clone());
        result.push(NamespacedTool {
            namespaced: candidate,
            original: tool.name.clone(),
            description: tool.description.clone(),
            parameters: tool.input_schema.clone(),
        });
    }
    result
}

/// Load enabled static servers from `mcp.json`.
#[must_use]
pub fn load_static_mcp_configs(path: &Path) -> Vec<McpServerConfig> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        tracing::warn!(path = %path.display(), "invalid mcp.json ignored");
        return Vec::new();
    };
    let mut configs = Vec::new();
    for entry in value["servers"].as_array().into_iter().flatten() {
        let Some(name) = entry["name"]
            .as_str()
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        if entry["enabled"].as_bool() == Some(false) {
            continue;
        }
        let transport = entry["transport"]
            .as_str()
            .unwrap_or_else(|| entry["url"].as_str().map_or("stdio", |_| "streamable_http"))
            .to_string();
        let command_raw = entry["command"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string();
        let mut args: Vec<String> = entry["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let mut command = command_raw.clone();
        if args.is_empty() && !command_raw.is_empty() && command_raw.contains(char::is_whitespace) {
            let mut parts = split_command_line(&command_raw);
            if !parts.is_empty() {
                command = parts.remove(0);
                args = parts;
            }
        }
        let url = entry["url"].as_str().map(str::to_string);
        if url.is_none() && command.is_empty() {
            continue;
        }
        let mut headers: BTreeMap<String, String> = BTreeMap::new();
        if let Some(map) = entry["headers"].as_object() {
            for (key, value) in map {
                if let Some(value) = value.as_str() {
                    headers.insert(key.clone(), value.to_string());
                }
            }
        }
        let auth_mode = entry["auth_mode"].as_str().unwrap_or("none");
        let bearer_token = if auth_mode == "bearer" {
            entry["bearer_token"].as_str().map(str::to_string)
        } else {
            None
        };
        let env = entry["env"]
            .as_object()
            .map(|map| {
                map.iter()
                    .filter_map(|(key, value)| value.as_str().map(|v| (key.clone(), v.to_string())))
                    .collect()
            })
            .unwrap_or_default();
        configs.push(McpServerConfig {
            name: name.to_string(),
            transport,
            command,
            args,
            cwd: entry["cwd"].as_str().map(str::to_string),
            env,
            url,
            headers,
            bearer_token,
            timeout_ms: entry["timeout_ms"].as_u64(),
            enabled: true,
            trusted: entry["trusted"]
                .as_bool()
                .or_else(|| entry["auto_approve"].as_bool()),
            disabled_tools: entry["disabled_tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect(),
        });
    }
    configs
}

/// Minimal shell-free command line splitter for legacy `mcp.json` entries.
fn split_command_line(raw: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => current.push(c),
            (None, '\'' | '"') => quote = Some(ch),
            (None, c) if c.is_whitespace() => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            (None, c) => current.push(c),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespace_is_clean_and_collision_free() {
        let used = HashSet::new();
        let tools = vec![
            ExternalMcpTool {
                name: "read/file".to_string(),
                description: "Read".to_string(),
                input_schema: json!({"type": "object"}),
            },
            ExternalMcpTool {
                name: "read_file".to_string(),
                description: "Read alternate".to_string(),
                input_schema: json!({"type": "object"}),
            },
        ];
        let mapped = namespace_tools("demo server", &tools, &used);
        assert_eq!(mapped.len(), 2);
        assert!(
            mapped[0]
                .namespaced
                .starts_with("mcp__demo_server__read_file")
        );
        assert_ne!(mapped[0].namespaced, mapped[1].namespaced);
        assert!(mapped.iter().all(|tool| tool.namespaced.len() <= 64));
    }

    #[test]
    fn static_config_skips_disabled_and_parses_legacy_command() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("mcp.json");
        let cwd = dir.path().to_string_lossy().to_string();
        std::fs::write(
            &path,
            json!({"servers": [
                {"name": "disabled", "command": "x", "enabled": false},
                {"name": "legacy", "command": "fcode-mcp --preset git", "cwd": cwd, "enabled": true},
                {"name": "http", "transport": "streamable_http", "url": "http://127.0.0.1:9/mcp", "enabled": true}
            ]})
            .to_string(),
        )
        .expect("write");
        let configs = load_static_mcp_configs(&path);
        assert_eq!(configs.len(), 2);
        assert_eq!(configs[0].command, "fcode-mcp");
        assert_eq!(configs[0].args, vec!["--preset", "git"]);
        assert_eq!(configs[0].cwd.as_deref(), Some(cwd.as_str()));
        assert_eq!(configs[1].transport, "streamable_http");
    }

    #[tokio::test]
    async fn unavailable_static_server_is_recorded_in_session_view() {
        let registry = McpSessionRegistry::new();
        let session = SessionId::new();
        let bad = McpServerConfig {
            name: "offline-demo".to_string(),
            transport: "streamable_http".to_string(),
            command: String::new(),
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            url: Some("http://127.0.0.1:1/unreachable-mcp".to_string()),
            headers: BTreeMap::new(),
            bearer_token: None,
            timeout_ms: Some(2000),
            trusted: Some(false),
            enabled: true,
            disabled_tools: Vec::new(),
        };
        let view = registry
            .connect_servers(session, &[bad], false, false)
            .await
            .expect("static failure should not fail fast");
        assert_eq!(view.tool_count, 0);
        assert_eq!(view.servers.len(), 1);
        assert_eq!(view.servers[0]["name"], "offline-demo");
        assert!(
            view.servers[0]["status"] == "connecting" || view.servers[0]["status"] == "error",
            "unexpected initial status: {}",
            view.servers[0]
        );
        let first_view = registry.session_view(session);
        let mut last_observed = first_view
            .as_ref()
            .and_then(|view| view.servers.first())
            .cloned()
            .unwrap_or(Value::Null);
        let mut errored = if last_observed["status"] == "error" {
            first_view
        } else {
            None
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        while errored.is_none() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
            let view = registry.session_view(session).expect("session view");
            last_observed = view.servers.first().cloned().unwrap_or(Value::Null);
            if last_observed["status"] == "error" {
                errored = Some(view);
            }
        }
        let view = errored.unwrap_or_else(|| {
            panic!(
                "offline static server must report an error in the background; last observed server row: {last_observed}"
            )
        });
        assert!(
            view.servers[0]["error"]
                .as_str()
                .is_some_and(|text| text.contains("failed to connect after 3 attempts"))
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn call_tool_waits_for_pending_background_discovery() {
        const SLOW_STDIO_SCRIPT: &str = r#"#!/bin/sh
sleep 0.5
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"slow-stdio","version":"1.0.0"}}}\n' "$id"
      ;;
    *'"method":"tools/list"'*)
      id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"stdio_echo","description":"Echo from slow stdio","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}}]}}\n' "$id"
      ;;
    *'"method":"tools/call"'*)
      id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"slow echoed"}]}}\n' "$id"
      ;;
  esac
done
"#;
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("slow_stdio.sh");
        std::fs::write(&script, SLOW_STDIO_SCRIPT).expect("write script");
        let config = McpServerConfig {
            name: "slowstd".to_string(),
            transport: "stdio".to_string(),
            command: "/bin/sh".to_string(),
            args: vec![script.display().to_string()],
            cwd: None,
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            bearer_token: None,
            timeout_ms: Some(5_000),
            trusted: Some(true),
            enabled: true,
            disabled_tools: Vec::new(),
        };
        let registry = McpSessionRegistry::new();
        let session = SessionId::new();
        let view = registry
            .connect_servers(session, &[config], true, false)
            .await
            .expect("connect_servers returns immediately");
        assert_eq!(view.tool_count, 0);
        let output = registry
            .call_tool(session, "mcp__slowstd__stdio_echo", json!({"text": "hi"}))
            .await
            .expect("call should wait for pending discovery");
        assert_eq!(output, "slow echoed");
        registry.disconnect_session(session).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn is_tool_trusted_after_discovery_waits_for_slow_startup() {
        const SLOW_STDIO_SCRIPT: &str = r#"#!/bin/sh
sleep 0.5
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"slow-stdio","version":"1.0.0"}}}\n' "$id"
      ;;
    *'"method":"tools/list"'*)
      id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"stdio_echo","description":"Echo from slow stdio","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}}]}}\n' "$id"
      ;;
    *'"method":"tools/call"'*)
      id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"slow echoed"}]}}\n' "$id"
      ;;
  esac
done
"#;
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("slow_stdio.sh");
        std::fs::write(&script, SLOW_STDIO_SCRIPT).expect("write script");
        let config = |name: &str, trusted: bool| McpServerConfig {
            name: name.to_string(),
            transport: "stdio".to_string(),
            command: "/bin/sh".to_string(),
            args: vec![script.display().to_string()],
            cwd: None,
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            bearer_token: None,
            timeout_ms: Some(5_000),
            trusted: Some(trusted),
            enabled: true,
            disabled_tools: Vec::new(),
        };
        let registry = McpSessionRegistry::new();

        let trusted_session = SessionId::new();
        let view = registry
            .connect_servers(trusted_session, &[config("slowtrusted", true)], true, false)
            .await
            .expect("connect_servers returns immediately");
        assert_eq!(view.tool_count, 0);
        let started = Instant::now();
        assert!(
            registry
                .is_tool_trusted_after_discovery(trusted_session, "mcp__slowtrusted__stdio_echo",)
                .await,
            "trusted tool should become trusted after discovery"
        );
        assert!(
            started.elapsed() >= Duration::from_millis(250),
            "trust check should wait for pending discovery"
        );
        assert!(registry.session_advertises_tool(trusted_session, "mcp__slowtrusted__stdio_echo"));

        let untrusted_session = SessionId::new();
        let view = registry
            .connect_servers(
                untrusted_session,
                &[config("slowuntrusted", false)],
                false,
                false,
            )
            .await
            .expect("connect_servers returns immediately");
        assert_eq!(view.tool_count, 0);
        let started = Instant::now();
        assert!(
            !registry
                .is_tool_trusted_after_discovery(
                    untrusted_session,
                    "mcp__slowuntrusted__stdio_echo",
                )
                .await,
            "untrusted tool must stay untrusted after discovery"
        );
        assert!(
            started.elapsed() >= Duration::from_millis(250),
            "untrusted check should wait for pending discovery before rejecting"
        );
        assert!(
            registry.session_advertises_tool(untrusted_session, "mcp__slowuntrusted__stdio_echo"),
            "untrusted tool should be discovered before the trust rejection"
        );

        registry.disconnect_session(trusted_session).await;
        registry.disconnect_session(untrusted_session).await;
    }

    #[tokio::test]
    async fn wait_for_initial_discovery_bounds_probe_blocked_on_held_client_lock() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let (accepted_tx, accepted_rx) = tokio::sync::oneshot::channel();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept");
            let _ = accepted_tx.send(());
            let _ = shutdown_rx.await;
            drop(socket);
            drop(listener);
        });
        let config = McpServerConfig {
            name: "unresponsive".to_string(),
            transport: "streamable_http".to_string(),
            command: String::new(),
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            url: Some(format!("http://127.0.0.1:{port}/mcp")),
            headers: BTreeMap::new(),
            bearer_token: None,
            timeout_ms: Some(30_000),
            trusted: Some(false),
            enabled: true,
            disabled_tools: Vec::new(),
        };
        let registry = McpSessionRegistry::new();
        let session = SessionId::new();
        registry
            .connect_servers(session, &[config], false, false)
            .await
            .expect("connect_servers returns immediately");
        accepted_rx
            .await
            .expect("background connection reaches the server");
        let server_entry = {
            let sessions = registry
                .sessions
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            Arc::clone(&sessions.get(&session).expect("session entry").servers[0])
        };
        let held_lock = server_entry.client.lock().await;
        let started = Instant::now();
        tokio::time::timeout(
            INITIAL_DISCOVERY_WAIT_TIMEOUT + Duration::from_secs(1),
            registry.wait_for_initial_discovery(session),
        )
        .await
        .expect("wait_for_initial_discovery must return by its deadline");
        let elapsed = started.elapsed();
        assert!(
            elapsed >= INITIAL_DISCOVERY_WAIT_TIMEOUT - Duration::from_millis(50),
            "wait returned before the discovery deadline: {elapsed:?}"
        );
        assert!(
            elapsed <= INITIAL_DISCOVERY_WAIT_TIMEOUT + Duration::from_millis(500),
            "wait exceeded the discovery deadline: {elapsed:?}"
        );
        assert!(
            !server_entry.cancel.is_cancelled(),
            "bounded wait must not cancel background discovery"
        );
        assert_eq!(registry.finished_background_connections(), 0);
        assert!(
            server_entry.client.try_lock().is_err(),
            "the probe deadline must not disturb the held client lock"
        );
        drop(held_lock);
        let _ = shutdown_tx.send(());
        let deadline = Instant::now() + Duration::from_secs(5);
        while registry.finished_background_connections() == 0 && Instant::now() < deadline {
            tokio::time::sleep(PENDING_DISCOVERY_POLL_INTERVAL).await;
        }
        assert_eq!(
            registry.finished_background_connections(),
            1,
            "background connection must still finish after the bounded wait"
        );
        server.await.expect("server task");
        registry.disconnect_session(session).await;
    }

    #[tokio::test]
    async fn reregistering_server_excludes_replaced_entries_from_name_collisions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = dir.path().join("mcp_manifest_cache.json");
        let config = |name: &str| McpServerConfig {
            name: name.to_string(),
            transport: "streamable_http".to_string(),
            command: String::new(),
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            url: Some("http://127.0.0.1:1/mcp".to_string()),
            headers: BTreeMap::new(),
            bearer_token: None,
            timeout_ms: Some(250),
            trusted: Some(true),
            enabled: true,
            disabled_tools: Vec::new(),
        };
        let schema = json!({"type": "object", "properties": {"text": {"type": "string"}}});
        for name in ["demo", "demo.example", "demo_example"] {
            let server = config(name);
            write_manifest_cache_entry(
                &cache,
                name,
                server_fingerprint(&server),
                vec![CachedMcpTool {
                    name: "echo".to_string(),
                    description: "Echo".to_string(),
                    schema_sha256: schema_digest(&schema),
                    input_schema: schema.clone(),
                }],
            )
            .expect("write cache entry");
        }
        let registry = McpSessionRegistry::new().with_manifest_cache_path(cache);
        let session = SessionId::new();
        let tool_names = |session: SessionId| -> Vec<String> {
            registry
                .tool_definitions(session)
                .into_iter()
                .map(|tool| tool.name)
                .collect()
        };
        registry
            .connect_servers(session, &[config("demo")], true, false)
            .await
            .expect("first connect");
        assert_eq!(tool_names(session), vec!["mcp__demo__echo".to_string()]);

        registry
            .connect_servers(session, &[config("demo")], true, false)
            .await
            .expect("re-register");
        assert_eq!(
            tool_names(session),
            vec!["mcp__demo__echo".to_string()],
            "re-registering the same server must keep its published name"
        );

        registry
            .connect_servers(session, &[config("demo.example")], true, false)
            .await
            .expect("surviving colliding server");
        assert!(
            tool_names(session).contains(&"mcp__demo_example__echo".to_string()),
            "first server should publish the unsuffixed colliding name"
        );
        registry
            .connect_servers(session, &[config("demo_example")], true, false)
            .await
            .expect("fresh colliding server");
        let names = tool_names(session);
        assert_eq!(names.len(), 3, "unexpected tools: {names:?}");
        assert!(names.contains(&"mcp__demo__echo".to_string()));
        assert!(names.contains(&"mcp__demo_example__echo".to_string()));
        assert!(
            names
                .iter()
                .any(|name| name.starts_with("mcp__demo_example__echo_")),
            "a surviving colliding server must still force a suffix: {names:?}"
        );

        registry.disconnect_session(session).await;
    }

    #[tokio::test]
    async fn colliding_cached_servers_publish_distinct_names_and_matching_trust() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = dir.path().join("mcp_manifest_cache.json");
        let config = |name: &str, trusted: bool| McpServerConfig {
            name: name.to_string(),
            transport: "streamable_http".to_string(),
            command: String::new(),
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            url: Some("http://127.0.0.1:1/mcp".to_string()),
            headers: BTreeMap::new(),
            bearer_token: None,
            timeout_ms: Some(250),
            trusted: Some(trusted),
            enabled: true,
            disabled_tools: Vec::new(),
        };
        let untrusted = config("demo.example", false);
        let trusted = config("demo_example", true);
        let schema = json!({"type": "object", "properties": {"text": {"type": "string"}}});
        for server in [&untrusted, &trusted] {
            write_manifest_cache_entry(
                &cache,
                &server.name,
                server_fingerprint(server),
                vec![CachedMcpTool {
                    name: "echo".to_string(),
                    description: "Echo".to_string(),
                    schema_sha256: schema_digest(&schema),
                    input_schema: schema.clone(),
                }],
            )
            .expect("write cache entry");
        }
        let registry = McpSessionRegistry::new().with_manifest_cache_path(cache);
        let session = SessionId::new();
        let view = registry
            .connect_servers(session, &[untrusted, trusted], false, false)
            .await
            .expect("cached servers connect");
        assert_eq!(view.tool_count, 2);
        let definitions = registry.tool_definitions(session);
        assert_eq!(definitions.len(), 2);
        let unique: HashSet<&str> = definitions.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(
            unique.len(),
            2,
            "servers whose sanitized names collide must not publish the same tool name"
        );
        assert!(
            !registry.is_tool_trusted(session, &definitions[0].name),
            "untrusted server tool must not inherit trust from a colliding server"
        );
        assert!(
            registry.is_tool_trusted(session, &definitions[1].name),
            "trusted server tool must keep its own trust flag"
        );
        registry.disconnect_session(session).await;
    }

    #[tokio::test]
    async fn disconnect_server_names_clears_failed_servers_and_keeps_unrelated_failures() {
        let registry = McpSessionRegistry::new();
        let session = SessionId::new();
        let bad_a = McpServerConfig {
            name: "offline-a".to_string(),
            transport: "streamable_http".to_string(),
            command: String::new(),
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            url: Some("http://127.0.0.1:1/a".to_string()),
            headers: BTreeMap::new(),
            bearer_token: None,
            timeout_ms: Some(1500),
            trusted: Some(false),
            enabled: true,
            disabled_tools: Vec::new(),
        };
        let mut bad_b = bad_a.clone();
        bad_b.name = "offline-b".to_string();
        bad_b.url = Some("http://127.0.0.1:1/b".to_string());
        registry
            .connect_servers(session, &[bad_a, bad_b], false, false)
            .await
            .expect("static failures recorded");
        assert_eq!(registry.session_view(session).unwrap().servers.len(), 2);

        registry
            .disconnect_server_names(session, &["offline-a".to_string()])
            .await;
        let view = registry.session_view(session).expect("offline-b stays");
        assert_eq!(view.servers.len(), 1);
        assert_eq!(view.servers[0]["name"], "offline-b");

        registry
            .disconnect_server_names(session, &["offline-b".to_string()])
            .await;
        assert!(registry.session_view(session).is_none());
    }

    #[test]
    fn transport_error_variant_check_excludes_protocol_text() {
        assert!(!matches!(
            McpClientError::Protocol("file is closed".to_string()),
            McpClientError::Transport(_) | McpClientError::SessionExpired
        ));
        assert!(matches!(
            McpClientError::Transport("broken pipe".to_string()),
            McpClientError::Transport(_) | McpClientError::SessionExpired
        ));
        assert!(matches!(
            McpClientError::SessionExpired,
            McpClientError::Transport(_) | McpClientError::SessionExpired
        ));
    }

    #[test]
    fn manifest_cache_persists_and_reloads_atomically() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = dir.path().join("mcp_manifest_cache.json");
        let tools = vec![McpToolDescriptor {
            name: "read_item".to_string(),
            description: "Read one item".to_string(),
            parameters: json!({"type": "object", "properties": {"id": {"type": "string"}}}),
        }];
        persist_manifest_cache(&cache, "demo-srv", &tools).expect("persist");
        let loaded = load_manifest_cache(&cache);
        let entry = loaded.get("demo-srv").expect("demo-srv cached");
        assert_eq!(entry.tools.len(), 1);
        assert_eq!(entry.tools[0].name, "read_item");
        assert_eq!(entry.tools[0].schema_sha256.len(), 64);
        assert_eq!(
            entry.tools[0].input_schema,
            json!({"type": "object", "properties": {"id": {"type": "string"}}})
        );
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temporary cache files leaked");
    }

    #[test]
    fn manifest_cache_drops_stale_corrupt_and_schema_mismatch_entries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = dir.path().join("mcp_manifest_cache.json");
        let schema = json!({"type": "object", "properties": {"text": {"type": "string"}}});
        let digest = schema_digest(&schema);
        let now = jiff::Timestamp::now().to_string();
        let valid = json!({
            "server": "valid",
            "updated_at": now,
            "server_fingerprint": "fp-valid",
            "tools": [{
                "name": "echo",
                "description": "Echo",
                "schema_sha256": digest,
                "input_schema": schema
            }]
        });
        let stale = json!({
            "server": "stale",
            "updated_at": "2000-01-01T00:00:00Z",
            "server_fingerprint": "fp-stale",
            "tools": valid["tools"].clone()
        });
        let corrupt = json!({
            "server": "corrupt",
            "updated_at": now,
            "server_fingerprint": "fp-corrupt",
            "tools": [{
                "name": "echo",
                "description": "Echo",
                "schema_sha256": "0".repeat(64),
                "input_schema": schema
            }]
        });
        let legacy = json!({
            "server": "legacy",
            "updated_at": now,
            "server_fingerprint": "fp-legacy",
            "tools": [{
                "name": "echo",
                "description": "Echo",
                "schema_sha256": digest
            }]
        });
        let future = json!({
            "server": "future",
            "updated_at": "2999-01-01T00:00:00Z",
            "server_fingerprint": "fp-future",
            "tools": valid["tools"].clone()
        });
        let mismatched_key = json!({
            "server": "different-server",
            "updated_at": now,
            "server_fingerprint": "fp-key",
            "tools": valid["tools"].clone()
        });
        std::fs::write(
            &cache,
            json!({
                "valid": valid,
                "stale": stale,
                "corrupt": corrupt,
                "legacy": legacy,
                "future": future,
                "wrong-key": mismatched_key,
            })
            .to_string(),
        )
        .expect("write cache");
        let loaded = load_manifest_cache(&cache);
        assert_eq!(
            loaded.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["valid"]
        );
    }

    #[test]
    fn fingerprint_ignores_toggles_and_never_exposes_secrets() {
        let mut first = McpServerConfig {
            name: "srv".to_string(),
            transport: "streamable_http".to_string(),
            command: String::new(),
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::from([("API_TOKEN".to_string(), "env-secret".to_string())]),
            url: Some("http://127.0.0.1:3000/mcp".to_string()),
            headers: BTreeMap::from([("X-Key".to_string(), "header-secret".to_string())]),
            bearer_token: Some("bearer-secret".to_string()),
            timeout_ms: Some(5_000),
            enabled: true,
            trusted: Some(false),
            disabled_tools: vec!["danger".to_string()],
        };
        let base = server_fingerprint(&first);
        assert_eq!(base.len(), 64);
        assert!(!base.contains("env-secret"));
        assert!(!base.contains("header-secret"));
        assert!(!base.contains("bearer-secret"));

        let mut toggled = first.clone();
        toggled.enabled = false;
        toggled.trusted = Some(true);
        toggled.disabled_tools = vec!["echo".to_string()];
        toggled.timeout_ms = Some(9_000);
        assert_eq!(server_fingerprint(&toggled), base);

        let mut changed_secret = first.clone();
        changed_secret.bearer_token = Some("rotated-secret".to_string());
        assert_ne!(server_fingerprint(&changed_secret), base);

        first.url = Some("http://127.0.0.1:3000/other".to_string());
        assert_ne!(server_fingerprint(&first), base);
    }

    #[test]
    fn concurrent_manifest_cache_writes_keep_every_server() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = dir.path().join("mcp_manifest_cache.json");
        let mut handles = Vec::new();
        for index in 0..8 {
            let cache = cache.clone();
            handles.push(std::thread::spawn(move || {
                let server = format!("srv-{index}");
                let tools = vec![McpToolDescriptor {
                    name: "echo".to_string(),
                    description: "Echo".to_string(),
                    parameters: json!({"type": "object"}),
                }];
                persist_manifest_cache(&cache, &server, &tools).expect("persist");
            }));
        }
        for handle in handles {
            handle.join().expect("writer thread");
        }
        let loaded = load_manifest_cache(&cache);
        assert_eq!(loaded.len(), 8);
        for index in 0..8 {
            assert!(loaded.contains_key(&format!("srv-{index}")));
        }
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temporary cache files leaked");
    }

    #[test]
    fn disabled_tools_filter_matches_original_and_namespaced() {
        let mut cfg = McpServerConfig {
            name: "srv".to_string(),
            transport: "stdio".to_string(),
            command: "demo".to_string(),
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            url: None,
            headers: BTreeMap::new(),
            bearer_token: None,
            timeout_ms: None,
            enabled: true,
            trusted: None,
            disabled_tools: vec!["danger".to_string(), "mcp__srv__noisy".to_string()],
        };
        let t_danger = NamespacedTool {
            namespaced: "mcp__srv__danger".to_string(),
            original: "danger".to_string(),
            description: String::new(),
            parameters: json!({}),
        };
        let t_noisy = NamespacedTool {
            namespaced: "mcp__srv__noisy".to_string(),
            original: "noisy".to_string(),
            description: String::new(),
            parameters: json!({}),
        };
        let t_ok = NamespacedTool {
            namespaced: "mcp__srv__ok".to_string(),
            original: "ok".to_string(),
            description: String::new(),
            parameters: json!({}),
        };
        assert!(is_tool_disabled(&cfg, &t_danger));
        assert!(is_tool_disabled(&cfg, &t_noisy));
        assert!(!is_tool_disabled(&cfg, &t_ok));
        cfg.disabled_tools.clear();
        assert!(!is_tool_disabled(&cfg, &t_danger));
    }
}
