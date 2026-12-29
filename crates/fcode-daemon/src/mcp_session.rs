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
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use fcode_mcp::{ExternalMcpTool, McpClient, McpClientError, McpServerConfig};
use fcode_protocol::SessionId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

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

#[derive(Debug)]
struct NamespacedTool {
    namespaced: String,
    original: String,
    description: String,
    parameters: Value,
}

struct ServerEntry {
    config: McpServerConfig,
    trusted: AtomicBool,
    ephemeral: bool,
    client: Mutex<McpClient>,
    tools: std::sync::RwLock<Vec<NamespacedTool>>,
    reconnect_error: std::sync::RwLock<Option<String>>,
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
    /// Tool descriptors (`name`, `description`, `schema_sha256`).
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
    let mut entries = load_manifest_cache(cache_path);
    entries.insert(
        server.to_string(),
        CachedMcpManifest {
            server: server.to_string(),
            updated_at: jiff::Timestamp::now().to_string(),
            tools: tools
                .iter()
                .map(|tool| CachedMcpTool {
                    name: tool.name.clone(),
                    description: tool.description.clone(),
                    schema_sha256: schema_digest(&tool.parameters),
                })
                .collect(),
        },
    );
    if let Some(parent) = cache_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let tmp = cache_path.with_extension("json.tmp");
    let body = serde_json::to_vec_pretty(&entries).map_err(|error| error.to_string())?;
    std::fs::write(&tmp, body).map_err(|error| error.to_string())?;
    std::fs::rename(&tmp, cache_path).map_err(|error| error.to_string())?;
    Ok(())
}

/// Load persisted MCP tool manifests (returns empty map on missing or corrupt file).
#[must_use]
pub fn load_manifest_cache(cache_path: &Path) -> BTreeMap<String, CachedMcpManifest> {
    let Ok(raw) = std::fs::read_to_string(cache_path) else {
        return BTreeMap::new();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

#[derive(Default)]
struct ConnectCleanup {
    entries: Vec<Arc<ServerEntry>>,
    armed: bool,
}

impl ConnectCleanup {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            armed: true,
        }
    }

    fn disarm(&mut self) {
        self.armed = false;
        self.entries.clear();
    }

    async fn close_all(&mut self) {
        self.armed = false;
        for entry in std::mem::take(&mut self.entries) {
            let mut guard = entry.client.lock().await;
            guard.close().await;
        }
    }
}

impl Drop for ConnectCleanup {
    fn drop(&mut self) {
        if !self.armed || self.entries.is_empty() {
            return;
        }
        let entries = std::mem::take(&mut self.entries);
        self.armed = false;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                for entry in entries {
                    let mut guard = entry.client.lock().await;
                    guard.close().await;
                }
            });
        }
    }
}

#[derive(Default)]
struct SessionEntry {
    servers: Vec<Arc<ServerEntry>>,
    failed_servers: BTreeMap<String, String>,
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
#[derive(Default)]
pub struct McpSessionRegistry {
    sessions: RwLock<HashMap<SessionId, SessionEntry>>,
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

    /// Connect servers for a session.
    ///
    /// When `fail_fast` is true the first failure rolls back newly connected
    /// servers and returns an error. Otherwise failures are skipped (static
    /// `mcp.json` entries must not break unrelated sessions).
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
        let mut newly_connected: Vec<Arc<ServerEntry>> = Vec::new();
        let mut failed: Vec<(String, String)> = Vec::new();
        let mut connected_names: HashSet<String> = HashSet::new();
        let mut cleanup = ConnectCleanup::new();
        for config in configs {
            if !config.enabled {
                continue;
            }
            let client = match McpClient::connect(config.clone()).await {
                Ok(client) => client,
                Err(error) => {
                    let message =
                        format!("MCP server `{}` failed to connect: {error}", config.name);
                    if fail_fast {
                        cleanup.close_all().await;
                        return Err(message);
                    }
                    tracing::warn!(
                        server = config.name.as_str(),
                        %error,
                        "skipping unavailable static MCP server"
                    );
                    failed.push((config.name.clone(), error.to_string()));
                    continue;
                }
            };
            connected_names.insert(config.name.clone());
            let tools = client.tools().to_vec();
            let trusted = config.trusted.unwrap_or(default_trusted);
            let tools = namespace_tools(
                &config.name,
                &tools,
                &self.existing_tool_names(session_id, &newly_connected),
            );
            let entry = Arc::new(ServerEntry {
                config: config.clone(),
                trusted: AtomicBool::new(trusted),
                ephemeral: fail_fast,
                client: Mutex::new(client),
                tools: std::sync::RwLock::new(tools),
                reconnect_error: std::sync::RwLock::new(None),
            });
            cleanup.entries.push(Arc::clone(&entry));
            newly_connected.push(entry);
        }
        if !newly_connected.is_empty() || !failed.is_empty() {
            let mut replaced = Vec::new();
            {
                let mut sessions = self
                    .sessions
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let entry = sessions.entry(session_id).or_default();
                for name in &connected_names {
                    entry.failed_servers.remove(name);
                }
                for (name, reason) in failed {
                    // Keep one authoritative status per server name: if an
                    // active connection already exists for `name`, record the
                    // replacement failure on that entry instead of emitting
                    // duplicate connected+error rows in session_view().
                    if let Some(existing) = entry
                        .servers
                        .iter()
                        .find(|existing| existing.config.name == name)
                    {
                        if let Ok(mut err_slot) = existing.reconnect_error.write() {
                            *err_slot = Some(reason);
                        }
                    } else {
                        entry.failed_servers.insert(name, reason);
                    }
                }
                for new_entry in newly_connected {
                    if let Some(index) = entry
                        .servers
                        .iter()
                        .position(|existing| existing.config.name == new_entry.config.name)
                    {
                        replaced.push(entry.servers.remove(index));
                    }
                    entry.servers.push(new_entry);
                }
            }
            cleanup.disarm();
            for old in replaced {
                let mut guard = old.client.lock().await;
                guard.close().await;
            }
        } else {
            cleanup.disarm();
        }
        Ok(self.session_view(session_id).unwrap_or(SessionMcpView {
            servers: Vec::new(),
            tool_count: 0,
        }))
    }

    fn existing_tool_names(
        &self,
        session_id: SessionId,
        pending: &[Arc<ServerEntry>],
    ) -> HashSet<String> {
        let mut names = HashSet::new();
        if let Ok(sessions) = self.sessions.read()
            && let Some(entry) = sessions.get(&session_id)
        {
            for server in &entry.servers {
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
            if entry.servers.is_empty() && entry.failed_servers.is_empty() {
                sessions.remove(&session_id);
            }
            removed
        };
        for server in removed {
            let mut guard = server.client.lock().await;
            guard.close().await;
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
                let mut guard = server.client.lock().await;
                guard.close().await;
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
        for server in &entry.servers {
            let guard = server.tools.read().unwrap_or_else(|p| p.into_inner());
            for tool in guard.iter() {
                if is_tool_disabled(&server.config, tool) {
                    continue;
                }
                tools.push(McpToolDescriptor {
                    name: tool.namespaced.clone(),
                    description: format!("[mcp:{}] {}", server.config.name, tool.description),
                    parameters: tool.parameters.clone(),
                });
            }
        }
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
        sessions.get(&session_id).is_some_and(|entry| {
            entry.servers.iter().any(|server| {
                server.trusted.load(Ordering::SeqCst)
                    && server
                        .tools
                        .read()
                        .unwrap_or_else(|p| p.into_inner())
                        .iter()
                        .any(|tool| {
                            !is_tool_disabled(&server.config, tool)
                                && tool.namespaced == namespaced_tool
                        })
            })
        })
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
        let target = {
            let sessions = self
                .sessions
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(entry) = sessions.get(&session_id) else {
                return Err("no external MCP servers connected for the session".to_string());
            };
            let mut found = None;
            for server in &entry.servers {
                let guard = server.tools.read().unwrap_or_else(|p| p.into_inner());
                if let Some(tool) = guard.iter().find(|tool| tool.namespaced == namespaced) {
                    if is_tool_disabled(&server.config, tool) {
                        return Err(format!(
                            "MCP tool `{namespaced}` is disabled for server `{}`",
                            server.config.name
                        ));
                    }
                    found = Some((Arc::clone(server), tool.original.clone()));
                    break;
                }
            }
            found
        };
        let Some((server, original)) = target else {
            return Err(format!("unknown external MCP tool `{namespaced}`"));
        };
        let mut client = server.client.lock().await;
        let first_err = match client.call_tool(&original, arguments.clone()).await {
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
        let still_attached = {
            let sessions = self
                .sessions
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            sessions.get(&session_id).is_some_and(|entry| {
                entry
                    .servers
                    .iter()
                    .any(|current| Arc::ptr_eq(current, &server))
            })
        };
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
            "MCP transport dropped; reconnecting for subsequent calls without replaying"
        );
        // Never replay an in-flight tool invocation automatically after a
        // transport drop: external tools may have side effects and the server
        // may have executed the call before disconnecting.
        match McpClient::connect(server.config.clone()).await {
            Ok(fresh) => {
                // Close the stale client BEFORE checking ownership & swapping
                // atomically under the registry read lock (no await inside the
                // lock!) so a concurrent disconnect during close() can never
                // install `fresh` into a detached ServerEntry.
                client.close().await;
                let installed = {
                    let sessions = self
                        .sessions
                        .read()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    let still_live = sessions.get(&session_id).is_some_and(|entry| {
                        entry
                            .servers
                            .iter()
                            .any(|current| Arc::ptr_eq(current, &server))
                    });
                    if still_live {
                        let mut other_names = HashSet::new();
                        if let Some(entry) = sessions.get(&session_id) {
                            for other in &entry.servers {
                                if Arc::ptr_eq(other, &server) {
                                    continue;
                                }
                                let guard = other.tools.read().unwrap_or_else(|p| p.into_inner());
                                for tool in guard.iter() {
                                    other_names.insert(tool.namespaced.clone());
                                }
                            }
                        }
                        let refreshed =
                            namespace_tools(&server.config.name, fresh.tools(), &other_names);
                        *server.tools.write().unwrap_or_else(|p| p.into_inner()) = refreshed;
                        *client = fresh;
                        if let Ok(mut err_slot) = server.reconnect_error.write() {
                            *err_slot = None;
                        }
                        None
                    } else {
                        Some(fresh)
                    }
                };
                if let Some(mut rejected) = installed {
                    rejected.close().await;
                    Err(format!(
                        "MCP server `{}` tool `{original}`: {first_err} (server detached before reconnect completed)",
                        server.config.name
                    ))
                } else {
                    Err(format!(
                        "MCP server `{}` tool `{original}` failed due to transport drop ({first_err}). Execution result is unknown and was NOT replayed; server reconnected for the next call.",
                        server.config.name
                    ))
                }
            }
            Err(connect_error) => {
                let message = format!("{first_err} (reconnect failed: {connect_error})");
                if let Ok(mut err_slot) = server.reconnect_error.write() {
                    *err_slot = Some(message.clone());
                }
                Err(format!(
                    "MCP server `{}` tool `{original}`: {message}",
                    server.config.name
                ))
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
                None => ("connected", Value::Null),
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
        assert_eq!(view.servers[0]["status"], "error");
        assert!(
            view.servers[0]["error"]
                .as_str()
                .is_some_and(|text| !text.is_empty())
        );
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
