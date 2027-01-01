// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared daemon state.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use fcode_core::SessionEngine;
use fcode_memory::TelemetryStore;
use fcode_plugin::CordisRuntime;
use fcode_provider::config_store::ProvidersDocument;
use fcode_remote::{DeviceRegistry, PairingStore, RemoteAuditLog};
use fcode_swarm::SwarmHub;

use crate::active_repo::ActiveRepoRegistry;
use crate::approval::ApprovalBroker;
use crate::checkpoints::CheckpointStore;
use crate::config_raw::ConfigRoots;
use crate::dispatcher::ReadFileHashes;
use crate::environments::EnvironmentRegistry;
use crate::mcp_session::McpSessionRegistry;
use crate::permission::PermissionRegistry;
use crate::provider_backend::ProviderBackend;
use crate::provider_connect::ConnectFlowStore;
use crate::provider_pool::ProviderPoolRegistry;
use crate::read_only::ReadOnlyRegistry;
use crate::session_policy::SessionPolicyRegistry;
use crate::turns::TurnRuntime;
use crate::verticals::VerticalRegistry;
use crate::workspace_lock::WorkspaceLockRegistry;

/// Per-device signed-request replay cache: device id to nonce expiry in Unix
/// milliseconds. Capacity is bounded independently for each device.
pub type ReplayCache = BTreeMap<String, BTreeMap<String, u64>>;

/// Daemon state shared by HTTP and IPC handlers.
#[derive(Clone)]
pub struct DaemonState {
    /// Event-sourced session engine.
    pub engine: Arc<SessionEngine>,
    /// Swarm run registry shared with clients.
    pub swarm: SwarmHub,
    /// Provider catalog and credential readiness.
    pub provider: Option<Arc<ProviderBackend>>,
    /// Live multi-key pool registry across providers.
    pub pools: Arc<ProviderPoolRegistry>,
    /// Pending provider sign-in flows (device-code/browser). Secrets never stored here.
    pub connect_flows: ConnectFlowStore,
    /// Cordis-style composable plugin runtime.
    pub plugins: Arc<RwLock<CordisRuntime>>,
    /// Local-first SQLite telemetry store.
    pub telemetry: Arc<Mutex<TelemetryStore>>,
    /// Session-scoped read-only capability registry.
    pub read_only: ReadOnlyRegistry,
    /// Durable pre-edit checkpoints.
    pub checkpoints: Option<Arc<CheckpointStore>>,
    /// Session-scoped hashes of file bytes last observed by tools. Shared with
    /// the dispatcher so `/undo` and session deletion can invalidate them.
    pub read_file_hashes: Arc<ReadFileHashes>,
    /// Session-scoped permission modes.
    pub permissions: Arc<PermissionRegistry>,
    /// Per-session active vertical/mode registry.
    pub verticals: Arc<VerticalRegistry>,
    /// Daemon-owned detached turn runtime.
    pub turns: Arc<TurnRuntime>,
    /// Workspace-wide canonical repository mutation locks.
    pub workspace_locks: Arc<WorkspaceLockRegistry>,
    /// Pending interactive approvals.
    pub approvals: Arc<ApprovalBroker>,
    /// Active and per-session execution environment selection.
    pub environments: Arc<EnvironmentRegistry>,
    /// Per-session active sub-repository selection in multi-repo workspaces.
    pub active_repos: Arc<ActiveRepoRegistry>,
    /// Per-session external MCP client registry.
    pub mcp: Arc<McpSessionRegistry>,
    /// Static `mcp.json` file loaded for new sessions.
    pub mcp_config_file: std::path::PathBuf,
    /// Resolved config roots shared by raw config, plugins, and session defaults.
    config_roots: ConfigRoots,
    /// Per-session runtime mode, telemetry surface, and MCP trust policy.
    pub policies: Arc<SessionPolicyRegistry>,
    /// Explicitly authorized `(environment_id, workspace_scope)` pairs for
    /// workspace file/mention APIs. Populated by the desktop client when a
    /// workspace opens and by session creation; raw cwd query values are never
    /// trusted on their own.
    authorized_workspaces: Arc<Mutex<BTreeSet<(String, String)>>>,
    /// Graceful shutdown signal shared by HTTP handlers and the daemon loop.
    shutdown: tokio_util::sync::CancellationToken,
    /// Per-process token written to the profile data dir for updater shutdown.
    updater_token: Option<String>,
    /// Directory holding `remote-devices.json` and `remote-audit.jsonl` when
    /// remote state is initialized lazily by a local owner.
    remote_config_dir: Option<PathBuf>,
    /// In-memory pending pairing store. `None` until a local owner explicitly
    /// initializes remote state; `PairingStore::new()` has no disk path so the
    /// live SPAKE2 `pairing_key` never touches disk.
    pub remote_pairing: Arc<Mutex<Option<PairingStore>>>,
    /// Paired device public key registry. `None` until remote state is enabled.
    pub remote_devices: Arc<Mutex<Option<DeviceRegistry>>>,
    /// Append-only remote access audit log.
    pub remote_audit: Arc<Mutex<Option<RemoteAuditLog>>>,
    /// Replay cache for signed device requests, isolated and bounded per
    /// device so one device cannot exhaust capacity for its peers.
    pub remote_device_nonces: Arc<Mutex<ReplayCache>>,
    /// SAS confirmation fingerprints from verified host exchanges, memory only.
    pub remote_pairing_sas: Arc<Mutex<BTreeMap<String, String>>>,
    /// Active SSE streams opened by paired devices, keyed by device id and
    /// stream id so revocation can terminate every stream for one device.
    remote_device_streams:
        Arc<Mutex<BTreeMap<String, BTreeMap<u64, tokio_util::sync::CancellationToken>>>>,
}

static REMOTE_STREAM_ID: AtomicU64 = AtomicU64::new(1);

/// Tracks one active device-authenticated SSE stream and removes it when the
/// stream is dropped.
pub struct RemoteDeviceStreamGuard {
    streams: Arc<Mutex<BTreeMap<String, BTreeMap<u64, tokio_util::sync::CancellationToken>>>>,
    device_id: String,
    stream_id: u64,
    token: tokio_util::sync::CancellationToken,
}

impl RemoteDeviceStreamGuard {
    /// Whether this stream has been cancelled by device revocation.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.token.is_cancelled()
    }

    /// Resolves when this stream has been cancelled by device revocation.
    pub async fn cancelled(&self) {
        self.token.cancelled().await;
    }
}

impl Drop for RemoteDeviceStreamGuard {
    fn drop(&mut self) {
        let mut streams = self
            .streams
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(device_streams) = streams.get_mut(&self.device_id) {
            device_streams.remove(&self.stream_id);
            if device_streams.is_empty() {
                streams.remove(&self.device_id);
            }
        }
    }
}

impl DaemonState {
    /// Wrap an engine.
    #[must_use]
    pub fn new(engine: SessionEngine) -> Self {
        let telemetry = TelemetryStore::open_in_memory()
            .expect("in-memory telemetry store initialization cannot fail");
        let state = Self {
            engine: Arc::new(engine),
            swarm: SwarmHub::new(),
            provider: None,
            pools: Arc::new(ProviderPoolRegistry::from_document_and_env(
                &ProvidersDocument::default(),
                &BTreeMap::new(),
            )),
            connect_flows: ConnectFlowStore::new(),
            plugins: Arc::new(RwLock::new(CordisRuntime::new())),
            telemetry: Arc::new(Mutex::new(telemetry)),
            read_only: ReadOnlyRegistry::new(),
            checkpoints: None,
            read_file_hashes: Arc::new(ReadFileHashes::new()),
            permissions: Arc::new(PermissionRegistry::new()),
            verticals: VerticalRegistry::new(),
            turns: TurnRuntime::new(),
            workspace_locks: Arc::new(WorkspaceLockRegistry::with_config(
                crate::schedule::data_dir().join("workspace-locks"),
                crate::workspace_lock::DEFAULT_WORKSPACE_LOCK_WAIT,
            )),
            approvals: ApprovalBroker::new(),
            environments: Arc::new(EnvironmentRegistry::new()),
            active_repos: Arc::new(ActiveRepoRegistry::new()),
            mcp: McpSessionRegistry::new(),
            mcp_config_file: crate::schedule::data_dir().join("mcp.json"),
            config_roots: ConfigRoots::production(),
            policies: Arc::new(SessionPolicyRegistry::new()),
            authorized_workspaces: Arc::new(Mutex::new(BTreeSet::new())),
            shutdown: tokio_util::sync::CancellationToken::new(),
            updater_token: None,
            remote_config_dir: None,
            remote_pairing: Arc::new(Mutex::new(None)),
            remote_devices: Arc::new(Mutex::new(None)),
            remote_audit: Arc::new(Mutex::new(None)),
            remote_device_nonces: Arc::new(Mutex::new(BTreeMap::new())),
            remote_pairing_sas: Arc::new(Mutex::new(BTreeMap::new())),
            remote_device_streams: Arc::new(Mutex::new(BTreeMap::new())),
        };
        state
            .mcp
            .set_manifest_cache_path(crate::mcp_session::manifest_cache_path_for(
                &state.mcp_config_file,
            ));
        let environments = Arc::clone(&state.environments);
        state.restore_worktree_constraints(&environments);
        state
    }

    fn restore_worktree_constraints(&self, environments: &EnvironmentRegistry) {
        match self.engine.list_all_sessions() {
            Ok(sessions) => {
                for session in sessions {
                    if crate::environments::session_cwd_is_managed_worktree(&session.cwd) {
                        environments.restrict_local(session.id);
                    }
                }
            }
            Err(error) => {
                // Fail closed: if the persisted sessions cannot be enumerated,
                // no worktree session can be recognised, so pin every session to
                // the local environment rather than risk routing a worktree
                // session onto a remote host after an environment switch.
                environments.restrict_local_all();
                tracing::error!(%error, "failed to restore worktree session constraints; pinning all sessions to the local environment");
            }
        }
    }

    /// Whether a session is permanently constrained to the local environment
    /// because it lives in an fcode-managed worktree.
    #[must_use]
    pub fn session_is_local_only(&self, session: fcode_protocol::SessionId) -> bool {
        if self.environments.is_local_only(session) {
            return true;
        }
        self.engine.snapshot(session).is_ok_and(|snapshot| {
            crate::environments::session_cwd_is_managed_worktree(&snapshot.summary.cwd)
        })
    }

    /// Reject prompts for restored remote sessions that lost their explicit
    /// environment binding. Prompt admission must not silently fall back to the
    /// active default environment.
    ///
    /// Holds the environment bind lock so prompt admission cannot observe a
    /// transient remote/no-binding state during bind/persist/rollback.
    pub fn ensure_prompt_environment_ready(
        &self,
        session_id: fcode_protocol::SessionId,
    ) -> Result<(), fcode_core::CoreError> {
        let _bind_guard = self.environments.lock_bind_sync();
        if self.session_is_local_only(session_id) {
            return Ok(());
        }
        if self.engine.session_is_remote(session_id)
            && self.environments.explicit_for_session(session_id).is_none()
        {
            return Err(fcode_core::CoreError::EnvironmentRebindRequired(session_id));
        }
        Ok(())
    }

    /// Attach the process shutdown token so HTTP handlers can request a clean exit.
    #[must_use]
    pub fn with_shutdown(mut self, shutdown: tokio_util::sync::CancellationToken) -> Self {
        self.shutdown = shutdown;
        self
    }

    /// Attach the updater shutdown token minted at daemon startup.
    #[must_use]
    pub fn with_updater_token(mut self, token: String) -> Self {
        self.updater_token = Some(token);
        self
    }

    /// Expected updater shutdown token, when configured.
    #[must_use]
    pub fn updater_token(&self) -> Option<&str> {
        self.updater_token.as_deref()
    }

    /// Shared graceful shutdown signal.
    #[must_use]
    pub fn shutdown_token(&self) -> tokio_util::sync::CancellationToken {
        self.shutdown.clone()
    }

    /// Authorize one normalized workspace scope for file/mention APIs.
    pub fn authorize_workspace(&self, env_id: &str, scope: &str) {
        self.authorized_workspaces
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert((env_id.to_string(), scope.to_string()));
    }

    /// Whether a workspace scope was explicitly authorized.
    #[must_use]
    pub fn workspace_authorized(&self, env_id: &str, scope: &str) -> bool {
        self.authorized_workspaces
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(&(env_id.to_string(), scope.to_string()))
    }

    /// Attach the real provider backend for catalog/readiness endpoints.
    #[must_use]
    pub fn with_provider(mut self, provider: ProviderBackend) -> Self {
        self.provider = Some(Arc::new(provider));
        self
    }

    /// Attach an existing shared provider pool registry.
    #[must_use]
    pub fn with_pools(mut self, pools: Arc<ProviderPoolRegistry>) -> Self {
        self.pools = pools;
        self
    }

    /// Attach the shared Cordis plugin runtime.
    #[must_use]
    pub fn with_plugins(mut self, plugins: Arc<RwLock<CordisRuntime>>) -> Self {
        self.plugins = plugins;
        self
    }

    /// Attach the shared SQLite telemetry store.
    #[must_use]
    pub fn with_telemetry(mut self, telemetry: Arc<Mutex<TelemetryStore>>) -> Self {
        self.telemetry = telemetry;
        self
    }

    /// Attach the shared read-only registry.
    #[must_use]
    pub fn with_read_only(mut self, read_only: ReadOnlyRegistry) -> Self {
        self.read_only = read_only;
        self
    }

    /// Attach a pre-populated swarm hub.
    #[must_use]
    pub fn with_swarm_hub(mut self, hub: SwarmHub) -> Self {
        self.swarm = hub;
        self
    }

    /// Attach the durable checkpoint store.
    #[must_use]
    pub fn with_checkpoints(mut self, store: Arc<CheckpointStore>) -> Self {
        self.checkpoints = Some(store);
        self
    }

    /// Attach the shared read-file hash cache used by the dispatcher.
    #[must_use]
    pub fn with_read_file_hashes(mut self, hashes: Arc<ReadFileHashes>) -> Self {
        self.read_file_hashes = hashes;
        self
    }

    /// Attach the session permission registry.
    #[must_use]
    pub fn with_permissions(mut self, registry: Arc<PermissionRegistry>) -> Self {
        self.permissions = registry;
        self
    }

    /// Attach a shared vertical session registry.
    #[must_use]
    pub fn with_verticals(mut self, registry: Arc<VerticalRegistry>) -> Self {
        self.verticals = registry;
        self
    }

    /// Attach a shared detached turn runtime.
    #[must_use]
    pub fn with_turns(mut self, turns: Arc<TurnRuntime>) -> Self {
        self.turns = turns;
        self
    }

    /// Attach a shared workspace lock registry.
    #[must_use]
    pub fn with_workspace_locks(mut self, locks: Arc<WorkspaceLockRegistry>) -> Self {
        self.workspace_locks = locks;
        self
    }

    /// Attach the interactive approval broker.
    #[must_use]
    pub fn with_approvals(mut self, broker: Arc<ApprovalBroker>) -> Self {
        self.approvals = broker;
        self
    }

    /// Attach the shared execution environment registry.
    #[must_use]
    pub fn with_environments(mut self, environments: Arc<EnvironmentRegistry>) -> Self {
        self.environments = environments;
        let environments = Arc::clone(&self.environments);
        self.restore_worktree_constraints(&environments);
        self
    }

    /// Attach the shared active repository registry.
    #[must_use]
    pub fn with_active_repos(mut self, repos: Arc<ActiveRepoRegistry>) -> Self {
        self.active_repos = repos;
        self
    }

    /// Attach the shared external MCP session registry.
    #[must_use]
    pub fn with_mcp(mut self, mcp: Arc<McpSessionRegistry>) -> Self {
        self.mcp = mcp;
        self.mcp
            .set_manifest_cache_path(crate::mcp_session::manifest_cache_path_for(
                &self.mcp_config_file,
            ));
        self
    }

    /// Override the static `mcp.json` file used for new sessions.
    #[must_use]
    pub fn with_mcp_config_file(mut self, path: std::path::PathBuf) -> Self {
        self.mcp
            .set_manifest_cache_path(crate::mcp_session::manifest_cache_path_for(&path));
        self.mcp_config_file = path;
        self
    }

    /// Override the resolved configuration roots used by non-HTTP session
    /// creators (IPC, scheduler, swarm, automation planner, ACP).
    #[must_use]
    pub fn with_config_roots(mut self, roots: ConfigRoots) -> Self {
        self.config_roots = roots;
        self
    }

    /// Resolved configuration roots for this daemon state.
    #[must_use]
    pub fn config_roots(&self) -> &ConfigRoots {
        &self.config_roots
    }

    /// Default `workspace_instructions` session option from the resolved
    /// `plugins.json`: `Some(false)` when globally disabled, otherwise `None`.
    #[must_use]
    pub fn default_workspace_instructions(&self) -> Option<bool> {
        crate::extensions::default_workspace_instructions(&self.config_roots.plugins_file)
    }

    /// Whether turn discovery treats the session workspace as remote.
    ///
    /// Uses the engine's persisted remote-workspace marker so status endpoints
    /// match what the next turn actually sends. Switching the active default
    /// environment must not retroactively hide daemon-host instructions from an
    /// unbound local session whose turns still discover them.
    #[must_use]
    pub fn session_uses_remote_workspace(&self, session_id: fcode_protocol::SessionId) -> bool {
        self.engine.session_is_remote(session_id)
    }

    /// Effective local sub-repository selected for repository instruction
    /// discovery, or `None` when the session is remote or the selection points
    /// at the workspace root itself.
    ///
    /// Multi-repo sessions keep the parent workspace as `summary.cwd` while
    /// `/api/v1/sessions/{id}/cwd` stores the active child repository in
    /// [`Self::active_repos`]. Repository instructions must be discovered from
    /// the parent workspace root down to that selected child so both status
    /// payloads and turns agree.
    #[must_use]
    pub fn session_instruction_working_dir(
        &self,
        session_id: fcode_protocol::SessionId,
    ) -> Option<String> {
        if self.session_uses_remote_workspace(session_id) {
            return None;
        }
        let selected = self.active_repos.get(session_id)?;
        let workspace_cwd = self.engine.snapshot(session_id).ok()?.summary.cwd;
        (selected != workspace_cwd).then_some(selected)
    }

    /// Attach the shared session policy registry.
    #[must_use]
    pub fn with_policies(mut self, policies: Arc<SessionPolicyRegistry>) -> Self {
        self.policies = policies;
        self
    }

    /// Override the config directory used for lazy remote device registry and
    /// audit log storage.
    #[must_use]
    pub fn with_remote_config_dir(mut self, dir: PathBuf) -> Self {
        self.remote_config_dir = Some(dir);
        self
    }

    /// Attach a pre-initialized pairing store for the daemon process. Pairing
    /// keys live only in this in-memory store and are never persisted.
    #[must_use]
    pub fn with_remote_pairing(self, store: PairingStore) -> Self {
        *self
            .remote_pairing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(store);
        self
    }

    /// Attach a pre-initialized device registry.
    #[must_use]
    pub fn with_remote_devices(self, registry: DeviceRegistry) -> Self {
        *self
            .remote_devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(registry);
        self
    }

    /// Attach a remote audit log.
    #[must_use]
    pub fn with_remote_audit(self, log: RemoteAuditLog) -> Self {
        *self
            .remote_audit
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(log);
        self
    }

    fn remote_config_dir(&self) -> PathBuf {
        self.remote_config_dir
            .clone()
            .unwrap_or_else(fcode_protocol::paths::config_dir)
    }

    /// Whether remote device state has been explicitly initialized in this
    /// daemon process. Remote device authentication fails closed when false.
    #[must_use]
    pub fn remote_enabled(&self) -> bool {
        self.remote_devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }

    /// Load persisted remote device state (device registry and audit log)
    /// without touching the in-memory SPAKE2 pairing store. Used at startup
    /// when remote mode is enabled and lazily by local-owner pairing handlers.
    pub fn load_remote_persistent_state(&self) -> Result<(), fcode_remote::RemoteError> {
        let needs_devices = self
            .remote_devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_none();
        let loaded = if needs_devices {
            let dir = self.remote_config_dir();
            Some(DeviceRegistry::load(dir.join("remote-devices.json"))?)
        } else {
            None
        };
        if let Some(registry) = loaded {
            let mut slot = self
                .remote_devices
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if slot.is_none() {
                *slot = Some(registry);
            }
        }
        let mut audit = self
            .remote_audit
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if audit.is_none() {
            *audit = Some(RemoteAuditLog::new(
                self.remote_config_dir().join("remote-audit.jsonl"),
            ));
        }
        Ok(())
    }

    /// Initialize lazy remote state from a local-owner HTTP request, returning
    /// I/O or parse errors cleanly instead of panicking. Pairing keys stay in
    /// memory: the pairing store has no disk path and starts empty.
    pub fn ensure_remote_enabled(&self) -> Result<(), fcode_remote::RemoteError> {
        self.load_remote_persistent_state()?;
        let mut slot = self
            .remote_pairing
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_none() {
            *slot = Some(PairingStore::new());
        }
        Ok(())
    }

    /// Register a device-authenticated SSE stream so revocation can terminate
    /// it.
    #[must_use]
    pub fn register_remote_device_stream(&self, device_id: &str) -> RemoteDeviceStreamGuard {
        let stream_id = REMOTE_STREAM_ID.fetch_add(1, Ordering::Relaxed);
        let token = tokio_util::sync::CancellationToken::new();
        self.remote_device_streams
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(device_id.to_string())
            .or_default()
            .insert(stream_id, token.clone());
        RemoteDeviceStreamGuard {
            streams: Arc::clone(&self.remote_device_streams),
            device_id: device_id.to_string(),
            stream_id,
            token,
        }
    }

    /// Cancel and remove every active SSE stream opened by one device.
    pub fn terminate_remote_device_streams(&self, device_id: &str) {
        let streams = self
            .remote_device_streams
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(device_id);
        if let Some(streams) = streams {
            for token in streams.into_values() {
                token.cancel();
            }
        }
    }
}
