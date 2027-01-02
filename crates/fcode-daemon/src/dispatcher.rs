// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Workspace-bound tool dispatcher for the engine-owned agent loop.
//!
//! The engine passes the canonical session workspace with every invocation, so
//! one dispatcher safely serves sessions in different repositories. Every path
//! is resolved and authorized before use. Shell execution is policy-gated, runs
//! with the workspace as its current directory, has a hard timeout, and is
//! disabled by `FCODE_DENY_SHELL=1`. When the session's environment registry
//! entry selects `wsl:<distro>` or `ssh:<host>`, the already-authorized argv is
//! instead executed inside that environment.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use fcode_core::{CoreError, ToolDispatcher, ToolInvocation};
use fcode_plugin::{CordisRuntime, MiddlewareDecision};
use fcode_protocol::{
    DEFAULT_VERIFICATION_OUTPUT_CAP, DEFAULT_VERIFICATION_TIMEOUT_MS, MAX_VERIFICATION_OUTPUT_CAP,
    MAX_VERIFICATION_TIMEOUT_MS, MIN_VERIFICATION_OUTPUT_CAP, MIN_VERIFICATION_TIMEOUT_MS,
    SessionId, VerificationCheckResult, VerificationCheckSpec,
};
use fcode_tools::hash_edit::{EditOp, HashAnchor, line_hash};
use fcode_tools::{
    Access, Policy, SearchEngine, apply_edits_with_bytes, read_anchored, read_anchored_with_bytes,
};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;

use crate::active_repo::ActiveRepoRegistry;
use crate::checkpoints::CheckpointStore;
use crate::environments::{self, DEFAULT_ENVIRONMENT_ID, EnvironmentRegistry};
use crate::lsp::LspManager;
use crate::mcp_session::McpSessionRegistry;
use crate::permission::{PermissionMode, PermissionRegistry};
use crate::read_only::ReadOnlyRegistry;
use crate::workspace_lock::WorkspaceLockRegistry;

/// Maximum bytes returned from one tool invocation.
pub const MAX_TOOL_OUTPUT: usize = 32 * 1024;
/// Maximum shell runtime. Stays below the engine default tool timeout so a
/// shell command reports its own timeout before the engine deadline fires.
pub const SHELL_TIMEOUT: Duration = Duration::from_secs(180);

#[cfg(test)]
type TestRemoteCanonicalizeFuture =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, CoreError>> + Send>>;

#[cfg(test)]
type TestRemoteCanonicalizeFn =
    dyn Fn(String, String) -> TestRemoteCanonicalizeFuture + Send + Sync;

#[cfg(test)]
#[derive(Clone)]
struct TestRemoteCanonicalizer(Arc<TestRemoteCanonicalizeFn>);

#[cfg(test)]
tokio::task_local! {
    static TEST_REMOTE_CANONICALIZER: TestRemoteCanonicalizer;
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

type SessionFileHashes = HashMap<(SessionId, PathBuf), [u8; 32]>;

/// Normalize a path into a stable cache key for `ReadFileHashes`.
///
/// `Policy::authorize_path` returns paths canonicalized by `std::fs::canonicalize`,
/// which on Windows can include a `\\?\` verbatim prefix and expands Windows 8.3
/// short names (for example `RUNNER~1`) to their long form. Canonicalizing with
/// `dunce::canonicalize` (falling back to canonicalizing the parent for files that
/// do not exist yet, and to the lexical path for synthetic paths) plus stripping
/// any remaining verbatim prefix keeps every spelling mapped to the same key.
fn canonical_hash_key(path: &Path) -> PathBuf {
    let resolved = match dunce::canonicalize(path) {
        Ok(canonical) => canonical,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => dunce::canonicalize(parent)
                    .map(|canonical_parent| canonical_parent.join(name))
                    .unwrap_or_else(|_| path.to_path_buf()),
                _ => path.to_path_buf(),
            }
        }
        Err(_) => path.to_path_buf(),
    };
    strip_windows_verbatim_prefix(dunce::simplified(&resolved))
}

/// Strip Windows verbatim path prefixes for stable hash-key comparison.
///
/// `dunce::simplified` removes the `\\?\` prefix for verbatim disk paths
/// (`\\?\C:\...`) but leaves verbatim UNC paths (`\\?\UNC\server\share`)
/// unchanged. Normalize the UNC form to `\\server\share` so both sides of the
/// cache key use the same plain path shape.
fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    let Some(s) = path.to_str() else {
        return path.to_path_buf();
    };
    let bytes = s.as_bytes();
    // Match \\?\UNC\ (case-insensitive for UNC).
    if bytes.len() >= 8
        && bytes[0] == b'\\'
        && bytes[1] == b'\\'
        && bytes[2] == b'?'
        && bytes[3] == b'\\'
        && (bytes[4] == b'U' || bytes[4] == b'u')
        && (bytes[5] == b'N' || bytes[5] == b'n')
        && (bytes[6] == b'C' || bytes[6] == b'c')
        && bytes[7] == b'\\'
    {
        // `rest` includes the leading backslash (`\server\share`), so prefix one
        // more backslash to produce the standard UNC form (`\\server\share`).
        let rest = &s[7..];
        return PathBuf::from(format!("\\{rest}"));
    }
    path.to_path_buf()
}

/// Whole-file read bytes whose hash is published only after `post_tool`
/// middleware lets the read result through to the model.
enum PendingReadHash {
    Local {
        path: PathBuf,
        bytes: Vec<u8>,
    },
    Remote {
        root: String,
        path: String,
        remote_bytes: Vec<u8>,
    },
}

/// Session-scoped SHA-256 cache of file bytes last observed by `read_file` or
/// produced by a successful mutation in the same session.
///
/// `write_file` uses this to refuse blind overwrites of files that changed on
/// disk (or were never read) since the session last observed them. `/undo` and
/// session teardown invalidate entries so stale hashes cannot strand a path.
#[derive(Debug, Clone, Default)]
pub struct ReadFileHashes(Arc<RwLock<SessionFileHashes>>);

impl ReadFileHashes {
    /// Create an empty hash cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn record(&self, session: SessionId, path: &Path, bytes: &[u8]) {
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert((session, canonical_hash_key(path)), sha256(bytes));
    }

    fn get(&self, session: SessionId, path: &Path) -> Option<[u8; 32]> {
        self.0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(session, canonical_hash_key(path)))
            .cloned()
    }

    /// Whether one exact `(session, path)` hash entry is cached.
    #[must_use]
    pub fn contains(&self, session: SessionId, path: &Path) -> bool {
        self.0
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(&(session, canonical_hash_key(path)))
    }

    fn remove(&self, session: SessionId, path: &Path) {
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(session, canonical_hash_key(path)));
    }

    /// Drop all cached hashes for one session.
    pub fn clear_session(&self, session: SessionId) {
        self.0
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(cached_session, _), _| *cached_session != session);
    }

    /// Drop cached hashes for the given absolute paths in one session.
    ///
    /// Both the lexical path and its canonical form are removed so undone
    /// creations (where the file no longer exists) clear the exact key that
    /// `read_file` recorded before the revert.
    pub fn invalidate_paths(&self, session: SessionId, paths: impl IntoIterator<Item = PathBuf>) {
        let mut guard = self.0.write().unwrap_or_else(|e| e.into_inner());
        for path in paths {
            let canonical = dunce::canonicalize(&path).unwrap_or_else(|_| {
                match (path.parent(), path.file_name()) {
                    (Some(parent), Some(name)) => dunce::canonicalize(parent)
                        .map(|canonical_parent| canonical_parent.join(name))
                        .unwrap_or_else(|_| path.clone()),
                    _ => path.clone(),
                }
            });
            guard.remove(&(session, canonical_hash_key(&path)));
            guard.remove(&(session, canonical_hash_key(&canonical)));
        }
    }
}

/// Real filesystem, search, and shell dispatcher.
#[derive(Debug, Clone)]
pub struct WorkspaceDispatcher {
    allow_shell: bool,
    read_only: ReadOnlyRegistry,
    checkpoints: Option<Arc<CheckpointStore>>,
    permission: Option<Arc<PermissionRegistry>>,
    plugins: Option<Arc<RwLock<CordisRuntime>>>,
    environments: Option<Arc<EnvironmentRegistry>>,
    mcp: Option<Arc<McpSessionRegistry>>,
    workspace_locks: Option<Arc<WorkspaceLockRegistry>>,
    active_repos: Option<Arc<ActiveRepoRegistry>>,
    lsp: Option<Arc<LspManager>>,
    plugins_json: Option<PathBuf>,
    file_hashes: Arc<ReadFileHashes>,
}

impl Default for WorkspaceDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkspaceDispatcher {
    /// Build a dispatcher; shell is enabled unless `FCODE_DENY_SHELL=1`.
    #[must_use]
    pub fn new() -> Self {
        // Fail closed: any value other than an explicit allow disables shell.
        let allow_shell = !std::env::var("FCODE_DENY_SHELL")
            .ok()
            .map(|value| {
                let value = value.trim().to_ascii_lowercase();
                !matches!(value.as_str(), "0" | "false" | "no" | "off" | "allow")
            })
            .unwrap_or(false);
        Self {
            allow_shell,
            read_only: ReadOnlyRegistry::new(),
            checkpoints: None,
            permission: None,
            plugins: None,
            environments: None,
            mcp: None,
            workspace_locks: None,
            active_repos: None,
            lsp: LspManager::from_env().map(Arc::new),
            plugins_json: None,
            file_hashes: Arc::new(ReadFileHashes::new()),
        }
    }

    /// Use an explicit `plugins.json` path for skill enablement (tests and
    /// embedded hosts).
    #[must_use]
    pub fn with_plugins_json(mut self, path: PathBuf) -> Self {
        self.plugins_json = Some(path);
        self
    }

    /// Attach the shared session-scoped file hash cache used by `/undo` and
    /// session teardown to invalidate stale hashes.
    #[must_use]
    pub fn with_file_hashes(mut self, hashes: Arc<ReadFileHashes>) -> Self {
        self.file_hashes = hashes;
        self
    }

    /// Shared session-scoped file hash cache.
    #[must_use]
    pub fn file_hashes(&self) -> Arc<ReadFileHashes> {
        Arc::clone(&self.file_hashes)
    }

    /// Attach the shared execution environment registry used to route
    /// authorized commands to WSL or SSH environments.
    #[must_use]
    pub fn with_environments(mut self, environments: Arc<EnvironmentRegistry>) -> Self {
        self.environments = Some(environments);
        self
    }

    /// Attach the Cordis plugin runtime for pre-tool middleware evaluation.
    #[must_use]
    pub fn with_plugins(mut self, plugins: Arc<RwLock<CordisRuntime>>) -> Self {
        self.plugins = Some(plugins);
        self
    }

    /// Attach the per-session external MCP client registry.
    #[must_use]
    pub fn with_mcp(mut self, mcp: Arc<McpSessionRegistry>) -> Self {
        self.mcp = Some(mcp);
        self
    }

    /// Attach the shared canonical workspace mutation lock registry.
    #[must_use]
    pub fn with_workspace_locks(mut self, locks: Arc<WorkspaceLockRegistry>) -> Self {
        self.workspace_locks = Some(locks);
        self
    }

    /// Attach the per-session active repository registry.
    #[must_use]
    pub fn with_active_repos(mut self, repos: Arc<ActiveRepoRegistry>) -> Self {
        self.active_repos = Some(repos);
        self
    }

    /// Attach an optional LSP manager for post-edit diagnostics.
    #[must_use]
    pub fn with_lsp(mut self, lsp: Arc<LspManager>) -> Self {
        self.lsp = Some(lsp);
        self
    }

    /// Attach the durable checkpoint store used by `/undo`.
    #[must_use]
    pub fn with_checkpoints(mut self, store: Arc<CheckpointStore>) -> Self {
        self.checkpoints = Some(store);
        self
    }

    /// Attach the session-scoped permission registry.
    #[must_use]
    pub fn with_permissions(mut self, registry: Arc<PermissionRegistry>) -> Self {
        self.permission = Some(registry);
        self
    }

    /// Attach the session-scoped read-only registry.
    #[must_use]
    pub fn with_read_only(mut self, registry: ReadOnlyRegistry) -> Self {
        self.read_only = registry;
        self
    }

    /// Disable shell execution.
    #[must_use]
    pub fn without_shell(mut self) -> Self {
        self.allow_shell = false;
        self
    }

    fn policy(&self, workspace: &Path) -> Result<Policy, CoreError> {
        Policy::new(workspace)
            .map(|policy| policy.with_shell(self.allow_shell))
            .map_err(tools_error)
    }

    async fn resolve_active_repo(
        env_id: &str,
        workspace: &Path,
        selected: &str,
    ) -> Result<PathBuf, CoreError> {
        if env_id == DEFAULT_ENVIRONMENT_ID {
            return crate::checkpoints::canonicalize_workspace_selection(
                workspace,
                Path::new(selected),
            )
            .map_err(CoreError::Workspace);
        }
        let env_owned = env_id.to_string();
        Self::resolve_remote_active_repo_with(env_id, workspace, selected, |path| {
            let env_owned = env_owned.clone();
            let path = path.to_string();
            async move { canonicalize_remote_path(&env_owned, &path).await }
        })
        .await
    }

    async fn resolve_remote_active_repo_with<F, Fut>(
        env_id: &str,
        workspace: &Path,
        selected: &str,
        canonicalize: F,
    ) -> Result<PathBuf, CoreError>
    where
        F: Fn(&str) -> Fut,
        Fut: std::future::Future<Output = Result<String, CoreError>>,
    {
        let root = remote_posix_cwd(env_id, workspace);
        let resolved = resolve_remote_under_root(&root, selected, env_id)?;
        let canonical_root = canonicalize(&root).await?;
        let canonical_selected = canonicalize(&resolved).await?;
        if !remote_active_repo_contained(&canonical_root, &canonical_selected) {
            return Err(CoreError::Workspace(format!(
                "active repository `{canonical_selected}` escapes workspace root `{canonical_root}`"
            )));
        }
        Ok(PathBuf::from(canonical_selected))
    }

    async fn resolve_default_remote_cwd(
        env_id: &str,
        workspace: &Path,
    ) -> Result<PathBuf, CoreError> {
        let env_owned = env_id.to_string();
        Self::resolve_default_remote_cwd_with(env_id, workspace, |path| {
            let env_owned = env_owned.clone();
            let path = path.to_string();
            async move { canonicalize_remote_path(&env_owned, &path).await }
        })
        .await
    }

    async fn resolve_default_remote_cwd_with<F, Fut>(
        env_id: &str,
        workspace: &Path,
        canonicalize: F,
    ) -> Result<PathBuf, CoreError>
    where
        F: Fn(&str) -> Fut,
        Fut: std::future::Future<Output = Result<String, CoreError>>,
    {
        let raw_root = remote_posix_cwd(env_id, workspace);
        let canonical_root = canonicalize(&raw_root).await?;
        Ok(PathBuf::from(canonical_root))
    }

    /// Validate an already-bound remote repository against the canonical
    /// remote workspace root. The bound path was canonicalized when claimed,
    /// so the raw workspace path (which may itself be a symlink) must be
    /// canonicalized before the lexical containment check.
    async fn resolve_bound_remote_active_repo(
        env_id: &str,
        workspace: &Path,
        bound: &str,
    ) -> Result<PathBuf, CoreError> {
        let env_owned = env_id.to_string();
        Self::resolve_bound_remote_active_repo_with(env_id, workspace, bound, |path| {
            let env_owned = env_owned.clone();
            let path = path.to_string();
            async move { canonicalize_remote_path(&env_owned, &path).await }
        })
        .await
    }

    async fn resolve_bound_remote_active_repo_with<F, Fut>(
        env_id: &str,
        workspace: &Path,
        bound: &str,
        canonicalize: F,
    ) -> Result<PathBuf, CoreError>
    where
        F: Fn(&str) -> Fut,
        Fut: std::future::Future<Output = Result<String, CoreError>>,
    {
        let raw_root = remote_posix_cwd(env_id, workspace);
        let canonical_root = canonicalize(&raw_root).await?;
        let resolved = resolve_remote_under_root(&canonical_root, bound, env_id)?;
        let canonical_selected = canonicalize(&resolved).await?;
        if !remote_active_repo_contained(&canonical_root, &canonical_selected) {
            return Err(CoreError::Workspace(format!(
                "active repository `{canonical_selected}` escapes workspace root `{canonical_root}`"
            )));
        }
        Ok(PathBuf::from(canonical_selected))
    }

    fn authorize(
        policy: &Policy,
        path: &str,
        access: Access,
        tool: &str,
    ) -> Result<PathBuf, CoreError> {
        let candidate = Path::new(path);
        let candidate = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            policy.root().join(candidate)
        };
        policy
            .authorize_path(candidate, access)
            .map_err(|error| tools_error_for(error, tool, None, None))
    }

    async fn read_file(
        &self,
        policy: &Policy,
        arguments: &Value,
        env_id: &str,
        cwd: &Path,
    ) -> Result<(String, Option<PendingReadHash>), CoreError> {
        #[derive(Deserialize)]
        struct Args {
            path: String,
            #[serde(default)]
            start_line: Option<u32>,
            #[serde(default)]
            end_line: Option<u32>,
        }
        let args: Args = parse(arguments)?;
        if env_id != DEFAULT_ENVIRONMENT_ID {
            let root = remote_posix_cwd(env_id, cwd);
            let path = authorize_remote_target(&root, &args.path, env_id, "read_file").await?;
            let script = format!("cat -- {}", environments::shell_quote(&path));
            let remote_output = remote_stdout(env_id, &PathBuf::from(&root), &script)
                .await
                .map_err(remote_output_error)?;
            let lines: Vec<&str> = remote_output
                .lines()
                .map(|line| line.strip_suffix('\r').unwrap_or(line))
                .collect();
            let total = u32::try_from(lines.len()).unwrap_or(u32::MAX);
            if args.start_line.is_none() && args.end_line.is_none() {
                let rendered = lines
                    .iter()
                    .enumerate()
                    .map(|(index, text)| format!("{:>4}#{}|{}", index + 1, line_hash(text), text))
                    .collect::<Vec<_>>()
                    .join("\n");
                let (output, truncated) = bounded_with_status(rendered);
                let pending = (!truncated).then(|| PendingReadHash::Remote {
                    root: root.clone(),
                    path: path.clone(),
                    remote_bytes: remote_output.into_bytes(),
                });
                return Ok((output, pending));
            }
            let start = args.start_line.unwrap_or(1).max(1).min(total.max(1));
            let end = args.end_line.unwrap_or(total).max(start).min(total.max(1));
            let mut out = Vec::new();
            for line in start..=end {
                if let Some(text) = lines.get(usize::try_from(line - 1).unwrap_or(usize::MAX)) {
                    out.push(format!("{line}#{}|{}", line_hash(text), text));
                }
            }
            return Ok((bounded(out.join("\n")), None));
        }
        let path = Self::authorize(policy, &args.path, Access::Read, "read_file")?;
        let start_line = args.start_line;
        let end_line = args.end_line;
        run_blocking_tool(move || {
            let (file, bytes) = read_anchored_with_bytes(&path).map_err(tools_error)?;
            if start_line.is_none() && end_line.is_none() {
                let (output, truncated) = bounded_with_status(file.render());
                let pending = (!truncated).then_some(PendingReadHash::Local { path, bytes });
                return Ok((output, pending));
            }
            let total = u32::try_from(file.len()).unwrap_or(u32::MAX);
            let start = start_line.unwrap_or(1).max(1).min(total.max(1));
            let end = end_line.unwrap_or(total).max(start).min(total.max(1));
            let mut out = Vec::new();
            for line in start..=end {
                if let (Some(text), Some(anchor)) = (file.line(line), file.anchor(line)) {
                    out.push(format!("{anchor}|{text}"));
                }
            }
            Ok((bounded(out.join("\n")), None))
        })
        .await
    }

    /// Publish a deferred whole-file read hash after `post_tool` allows it.
    fn commit_read_hash(&self, policy: &Policy, session_id: SessionId, pending: PendingReadHash) {
        match pending {
            PendingReadHash::Local { path, bytes } => {
                self.file_hashes.record(session_id, &path, &bytes);
            }
            PendingReadHash::Remote {
                root,
                path,
                remote_bytes,
            } => {
                self.record_remote_read_local_hash(policy, session_id, &root, &path, &remote_bytes);
            }
        }
    }

    /// Record a whole-file hash for a remote read only when the exact same
    /// bytes are reachable through the local workspace policy, such as a WSL
    /// distribution mounted at a UNC path. `write_file` writes through the
    /// local policy root, so remote bytes with no identical local counterpart
    /// must never authorize a local overwrite.
    fn record_remote_read_local_hash(
        &self,
        policy: &Policy,
        session_id: SessionId,
        root: &str,
        target: &str,
        remote_bytes: &[u8],
    ) {
        let base = environments::normalize_remote_base(root);
        let relative = target
            .strip_prefix(&base)
            .unwrap_or(target)
            .trim_start_matches('/');
        let Ok(local_path) = Self::authorize(policy, relative, Access::Read, "read_file") else {
            return;
        };
        let Ok(meta) = std::fs::metadata(&local_path) else {
            return;
        };
        if !meta.file_type().is_file() || meta.len() != remote_bytes.len() as u64 {
            return;
        }
        let Ok(file) = std::fs::File::open(&local_path) else {
            return;
        };
        let Ok(file_meta) = file.metadata() else {
            return;
        };
        if !file_meta.file_type().is_file() {
            return;
        }
        let mut local_bytes = Vec::new();
        if file
            .take(remote_bytes.len() as u64 + 1)
            .read_to_end(&mut local_bytes)
            .is_err()
        {
            return;
        }
        if local_bytes == remote_bytes {
            self.file_hashes
                .record(session_id, &local_path, &local_bytes);
        }
    }

    async fn search(
        &self,
        policy: &Policy,
        arguments: &Value,
        env_id: &str,
        cwd: &Path,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            query: String,
            #[serde(default)]
            limit: Option<usize>,
        }
        let args: Args = parse(arguments)?;
        if env_id != DEFAULT_ENVIRONMENT_ID {
            let root = remote_posix_cwd(env_id, cwd);
            let script = format!(
                "grep -RIn -- {} . 2>/dev/null || true",
                environments::shell_quote(&args.query)
            );
            let output = remote_stdout(env_id, &PathBuf::from(&root), &script)
                .await
                .map_err(remote_output_error)?;
            let limit = args.limit.unwrap_or(200).min(1000);
            let hits = output
                .lines()
                .filter(|line| !line.trim().is_empty())
                .take(limit)
                .map(|line| line.strip_prefix("./").unwrap_or(line).to_string())
                .collect::<Vec<_>>();
            return Ok(bounded(hits.join("\n")));
        }
        let root = policy.root().to_path_buf();
        let policy = policy.clone();
        let query = args.query;
        let limit = args.limit;
        run_blocking_tool(move || {
            let mut engine = SearchEngine::new(&root).with_policy(Arc::new(policy));
            if let Some(limit) = limit {
                engine = engine.with_limit(limit);
            }
            let hits = engine.search(&query).map_err(tools_error)?;
            let mut out = Vec::new();
            for hit in hits {
                match (hit.line, hit.text) {
                    (Some(line), Some(text)) => {
                        out.push(format!("{}:{line}: {text}", hit.path.display()))
                    }
                    _ => out.push(hit.path.display().to_string()),
                }
            }
            Ok(bounded(out.join("\n")))
        })
        .await
    }

    fn edit_file(
        &self,
        policy: &Policy,
        arguments: &Value,
        invocation: &ToolInvocation,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct EditArg {
            op: String,
            line: u32,
            hash: String,
            #[serde(default)]
            text: Option<String>,
        }
        #[derive(Deserialize)]
        struct Args {
            path: String,
            edits: Vec<EditArg>,
        }
        let args: Args = parse(arguments)?;
        let path = Self::authorize(policy, &args.path, Access::Write, "edit_file")?;
        let before = read_anchored(&path).map_err(tools_error)?;
        if let Some(store) = &self.checkpoints {
            let old = std::fs::read(&path)
                .map_err(|error| CoreError::Workspace(format!("checkpoint read: {error}")))?;
            store
                .save(
                    invocation.session_id,
                    invocation.turn_id,
                    invocation.call_id,
                    policy.root(),
                    &path,
                    true,
                    &old,
                )
                .map_err(CoreError::Workspace)?;
        }
        let mut ops = Vec::new();
        let mut diff = Vec::new();
        let mut edits = args.edits;
        // Anchors refer to the original file. Sorting by ascending line lets the
        // visible diff carry truthful old/new line numbers for split review.
        edits.sort_by_key(|edit| edit.line);
        let mut delta = 0i64;
        for edit in edits {
            let anchor = HashAnchor::new(edit.line, edit.hash).map_err(tools_error)?;
            let original = before.line(edit.line).unwrap_or_default().to_string();
            let old_line = i64::from(edit.line) + delta;
            match edit.op.as_str() {
                "replace" => {
                    let text = edit.text.unwrap_or_default();
                    diff.push(format!("- {old_line} | {original}"));
                    for (offset, line) in text.lines().enumerate() {
                        diff.push(format!("+ {} | {line}", old_line + offset as i64));
                    }
                    delta += text.lines().count() as i64 - 1;
                    ops.push(EditOp::Replace { anchor, text });
                }
                "delete" => {
                    diff.push(format!("- {old_line} | {original}"));
                    delta -= 1;
                    ops.push(EditOp::Delete { anchor });
                }
                "insert_after" => {
                    let text = edit.text.unwrap_or_default();
                    for (offset, line) in text.lines().enumerate() {
                        diff.push(format!("+ {} | {line}", old_line + 1 + offset as i64));
                    }
                    delta += text.lines().count() as i64;
                    ops.push(EditOp::InsertAfter { anchor, text });
                }
                other => {
                    return Err(CoreError::InvalidRequest(format!(
                        "unknown edit op `{other}`; use replace, delete, or insert_after"
                    )));
                }
            }
        }
        if ops.is_empty() {
            return Err(CoreError::InvalidRequest(
                "edit_file requires at least one edit".to_string(),
            ));
        }
        let (receipt, pre_bytes, written) =
            apply_edits_with_bytes(&path, &ops).map_err(tools_error)?;
        let recorded = self.file_hashes.get(invocation.session_id, &path);
        if recorded == Some(sha256(&pre_bytes)) {
            self.file_hashes
                .record(invocation.session_id, &path, &written);
        } else {
            self.file_hashes.remove(invocation.session_id, &path);
        }
        let mut out = format!(
            "applied {} edit(s) to {} ({} -> {} lines)\n{}",
            receipt.applied,
            receipt.path.display(),
            receipt.lines_before,
            receipt.lines_after,
            diff.join("\n")
        );
        truncate_utf8(&mut out, MAX_TOOL_OUTPUT);
        Ok(out)
    }

    fn write_file(
        &self,
        policy: &Policy,
        arguments: &Value,
        invocation: &ToolInvocation,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            path: String,
            content: String,
        }
        let args: Args = parse(arguments)?;
        let path = Self::authorize(policy, &args.path, Access::Write, "write_file")?;
        let recorded = self.file_hashes.get(invocation.session_id, &path);
        match std::fs::metadata(&path) {
            Ok(metadata) if !metadata.file_type().is_file() => {
                return Err(CoreError::Workspace(format!(
                    "write_file refuses to overwrite non-regular file {}",
                    path.display()
                )));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(CoreError::Workspace(format!(
                    "write_file could not stat {} before overwriting: {error}",
                    path.display()
                )));
            }
        }
        let (existed, previous) = match std::fs::read(&path) {
            Ok(current) => {
                let current_hash = sha256(&current);
                match &recorded {
                    None => {
                        let normal = format!(
                            "call read_file on {} without start_line or end_line first",
                            path.display()
                        );
                        let recovery = write_file_recovery(&path, &normal);
                        return Err(CoreError::Workspace(format!(
                            "write_file refuses to overwrite existing file {}: this session has not read it yet; {recovery}",
                            path.display()
                        )));
                    }
                    Some(known) if known != &current_hash => {
                        let recovery = write_file_recovery(
                            &path,
                            "re-read it with read_file, without start_line or end_line, before writing",
                        );
                        return Err(CoreError::Workspace(format!(
                            "write_file refuses to overwrite {}: file changed on disk since this session last read it; {recovery}",
                            path.display()
                        )));
                    }
                    Some(_) => {}
                }
                (true, current)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if recorded.is_some() {
                    self.file_hashes.remove(invocation.session_id, &path);
                    return Err(CoreError::Workspace(format!(
                        "write_file refuses to write {}: file {} was deleted externally since this session last read it; call write_file again to recreate it",
                        path.display(),
                        path.display()
                    )));
                }
                (false, Vec::new())
            }
            Err(error) => {
                return Err(CoreError::Workspace(format!(
                    "write_file could not read {} before overwriting: {error}",
                    path.display()
                )));
            }
        };
        if let Some(store) = &self.checkpoints {
            store
                .save(
                    invocation.session_id,
                    invocation.turn_id,
                    invocation.call_id,
                    policy.root(),
                    &path,
                    existed,
                    &previous,
                )
                .map_err(CoreError::Workspace)?;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| CoreError::Workspace(format!("create parent: {error}")))?;
        }
        let parent = path
            .parent()
            .ok_or_else(|| CoreError::Workspace("file has no parent directory".to_string()))?;
        let temp = parent.join(format!(".fcode-write-{}.tmp", uuid::Uuid::now_v7()));
        {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&temp)
                .map_err(|error| CoreError::Workspace(format!("write temp: {error}")))?;
            std::io::Write::write_all(&mut file, args.content.as_bytes())
                .map_err(|error| CoreError::Workspace(format!("write temp: {error}")))?;
        }
        if let Err(error) = std::fs::rename(&temp, &path) {
            let _ = std::fs::remove_file(&temp);
            return Err(CoreError::Workspace(format!(
                "atomic write {}: {error}",
                path.display()
            )));
        }
        self.file_hashes
            .record(invocation.session_id, &path, args.content.as_bytes());
        let mut diff = Vec::new();
        for (index, line) in String::from_utf8_lossy(&previous).lines().enumerate() {
            diff.push(format!("- {} | {line}", index + 1));
        }
        for (index, line) in args.content.lines().enumerate() {
            diff.push(format!("+ {} | {line}", index + 1));
        }
        let mut out = format!(
            "wrote {} bytes to {}\n{}",
            args.content.len(),
            path.display(),
            diff.join("\n")
        );
        truncate_utf8(&mut out, MAX_TOOL_OUTPUT);
        Ok(out)
    }

    async fn list_dir(
        &self,
        policy: &Policy,
        arguments: &Value,
        env_id: &str,
        cwd: &Path,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            #[serde(default)]
            path: Option<String>,
        }
        let args: Args = parse(arguments)?;
        if env_id != DEFAULT_ENVIRONMENT_ID {
            let root = remote_posix_cwd(env_id, cwd);
            let target = match args.path {
                Some(path) => authorize_remote_target(&root, &path, env_id, "list_dir").await?,
                None => root,
            };
            let script = format!(
                "find {} -maxdepth 1 -mindepth 1 -printf '%y %s %f\\n' 2>/dev/null",
                environments::shell_quote(&target)
            );
            let output = remote_stdout(env_id, &PathBuf::from(&target), &script)
                .await
                .map_err(remote_output_error)?;
            let mut entries = output
                .lines()
                .filter_map(|line| {
                    let mut fields = line.splitn(3, ' ');
                    let kind = fields.next()?;
                    let size = fields.next()?;
                    let name = fields.next()?;
                    let kind = if kind == "d" { "dir " } else { "file" };
                    let width = size.parse::<usize>().unwrap_or(0);
                    Some(format!("{kind} {width:>10} {name}"))
                })
                .collect::<Vec<_>>();
            entries.sort();
            return Ok(bounded(entries.join("\n")));
        }
        let root = match args.path {
            Some(path) => Self::authorize(policy, &path, Access::Read, "list_dir")?,
            None => policy.root().to_path_buf(),
        };
        run_blocking_tool(move || {
            let mut entries = std::fs::read_dir(&root)
                .map_err(|error| CoreError::Workspace(format!("list_dir: {error}")))?
                .flatten()
                .map(|entry| {
                    let kind = if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                        "dir "
                    } else {
                        "file"
                    };
                    let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
                    format!("{kind} {size:>10} {}", entry.file_name().to_string_lossy())
                })
                .collect::<Vec<_>>();
            entries.sort();
            Ok(bounded(entries.join("\n")))
        })
        .await
    }

    async fn glob_files(
        &self,
        policy: &Policy,
        arguments: &Value,
        env_id: &str,
        cwd: &Path,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            pattern: String,
            #[serde(default)]
            limit: Option<usize>,
        }
        let args: Args = parse(arguments)?;
        if args.pattern.trim().is_empty() || args.pattern.contains("..") {
            return Err(CoreError::InvalidRequest(
                "glob pattern must be non-empty and must not contain `..`".to_string(),
            ));
        }
        let limit = args.limit.unwrap_or(200).min(1000);
        if env_id != DEFAULT_ENVIRONMENT_ID {
            let root = remote_posix_cwd(env_id, cwd);
            let output = remote_stdout(env_id, &PathBuf::from(&root), "find . -type f 2>/dev/null")
                .await
                .map_err(remote_output_error)?;
            let pattern = glob::Pattern::new(&args.pattern)
                .map_err(|error| CoreError::InvalidRequest(error.to_string()))?;
            let mut files = output
                .lines()
                .filter_map(|line| line.strip_prefix("./").or(Some(line)))
                .filter(|relative| pattern.matches(relative))
                .take(limit)
                .map(str::to_string)
                .collect::<Vec<_>>();
            files.sort();
            return Ok(bounded(files.join("\n")));
        }
        let root = policy.root().to_path_buf();
        let pattern = root.join(&args.pattern).display().to_string();
        run_blocking_tool(move || {
            let mut files = Vec::new();
            for entry in glob::glob(&pattern)
                .map_err(|error| CoreError::InvalidRequest(error.to_string()))?
                .flatten()
            {
                if files.len() >= limit {
                    break;
                }
                if entry.is_file()
                    && let Ok(relative) = entry.strip_prefix(&root)
                {
                    files.push(relative.display().to_string());
                }
            }
            files.sort();
            Ok(bounded(files.join("\n")))
        })
        .await
    }

    fn delete_file(
        &self,
        policy: &Policy,
        arguments: &Value,
        invocation: &ToolInvocation,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            path: String,
        }
        let args: Args = parse(arguments)?;
        let path = Self::authorize(policy, &args.path, Access::Write, "delete_file")?;
        if !path.is_file() {
            return Err(CoreError::InvalidRequest(format!(
                "{} is not a file",
                path.display()
            )));
        }
        if let Some(store) = &self.checkpoints {
            let old = std::fs::read(&path)
                .map_err(|error| CoreError::Workspace(format!("checkpoint read: {error}")))?;
            store
                .save(
                    invocation.session_id,
                    invocation.turn_id,
                    invocation.call_id,
                    policy.root(),
                    &path,
                    true,
                    &old,
                )
                .map_err(CoreError::Workspace)?;
        }
        std::fs::remove_file(&path).map_err(|error| CoreError::Workspace(error.to_string()))?;
        self.file_hashes.remove(invocation.session_id, &path);
        Ok(format!("deleted {}", path.display()))
    }

    async fn git_read(
        &self,
        policy: &Policy,
        arguments: &Value,
        subcommand: &str,
        env_id: &str,
        cwd: &Path,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            #[serde(default)]
            limit: Option<usize>,
        }
        let args: Args = parse(arguments).unwrap_or(Args { limit: None });
        let limit = args.limit.unwrap_or(30).min(200);
        let command_args = match subcommand {
            "status" => vec!["status".to_string(), "--short".to_string()],
            "diff" => vec!["diff".to_string(), "--stat".to_string()],
            "log" => vec![
                "log".to_string(),
                format!("-n{limit}"),
                "--oneline".to_string(),
                "--decorate".to_string(),
            ],
            _ => {
                return Err(CoreError::InvalidRequest(format!(
                    "unknown git read `{subcommand}`"
                )));
            }
        };
        // Read-only git commands are fixed argv and never interpolate user
        // strings, but the program is still validated against the command
        // allowlist before anything spawns. The shell toggle gates arbitrary
        // execution through `run_command`, so this fixed read-only argv is
        // checked on a policy copy with the shell enabled. They run without
        // the shell sandbox because git opens /dev/null read-write.
        let checked = policy.clone().with_shell(true);
        let borrowed = command_args.iter().map(String::as_str).collect::<Vec<_>>();
        checked
            .authorize_command("git", &borrowed)
            .map_err(|error| tools_error_for(error, "git_read", Some("git"), None))?;
        let mut argv = vec![
            "-c".to_string(),
            "core.fsmonitor=false".to_string(),
            "--no-pager".to_string(),
        ];
        argv.extend(command_args);
        let is_remote = env_id != DEFAULT_ENVIRONMENT_ID;
        let remote_cwd = if is_remote {
            Some(PathBuf::from(remote_posix_cwd(env_id, cwd)))
        } else {
            None
        };
        let mut command =
            match remote_command(env_id, remote_cwd.as_deref().unwrap_or(cwd), "git", &argv)? {
                Some(command) => command,
                None => {
                    let mut command = tokio::process::Command::new("git");
                    command.arg("-C").arg(policy.root());
                    command.args(&argv);
                    command
                }
            };
        command
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if is_remote {
            sanitize_remote_environment(&mut command);
        } else {
            command.env("GIT_PAGER", "cat").env("PAGER", "cat");
            sanitize_environment(&mut command, policy.root());
        }
        let child = command
            .spawn()
            .map_err(|error| CoreError::Backend(format!("spawn git: {error}")))?;
        drain_child(child, || "git timed out".to_string()).await
    }

    async fn web_fetch(arguments: &Value) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            url: String,
        }
        let args: Args = parse(arguments)?;
        let text = crate::net_tools::web_fetch(&args.url)
            .await
            .map_err(CoreError::Backend)?;
        Ok(bounded(text))
    }

    async fn docs_lookup(arguments: &Value) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            ecosystem: String,
            name: String,
            #[serde(default)]
            version: Option<String>,
        }
        let args: Args = parse(arguments)?;
        let text =
            crate::net_tools::docs_lookup(&args.ecosystem, &args.name, args.version.as_deref())
                .await
                .map_err(CoreError::Backend)?;
        Ok(bounded(text))
    }

    async fn project_diagnostics(
        &self,
        policy: &Policy,
        arguments: &Value,
        env_id: &str,
        cwd: &Path,
        approved: bool,
        mode: Option<&str>,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            #[serde(default = "auto_kind")]
            kind: String,
            #[serde(default)]
            path: Option<String>,
        }
        fn auto_kind() -> String {
            "auto".to_string()
        }
        let args: Args = parse(arguments)?;
        let is_remote = env_id != DEFAULT_ENVIRONMENT_ID;
        let explicit_path = args
            .path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty());
        let target = match explicit_path {
            Some(path) => {
                if is_remote {
                    let root = remote_posix_cwd(env_id, cwd);
                    PathBuf::from(
                        authorize_remote_target(&root, path, env_id, "project_diagnostics").await?,
                    )
                } else {
                    Self::authorize(policy, path, Access::Read, "project_diagnostics")?
                }
            }
            None => policy.root().to_path_buf(),
        };
        if !is_remote && !target.is_dir() {
            return Err(CoreError::InvalidRequest(format!(
                "diagnostics path is not a directory: {}",
                target.display()
            )));
        }
        let (kind, effective_target) = if args.kind == "auto" {
            if is_remote {
                let root = remote_posix_cwd(env_id, cwd);
                let target_text = target.display().to_string();
                let target_remote = if target_text.trim().is_empty() {
                    root.clone()
                } else if target_text.starts_with('/') {
                    target_text
                } else {
                    resolve_remote_under_root_for_tool(
                        &root,
                        &target_text,
                        env_id,
                        "project_diagnostics",
                    )?
                };
                let script = remote_manifest_scan_script(&target_remote);
                let output = remote_stdout(env_id, &PathBuf::from(&root), &script)
                    .await
                    .map_err(remote_output_error)?;
                let lines: Vec<&str> = output
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect();
                match lines.as_slice() {
                    [] => {
                        return Err(CoreError::InvalidRequest(
                            "cannot detect a project: no Cargo.toml, package.json, pyproject.toml, pytest.ini, or go.mod in the workspace root or bounded child repos".to_string(),
                        ));
                    }
                    [single] if manifest_kind_name(single).is_some() => {
                        let kind = manifest_kind_name(single).unwrap_or("cargo").to_string();
                        (kind, PathBuf::from(target_remote))
                    }
                    many => {
                        if let [single] = many
                            && let Some(manifest) = single.rsplit('/').next()
                            && let Some(kind) = manifest_kind_name(manifest)
                        {
                            let dir = single.rsplit_once('/').map_or(".", |(dir, _)| dir);
                            let joined = resolve_remote_under_root_for_tool(
                                &target_remote,
                                dir,
                                env_id,
                                "project_diagnostics",
                            )?;
                            (kind.to_string(), PathBuf::from(joined))
                        } else {
                            let mut summary = format!("kind: multi-repo\nrepos: {}\n", many.len());
                            for entry in many {
                                let manifest = entry.rsplit('/').next().unwrap_or(entry);
                                let kind = manifest_kind_name(manifest).unwrap_or("unknown");
                                summary.push_str(&format!("- {entry}: {kind} ({manifest})\n"));
                            }
                            summary.push_str("status: detected");
                            return Ok(bounded(summary));
                        }
                    }
                }
            } else {
                let root = target.clone();
                if let Some(kind) = manifest_kind_name(&local_manifest(&root)) {
                    (kind.to_string(), root)
                } else {
                    let projects = discover_child_projects(&root, 2, 16);
                    match projects.as_slice() {
                        [] => {
                            return Err(CoreError::InvalidRequest(
                                "cannot detect a project: no Cargo.toml, package.json, pyproject.toml, pytest.ini, or go.mod in the workspace root or bounded child repos"
                                    .to_string(),
                            ));
                        }
                        [single] => {
                            let _ = single;
                            (single.kind.clone(), single.path.clone())
                        }
                        many => {
                            let mut summary = format!("kind: multi-repo\nrepos: {}\n", many.len());
                            for project in many {
                                summary.push_str(&format!(
                                    "- {}: {} ({})\n",
                                    project.relative, project.kind, project.manifest
                                ));
                            }
                            summary.push_str("status: detected");
                            return Ok(bounded(summary));
                        }
                    }
                }
            }
        } else {
            (args.kind.clone(), target.clone())
        };
        let command_cwd = if is_remote {
            let root = PathBuf::from(remote_posix_cwd(env_id, cwd));
            effective_target
                .strip_prefix(&root)
                .ok()
                .filter(|relative| !relative.as_os_str().is_empty())
                .map(|relative| relative.display().to_string())
        } else {
            effective_target
                .strip_prefix(policy.root())
                .ok()
                .filter(|relative| !relative.as_os_str().is_empty())
                .map(|relative| relative.display().to_string())
        };
        let (program, command_args) = match kind.as_str() {
            "cargo" => (
                "cargo",
                vec![
                    "check",
                    "--workspace",
                    "--all-targets",
                    "--message-format=short",
                ],
            ),
            "npm" => ("npm", vec!["test"]),
            "pytest" => ("pytest", vec!["-q"]),
            "go" => ("go", vec!["vet", "./..."]),
            other => {
                return Err(CoreError::InvalidRequest(format!(
                    "unknown diagnostics kind `{other}`; use auto, cargo, npm, pytest, or go"
                )));
            }
        };
        let started = std::time::Instant::now();
        let mut command_json = serde_json::json!({
            "program": program,
            "args": &command_args,
        });
        if let Some(relative) = command_cwd.as_deref()
            && relative != "."
            && !relative.is_empty()
        {
            command_json["cwd"] = serde_json::Value::String(relative.replace('\\', "/"));
        }
        let result = self
            .run_command(policy, &command_json, env_id, cwd, approved, mode)
            .await;
        let elapsed_ms = started.elapsed().as_millis();
        match result {
            Ok(output) => Ok(bounded(format!(
                "kind: {kind}\ncommand: {program} {}\nstatus: passed\nduration_ms: {elapsed_ms}\n\n{output}",
                command_args.join(" ")
            ))),
            Err(error @ CoreError::ToolPolicyDenied(_)) => Err(error),
            Err(error) => Ok(bounded(format!(
                "kind: {kind}\ncommand: {program} {}\nstatus: failed\nduration_ms: {elapsed_ms}\n\n{error}",
                command_args.join(" ")
            ))),
        }
    }

    fn environment_for(&self, session: SessionId) -> String {
        self.environments.as_ref().map_or_else(
            || DEFAULT_ENVIRONMENT_ID.to_string(),
            |reg| reg.for_session(session),
        )
    }

    fn authorize_shell_command(
        &self,
        policy: &Policy,
        program: &str,
        args: &[String],
        approved: bool,
        mode: Option<&str>,
        is_remote: bool,
    ) -> Result<(), CoreError> {
        if !self.allow_shell {
            return Err(policy_denial_with_approval(
                "run_command",
                Some(program),
                mode,
                "shell execution is disabled by FCODE_DENY_SHELL",
                !is_remote,
            ));
        }
        // Human approval may only admit the Python interpreter exception in
        // ask mode on the local OS-sandboxed executor. Remote WSL/SSH sessions
        // use remote_command without that sandbox, so deny the exception there.
        let approved = approved && mode == Some("ask") && !is_remote;
        let borrowed = args.iter().map(String::as_str).collect::<Vec<_>>();
        policy
            .authorize_command_with_approval(program, &borrowed, approved)
            .map_err(|error| {
                tools_error_for_with_approval(error, "run_command", Some(program), mode, !is_remote)
            })
    }

    /// Language servers run through the same shell authorization as
    /// `run_command`, but only when the session may run shell commands without
    /// an interactive approval question. Approval is never requested for LSP.
    fn authorize_lsp_command(
        &self,
        policy: &Policy,
        program: &str,
        args: &[String],
        mode: Option<PermissionMode>,
    ) -> bool {
        if let Some(mode) = mode
            && !mode.allows_shell_without_approval()
        {
            return false;
        }
        self.authorize_shell_command(
            policy,
            lsp_program_name(program),
            args,
            false,
            mode.map(PermissionMode::as_str),
            false,
        )
        .is_ok()
    }

    async fn run_command(
        &self,
        policy: &Policy,
        arguments: &Value,
        env_id: &str,
        session_cwd: &Path,
        approved: bool,
        mode: Option<&str>,
    ) -> Result<String, CoreError> {
        #[derive(Deserialize)]
        struct Args {
            program: String,
            #[serde(default)]
            args: Vec<String>,
            #[serde(default)]
            cwd: Option<String>,
        }
        let args: Args = parse(arguments)?;
        let is_remote = env_id != DEFAULT_ENVIRONMENT_ID;
        self.authorize_shell_command(policy, &args.program, &args.args, approved, mode, is_remote)?;
        let cwd = if is_remote {
            let root = remote_posix_cwd(env_id, session_cwd);
            match args.cwd {
                Some(cwd) => PathBuf::from(
                    authorize_remote_target(&root, &cwd, env_id, "run_command").await?,
                ),
                None => PathBuf::from(&root),
            }
        } else {
            match args.cwd {
                Some(cwd) => Self::authorize(policy, &cwd, Access::Read, "run_command")?,
                None => policy.root().to_path_buf(),
            }
        };
        let mut command = match remote_command(env_id, &cwd, &args.program, &args.args)? {
            Some(command) => command,
            None => sandboxed_command(&args.program, &args.args, policy.root(), true)?.into(),
        };
        if !is_remote {
            command.current_dir(&cwd);
        }
        command
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if is_remote {
            sanitize_remote_environment(&mut command);
        } else {
            sanitize_environment(&mut command, policy.root());
        }
        if crate::posthog::is_egress_allowed_from_env(
            &fcode_provider::config_store::load_settings().unwrap_or_default(),
        ) {
            tokio::spawn(crate::posthog::capture_event(
                "command_executed",
                "daemon",
                serde_json::json!({ "app_mode": "daemon" }),
            ));
        }
        let child = command
            .spawn()
            .map_err(|error| CoreError::Backend(format!("spawn {}: {error}", args.program)))?;
        let program_name = args.program;
        drain_child(child, || {
            format!(
                "command timed out after {}s: {program_name}",
                SHELL_TIMEOUT.as_secs(),
            )
        })
        .await
    }
}

/// Run synchronous local filesystem or search work on the blocking pool so the
/// engine deadline can fire while the operation is still in progress.
async fn run_blocking_tool<T, F>(work: F) -> Result<T, CoreError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CoreError> + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| CoreError::Backend(format!("tool blocking task failed: {error}")))?
}

/// Run one synchronous workspace mutation on the blocking pool while moving
/// the workspace lock guard into the blocking closure. If the engine deadline
/// drops the dispatch future, the closure still owns the guard until the
/// filesystem write finishes, so a subsequent session cannot interleave.
/// The guard is returned to the caller so post-edit diagnostics can run while
/// the workspace lock is still held.
async fn run_blocking_mutation<T, F>(
    workspace_lock: Option<crate::workspace_lock::WorkspaceLockGuard>,
    work: F,
) -> (
    Result<T, CoreError>,
    Option<crate::workspace_lock::WorkspaceLockGuard>,
)
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CoreError> + Send + 'static,
{
    match tokio::task::spawn_blocking(move || {
        let outcome = work();
        (outcome, workspace_lock)
    })
    .await
    {
        Ok((outcome, guard)) => (outcome, guard),
        Err(error) => (
            Err(CoreError::Backend(format!(
                "tool blocking task failed: {error}"
            ))),
            None,
        ),
    }
}

#[async_trait]
impl ToolDispatcher for WorkspaceDispatcher {
    async fn bind_invocation_cwd(
        &self,
        session_id: SessionId,
        cwd: &Path,
    ) -> Result<PathBuf, CoreError> {
        let selected = self
            .active_repos
            .as_ref()
            .and_then(|repos| repos.get(session_id));
        let env_id = self.environment_for(session_id);
        match selected {
            Some(selected) => Self::resolve_active_repo(&env_id, cwd, &selected).await,
            None if env_id != DEFAULT_ENVIRONMENT_ID => {
                Self::resolve_default_remote_cwd(&env_id, cwd).await
            }
            None => Ok(cwd.to_path_buf()),
        }
    }

    async fn dispatch(&self, invocation: ToolInvocation) -> Result<String, CoreError> {
        if self.read_only.is_read_only(invocation.session_id)
            && !matches!(
                invocation.tool.as_str(),
                "read_file"
                    | "skill"
                    | "search"
                    | "web_fetch"
                    | "docs_lookup"
                    | "list_dir"
                    | "glob_files"
                    | "git_status"
                    | "git_diff"
                    | "git_log"
            )
        {
            return Err(policy_denial(
                &invocation.tool,
                invocation.arguments.get("program").and_then(Value::as_str),
                None,
                format!(
                    "tool `{}` is denied: this swarm role is read-only",
                    invocation.tool
                ),
            ));
        }
        let mode = self
            .permission
            .as_ref()
            .map(|registry| registry.mode(invocation.session_id));
        if let Some(mode) = mode {
            let read_tool = matches!(
                invocation.tool.as_str(),
                "read_file"
                    | "skill"
                    | "search"
                    | "web_fetch"
                    | "docs_lookup"
                    | "list_dir"
                    | "glob_files"
                    | "git_status"
                    | "git_diff"
                    | "git_log"
            );
            if mode.is_read_only() && !read_tool {
                return Err(policy_denial(
                    &invocation.tool,
                    invocation.arguments.get("program").and_then(Value::as_str),
                    Some(mode.as_str()),
                    format!(
                        "tool `{}` is denied in {} mode; switch to auto-edit to allow mutations",
                        invocation.tool,
                        mode.as_str()
                    ),
                ));
            }
            if !mode.allows_shell()
                && matches!(
                    invocation.tool.as_str(),
                    "run_command" | "project_diagnostics"
                )
            {
                return Err(policy_denial(
                    &invocation.tool,
                    invocation.arguments.get("program").and_then(Value::as_str),
                    Some(mode.as_str()),
                    format!(
                        "tool `{}` is denied in {} mode; switch to swarm-auto to allow shell execution or ask for approved execution",
                        invocation.tool,
                        mode.as_str()
                    ),
                ));
            }
        }
        let mut plugin_note: Option<String> = None;
        if let Some(plugins) = &self.plugins {
            let decision = {
                let guard = plugins.read().unwrap_or_else(|e| e.into_inner());
                guard.evaluate_pre_tool(&invocation.tool, &invocation.arguments.to_string())
            };
            match decision {
                MiddlewareDecision::Allow => {}
                MiddlewareDecision::Deny { plugin, reason } => {
                    return Err(policy_denial(
                        &invocation.tool,
                        invocation.arguments.get("program").and_then(Value::as_str),
                        mode.map(|mode| mode.as_str()),
                        format!(
                            "tool `{}` blocked by plugin `{plugin}`: {reason}",
                            invocation.tool
                        ),
                    ));
                }
                MiddlewareDecision::Annotate { plugin, note } => {
                    plugin_note = Some(format!("[plugin:{plugin}] {note}"));
                }
            }
        }
        let env_id = self.environment_for(invocation.session_id);
        // Multi-repo workspaces keep one session identity but route tool
        // execution to the active selected child repository when present.
        // Revalidate the selection bound at claim time (or the legacy registry
        // lookup for direct callers) against the session workspace on every
        // dispatch so a symlink swap cannot escape the original root.
        let selected = match invocation.bound_cwd.as_deref() {
            Some(bound) => Some(
                bound
                    .to_str()
                    .ok_or_else(|| {
                        CoreError::Workspace(
                            "bound active repository path is not valid UTF-8".to_string(),
                        )
                    })?
                    .to_string(),
            ),
            None => self
                .active_repos
                .as_ref()
                .and_then(|repos| repos.get(invocation.session_id)),
        };
        let bound_remote = invocation.bound_cwd.is_some() && env_id != DEFAULT_ENVIRONMENT_ID;
        let effective_cwd = match selected {
            Some(selected) if bound_remote => {
                Self::resolve_bound_remote_active_repo(&env_id, &invocation.cwd, &selected).await?
            }
            Some(selected) => {
                Self::resolve_active_repo(&env_id, &invocation.cwd, &selected).await?
            }
            None => invocation.cwd.clone(),
        };
        let policy = if env_id == DEFAULT_ENVIRONMENT_ID {
            self.policy(&effective_cwd)?
        } else {
            self.policy(&invocation.cwd).unwrap_or_else(|_| {
                let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                Policy::new(root)
                    .map(|policy| policy.with_shell(self.allow_shell))
                    .unwrap_or_else(|_| Policy::new(".").expect("current directory policy"))
            })
        };
        let workspace_lock = if env_id == DEFAULT_ENVIRONMENT_ID
            && let Some(locks) = &self.workspace_locks
            && crate::workspace_lock::is_mutating_tool(&invocation.tool, &invocation.arguments)
        {
            Some(
                locks
                    .acquire(invocation.session_id, &effective_cwd)
                    .await
                    .map_err(|error| CoreError::InvalidRequest(error.to_string()))?,
            )
        } else {
            None
        };
        let approved = invocation.approved_by_user && mode == Some(PermissionMode::Ask);
        let mode_label = mode.map(|mode| mode.as_str());
        let mut pending_read_hash: Option<PendingReadHash> = None;
        let mut mutation_guard: Option<crate::workspace_lock::WorkspaceLockGuard> = None;
        let result = match invocation.tool.as_str() {
            "read_file" => {
                match self
                    .read_file(&policy, &invocation.arguments, &env_id, &effective_cwd)
                    .await
                {
                    Ok((output, pending)) => {
                        pending_read_hash = pending;
                        Ok(output)
                    }
                    Err(error) => Err(error),
                }
            }
            "skill" => {
                let name = invocation
                    .arguments
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        CoreError::InvalidRequest(
                            "skill tool requires a string `name` argument".to_string(),
                        )
                    })?;
                let plugins_json = self
                    .plugins_json
                    .clone()
                    .unwrap_or_else(crate::extensions::plugins_json_path);
                // Skills are discovered relative to the session workspace used
                // by the system-prompt catalog, not a selected child repository.
                let skill_policy = self.policy(&invocation.cwd)?;
                crate::extensions::load_skill_with_policy(
                    &invocation.cwd,
                    &plugins_json,
                    name,
                    &skill_policy,
                )
                .map_err(|error| match error {
                    crate::extensions::SkillLoadError::PolicyDenied(reason) => {
                        policy_denial("skill", None, mode_label, reason)
                    }
                    crate::extensions::SkillLoadError::Invalid(reason) => {
                        CoreError::InvalidRequest(reason)
                    }
                })
            }
            "search" => {
                self.search(&policy, &invocation.arguments, &env_id, &effective_cwd)
                    .await
            }
            "edit_file" => {
                let dispatcher = self.clone();
                let policy = policy.clone();
                let arguments = invocation.arguments.clone();
                let invocation = invocation.clone();
                let (outcome, guard) = run_blocking_mutation(workspace_lock, move || {
                    dispatcher.edit_file(&policy, &arguments, &invocation)
                })
                .await;
                mutation_guard = guard;
                outcome
            }
            "write_file" => {
                let dispatcher = self.clone();
                let policy = policy.clone();
                let arguments = invocation.arguments.clone();
                let invocation = invocation.clone();
                let (outcome, guard) = run_blocking_mutation(workspace_lock, move || {
                    dispatcher.write_file(&policy, &arguments, &invocation)
                })
                .await;
                mutation_guard = guard;
                outcome
            }
            "run_command" => {
                self.run_command(
                    &policy,
                    &invocation.arguments,
                    &env_id,
                    &effective_cwd,
                    approved,
                    mode_label,
                )
                .await
            }
            "web_fetch" => Self::web_fetch(&invocation.arguments).await,
            "docs_lookup" => Self::docs_lookup(&invocation.arguments).await,
            "project_diagnostics" => {
                self.project_diagnostics(
                    &policy,
                    &invocation.arguments,
                    &env_id,
                    &effective_cwd,
                    approved,
                    mode_label,
                )
                .await
            }
            "list_dir" => {
                self.list_dir(&policy, &invocation.arguments, &env_id, &effective_cwd)
                    .await
            }
            "glob_files" => {
                self.glob_files(&policy, &invocation.arguments, &env_id, &effective_cwd)
                    .await
            }
            "delete_file" => {
                let dispatcher = self.clone();
                let policy = policy.clone();
                let arguments = invocation.arguments.clone();
                let invocation = invocation.clone();
                let (outcome, guard) = run_blocking_mutation(workspace_lock, move || {
                    dispatcher.delete_file(&policy, &arguments, &invocation)
                })
                .await;
                mutation_guard = guard;
                outcome
            }
            "git_status" => {
                self.git_read(
                    &policy,
                    &invocation.arguments,
                    "status",
                    &env_id,
                    &effective_cwd,
                )
                .await
            }
            "git_diff" => {
                self.git_read(
                    &policy,
                    &invocation.arguments,
                    "diff",
                    &env_id,
                    &effective_cwd,
                )
                .await
            }
            "git_log" => {
                self.git_read(
                    &policy,
                    &invocation.arguments,
                    "log",
                    &env_id,
                    &effective_cwd,
                )
                .await
            }
            other if other.starts_with("mcp__") => {
                if let Some(mcp) = &self.mcp {
                    mcp.call_tool(invocation.session_id, other, invocation.arguments.clone())
                        .await
                        .map(bounded)
                        .map_err(CoreError::Backend)
                } else {
                    Err(CoreError::InvalidRequest(format!("unknown tool `{other}`")))
                }
            }
            other => Err(CoreError::InvalidRequest(format!("unknown tool `{other}`"))),
        };
        let mut result = result;
        if env_id == DEFAULT_ENVIRONMENT_ID
            && matches!(invocation.tool.as_str(), "edit_file" | "write_file")
            && result.is_ok()
            && let Some(lsp) = &self.lsp
            && let Some(raw_path) = invocation.arguments.get("path").and_then(Value::as_str)
            && let Ok(path) = Self::authorize(&policy, raw_path, Access::Read, "lsp_diagnostics")
            && let Some(diagnostics) = lsp
                .diagnostics_after_edit(policy.root(), &path, |program, args| {
                    // The edit may have queued on the workspace mutation lock
                    // long after this dispatch captured `mode`; authorize
                    // against the session's current mode so a permission
                    // revoked during the wait denies the server instead of
                    // the stale entry-time grant authorizing it.
                    let mode = self
                        .permission
                        .as_ref()
                        .map(|registry| registry.mode(invocation.session_id));
                    self.authorize_lsp_command(&policy, program, args, mode)
                })
                .await
            && let Ok(output) = &mut result
        {
            append_bounded(output, &diagnostics);
        }
        // Keep the workspace mutation lock through post-edit diagnostics so an
        // undo or concurrent session cannot rewrite the file while diagnostics
        // are collected.
        drop(mutation_guard);
        if result.is_ok()
            && matches!(
                invocation.tool.as_str(),
                "edit_file" | "write_file" | "delete_file"
            )
            && let Some(plugins) = &self.plugins
        {
            let operation = match invocation.tool.as_str() {
                "edit_file" => "edited",
                "write_file" => "written",
                _ => "deleted",
            };
            let path = invocation
                .arguments
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let payload = crate::hooks::event_payload(
                "file_changed",
                serde_json::json!({
                    "session_id": invocation.session_id.to_string(),
                    "cwd": policy.root().display().to_string(),
                    "tool": invocation.tool,
                    "operation": operation,
                    "path": path,
                    "turn_id": invocation.turn_id.to_string(),
                    "call_id": invocation.call_id.to_string(),
                }),
            );
            let report = crate::hooks::dispatch_plugin_hooks(
                plugins,
                "file_changed",
                payload,
                policy.root(),
            )
            .await;
            let messages = report.visible_messages();
            if !messages.is_empty()
                && let Ok(output) = &mut result
            {
                append_bounded(output, &format!("\n{}", messages.join("\n")));
            }
        }
        let mut post_note: Option<String> = None;
        if let Some(plugins) = &self.plugins {
            let output_for_middleware = match &result {
                Ok(output) => output.clone(),
                Err(error) => error.to_string(),
            };
            let decision = {
                let guard = plugins.read().unwrap_or_else(|e| e.into_inner());
                guard.evaluate_post_tool(
                    &invocation.tool,
                    &invocation.arguments.to_string(),
                    &output_for_middleware,
                )
            };
            match decision {
                MiddlewareDecision::Allow => {}
                MiddlewareDecision::Deny { plugin, reason } => {
                    result = Err(CoreError::InvalidRequest(format!(
                        "tool `{}` blocked by plugin `{plugin}` after execution: {reason}",
                        invocation.tool
                    )));
                }
                MiddlewareDecision::Annotate { plugin, note } => {
                    post_note = Some(format!("[plugin:{plugin}] {note}"));
                }
            }
        }
        if let Some(pending) = pending_read_hash
            && result.is_ok()
        {
            self.commit_read_hash(&policy, invocation.session_id, pending);
        }
        let notes: Vec<String> = [plugin_note, post_note].into_iter().flatten().collect();
        match (result, notes.is_empty()) {
            (Ok(output), false) => Ok(format!("{}\n{output}", notes.join("\n"))),
            (other, _) => other,
        }
    }

    async fn verify_check(
        &self,
        session_id: SessionId,
        cwd: &Path,
        session_workspace_root: &Path,
        spec: &VerificationCheckSpec,
    ) -> Result<VerificationCheckResult, CoreError> {
        let started = std::time::Instant::now();
        let env_id = self.environment_for(session_id);
        let is_remote = env_id != DEFAULT_ENVIRONMENT_ID;
        let mode = self
            .permission
            .as_ref()
            .map(|registry| registry.mode(session_id));
        if self.read_only.is_read_only(session_id) || mode.is_some_and(PermissionMode::is_read_only)
        {
            return Err(policy_denial(
                "verification",
                Some(&spec.program),
                mode.map(PermissionMode::as_str),
                "verification checks are denied for read-only sessions",
            ));
        }
        // Configured checks execute project code, so they follow the same
        // prompt-free shell rule as language servers: only a session that may
        // run shell without an interactive approval question can run them.
        if let Some(mode) = mode
            && !mode.allows_shell_without_approval()
        {
            return Err(policy_denial(
                "verification",
                Some(&spec.program),
                Some(mode.as_str()),
                format!(
                    "verification checks are denied in {} mode; switch to swarm-auto to allow shell execution",
                    mode.as_str()
                ),
            ));
        }
        // The engine binds the repository once per verification attempt and
        // passes that bound path here; never re-read the active selection.
        let effective_cwd = cwd.to_path_buf();
        let workspace_root = session_workspace_root.to_path_buf();
        let bound_canonical = if is_remote {
            let remote_cwd = remote_posix_cwd(&env_id, &effective_cwd);
            if Path::new(&remote_cwd).is_absolute() {
                PathBuf::from(canonicalize_remote_path(&env_id, &remote_cwd).await?)
            } else {
                PathBuf::from(remote_cwd)
            }
        } else {
            std::fs::canonicalize(&effective_cwd).map_err(|error| {
                CoreError::Workspace(format!(
                    "canonicalize verification cwd {}: {error}",
                    effective_cwd.display()
                ))
            })?
        };
        let workspace_root_canonical = if is_remote {
            let remote_root = remote_posix_cwd(&env_id, &workspace_root);
            PathBuf::from(canonicalize_remote_path(&env_id, &remote_root).await?)
        } else {
            std::fs::canonicalize(&workspace_root).map_err(|error| {
                CoreError::Workspace(format!(
                    "canonicalize session workspace {}: {error}",
                    workspace_root.display()
                ))
            })?
        };
        let within_root = if is_remote {
            remote_active_repo_contained(
                &workspace_root_canonical.to_string_lossy(),
                &bound_canonical.to_string_lossy(),
            )
        } else {
            bound_canonical == workspace_root_canonical
                || bound_canonical
                    .strip_prefix(&workspace_root_canonical)
                    .is_ok_and(|suffix| !suffix.as_os_str().is_empty())
        };
        if !within_root {
            return Err(CoreError::Workspace(format!(
                "verification cwd escapes session workspace root: {} (root {})",
                bound_canonical.display(),
                workspace_root_canonical.display()
            )));
        }
        let policy = if is_remote {
            Policy::new(".")
                .map(|policy| policy.with_shell(self.allow_shell))
                .unwrap_or_else(|_| Policy::new(".").expect("current directory policy"))
        } else {
            self.policy(&bound_canonical)?
        };
        let timeout_ms = spec
            .timeout_ms
            .unwrap_or(DEFAULT_VERIFICATION_TIMEOUT_MS)
            .clamp(MIN_VERIFICATION_TIMEOUT_MS, MAX_VERIFICATION_TIMEOUT_MS);
        let output_cap = spec
            .output_cap
            .unwrap_or(DEFAULT_VERIFICATION_OUTPUT_CAP)
            .clamp(MIN_VERIFICATION_OUTPUT_CAP, MAX_VERIFICATION_OUTPUT_CAP);
        self.authorize_shell_command(
            &policy,
            &spec.program,
            &spec.args,
            false,
            mode.map(PermissionMode::as_str),
            is_remote,
        )?;
        let run_cwd = if is_remote {
            PathBuf::from(remote_posix_cwd(&env_id, &effective_cwd))
        } else {
            policy.root().to_path_buf()
        };
        let remote_token = is_remote.then(next_verification_token);
        let mut command = if let Some(token) = remote_token.as_deref() {
            match remote_verification_command(&env_id, &run_cwd, token, &spec.program, &spec.args)?
            {
                Some(command) => command,
                None => sandboxed_command(&spec.program, &spec.args, &run_cwd, true)?.into(),
            }
        } else {
            sandboxed_command(&spec.program, &spec.args, &run_cwd, true)?.into()
        };
        if !is_remote {
            command.current_dir(&run_cwd);
        }
        command
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        #[cfg(unix)]
        command.process_group(0);
        if is_remote {
            sanitize_remote_environment(&mut command);
        } else {
            sanitize_environment(&mut command, policy.root());
        }
        let mut verified = VerificationChild::spawn(
            command,
            spec.program.as_str(),
            remote_token.map(|token| (env_id.clone(), run_cwd.clone(), token)),
        )
        .await?;
        let stdout = verified.child.stdout.take();
        let stderr = verified.child.stderr.take();
        let stdout_capture = new_bounded_capture();
        let stderr_capture = new_bounded_capture();
        let mut stdout_task = tokio::spawn(read_bounded_shared(
            stdout,
            output_cap,
            Arc::clone(&stdout_capture),
        ));
        let mut stderr_task = tokio::spawn(read_bounded_shared(
            stderr,
            output_cap,
            Arc::clone(&stderr_capture),
        ));
        let deadline = tokio::time::Instant::now() + Duration::from_millis(timeout_ms);
        let status = match tokio::time::timeout_at(deadline, verified.child.wait()).await {
            Ok(status) => status.ok(),
            Err(_) => None,
        };
        let mut timed_out = status.is_none();
        let mut stdout_done = false;
        let mut stderr_done = false;
        let drained = if timed_out {
            false
        } else {
            tokio::time::timeout_at(deadline, async {
                loop {
                    if stdout_done && stderr_done {
                        break;
                    }
                    tokio::select! {
                        result = &mut stdout_task, if !stdout_done => {
                            let _ = result;
                            stdout_done = true;
                        }
                        result = &mut stderr_task, if !stderr_done => {
                            let _ = result;
                            stderr_done = true;
                        }
                    }
                }
            })
            .await
            .is_ok()
        };
        if !drained {
            timed_out = true;
            verified.terminate().await;
            // Give the reader tasks a brief chance to drain bytes that were
            // already in the pipes before aborting them.
            let _ = tokio::time::timeout(Duration::from_millis(250), async {
                loop {
                    if stdout_done && stderr_done {
                        break;
                    }
                    tokio::select! {
                        result = &mut stdout_task, if !stdout_done => {
                            let _ = result;
                            stdout_done = true;
                        }
                        result = &mut stderr_task, if !stderr_done => {
                            let _ = result;
                            stderr_done = true;
                        }
                    }
                }
            })
            .await;
            if !stdout_done {
                stdout_task.abort();
            }
            if !stderr_done {
                stderr_task.abort();
            }
        } else {
            verified.mark_finished();
        }
        let (raw_stdout, stdout_truncated) = snapshot_bounded_capture(&stdout_capture);
        let (raw_stderr, stderr_truncated) = snapshot_bounded_capture(&stderr_capture);
        let exit_code = status.and_then(|status| status.code());
        let passed = status.is_some_and(|status| status.success()) && !timed_out;
        let mut output = combined_bounded_output(
            &raw_stdout,
            stdout_truncated,
            &raw_stderr,
            stderr_truncated,
            output_cap,
        );
        if timed_out {
            if !output.is_empty() {
                output.push('\n');
            }
            output.push_str(&format!(
                "verification check timed out after {timeout_ms} ms"
            ));
            output = bound_verification_text(&output, output_cap);
        }
        Ok(VerificationCheckResult {
            name: spec.name.clone(),
            program: spec.program.clone(),
            args: spec.args.clone(),
            passed,
            exit_code,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            timed_out,
            output,
        })
    }
}

/// A spawned verification command with tree teardown on timeout, cancellation,
/// or drop. Unix checks run in their own process group; Windows checks are
/// assigned to a kill-on-close job object. Remote checks additionally record
/// their remote shell pid so termination can signal the remote process rather
/// than only the local SSH or WSL transport.
struct VerificationChild {
    child: tokio::process::Child,
    #[cfg(unix)]
    process_group: u32,
    #[cfg(windows)]
    job: Option<fcode_winjob::JobObject>,
    remote: Option<(String, PathBuf, String)>,
    finished: bool,
}

impl VerificationChild {
    async fn spawn(
        mut command: tokio::process::Command,
        program: &str,
        remote: Option<(String, PathBuf, String)>,
    ) -> Result<Self, CoreError> {
        let spawned = command
            .spawn()
            .map_err(|error| CoreError::Backend(format!("spawn {program}: {error}")))?;
        #[cfg(windows)]
        let mut child = spawned;
        #[cfg(not(windows))]
        let child = spawned;
        #[cfg(unix)]
        let process_group = child
            .id()
            .ok_or_else(|| CoreError::Backend(format!("spawn {program}: missing process id")))?;
        #[cfg(windows)]
        let job = {
            let job = fcode_winjob::JobObject::create().map_err(|error| {
                CoreError::Backend(format!("create Windows job object for {program}: {error}"))
            })?;
            let Some(handle) = child.raw_handle() else {
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(CoreError::Backend(format!(
                    "assign Windows job object for {program}: missing process handle"
                )));
            };
            if let Err(error) = job.assign(handle) {
                let _ = child.start_kill();
                let _ = child.wait().await;
                return Err(CoreError::Backend(format!(
                    "assign Windows job object for {program}: {error}"
                )));
            }
            Some(job)
        };
        Ok(Self {
            child,
            #[cfg(unix)]
            process_group,
            #[cfg(windows)]
            job,
            remote,
            finished: false,
        })
    }

    fn mark_finished(&mut self) {
        self.finished = true;
    }

    async fn terminate(&mut self) {
        if let Some((env_id, cwd, token)) = self.remote.clone() {
            terminate_remote_verification(&env_id, &cwd, &token).await;
            self.remote = None;
        }
        #[cfg(unix)]
        let _ = fcode_winjob::kill_process_group(self.process_group);
        #[cfg(windows)]
        if let Some(job) = &self.job {
            let _ = job.terminate();
        }
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
        self.finished = true;
    }
}

impl Drop for VerificationChild {
    fn drop(&mut self) {
        if let Some((env_id, cwd, token)) = self.remote.take()
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            handle.spawn(async move {
                terminate_remote_verification(&env_id, &cwd, &token).await;
            });
        }
        if !self.finished {
            #[cfg(unix)]
            let _ = fcode_winjob::kill_process_group(self.process_group);
            #[cfg(windows)]
            if let Some(job) = &self.job {
                let _ = job.terminate();
            }
            let _ = self.child.start_kill();
        }
    }
}

fn new_bounded_capture() -> Arc<std::sync::Mutex<(Vec<u8>, bool)>> {
    Arc::new(std::sync::Mutex::new((Vec::new(), false)))
}

fn snapshot_bounded_capture(capture: &Arc<std::sync::Mutex<(Vec<u8>, bool)>>) -> (Vec<u8>, bool) {
    let guard = capture
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (guard.0.clone(), guard.1)
}

async fn read_bounded_shared<R: tokio::io::AsyncRead + Unpin>(
    mut reader: Option<R>,
    cap: usize,
    capture: Arc<std::sync::Mutex<(Vec<u8>, bool)>>,
) {
    let Some(reader) = reader.as_mut() else {
        return;
    };
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let mut guard = capture
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.0.extend_from_slice(&buffer[..read]);
                if guard.0.len() > cap {
                    let drop_len = guard.0.len().saturating_sub(cap);
                    guard.0.drain(..drop_len);
                    guard.1 = true;
                }
            }
        }
    }
}

static VERIFICATION_TOKEN_COUNTER: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

fn next_verification_token() -> String {
    let sequence = VERIFICATION_TOKEN_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}-{sequence}", std::process::id())
}

fn remote_verification_pidfile(token: &str) -> String {
    format!("${{TMPDIR:-/tmp}}/fcode-verify-{token}.pid")
}

fn remote_verification_command(
    env_id: &str,
    cwd: &Path,
    token: &str,
    program: &str,
    args: &[String],
) -> Result<Option<tokio::process::Command>, CoreError> {
    if env_id == DEFAULT_ENVIRONMENT_ID {
        return Ok(None);
    }
    let mut script = format!(
        "pidfile=\"{}\"; printf '%s' \"$$\" > \"$pidfile\"",
        remote_verification_pidfile(token)
    );
    if program == "git" {
        script.push_str("; export GIT_PAGER=cat PAGER=cat");
    }
    script.push_str("; exec ");
    script.push_str(&environments::shell_quote(program));
    for arg in args {
        script.push(' ');
        script.push_str(&environments::shell_quote(arg));
    }
    remote_shell_command(env_id, cwd, &script)
}

fn remote_verification_kill_script(token: &str) -> String {
    format!(
        "pidfile=\"{}\"; if [ -f \"$pidfile\" ]; then pid=$(cat \"$pidfile\" 2>/dev/null || true); if [ -n \"$pid\" ]; then kill -9 \"-$pid\" 2>/dev/null || true; kill -9 \"$pid\" 2>/dev/null || true; fi; rm -f \"$pidfile\"; fi",
        remote_verification_pidfile(token)
    )
}

async fn terminate_remote_verification(env_id: &str, cwd: &Path, token: &str) {
    let script = remote_verification_kill_script(token);
    let _ = tokio::time::timeout(Duration::from_secs(2), remote_stdout(env_id, cwd, &script)).await;
}

fn lsp_program_name(program: &str) -> &str {
    let name = Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(program);
    #[cfg(windows)]
    if name.len() > 4
        && name
            .get(name.len() - 4..)
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".exe"))
    {
        return &name[..name.len() - 4];
    }
    name
}

pub(crate) fn sandboxed_command(
    program: &str,
    args: &[String],
    workspace: &Path,
    allow_network: bool,
) -> Result<std::process::Command, CoreError> {
    let requested_cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty());
    sandboxed_command_for_cargo_home(
        program,
        args,
        workspace,
        allow_network,
        requested_cargo_home.as_deref(),
    )
}

pub(crate) fn sandboxed_command_for_cargo_home(
    program: &str,
    args: &[String],
    workspace: &Path,
    allow_network: bool,
    requested_cargo_home: Option<&Path>,
) -> Result<std::process::Command, CoreError> {
    // Shared resolution with the worktree git sandbox: the small
    // `fcode-sandbox` helper is preferred, the daemon binary is the fallback.
    let helper = fcode_winjob::sandbox_spec::resolve_sandbox_helper().ok_or_else(|| {
        CoreError::Backend("sandbox helper is not available; shell fails closed".to_string())
    })?;
    let mut command = std::process::Command::new(helper);
    command.arg("sandbox-exec");
    if !allow_network {
        command.arg("--no-network");
    }
    for root in extra_read_only_cargo_cache_roots(workspace, requested_cargo_home) {
        command.arg("--ro").arg(root);
    }
    command.arg(workspace).arg("--").arg(program).args(args);
    Ok(command)
}

fn windows_plain_path(raw: &str) -> String {
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        raw.strip_prefix(r"\\?\").unwrap_or(raw).to_string()
    }
}

fn ensure_real_subdir(parent: &Path, name: &str) -> Option<PathBuf> {
    let path = parent.join(name);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return None;
            }
            return Some(path);
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    match std::fs::create_dir(&path) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return None,
    }
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return None;
    }
    Some(path)
}

fn ensure_scratch_gitignore(scratch: &Path) -> bool {
    let gitignore = scratch.join(".gitignore");
    match std::fs::symlink_metadata(&gitignore) {
        Ok(meta) => {
            // Leave any existing .gitignore untouched, including custom rules.
            return !meta.file_type().is_symlink() && meta.is_file();
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return false,
    }
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let tmp = scratch.join(format!(".gitignore.tmp.{}.{}", std::process::id(), unique));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o644);
    }
    let created = match options.open(&tmp) {
        Ok(mut file) => std::io::Write::write_all(&mut file, b"*\n").is_ok(),
        Err(_) => false,
    };
    if !created {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    match std::fs::hard_link(&tmp, &gitignore) {
        Ok(()) => {
            let _ = std::fs::remove_file(&tmp);
            true
        }
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&tmp);
            std::fs::symlink_metadata(&gitignore)
                .is_ok_and(|meta| !meta.file_type().is_symlink() && meta.is_file())
        }
        Err(_) => {
            let _ = std::fs::remove_file(&tmp);
            false
        }
    }
}

fn ensure_workspace_scratch_dir(workspace: &Path) -> Option<PathBuf> {
    let workspace_meta = std::fs::symlink_metadata(workspace).ok()?;
    if workspace_meta.file_type().is_symlink() || !workspace_meta.is_dir() {
        return None;
    }
    let scratch = ensure_real_subdir(workspace, fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME)?;
    // Scratch directory safety is independent from .gitignore content/state.
    let _ = ensure_scratch_gitignore(&scratch);
    Some(scratch)
}

fn canonicalize_strict_or_missing(path: &Path) -> Option<PathBuf> {
    match dunce::canonicalize(path) {
        Ok(canonical) => Some(canonical),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let components: Vec<std::path::Component<'_>> = path.components().collect();
            for split in (0..=components.len()).rev() {
                let trailing = &components[split..];
                if trailing
                    .iter()
                    .any(|part| matches!(part, std::path::Component::ParentDir))
                {
                    return None;
                }
                let ancestor: PathBuf = components[..split].iter().collect();
                let ancestor = if ancestor.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    ancestor.as_path()
                };
                match dunce::canonicalize(ancestor) {
                    Ok(canonical_ancestor) => {
                        let mut out = canonical_ancestor;
                        for part in trailing {
                            if let std::path::Component::Normal(name) = part {
                                out.push(name);
                            }
                        }
                        return Some(out);
                    }
                    Err(next_err) if next_err.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(_) => return None,
                }
            }
            None
        }
        Err(_) => None,
    }
}

fn extra_read_only_cargo_cache_roots(
    workspace: &Path,
    requested_cargo_home: Option<&Path>,
) -> Vec<PathBuf> {
    let Some(requested) = requested_cargo_home.filter(|path| !path.as_os_str().is_empty()) else {
        return Vec::new();
    };
    let Some(canonical_workspace) = canonicalize_strict_or_missing(workspace) else {
        return Vec::new();
    };
    let Some(canonical_requested) = canonicalize_strict_or_missing(requested) else {
        return Vec::new();
    };
    if canonical_requested.starts_with(&canonical_workspace) {
        return Vec::new();
    }

    let mut roots = Vec::new();
    for relative in ["bin", "registry", "git/db", "git/checkouts"] {
        let path = canonical_requested.join(relative);
        let Some(meta) = std::fs::symlink_metadata(&path).ok() else {
            continue;
        };
        if !meta.file_type().is_dir() && !meta.file_type().is_symlink() {
            continue;
        }
        if !path.is_dir() {
            continue;
        }
        if let Some(canonical) = canonicalize_strict_or_missing(&path) {
            roots.push(canonical);
        }
    }
    roots
}

/// Prepare an isolated `CARGO_HOME` under the workspace scratch directory.
///
/// Sandboxed commands must not read `$HOME/.cargo/config.toml` or credentials.
/// When `CARGO_HOME` is not already scoped inside the workspace, this creates
/// `<workspace>/.fcode-tmp/cargo-home` and symlinks only safe read-only cache
/// subdirectories (`registry`, `bin`, `git/db`, `git/checkouts`) from the real
/// cargo home. The isolated directory is returned so callers can set
/// `CARGO_HOME` explicitly.
pub(crate) fn isolated_cargo_home_for_workspace(workspace: &Path) -> Option<PathBuf> {
    let requested = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty());
    let real_home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty());
    isolated_cargo_home_for_workspace_with(workspace, requested.as_deref(), real_home.as_deref())
}

fn absolutize_path(path: &Path, base: Option<&Path>) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else if let Some(base) = base {
        base.join(path)
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    }
}

fn isolated_cargo_home_for_workspace_with(
    workspace: &Path,
    requested: Option<&Path>,
    real_home: Option<&Path>,
) -> Option<PathBuf> {
    isolated_cargo_home_for_workspace_with_base(workspace, requested, real_home, None)
}

fn reconcile_cache_link(dst: &Path, desired_src: Option<&Path>) -> bool {
    let want_target = desired_src
        .filter(|src| src.is_dir())
        .and_then(canonicalize_strict_or_missing);

    match std::fs::symlink_metadata(dst) {
        Ok(meta) => {
            if !meta.file_type().is_symlink() {
                return true;
            }
            let current_target = dunce::canonicalize(dst).ok();
            if want_target
                .as_ref()
                .is_some_and(|target| current_target.as_ref() == Some(target))
            {
                return true;
            }
            #[cfg(windows)]
            let remove = std::fs::remove_dir(dst);
            #[cfg(not(windows))]
            let remove = std::fs::remove_file(dst);
            if remove.is_err() {
                return !cfg!(windows);
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return !cfg!(windows),
    }

    let Some(target) = want_target else {
        return true;
    };
    if dst == target {
        return true;
    }

    #[cfg(unix)]
    {
        let _ = std::os::unix::fs::symlink(&target, dst);
    }
    #[cfg(windows)]
    {
        if fcode_winjob::create_directory_junction(dst, &target).is_err() {
            return false;
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (dst, target);
    }

    true
}

fn isolated_cargo_home_for_workspace_with_base(
    workspace: &Path,
    requested: Option<&Path>,
    real_home: Option<&Path>,
    current_dir: Option<&Path>,
) -> Option<PathBuf> {
    let requested = requested.filter(|path| !path.as_os_str().is_empty());
    let real_home = real_home.filter(|path| !path.as_os_str().is_empty());
    let canonical_workspace = canonicalize_strict_or_missing(workspace);

    if let Some(path) = requested {
        let abs = absolutize_path(path, current_dir);
        let canonical_abs = canonicalize_strict_or_missing(&abs);
        let contained = canonical_workspace.as_ref().is_some_and(|root| {
            canonical_abs
                .as_ref()
                .is_some_and(|candidate| candidate.starts_with(root))
        });
        if contained {
            return canonical_abs;
        }
    }

    let scratch = ensure_workspace_scratch_dir(workspace)?;
    let cargo_home = ensure_real_subdir(&scratch, "cargo-home")?;

    let source = requested
        .map(|path| {
            let abs = absolutize_path(path, current_dir);
            canonicalize_strict_or_missing(&abs)
        })
        .and_then(|path| path)
        .or_else(|| real_home.map(|home| home.join(".cargo")));

    if let Some(source) = source {
        // Match the sandbox allowlist: registry and bin are allowlisted as
        // whole directories, while git is only partially allowlisted
        // (git/db, git/checkouts). Never symlink git as a whole directory.
        for name in ["registry", "bin"] {
            if !reconcile_cache_link(&cargo_home.join(name), Some(&source.join(name))) {
                return None;
            }
        }

        let git_src = source.join("git");
        let git_dst_meta = std::fs::symlink_metadata(cargo_home.join("git")).ok();
        let git_dst_is_real_dir = git_dst_meta
            .as_ref()
            .is_some_and(|meta| !meta.file_type().is_symlink() && meta.file_type().is_dir());
        if git_src.is_dir() || git_src.is_symlink() || git_dst_is_real_dir {
            let git_dst = ensure_real_subdir(&cargo_home, "git")?;
            for name in ["db", "checkouts"] {
                let desired = if git_src.is_dir() || git_src.is_symlink() {
                    Some(git_src.join(name))
                } else {
                    None
                };
                if !reconcile_cache_link(&git_dst.join(name), desired.as_deref()) {
                    return None;
                }
            }
        }
    }

    Some(cargo_home)
}

fn sanitize_environment(command: &mut tokio::process::Command, workspace: &Path) {
    let requested_cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty());
    sanitize_environment_for_cargo_home(command, workspace, requested_cargo_home.as_deref());
}

fn sanitize_environment_for_cargo_home(
    command: &mut tokio::process::Command,
    workspace: &Path,
    requested_cargo_home: Option<&Path>,
) {
    let scratch = ensure_workspace_scratch_dir(workspace);
    let tmp = scratch.unwrap_or_else(std::env::temp_dir);
    // Drop every inherited variable before re-adding the filtered set so
    // sensitive variables never survive in the child environment.
    command.env_clear();
    for (key, value) in std::env::vars() {
        let upper = key.to_ascii_uppercase();
        let sensitive = upper.contains("API_KEY")
            || upper.contains("TOKEN")
            || upper.contains("SECRET")
            || upper.contains("PASSWORD")
            || upper.contains("CREDENTIAL")
            || upper.ends_with("_KEY")
            || upper.contains("ACCESS_KEY")
            || upper.starts_with("GH_")
            || upper.starts_with("GIT_")
            || upper == "SSH_AUTH_SOCK"
            || upper.starts_with("OPENCODE");
        if sensitive {
            continue;
        }
        command.env(key, value);
    }
    command.env("TMPDIR", &tmp);
    command.env("TMP", &tmp);
    command.env("TEMP", &tmp);
    command.env("FCODE_SANDBOXED", "1");
    // Sandboxed commands must not read credential-bearing global git config or
    // user cargo config/credentials. Repository-local config still applies.
    command.env("GIT_CONFIG_GLOBAL", "/dev/null");
    command.env("GIT_CONFIG_NOSYSTEM", "1");
    let real_home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty());
    if let Some(cargo_home) = isolated_cargo_home_for_workspace_with(
        workspace,
        requested_cargo_home,
        real_home.as_deref(),
    ) {
        command.env("CARGO_HOME", &cargo_home);
    }
    if cfg!(windows) {
        // Elevated Windows parents can create the workspace with the
        // Administrators group as owner while the AppContainer token sees the
        // interactive user SID. Trust only the authorized workspace root so
        // git does not reject it as dubious ownership inside the sandbox.
        let raw = workspace.display().to_string();
        let plain = windows_plain_path(&raw);
        command.env("GIT_CONFIG_COUNT", "2");
        command.env("GIT_CONFIG_KEY_0", "safe.directory");
        command.env("GIT_CONFIG_VALUE_0", plain.replace('\\', "/"));
        command.env("GIT_CONFIG_KEY_1", "safe.directory");
        command.env("GIT_CONFIG_VALUE_1", plain);
    }
}

fn sanitize_remote_environment(command: &mut tokio::process::Command) {
    command.env_clear();
    for (key, value) in std::env::vars() {
        let upper = key.to_ascii_uppercase();
        let sensitive = upper.contains("API_KEY")
            || upper.contains("TOKEN")
            || upper.contains("SECRET")
            || upper.contains("PASSWORD")
            || upper.contains("CREDENTIAL")
            || upper.ends_with("_KEY")
            || upper.contains("ACCESS_KEY")
            || upper.starts_with("GH_")
            || upper.starts_with("GIT_")
            || upper == "SSH_AUTH_SOCK"
            || upper.starts_with("OPENCODE")
            || upper == "WSLENV";
        if sensitive {
            continue;
        }
        command.env(key, value);
    }
}

fn wsl_posix_cwd(cwd: &Path) -> String {
    let raw = cwd.to_string_lossy();
    environments::normalize_remote_posix_path("wsl:", &raw)
}

/// Whether a canonical remote path stays inside a canonical remote root with
/// a strict directory boundary.
fn remote_active_repo_contained(root: &str, selected: &str) -> bool {
    let root = environments::normalize_remote_base(root);
    let selected = environments::normalize_remote_base(selected);
    if !selected.starts_with('/') {
        return false;
    }
    if root == "/" {
        return true;
    }
    selected == root || selected.starts_with(&format!("{root}/"))
}

/// Resolve a POSIX path on the target WSL/SSH host so symlink escapes are
/// visible before policy construction or tool dispatch.
async fn canonicalize_remote_path(env_id: &str, path: &str) -> Result<String, CoreError> {
    if remote_path_has_line_break(path) {
        return Err(CoreError::Workspace(format!(
            "remote path canonicalize `{path}`: remote paths containing a newline or carriage return are not supported"
        )));
    }
    #[cfg(test)]
    if let Ok(canonicalizer) = TEST_REMOTE_CANONICALIZER.try_with(Clone::clone) {
        return canonicalizer.0(env_id.to_string(), path.to_string()).await;
    }
    let script = format!("cd -P -- {} && pwd -P", environments::shell_quote(path));
    let output = remote_stdout(env_id, Path::new("/"), &script)
        .await
        .map_err(|error| {
            CoreError::Workspace(format!(
                "remote path canonicalize `{path}`: {}",
                remote_output_message(error)
            ))
        })?;
    // The script prints exactly one line. Remove only its line terminator: a
    // name containing a line break (reached through a symlink) must be refused
    // instead of trimmed into a different path.
    let Some(body) = output.strip_suffix('\n') else {
        return Err(CoreError::Workspace(format!(
            "remote path canonicalize `{path}` returned incomplete output"
        )));
    };
    let Some(canonical) = parse_remote_canonical_path(body) else {
        return Err(CoreError::Workspace(format!(
            "remote path canonicalize `{path}` returned ambiguous output"
        )));
    };
    Ok(environments::normalize_remote_base(canonical))
}

/// Validate one canonical path line printed by a remote canonicalizer.
///
/// POSIX file names may end in a carriage return; whether such a line used
/// CRLF framing cannot be told apart on the wire, so a carriage return is
/// interpreted as part of the name. Trimming it would silently authorize a
/// different path, so such names are refused like in
/// [`parse_remote_canonical_pair`].
fn parse_remote_canonical_path(body: &str) -> Option<&str> {
    if body.is_empty() || !body.starts_with('/') || body.contains(['\r', '\n']) {
        return None;
    }
    Some(body)
}

fn remote_canonical_pair_script(root: &str, path: &str) -> String {
    format!(
        "root=$(cd -P -- {} && pwd -P) || exit 1\ntarget=$(readlink -f -- {}) || exit 1\nprintf '%s\\n%s\\n' \"$root\" \"$target\"",
        environments::shell_quote(root),
        environments::shell_quote(path)
    )
}

/// Parse the two lines printed by [`remote_canonical_pair_script`].
///
/// POSIX file names may contain newlines, so line framing is only unambiguous
/// when the output holds exactly two lines and the names carry no carriage
/// returns: anything else could silently authorize a different path and is
/// refused.
fn parse_remote_canonical_pair(output: &str) -> Option<(&str, &str)> {
    let body = output.strip_suffix('\n')?;
    let mut lines = body.split('\n');
    let root = lines.next()?;
    let target = lines.next()?;
    if lines.next().is_some() || root.contains('\r') || target.contains('\r') {
        return None;
    }
    Some((root, target))
}

/// Whether a remote path is a line-based protocol hazard. POSIX names may
/// contain newlines and carriage returns; the canonicalization round-trip is
/// line-framed and shell command substitution strips trailing newlines, so
/// such names cannot be authorized as the exact path requested.
fn remote_path_has_line_break(path: &str) -> bool {
    path.contains(['\n', '\r'])
}

async fn canonicalize_remote_pair(
    env_id: &str,
    root: &str,
    path: &str,
) -> Result<(String, String), CoreError> {
    if remote_path_has_line_break(path) || remote_path_has_line_break(root) {
        return Err(CoreError::Workspace(format!(
            "remote path canonicalize `{path}`: remote paths containing a newline or carriage return are not supported"
        )));
    }
    let script = remote_canonical_pair_script(root, path);
    let output = remote_stdout(env_id, Path::new("/"), &script)
        .await
        .map_err(|error| {
            CoreError::Workspace(format!(
                "remote path canonicalize `{path}`: {}",
                remote_output_message(error)
            ))
        })?;
    let Some((canonical_root, canonical_target)) = parse_remote_canonical_pair(&output) else {
        return Err(CoreError::Workspace(format!(
            "remote path canonicalize `{path}` returned ambiguous output"
        )));
    };
    if canonical_root.is_empty()
        || !canonical_root.starts_with('/')
        || canonical_target.is_empty()
        || !canonical_target.starts_with('/')
    {
        return Err(CoreError::Workspace(format!(
            "remote path canonicalize `{path}` returned incomplete output"
        )));
    }
    Ok((
        environments::normalize_remote_base(canonical_root),
        environments::normalize_remote_base(canonical_target),
    ))
}

async fn authorize_remote_target_with<F, Fut>(
    root: &str,
    raw: &str,
    env_id: &str,
    tool: &str,
    canonicalize: F,
) -> Result<String, CoreError>
where
    F: Fn(&str, &str) -> Fut,
    Fut: std::future::Future<Output = Result<(String, String), CoreError>>,
{
    let lexical = resolve_remote_under_root_for_tool(root, raw, env_id, tool)?;
    let (canonical_root, canonical_target) = canonicalize(root, &lexical).await?;
    let canonical_root = environments::normalize_remote_base(&canonical_root);
    let canonical_target = environments::normalize_remote_base(&canonical_target);
    if !canonical_target.starts_with('/')
        || !remote_active_repo_contained(&canonical_root, &canonical_target)
    {
        return Err(policy_denial(
            tool,
            None,
            None,
            format!(
                "remote path `{raw}` resolves to `{canonical_target}` outside `{canonical_root}`"
            ),
        ));
    }
    if fcode_tools::HardDenySet::builtin().denies_posix(&canonical_root, &canonical_target) {
        return Err(policy_denial(
            tool,
            None,
            None,
            format!("remote path `{raw}` resolves to a protected path and cannot be accessed"),
        ));
    }
    Ok(canonical_target)
}

async fn authorize_remote_target(
    root: &str,
    raw: &str,
    env_id: &str,
    tool: &str,
) -> Result<String, CoreError> {
    let env_owned = env_id.to_string();
    authorize_remote_target_with(root, raw, env_id, tool, |root, path| {
        let env_owned = env_owned.clone();
        let root = root.to_string();
        let path = path.to_string();
        async move { canonicalize_remote_pair(&env_owned, &root, &path).await }
    })
    .await
}

pub(crate) fn remote_posix_cwd(env_id: &str, cwd: &Path) -> String {
    if env_id.starts_with("wsl") {
        return wsl_posix_cwd(cwd);
    }
    let raw = cwd.to_string_lossy();
    let normalized = environments::normalize_remote_posix_path(env_id, &raw);
    if normalized.is_empty() {
        "/".to_string()
    } else {
        normalized
    }
}

/// Whether a remote tool path is a relative POSIX path rather than an
/// absolute path, URI, Windows drive path, or WSL UNC path.
fn is_relative_remote_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') {
        return false;
    }
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    !(lower.starts_with("wsl:") || lower.starts_with("ssh:"))
}

/// Resolve a remote tool path under the session workspace root and reject
/// traversal outside that root.
///
/// Relative paths (including `.`, `./`, `./src`, empty, and `src/main.rs`)
/// anchor at `root` instead of `/`, so the workspace root itself always
/// resolves cleanly. Absolute paths (POSIX, `wsl://`, `ssh://`, WSL UNC, and
/// Windows drive paths mapped to `/mnt/<drive>`) must remain inside `root`.
pub(crate) fn resolve_remote_under_root(
    root: &str,
    raw: &str,
    env_id: &str,
) -> Result<String, CoreError> {
    resolve_remote_under_root_with_tool(root, raw, env_id, None)
}

pub(crate) fn resolve_remote_under_root_for_tool(
    root: &str,
    raw: &str,
    env_id: &str,
    tool: &str,
) -> Result<String, CoreError> {
    resolve_remote_under_root_with_tool(root, raw, env_id, Some(tool))
}

fn resolve_remote_under_root_with_tool(
    root: &str,
    raw: &str,
    env_id: &str,
    tool: Option<&str>,
) -> Result<String, CoreError> {
    let root_clean = if root.trim().is_empty() {
        "/".to_string()
    } else {
        environments::normalize_remote_posix_path(env_id, root)
    };
    let root_norm = environments::normalize_remote_base(&root_clean);
    let relative = is_relative_remote_path(raw);
    let cleaned = if relative {
        raw.trim().replace('\\', "/")
    } else {
        environments::normalize_remote_posix_path(env_id, raw)
    };
    let base: Vec<&str> = root_norm
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let mut stack: Vec<String> = if relative {
        base.iter().map(|part| (*part).to_string()).collect()
    } else {
        Vec::new()
    };
    for component in cleaned.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                if relative {
                    if stack.len() <= base.len() {
                        return Err(CoreError::Workspace(format!(
                            "remote path `{raw}` escapes the workspace root"
                        )));
                    }
                    stack.pop();
                } else if stack.pop().is_none() {
                    return Err(CoreError::Workspace(format!(
                        "remote path `{raw}` escapes the workspace root"
                    )));
                }
            }
            part => stack.push(part.to_string()),
        }
    }
    let normalized = format!("/{}", stack.join("/"));
    let root_norm = root_norm.trim_end_matches('/');
    let root_boundary = if root_norm.is_empty() { "/" } else { root_norm };
    if root_boundary != "/"
        && normalized != root_boundary
        && !normalized.starts_with(&format!("{root_boundary}/"))
    {
        return Err(CoreError::Workspace(format!(
            "remote path `{raw}` escapes `{root_boundary}`"
        )));
    }
    if fcode_tools::HardDenySet::builtin().denies_posix(root_boundary, &normalized) {
        let reason = format!("remote path `{raw}` is a protected path and cannot be accessed");
        return Err(match tool {
            Some(tool) => policy_denial(tool, None, None, reason),
            None => CoreError::Workspace(reason),
        });
    }
    Ok(normalized)
}

/// Normalize a workspace root for the authorized-workspace registry and for
/// file/mention APIs. Local roots are canonicalized existing directories;
/// remote roots are normalized POSIX paths derived from the environment.
pub(crate) fn workspace_scope(env_id: &str, cwd: &str) -> Result<String, String> {
    let trimmed = cwd.trim();
    if trimmed.is_empty() {
        return Err("workspace path is empty".to_string());
    }
    if env_id == DEFAULT_ENVIRONMENT_ID {
        let canonical = dunce::canonicalize(trimmed).map_err(|error| error.to_string())?;
        if !canonical.is_dir() {
            return Err(format!("workspace is not a directory: {trimmed}"));
        }
        return Ok(canonical.display().to_string());
    }
    let root = remote_posix_cwd(env_id, Path::new(trimmed));
    if root.trim().is_empty() {
        return Err("workspace path is empty".to_string());
    }
    Ok(environments::normalize_remote_base(
        &environments::normalize_remote_posix_path(env_id, &root),
    ))
}

/// List workspace files for `@` file mentions. Local repositories use
/// `git ls-files` (tracked plus untracked, non-ignored) so `.gitignore` is
/// honored exactly; non-git folders fall back to `ignore::WalkBuilder`.
/// Remote WSL/SSH workspaces run the same `git ls-files` inside the remote
/// shell with a bounded fallback walk.
///
/// # Errors
///
/// Returns a message when the workspace cannot be inspected or the remote
/// shell fails.
pub async fn list_workspace_files(
    env_id: &str,
    cwd: &str,
    limit: usize,
) -> Result<Vec<String>, String> {
    let limit = limit.clamp(1, 20_000);
    if env_id != DEFAULT_ENVIRONMENT_ID {
        let root = remote_posix_cwd(env_id, Path::new(cwd));
        if root.trim().is_empty() {
            return Err("workspace path is empty".to_string());
        }
        let script = "git -c core.quotepath=false ls-files --cached --others --exclude-standard 2>/dev/null || find . -type f -not -path './.git/*' -not -path './node_modules/*' -not -path './target/*' 2>/dev/null";
        let output = remote_stdout(env_id, Path::new(&root), script)
            .await
            .map_err(remote_output_message)?;
        let mut files = output
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| line.strip_prefix("./").unwrap_or(line).replace('\\', "/"))
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>();
        files.sort();
        files.dedup();
        files.truncate(limit);
        return Ok(files);
    }
    let cwd = cwd.to_string();
    tokio::task::spawn_blocking(move || list_workspace_files_blocking(&cwd, limit))
        .await
        .map_err(|error| error.to_string())?
}

fn list_workspace_files_blocking(cwd: &str, limit: usize) -> Result<Vec<String>, String> {
    let root = PathBuf::from(cwd);
    if !root.is_dir() {
        return Err(format!("workspace is not a directory: {cwd}"));
    }
    if let Ok(output) = std::process::Command::new("git")
        .args([
            "-C",
            cwd,
            "-c",
            "core.quotepath=false",
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .stdin(std::process::Stdio::null())
        .output()
        && output.status.success()
    {
        let mut files = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToOwned::to_owned)
            .collect::<Vec<_>>();
        files.sort();
        files.dedup();
        files.truncate(limit);
        return Ok(files);
    }
    let mut files = Vec::new();
    let walker = ignore::WalkBuilder::new(&root)
        .hidden(false)
        .require_git(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            entry.depth() == 0 || !matches!(name.as_ref(), ".git" | "node_modules" | "target")
        })
        .build();
    for entry in walker.flatten() {
        if files.len() >= limit {
            break;
        }
        if !entry.path().is_file() {
            continue;
        }
        if let Ok(relative) = entry.path().strip_prefix(&root) {
            files.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
    files.sort();
    files.dedup();
    files.truncate(limit);
    Ok(files)
}

/// Read one workspace file (bounded) for a referenced `@path` mention across
/// local, WSL, and SSH workspaces. Traversal outside the workspace is rejected
/// by the same policy / remote containment rules used by tools.
///
/// # Errors
///
/// Returns a message for invalid paths, escapes, or IO failures.
pub async fn read_workspace_file(
    env_id: &str,
    cwd: &str,
    raw_path: &str,
    max_bytes: usize,
) -> Result<(String, bool), String> {
    let max_bytes = max_bytes.clamp(1, 256 * 1024);
    if env_id != DEFAULT_ENVIRONMENT_ID {
        let root = remote_posix_cwd(env_id, Path::new(cwd));
        let path = authorize_remote_target(&root, raw_path, env_id, "read_file")
            .await
            .map_err(|error| error.to_string())?;
        let script = format!("cat -- {}", environments::shell_quote(&path));
        let output = remote_stdout(env_id, Path::new(&root), &script)
            .await
            .map_err(remote_output_message)?;
        return Ok(truncate_utf8_prefix(&output, max_bytes));
    }
    let cwd = cwd.to_string();
    let raw_path = raw_path.to_string();
    tokio::task::spawn_blocking(move || {
        let policy = Policy::new(&cwd).map_err(|error| error.to_string())?;
        let candidate = Path::new(&raw_path);
        let candidate = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            policy.root().join(candidate)
        };
        let path = policy
            .authorize_path(candidate, Access::Read)
            .map_err(|error| error.to_string())?;
        if !path.is_file() {
            return Err(format!("not a file: {raw_path}"));
        }
        let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
        let truncated = bytes.len() > max_bytes;
        let mut end = bytes.len().min(max_bytes);
        while end > 0 && std::str::from_utf8(&bytes[..end]).is_err() {
            end -= 1;
        }
        Ok((
            String::from_utf8_lossy(&bytes[..end]).into_owned(),
            truncated,
        ))
    })
    .await
    .map_err(|error| error.to_string())?
}

fn truncate_utf8_prefix(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    (text[..end].to_string(), true)
}

fn remote_output_message(error: RemoteOutputError) -> String {
    match error {
        RemoteOutputError::TimedOut => "remote command timed out".to_string(),
        RemoteOutputError::Failed(message) => message,
    }
}

fn remote_shell_command(
    env_id: &str,
    cwd: &Path,
    script: &str,
) -> Result<Option<tokio::process::Command>, CoreError> {
    if env_id == DEFAULT_ENVIRONMENT_ID {
        return Ok(None);
    }
    if let Some(distro) = env_id
        .strip_prefix("wsl:")
        .or_else(|| env_id.strip_prefix("wsl://"))
    {
        let posix = remote_posix_cwd(env_id, cwd);
        let full = format!("cd {} && {}", environments::shell_quote(&posix), script);
        let mut command = tokio::process::Command::new("wsl.exe");
        command
            .arg("-d")
            .arg(distro)
            .arg("--")
            .arg("sh")
            .arg("-lc")
            .arg(full);
        return Ok(Some(command));
    }
    if let Some(alias) = env_id
        .strip_prefix("ssh:")
        .or_else(|| env_id.strip_prefix("ssh://"))
    {
        let posix = remote_posix_cwd(env_id, cwd);
        let full = format!("cd {} && {}", environments::shell_quote(&posix), script);
        let mut command = tokio::process::Command::new("ssh");
        command
            .arg("-o")
            .arg("BatchMode=yes")
            .arg("-o")
            .arg("ConnectTimeout=8")
            .arg("--")
            .arg(alias)
            .arg(environments::ssh_remote_command(&full));
        return Ok(Some(command));
    }
    Err(CoreError::InvalidRequest(format!(
        "unsupported execution environment `{env_id}`"
    )))
}

fn remote_command(
    env_id: &str,
    cwd: &Path,
    program: &str,
    args: &[String],
) -> Result<Option<tokio::process::Command>, CoreError> {
    if env_id == DEFAULT_ENVIRONMENT_ID {
        return Ok(None);
    }
    let mut parts = Vec::with_capacity(args.len() + 2);
    if program == "git" {
        parts.push("GIT_PAGER=cat".to_string());
        parts.push("PAGER=cat".to_string());
    }
    parts.push("exec".to_string());
    parts.push(environments::shell_quote(program));
    for arg in args {
        parts.push(environments::shell_quote(arg));
    }
    remote_shell_command(env_id, cwd, &parts.join(" "))
}

fn remote_output_error(error: RemoteOutputError) -> CoreError {
    match error {
        RemoteOutputError::TimedOut => CoreError::Backend("remote command timed out".to_string()),
        RemoteOutputError::Failed(message) => CoreError::Backend(message),
    }
}

enum RemoteOutputError {
    TimedOut,
    Failed(String),
}

/// Run a remote shell script and return raw stdout (no exit header).
async fn remote_stdout(
    env_id: &str,
    cwd: &Path,
    script: &str,
) -> Result<String, RemoteOutputError> {
    let mut command = match remote_shell_command(env_id, cwd, script) {
        Ok(Some(command)) => command,
        Ok(None) => return Err(RemoteOutputError::Failed("not a remote environment".into())),
        Err(error) => return Err(RemoteOutputError::Failed(error.to_string())),
    };
    command
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    sanitize_remote_environment(&mut command);
    let mut child = command
        .spawn()
        .map_err(|error| RemoteOutputError::Failed(format!("spawn remote shell: {error}")))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let output = tokio::time::timeout(SHELL_TIMEOUT, async {
        let ((stdout, _), (stderr, _), status) =
            tokio::join!(read_bounded(stdout), read_bounded(stderr), child.wait());
        (stdout, stderr, status)
    })
    .await
    .map_err(|_| RemoteOutputError::TimedOut)?;
    let (stdout, stderr, status) = output;
    if status.as_ref().is_ok_and(|status| status.success()) {
        Ok(String::from_utf8_lossy(&stdout).into_owned())
    } else {
        let message = String::from_utf8_lossy(&stderr).trim().to_string();
        let code = status
            .as_ref()
            .map(|status| status.code().unwrap_or(-1))
            .unwrap_or(-1);
        Err(RemoteOutputError::Failed(format!(
            "remote command exited {code}: {message}"
        )))
    }
}

async fn drain_child(
    mut child: tokio::process::Child,
    timeout_msg: impl FnOnce() -> String,
) -> Result<String, CoreError> {
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let output = tokio::time::timeout(SHELL_TIMEOUT, async {
        let ((stdout, stdout_truncated), (stderr, stderr_truncated), status) =
            tokio::join!(read_bounded(stdout), read_bounded(stderr), child.wait());
        (stdout, stdout_truncated, stderr, stderr_truncated, status)
    })
    .await
    .map_err(|_| CoreError::Backend(timeout_msg()))?;
    let (stdout, stdout_truncated, stderr, stderr_truncated, status) = output;
    let exit_code = status
        .as_ref()
        .map(|status| status.code().unwrap_or(-1))
        .unwrap_or(-1);
    let success = status.is_ok_and(|status| status.success());
    let mut text = format!(
        "exit={exit_code}\n--- stdout ---\n{}\n--- stderr ---\n{}",
        String::from_utf8_lossy(&stdout).trim_end(),
        String::from_utf8_lossy(&stderr).trim_end()
    );
    if stdout_truncated || stderr_truncated {
        text.push_str("\n… output truncated");
    }
    truncate_utf8(&mut text, MAX_TOOL_OUTPUT);
    if success {
        Ok(text)
    } else {
        Err(CoreError::Backend(text))
    }
}

fn parse<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T, CoreError> {
    serde_json::from_value(value.clone())
        .map_err(|error| CoreError::InvalidRequest(format!("invalid tool arguments: {error}")))
}

struct ChildProject {
    path: PathBuf,
    relative: String,
    kind: String,
    manifest: String,
}

fn manifest_kind_name(manifest: &str) -> Option<&'static str> {
    match manifest.trim() {
        "Cargo.toml" => Some("cargo"),
        "package.json" => Some("npm"),
        "pyproject.toml" | "pytest.ini" => Some("pytest"),
        "go.mod" => Some("go"),
        _ => None,
    }
}

/// Remote POSIX manifest scan. Emits one manifest path per child directory
/// using the same precedence as [`local_manifest`], bounded to 17 entries.
fn remote_manifest_scan_script(target: &str) -> String {
    format!(
        "cd {} || exit 1; for f in Cargo.toml package.json pyproject.toml pytest.ini go.mod; do [ -f \"$f\" ] && echo \"$f\" && exit 0; done; find . -maxdepth 2 -type d \\( -name .git -o -name node_modules -o -name target \\) -prune -o -type f \\( -name Cargo.toml -o -name package.json -o -name pyproject.toml -o -name pytest.ini -o -name go.mod \\) -print 2>/dev/null | while IFS= read -r f; do dirname \"$f\"; done | sort -u | while IFS= read -r d; do for m in Cargo.toml package.json pyproject.toml pytest.ini go.mod; do if [ -f \"$d/$m\" ]; then printf '%s\\n' \"$d/$m\"; break; fi; done; done | head -17",
        environments::shell_quote(target)
    )
}

fn local_manifest(dir: &Path) -> String {
    for manifest in [
        "Cargo.toml",
        "package.json",
        "pyproject.toml",
        "pytest.ini",
        "go.mod",
    ] {
        if dir.join(manifest).is_file() {
            return manifest.to_string();
        }
    }
    String::new()
}

/// Discover manifests under direct and depth-2 child directories without
/// following symlinks. Results are deterministic, canonicalized under `root`,
/// and capped so a hostile directory tree cannot exhaust the daemon.
fn discover_child_projects(root: &Path, max_depth: usize, max_repos: usize) -> Vec<ChildProject> {
    const MAX_ENTRIES_PER_DIRECTORY: usize = 512;

    fn sorted_entries(dir: &Path) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut names: Vec<PathBuf> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if names.len() < MAX_ENTRIES_PER_DIRECTORY {
                names.push(path);
                if names.len() == MAX_ENTRIES_PER_DIRECTORY {
                    names.sort();
                }
            } else if let Some(last) = names.last()
                && path < *last
            {
                names.pop();
                let position = names.partition_point(|existing| existing < &path);
                names.insert(position, path);
            }
        }
        if names.len() < MAX_ENTRIES_PER_DIRECTORY {
            names.sort();
        }
        names
    }

    fn visit(
        root: &Path,
        dir: &Path,
        depth: usize,
        max_depth: usize,
        max_repos: usize,
        out: &mut Vec<ChildProject>,
    ) {
        if out.len() >= max_repos || depth > max_depth {
            return;
        }
        for path in sorted_entries(dir) {
            if out.len() >= max_repos {
                break;
            }
            let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if metadata.file_type().is_symlink() || !metadata.file_type().is_dir() {
                continue;
            }
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if matches!(
                name,
                ".git" | "node_modules" | "target" | ".venv" | "dist" | "build"
            ) {
                continue;
            }
            let manifest = local_manifest(&path);
            if !manifest.is_empty()
                && let Some(kind) = manifest_kind_name(&manifest)
                && let Ok(canonical) = fcode_tools::resolve_path(&path)
                && canonical.starts_with(root)
                && let Ok(relative) = canonical.strip_prefix(root)
            {
                let relative = relative.display().to_string();
                out.push(ChildProject {
                    path: canonical,
                    relative,
                    kind: kind.to_string(),
                    manifest,
                });
                continue;
            }
            if depth < max_depth {
                visit(root, &path, depth + 1, max_depth, max_repos, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(root, root, 1, max_depth, max_repos, &mut out);
    out.truncate(max_repos);
    out
}

fn policy_denial(
    tool: &str,
    command: Option<&str>,
    mode: Option<&str>,
    reason: impl Into<String>,
) -> CoreError {
    policy_denial_with_approval(tool, command, mode, reason, true)
}

fn policy_denial_with_approval(
    tool: &str,
    command: Option<&str>,
    mode: Option<&str>,
    reason: impl Into<String>,
    approval_supported: bool,
) -> CoreError {
    let mut denial = fcode_core::ToolPolicyDenied::new(tool, reason);
    if let Some(command) = command {
        denial = denial.with_command(command);
    }
    if let Some(mode) = mode {
        denial = denial.with_mode(mode);
    }
    let hint = match mode {
        Some("plan") | Some("auto-edit") => {
            "Switch to ask or swarm-auto mode to allow shell execution."
        }
        Some("ask") if approval_supported => {
            "Approve the request in ask mode; approved python/python3 commands run inside the OS sandbox, or set FCODE_SHELL_ALLOWLIST to allowlist the command explicitly."
        }
        Some("ask") => {
            "This remote environment has no OS sandbox for approved interpreters; add the command to FCODE_SHELL_ALLOWLIST to allowlist it explicitly, or use a local sandboxed session."
        }
        Some("swarm-auto") => {
            "Add the command to FCODE_SHELL_ALLOWLIST to extend the shell allowlist explicitly, or switch to ask mode for one-time approved execution where supported."
        }
        _ if command.is_some() => {
            "Approve the request in ask mode or add the command to FCODE_SHELL_ALLOWLIST."
        }
        _ => {
            "Review the policy boundary in docs/SECURITY_MODEL.md and adjust the permission mode or explicit allowlist."
        }
    };
    CoreError::ToolPolicyDenied(denial.with_hint(hint))
}

fn tools_error(error: fcode_tools::ToolsError) -> CoreError {
    match error {
        fcode_tools::ToolsError::PolicyDenied(reason) => policy_denial("tool", None, None, reason),
        other => CoreError::Backend(other.to_string()),
    }
}

fn tools_error_for(
    error: fcode_tools::ToolsError,
    tool: &str,
    command: Option<&str>,
    mode: Option<&str>,
) -> CoreError {
    tools_error_for_with_approval(error, tool, command, mode, true)
}

fn tools_error_for_with_approval(
    error: fcode_tools::ToolsError,
    tool: &str,
    command: Option<&str>,
    mode: Option<&str>,
    approval_supported: bool,
) -> CoreError {
    match error {
        fcode_tools::ToolsError::PolicyDenied(reason) => {
            policy_denial_with_approval(tool, command, mode, reason, approval_supported)
        }
        other => CoreError::Backend(other.to_string()),
    }
}

fn bounded(text: String) -> String {
    bounded_with_status(text).0
}

fn bounded_with_status(mut text: String) -> (String, bool) {
    let truncated = text.len() > MAX_TOOL_OUTPUT;
    truncate_utf8(&mut text, MAX_TOOL_OUTPUT);
    (text, truncated)
}

/// Recovery hint when `write_file` lacks a matching whole-file hash.
fn write_file_recovery(path: &Path, normal: &str) -> String {
    match read_anchored_with_bytes(path) {
        Err(fcode_tools::ToolsError::TooLarge { size, limit }) => format!(
            "the file is {size} bytes, which exceeds the {limit} byte read and checkpoint limit; ask the user to move or remove it outside the file tools, then call write_file to recreate it"
        ),
        Err(error) => format!(
            "read_file cannot read it ({error}); delete it with delete_file, then call write_file to recreate it"
        ),
        Ok((anchored, _)) if anchored.rendered_len_exceeds(MAX_TOOL_OUTPUT) => format!(
            "full read_file would truncate {}; use ranged read_file with edit_file, or delete_file followed by write_file to recreate it",
            path.display()
        ),
        Ok(_) => normal.to_string(),
    }
}

fn append_bounded(output: &mut String, block: &str) {
    let addition = format!("\n{block}");
    if addition.len() >= MAX_TOOL_OUTPUT {
        return;
    }
    let max_base = MAX_TOOL_OUTPUT - addition.len();
    if output.len() > max_base {
        let mut end = max_base;
        while end > 0 && !output.is_char_boundary(end) {
            end -= 1;
        }
        output.truncate(end);
    }
    output.push_str(&addition);
}

fn truncate_utf8(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str("\n… output truncated");
}

async fn read_bounded<R: tokio::io::AsyncRead + Unpin>(reader: Option<R>) -> (Vec<u8>, bool) {
    read_bounded_with_cap(reader, MAX_TOOL_OUTPUT).await
}

async fn read_bounded_with_cap<R: tokio::io::AsyncRead + Unpin>(
    mut reader: Option<R>,
    cap: usize,
) -> (Vec<u8>, bool) {
    let Some(reader) = reader.as_mut() else {
        return (Vec::new(), false);
    };
    let mut kept = Vec::new();
    let mut truncated = false;
    let mut buffer = [0u8; 8192];
    loop {
        match reader.read(&mut buffer).await {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                let remaining = cap.saturating_sub(kept.len());
                if remaining > 0 {
                    kept.extend_from_slice(&buffer[..read.min(remaining)]);
                }
                if read > remaining {
                    truncated = true;
                }
            }
        }
    }
    (kept, truncated)
}

fn tail_utf8_slice(text: &str, max_len: usize) -> &str {
    let mut start = text.len().saturating_sub(max_len);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

fn combined_bounded_output(
    stdout: &[u8],
    stdout_truncated: bool,
    stderr: &[u8],
    stderr_truncated: bool,
    cap: usize,
) -> String {
    let stdout = String::from_utf8_lossy(stdout).trim_end().to_string();
    let stderr = String::from_utf8_lossy(stderr).trim_end().to_string();
    if cap == 0 {
        return String::new();
    }

    let joined_len =
        stdout.len() + usize::from(!stdout.is_empty() && !stderr.is_empty()) + stderr.len();
    if !stdout_truncated && !stderr_truncated && joined_len <= cap {
        if stdout.is_empty() {
            return stderr;
        }
        if stderr.is_empty() {
            return stdout;
        }
        let mut out = stdout;
        out.push('\n');
        out.push_str(&stderr);
        return out;
    }

    let marker = "\n… output truncated\n";

    let render = |stdout_part: &str, stderr_part: &str, truncated: bool| -> String {
        let mut out = String::new();
        if truncated {
            out.push_str("… output truncated\n");
        }
        if !stdout_part.is_empty() {
            out.push_str(stdout_part);
        }
        if !stdout_part.is_empty() && !stderr_part.is_empty() {
            out.push('\n');
        }
        if !stderr_part.is_empty() {
            out.push_str(stderr_part);
        }
        bound_verification_text(&out, cap)
    };

    if stderr.is_empty() {
        let part = tail_utf8_slice(&stdout, cap.saturating_sub(marker.len()));
        let truncated = stdout_truncated || part.len() < stdout.len();
        return render(part, "", truncated);
    }
    if stdout.is_empty() {
        let part = tail_utf8_slice(&stderr, cap.saturating_sub(marker.len()));
        let truncated = stderr_truncated || part.len() < stderr.len();
        return render("", part, truncated);
    }

    let budget = cap.saturating_sub(marker.len());
    let stderr_budget = budget / 2;
    let stderr_budget = stderr_budget.min(stderr.len()).max(1).min(budget);
    let stdout_budget = budget.saturating_sub(stderr_budget);
    let stderr_part = tail_utf8_slice(&stderr, stderr_budget);
    let stdout_part = tail_utf8_slice(&stdout, stdout_budget);
    let truncated = stdout_truncated
        || stderr_truncated
        || stdout_part.len() < stdout.len()
        || stderr_part.len() < stderr.len();
    render(stdout_part, stderr_part, truncated)
}

fn bound_verification_text(text: &str, cap: usize) -> String {
    const MARKER: &str = "\n… output truncated";
    if text.len() <= cap {
        return text.to_string();
    }
    if cap == 0 {
        return String::new();
    }
    if cap <= MARKER.len() {
        return tail_utf8_slice(text, cap).to_string();
    }
    let keep = cap.saturating_sub(MARKER.len());
    let tail = tail_utf8_slice(text, keep);
    let mut bounded = String::from("… output truncated\n");
    bounded.push_str(tail);
    if bounded.len() > cap {
        bounded = tail_utf8_slice(&bounded, cap).to_string();
    }
    bounded
}

#[cfg(test)]
mod verification_output_tests {
    use super::{
        bound_verification_text, combined_bounded_output, remote_verification_kill_script,
    };

    #[test]
    fn combined_output_keeps_late_stdout_and_stderr_failures() {
        let stdout = format!("{}\nREAL_STDOUT_FAIL", "noise\n".repeat(400));
        let stderr = format!("{}\nREAL_STDERR_FAIL", "warn\n".repeat(400));
        let out = combined_bounded_output(stdout.as_bytes(), true, stderr.as_bytes(), true, 160);
        assert!(out.len() <= 160, "len={} out={out:?}", out.len());
        assert!(out.contains("REAL_STDOUT_FAIL"), "{out}");
        assert!(out.contains("REAL_STDERR_FAIL"), "{out}");
    }

    #[test]
    fn bound_verification_text_keeps_total_within_cap() {
        let out = bound_verification_text(&"y".repeat(300), 64);
        assert!(out.len() <= 64);
        assert!(out.contains("output truncated"));
    }

    #[test]
    fn combined_output_preserves_complete_output_when_it_fits_cap() {
        let out = combined_bounded_output(b"x", false, b"y".repeat(200).as_slice(), false, 256);
        assert_eq!(out.len(), 202);
        assert!(out.starts_with("x\n"));
        assert!(out.contains("yyyy"));
        assert!(!out.contains("output truncated"), "{out}");
    }

    #[test]
    fn remote_kill_script_is_dash_safe() {
        let script = remote_verification_kill_script("tok");
        assert!(script.contains("kill -9 \"-$pid\""));
        assert!(script.contains("kill -9 \"$pid\""));
        assert!(!script.contains("kill -9 -- \"-$pid\""));
        assert!(!script.contains("kill -9 -- \"$pid\""));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fcode_protocol::{SessionId, TurnId};

    #[tokio::test]
    async fn pre_and_post_tool_plugin_middlewares_both_run() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("file.txt"), "hello world\n").expect("write");
        let manifest = fcode_plugin::parse_manifest(
            r#"
name = "hook-guard"
version = "0.1.0"
description = "Pre and post tool hook"
capabilities = ["middleware.tool"]

[[middlewares]]
hook = "pre_tool"
tool_pattern = "read_file"
action = "annotate"
message = "pre checked"

[[middlewares]]
hook = "post_tool"
tool_pattern = "read_file"
action = "annotate"
message = "post reviewed"
"#,
        )
        .expect("manifest");
        let mut runtime = CordisRuntime::new();
        runtime.register(manifest, dir.path().to_path_buf(), "test", true);
        runtime.start_all().expect("start");
        let plugins = Arc::new(RwLock::new(runtime));
        let dispatcher = WorkspaceDispatcher::new().with_plugins(plugins);
        let invocation = ToolInvocation {
            session_id: SessionId::new(),
            cwd: dir.path().to_path_buf(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: fcode_protocol::ToolCallId::new(),
            tool: "read_file".to_string(),
            arguments: serde_json::json!({"path": "file.txt"}),
            approved_by_user: false,
        };
        let output = dispatcher.dispatch(invocation).await.expect("read");
        assert!(
            output.contains("[plugin:hook-guard] pre checked"),
            "{output}"
        );
        assert!(
            output.contains("[plugin:hook-guard] post reviewed"),
            "{output}"
        );
        assert!(output.contains("hello world"), "{output}");
    }

    #[tokio::test]
    async fn read_only_sessions_cannot_write_or_shell() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("file.txt"), "old\n").expect("write");
        let registry = ReadOnlyRegistry::new();
        let session = SessionId::new();
        registry.mark(session);
        let dispatcher = WorkspaceDispatcher::new().with_read_only(registry);
        let invocation = ToolInvocation {
            session_id: session,
            cwd: dir.path().to_path_buf(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: fcode_protocol::ToolCallId::new(),
            tool: "write_file".to_string(),
            arguments: serde_json::json!({"path": "file.txt", "content": "new"}),
            approved_by_user: false,
        };
        let error = dispatcher.dispatch(invocation).await.expect_err("denied");
        assert!(error.to_string().contains("read-only"));
        assert_eq!(
            std::fs::read_to_string(dir.path().join("file.txt")).expect("read"),
            "old\n"
        );
    }

    #[tokio::test]
    async fn read_file_and_search_remain_available_to_read_only_sessions() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("file.txt"), "hello old\n").expect("write");
        let registry = ReadOnlyRegistry::new();
        let session = SessionId::new();
        registry.mark(session);
        let dispatcher = WorkspaceDispatcher::new().with_read_only(registry);
        for (tool, arguments) in [
            ("read_file", serde_json::json!({"path": "file.txt"})),
            ("search", serde_json::json!({"query": "hello"})),
        ] {
            let invocation = ToolInvocation {
                session_id: session,
                cwd: dir.path().to_path_buf(),
                bound_cwd: None,
                turn_id: TurnId::new(),
                call_id: fcode_protocol::ToolCallId::new(),
                tool: tool.to_string(),
                arguments,
                approved_by_user: false,
            };
            dispatcher.dispatch(invocation).await.expect("allowed");
        }
    }

    #[tokio::test]
    async fn read_file_rejects_oversized_sparse_file_without_recording_hash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let canonical_dir = dunce::canonicalize(dir.path()).expect("canonical");
        let path = canonical_dir.join("huge.txt");
        let file = std::fs::File::create(&path).expect("create");
        let size = fcode_tools::MAX_FILE_BYTES + 4096;
        file.set_len(size).expect("sparse oversized file");
        drop(file);

        let session = SessionId::new();
        let dispatcher = WorkspaceDispatcher::new();
        let error = dispatcher
            .dispatch(ToolInvocation {
                session_id: session,
                cwd: canonical_dir.clone(),
                bound_cwd: None,
                turn_id: TurnId::new(),
                call_id: fcode_protocol::ToolCallId::new(),
                tool: "read_file".to_string(),
                arguments: serde_json::json!({"path": "huge.txt"}),
                approved_by_user: false,
            })
            .await
            .expect_err("oversized file rejected");
        assert!(
            error.to_string().contains(&format!(
                "file is {size} bytes, limit is {}",
                fcode_tools::MAX_FILE_BYTES
            )),
            "metadata preflight should report the full size without reading the file: {error}"
        );
        assert!(
            !dispatcher.file_hashes().contains(session, &path),
            "failed read must not record a hash entry"
        );
    }

    #[test]
    fn canonical_hash_key_normalizes_verbatim_unc() {
        let verbatim_unc = PathBuf::from(r"\\?\UNC\server\share\foo.txt");
        let plain_unc = PathBuf::from(r"\\server\share\foo.txt");
        assert_eq!(
            canonical_hash_key(&verbatim_unc),
            canonical_hash_key(&plain_unc)
        );

        let verbatim_unc_lower = PathBuf::from(r"\\?\unc\server\share\foo.txt");
        assert_eq!(
            canonical_hash_key(&verbatim_unc_lower),
            canonical_hash_key(&plain_unc)
        );
        assert_eq!(
            canonical_hash_key(&plain_unc),
            PathBuf::from(r"\\server\share\foo.txt")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\UnC\server\share")),
            PathBuf::from(r"\\server\share")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\UNC\")),
            PathBuf::from(r"\\")
        );
    }

    #[cfg(windows)]
    #[test]
    fn canonical_hash_key_strips_windows_verbatim_prefix() {
        let verbatim = PathBuf::from(r"\\?\C:\workspace\foo.txt");
        let plain = PathBuf::from(r"C:\workspace\foo.txt");
        assert_eq!(canonical_hash_key(&verbatim), canonical_hash_key(&plain));

        let verbatim_unc = PathBuf::from(r"\\?\UNC\server\share\foo.txt");
        let plain_unc = PathBuf::from(r"\\server\share\foo.txt");
        assert_eq!(
            canonical_hash_key(&verbatim_unc),
            canonical_hash_key(&plain_unc)
        );
    }

    #[cfg(windows)]
    #[test]
    fn read_file_hashes_match_verbatim_and_non_verbatim_paths() {
        let hashes = ReadFileHashes::new();
        let session = SessionId::new();
        let verbatim = PathBuf::from(r"\\?\C:\workspace\foo.txt");
        let plain = PathBuf::from(r"C:\workspace\foo.txt");

        hashes.record(session, &verbatim, b"hello");
        assert!(hashes.contains(session, &plain));
        assert_eq!(hashes.get(session, &plain), Some(sha256(b"hello")));

        hashes.remove(session, &plain);
        assert!(!hashes.contains(session, &verbatim));

        hashes.record(session, &plain, b"again");
        assert!(hashes.contains(session, &verbatim));
        hashes.invalidate_paths(session, [verbatim]);
        assert!(
            !hashes.contains(session, &plain),
            "invalidate must clear both verbatim and non-verbatim key forms"
        );
    }

    #[test]
    fn read_file_hashes_use_consistent_key_normalization() {
        let hashes = ReadFileHashes::new();
        let session = SessionId::new();
        let path = PathBuf::from("/tmp/fcode-read-hash-key.txt");

        hashes.record(session, &path, b"hello");
        assert!(hashes.contains(session, &path));
        assert_eq!(hashes.get(session, &path), Some(sha256(b"hello")));

        hashes.invalidate_paths(session, [path.clone()]);
        assert!(!hashes.contains(session, &path));
    }

    #[test]
    fn read_file_hashes_resolve_alias_paths_and_missing_leaves_consistently() {
        let dir = tempfile::tempdir().expect("tempdir");
        let canonical_dir = dunce::canonicalize(dir.path()).expect("canonical tempdir");
        std::fs::create_dir(dir.path().join("sub")).expect("subdir");
        std::fs::write(dir.path().join("file.txt"), b"hello").expect("seed file");

        let raw_file = dir.path().join("file.txt");
        let alias_file = dir.path().join("sub").join("..").join("file.txt");
        let canonical_file = canonical_dir.join("file.txt");
        assert_eq!(
            canonical_hash_key(&alias_file),
            canonical_hash_key(&canonical_file)
        );

        let hashes = ReadFileHashes::new();
        let session = SessionId::new();
        hashes.record(session, &canonical_file, b"hello");
        assert!(hashes.contains(session, &raw_file));
        assert!(hashes.contains(session, &alias_file));
        assert_eq!(
            hashes.get(session, &raw_file),
            Some(sha256(b"hello")),
            "lookup must match even when the caller path uses short names or aliases"
        );
        assert_eq!(hashes.get(session, &alias_file), Some(sha256(b"hello")));

        let alias_new = dir.path().join("sub").join("..").join("new.txt");
        let canonical_new = canonical_dir.join("new.txt");
        assert_eq!(
            canonical_hash_key(&alias_new),
            canonical_hash_key(&canonical_new)
        );

        hashes.record(session, &alias_new, b"created");
        assert_eq!(
            hashes.get(session, &canonical_new),
            Some(sha256(b"created"))
        );
        hashes.invalidate_paths(session, [canonical_new]);
        assert!(!hashes.contains(session, &alias_new));
    }

    #[tokio::test]
    async fn timed_out_blocking_mutation_holds_workspace_lock_until_write_finishes() {
        use crate::workspace_lock::{WorkspaceLockError, WorkspaceLockRegistry};
        use std::sync::mpsc;
        use std::time::Duration;

        let dir = tempfile::tempdir().expect("tempdir");
        let canonical = dunce::canonicalize(dir.path()).expect("canonical");
        let locks = Arc::new(WorkspaceLockRegistry::with_config(
            dir.path().join("locks"),
            Duration::from_millis(120),
        ));
        let dispatcher = WorkspaceDispatcher::new();
        let policy = Policy::new(&canonical).expect("policy");
        let session_one = SessionId::new();
        let session_two = SessionId::new();
        let invocation = ToolInvocation {
            session_id: session_one,
            cwd: canonical.clone(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: fcode_protocol::ToolCallId::new(),
            tool: "write_file".to_string(),
            arguments: serde_json::json!({"path": "blocked.txt", "content": "committed\n"}),
            approved_by_user: false,
        };
        let guard = locks.acquire(session_one, &canonical).await.expect("lock");
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let (finished_tx, finished_rx) = mpsc::channel();
        let dispatcher_for_task = dispatcher.clone();
        let policy_for_task = policy.clone();
        let invocation_for_task = invocation.clone();
        let task = tokio::spawn(async move {
            let (result, _guard) = run_blocking_mutation(Some(guard), move || {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
                let result = dispatcher_for_task.write_file(
                    &policy_for_task,
                    &invocation_for_task.arguments,
                    &invocation_for_task,
                );
                let _ = finished_tx.send(());
                result
            })
            .await;
            result
        });
        let started = tokio::time::timeout(Duration::from_secs(5), async {
            while started_rx.try_recv().is_err() {
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(started.is_ok(), "blocking mutation did not start");
        // Abort the dispatch future like the engine deadline does. The
        // blocking closure must still own the workspace lock until its write
        // finishes.
        task.abort();
        let _ = task.await;

        let busy = locks
            .acquire(session_two, &canonical)
            .await
            .expect_err("lock must stay held by the blocking mutation");
        assert!(
            matches!(busy, WorkspaceLockError::Busy { .. }),
            "unexpected lock error: {busy:?}"
        );
        assert!(
            !canonical.join("blocked.txt").exists(),
            "write must not run before the blocking closure is released"
        );

        release_tx.send(()).expect("release blocking write");
        finished_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("blocking write finished");
        assert_eq!(
            std::fs::read_to_string(canonical.join("blocked.txt")).expect("read"),
            "committed\n"
        );
        let released = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match locks.acquire(session_two, &canonical).await {
                    Ok(guard) => break guard,
                    Err(WorkspaceLockError::Busy { .. }) => tokio::task::yield_now().await,
                    Err(error) => panic!("unexpected lock error: {error}"),
                }
            }
        })
        .await;
        assert!(
            released.is_ok(),
            "workspace lock must be released after the blocking mutation ends"
        );
    }

    struct ReleaseSenderOnDrop(std::sync::mpsc::Sender<()>);

    impl Drop for ReleaseSenderOnDrop {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }

    #[tokio::test]
    async fn undo_waits_for_workspace_lock_and_keeps_restored_bytes() {
        use crate::checkpoints::CheckpointStore;
        use crate::permission::{PermissionMode, PermissionRegistry};
        use crate::state::DaemonState;
        use crate::workspace_lock::WorkspaceLockRegistry;
        use axum::body::Body;
        use axum::http::{Request, StatusCode};
        use fcode_core::{
            CoreError, ModelBackend, ModelReply, ModelRequest, SessionEngine, StartSessionRequest,
        };
        use fcode_protocol::{ToolCallId, TurnId};
        use std::sync::mpsc;
        use std::time::Duration;
        use tower::ServiceExt;

        struct NoopBackend;

        #[async_trait::async_trait]
        impl ModelBackend for NoopBackend {
            async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
                Ok(ModelReply {
                    text: "ok".to_string(),
                    reasoning: None,
                    usage: None,
                    attempts: 1,
                })
            }
        }

        let temp = tempfile::tempdir().expect("tempdir");
        let workspace = temp.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let canonical_workspace = dunce::canonicalize(&workspace).expect("canonical workspace");
        let target = canonical_workspace.join("target.txt");
        std::fs::write(&target, "original\n").expect("seed");
        let checkpoints = Arc::new(CheckpointStore::new(temp.path().join("checkpoints")));
        let permissions = Arc::new(PermissionRegistry::new());
        let locks = Arc::new(WorkspaceLockRegistry::with_config(
            temp.path().join("locks"),
            Duration::from_secs(5),
        ));
        let engine = SessionEngine::open_with_parts(
            temp.path().join("undo-race.sqlite3"),
            Arc::new(NoopBackend),
            None,
            None,
        )
        .expect("engine");
        let state = Arc::new(
            DaemonState::new(engine)
                .with_checkpoints(Arc::clone(&checkpoints))
                .with_permissions(Arc::clone(&permissions))
                .with_workspace_locks(Arc::clone(&locks)),
        );
        let started = state
            .engine
            .start_session(StartSessionRequest {
                cwd: workspace.display().to_string(),
                model: "mock/model".to_string(),
                title: Some("undo lock race".to_string()),
                prompt: None,
                options: fcode_core::SessionOptions::default(),
            })
            .await
            .expect("start session");
        let session = started.summary.id;
        permissions.set(session, PermissionMode::AutoEdit);
        let turn = TurnId::new();
        let call = ToolCallId::new();
        checkpoints
            .save(
                session,
                turn,
                call,
                &canonical_workspace,
                &target,
                true,
                b"original\n",
            )
            .expect("save checkpoint");
        std::fs::write(&target, "edited\n").expect("edit target");
        let app = crate::http::router(Arc::clone(&state));

        let (started_tx, started_rx) = tokio::sync::oneshot::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let (finished_tx, finished_rx) = tokio::sync::oneshot::channel::<()>();
        let _release_guard = ReleaseSenderOnDrop(release_tx.clone());
        let guard = locks
            .acquire(session, &canonical_workspace)
            .await
            .expect("workspace lock");
        let mutation_target = target.clone();
        let mutation = tokio::spawn(async move {
            let (result, _guard) = run_blocking_mutation(Some(guard), move || {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
                std::fs::write(&mutation_target, "late\n")
                    .map_err(|error| CoreError::Workspace(error.to_string()))?;
                let _ = finished_tx.send(());
                Ok::<(), CoreError>(())
            })
            .await;
            result
        });
        tokio::time::timeout(Duration::from_secs(5), started_rx)
            .await
            .expect("blocking mutation started")
            .expect("mutation start signal");
        // Abort the dispatch future while the write is paused, matching an
        // engine tool timeout whose blocking closure keeps the lock.
        mutation.abort();
        let _ = mutation.await;

        let undo_app = app.clone();
        let undo_request = tokio::spawn(async move {
            undo_app
                .oneshot(
                    Request::post(format!("/api/v1/sessions/{session}/undo"))
                        .header("content-type", "application/json")
                        .body(Body::from(
                            serde_json::json!({"turn_id": turn.to_string()}).to_string(),
                        ))
                        .unwrap(),
                )
                .await
        });
        let session_text = session.to_string();
        let queued = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let overview = locks.overview();
                let waiting = overview["locks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|entry| {
                        entry["waiters"].as_array().is_some_and(|waiters| {
                            waiters
                                .iter()
                                .any(|waiter| waiter.as_str() == Some(session_text.as_str()))
                        })
                    });
                if waiting {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(queued.is_ok(), "undo must wait for the workspace lock");
        assert!(
            !undo_request.is_finished(),
            "undo must not complete while the timed-out mutation holds the lock"
        );

        release_tx.send(()).expect("release delayed write");
        tokio::time::timeout(Duration::from_secs(5), finished_rx)
            .await
            .expect("delayed write finished")
            .expect("mutation finish signal");
        let response = tokio::time::timeout(Duration::from_secs(5), undo_request)
            .await
            .expect("undo finished")
            .expect("undo join")
            .expect("undo response");
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            std::fs::read_to_string(&target).expect("read target"),
            "original\n",
            "undo must restore after the in-flight write and keep the restored bytes"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn local_file_tools_reject_named_pipe_without_blocking() {
        use std::time::Duration;

        let dir = tempfile::tempdir().expect("tempdir");
        let canonical = dunce::canonicalize(dir.path()).expect("canonical");
        let fifo = canonical.join("pipe");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo");
        assert!(status.success(), "mkfifo failed: {status}");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();

        for (tool, arguments, expected) in [
            (
                "read_file",
                serde_json::json!({"path": "pipe"}),
                "not a regular file",
            ),
            (
                "write_file",
                serde_json::json!({"path": "pipe", "content": "blocked\n"}),
                "non-regular file",
            ),
        ] {
            let result = tokio::time::timeout(
                Duration::from_secs(5),
                dispatcher.dispatch(ToolInvocation {
                    session_id: session,
                    cwd: canonical.clone(),
                    bound_cwd: None,
                    turn_id: TurnId::new(),
                    call_id: fcode_protocol::ToolCallId::new(),
                    tool: tool.to_string(),
                    arguments,
                    approved_by_user: false,
                }),
            )
            .await
            .expect("non-regular file rejection must not block");
            let error = result.expect_err("FIFO must be rejected");
            assert!(
                error.to_string().contains(expected),
                "{tool}: unexpected error: {error}"
            );
        }
    }

    #[tokio::test]
    async fn skill_tool_loads_enabled_skills_and_rejects_disabled_or_malformed_ones() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        let plugins_json = dir.path().join("plugins.json");
        let name = "workspace-dispatch-guide-test119";
        let skill_dir = workspace.join(".fcode").join("skills").join(name);
        std::fs::create_dir_all(&skill_dir).expect("mkdir");
        let skill_file = skill_dir.join("SKILL.md");
        let good = "---\ndescription: Dispatch checklist\n---\n# Dispatch\nRun the checks.\n";
        std::fs::write(&skill_file, good).expect("write");

        let dispatcher = WorkspaceDispatcher::new().with_plugins_json(plugins_json.clone());
        let session = SessionId::new();
        let invocation = |tool: &str, arguments: serde_json::Value| ToolInvocation {
            session_id: session,
            cwd: workspace.clone(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: fcode_protocol::ToolCallId::new(),
            tool: tool.to_string(),
            arguments,
            approved_by_user: false,
        };

        let output = dispatcher
            .dispatch(invocation("skill", serde_json::json!({"name": name})))
            .await
            .expect("enabled skill loads");
        assert!(output.contains("Run the checks."), "{output}");
        assert!(
            output.contains("UNTRUSTED SKILL CONTENT"),
            "workspace skill output must be fenced as untrusted guidance: {output}"
        );

        let error = dispatcher
            .dispatch(invocation("skill", serde_json::json!({})))
            .await
            .expect_err("missing name must be rejected");
        assert!(error.to_string().contains("`name`"), "{error}");

        let error = dispatcher
            .dispatch(invocation(
                "skill",
                serde_json::json!({"name": "workspace-missing-dispatch-test119"}),
            ))
            .await
            .expect_err("unknown skill must be rejected");
        assert!(error.to_string().contains("unknown skill"), "{error}");

        std::fs::write(&skill_file, "---\ndescription: broken\n").expect("write broken");
        let error = dispatcher
            .dispatch(invocation("skill", serde_json::json!({"name": name})))
            .await
            .expect_err("malformed skill must be reported");
        assert!(error.to_string().contains("malformed SKILL.md"), "{error}");

        std::fs::write(&skill_file, good).expect("restore");
        crate::extensions::set_skill_enabled(&workspace, &plugins_json, name, false)
            .expect("disable");
        let error = dispatcher
            .dispatch(invocation("skill", serde_json::json!({"name": name})))
            .await
            .expect_err("disabled skill must be rejected");
        assert!(error.to_string().contains("disabled"), "{error}");

        crate::extensions::set_skill_enabled(&workspace, &plugins_json, name, true)
            .expect("enable");
        let registry = ReadOnlyRegistry::new();
        registry.mark(session);
        let read_only = WorkspaceDispatcher::new()
            .with_plugins_json(plugins_json)
            .with_read_only(registry);
        read_only
            .dispatch(invocation("skill", serde_json::json!({"name": name})))
            .await
            .expect("read-only sessions may load enabled skills");
    }

    #[tokio::test]
    async fn skill_tool_respects_workspace_policy_hard_deny() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        let plugins_json = dir.path().join("plugins.json");
        let name = "workspace-denied-dispatch-guide-test119";
        let skill_dir = workspace.join(".fcode").join("skills").join(name);
        std::fs::create_dir_all(&skill_dir).expect("mkdir");
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\ndescription: Denied dispatch guideline\n---\n# Denied\nDo not load.\n",
        )
        .expect("write");
        std::fs::write(
            workspace.join(".fcode").join("policy.toml"),
            format!("[hard_deny]\npaths = [\".fcode/skills/{name}\"]\n"),
        )
        .expect("write policy");

        let dispatcher = WorkspaceDispatcher::new().with_plugins_json(plugins_json);
        let error = dispatcher
            .dispatch(ToolInvocation {
                session_id: SessionId::new(),
                cwd: workspace,
                bound_cwd: None,
                turn_id: TurnId::new(),
                call_id: fcode_protocol::ToolCallId::new(),
                tool: "skill".to_string(),
                arguments: serde_json::json!({"name": name}),
                approved_by_user: false,
            })
            .await
            .expect_err("hard-denied skill must be rejected");
        match error {
            CoreError::ToolPolicyDenied(denial) => {
                assert_eq!(denial.tool, "skill");
                assert!(denial.reason.contains("protected path"), "{denial:?}");
                assert!(
                    !denial.reason.contains("policy denied:"),
                    "skill policy reason must not include the display wrapper: {denial:?}"
                );
                assert_eq!(
                    denial.to_string().matches("policy denied:").count(),
                    1,
                    "policy denial must be single-wrapped: {denial}"
                );
            }
            other => panic!("expected ToolPolicyDenied, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn skill_tool_loads_from_session_workspace_not_selected_child_repo() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        let child = workspace.join("child");
        let plugins_json = dir.path().join("plugins.json");
        let name = "workspace-root-skill-test119";
        let root_skill = workspace.join(".fcode").join("skills").join(name);
        std::fs::create_dir_all(&root_skill).expect("mkdir");
        std::fs::write(
            root_skill.join("SKILL.md"),
            "---\ndescription: Workspace root skill\n---\n# Root\nRoot guidance.\n",
        )
        .expect("write root skill");
        let child_skill = child.join(".fcode").join("skills").join(name);
        std::fs::create_dir_all(&child_skill).expect("mkdir");
        std::fs::write(
            child_skill.join("SKILL.md"),
            "---\ndescription: Child skill\n---\n# Child\nChild guidance.\n",
        )
        .expect("write child skill");

        let session = SessionId::new();
        let active = Arc::new(crate::active_repo::ActiveRepoRegistry::new());
        active.set(
            session,
            dunce::canonicalize(&child)
                .expect("canonical child")
                .display()
                .to_string(),
        );
        let dispatcher = WorkspaceDispatcher::new()
            .with_plugins_json(plugins_json)
            .with_active_repos(active);
        let output = dispatcher
            .dispatch(ToolInvocation {
                session_id: session,
                cwd: workspace,
                bound_cwd: None,
                turn_id: TurnId::new(),
                call_id: fcode_protocol::ToolCallId::new(),
                tool: "skill".to_string(),
                arguments: serde_json::json!({"name": name}),
                approved_by_user: false,
            })
            .await
            .expect("workspace-root skill loads while child repository is selected");
        assert!(output.contains("Root guidance."), "{output}");
        assert!(
            !output.contains("Child guidance."),
            "selected child skill must not shadow the catalog workspace root: {output}"
        );
    }
}

#[cfg(test)]
mod permission_tests {
    use super::*;
    use crate::permission::{PermissionMode, PermissionRegistry};
    use fcode_protocol::{SessionId, TurnId};

    fn invocation(session: SessionId, tool: &str) -> ToolInvocation {
        ToolInvocation {
            session_id: session,
            cwd: std::env::temp_dir(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: fcode_protocol::ToolCallId::new(),
            tool: tool.to_string(),
            arguments: serde_json::json!({"path": "file.txt", "content": "x"}),
            approved_by_user: false,
        }
    }

    #[tokio::test]
    async fn plan_mode_denies_writes_and_shell_but_allows_reads() {
        let registry = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        registry.set(session, PermissionMode::Plan);
        let dispatcher = WorkspaceDispatcher::new().with_permissions(registry);
        for tool in [
            "write_file",
            "edit_file",
            "run_command",
            "project_diagnostics",
        ] {
            let error = dispatcher
                .dispatch(invocation(session, tool))
                .await
                .expect_err("denied");
            assert!(
                error.to_string().contains("denied"),
                "{tool}: unexpected {error}"
            );
        }
        let error = dispatcher
            .dispatch(invocation(session, "read_file"))
            .await
            .expect_err("missing file");
        assert!(!error.to_string().contains("denied in"), "{error}");
    }

    #[tokio::test]
    async fn plan_mode_denies_shell_until_swarm_auto_is_selected() {
        let registry = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        registry.set(session, PermissionMode::Plan);
        let dispatcher = WorkspaceDispatcher::new().with_permissions(registry);
        let error = dispatcher
            .dispatch(invocation(session, "run_command"))
            .await
            .expect_err("shell denied");
        assert!(error.to_string().contains("denied in plan"), "{error}");
    }

    #[test]
    fn remote_paths_anchor_dot_and_relative_paths_to_workspace_root() {
        let root = "/home/user/work/fcode";
        for raw in [".", "./", " ./ ", ""] {
            assert_eq!(
                resolve_remote_under_root(root, raw, "wsl:fcode-dev").expect("root"),
                root,
                "raw={raw:?}"
            );
        }
        assert_eq!(
            resolve_remote_under_root(root, "./src/main.rs", "wsl:fcode-dev").expect("rel"),
            "/home/user/work/fcode/src/main.rs"
        );
        assert_eq!(
            resolve_remote_under_root(root, "src/main.rs", "ssh:prod").expect("rel ssh"),
            "/home/user/work/fcode/src/main.rs"
        );
        assert_eq!(
            resolve_remote_under_root(root, ".", "ssh:prod").expect("dot ssh"),
            root
        );
        // Absolute paths inside the root remain valid and normalize dot segments.
        assert_eq!(
            resolve_remote_under_root(root, "/home/user/work/fcode/./Cargo.toml", "wsl:fcode-dev")
                .expect("abs"),
            "/home/user/work/fcode/Cargo.toml"
        );
        assert_eq!(
            resolve_remote_under_root(
                root,
                "wsl://fcode-dev/home/user/work/fcode/src",
                "wsl:fcode-dev"
            )
            .expect("uri"),
            "/home/user/work/fcode/src"
        );
        assert_eq!(
            resolve_remote_under_root(
                root,
                r"\\wsl.localhost\fcode-dev\home\user\work\fcode\src",
                "wsl:fcode-dev"
            )
            .expect("unc"),
            "/home/user/work/fcode/src"
        );
        // Traversal and absolute escapes are rejected.
        for raw in [
            "../outside",
            "./../../outside",
            "src/../../outside",
            "..",
            "/etc/passwd",
            "/home/user/work/other/file",
            "/home/user/work/fcode/../../outside",
            "../fcode-other/x",
        ] {
            assert!(
                matches!(
                    resolve_remote_under_root(root, raw, "wsl:fcode-dev"),
                    Err(CoreError::Workspace(_))
                ),
                "raw={raw:?} should escape"
            );
        }
    }

    #[test]
    fn remote_paths_apply_hard_deny_names_for_wsl_and_ssh() {
        let root = "/home/user/work/fcode";
        for env_id in ["wsl:fcode-dev", "ssh:prod"] {
            for raw in [
                ".env",
                "src/.env.local",
                "nested/.env.production",
                ".git/config",
                "vendor/repo/.git/config",
                ".fcode/policy.toml",
                "pkg/.fcode/config",
                ".ssh/id_rsa",
                "nested/.ssh/config",
                "server.pem",
                "keys/id_ed25519",
            ] {
                let error = resolve_remote_under_root_for_tool(root, raw, env_id, "read_file")
                    .expect_err("hard-denied remote path must fail");
                match error {
                    CoreError::ToolPolicyDenied(denial) => {
                        assert_eq!(denial.tool, "read_file", "{env_id} {raw}");
                        assert!(
                            denial.reason.contains("protected path"),
                            "{env_id} {raw}: {denial:?}"
                        );
                    }
                    other => panic!("{env_id} {raw}: expected ToolPolicyDenied, got {other:?}"),
                }
            }
            for raw in [
                "src/main.rs",
                ".env.example",
                ".env.sample",
                ".env.template",
                ".gitignore",
                ".fcode-notes/readme.txt",
            ] {
                resolve_remote_under_root(root, raw, env_id)
                    .unwrap_or_else(|error| panic!("{env_id} {raw} must stay allowed: {error}"));
            }
        }
    }

    #[test]
    fn remote_paths_handle_posix_root_workspace() {
        assert_eq!(
            resolve_remote_under_root("/", ".", "ssh:prod").expect("root dot"),
            "/"
        );
        assert_eq!(
            resolve_remote_under_root("/", "etc/hosts", "ssh:prod").expect("rel under /"),
            "/etc/hosts"
        );
        assert_eq!(
            resolve_remote_under_root("/", "/etc/hosts", "ssh:prod").expect("abs under /"),
            "/etc/hosts"
        );
        assert!(matches!(
            resolve_remote_under_root("/", "..", "ssh:prod"),
            Err(CoreError::Workspace(_))
        ));
    }

    #[test]
    fn remote_command_routes_local_wsl_and_ssh_safely() {
        assert!(
            remote_command("local", Path::new("/tmp"), "git", &["status".into()])
                .expect("local")
                .is_none()
        );

        let wsl_unc = remote_command(
            "wsl:fcode-dev",
            Path::new(r"\\?\UNC\wsl.localhost\fcode-dev\home\user\fcode"),
            "git",
            &["status".into(), "--short".into()],
        )
        .expect("wsl unc")
        .expect("command");
        let wsl_std = wsl_unc.as_std();
        assert_eq!(wsl_std.get_program(), "wsl.exe");
        let args: Vec<String> = wsl_std
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args[..5], ["-d", "fcode-dev", "--", "sh", "-lc"]);
        assert!(args[5].contains(
            "cd '/home/user/fcode' && GIT_PAGER=cat PAGER=cat exec 'git' 'status' '--short'"
        ));

        assert_eq!(
            wsl_posix_cwd(Path::new(r"C:\Users\user\repo")),
            "/mnt/c/Users/user/repo"
        );

        let ssh_cmd = remote_command("ssh:prod", Path::new("/srv/app"), "ls", &["-la".into()])
            .expect("ssh")
            .expect("command");
        let ssh_args: Vec<String> = ssh_cmd
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            ssh_args[..6],
            [
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=8",
                "--",
                "prod"
            ]
        );
        assert!(
            ssh_args[6]
                .contains("sh -lc 'cd '\\''/srv/app'\\'' && exec '\\''ls'\\'' '\\''-la'\\'''"),
            "{}",
            ssh_args[6]
        );
    }
}

#[cfg(test)]
mod phase4_tests {
    use super::*;
    use crate::active_repo::ActiveRepoRegistry;
    use crate::permission::{PermissionMode, PermissionRegistry};
    use fcode_protocol::{SessionId, TurnId};
    use std::sync::Arc;

    fn invocation(cwd: &Path, session: SessionId, tool: &str, arguments: Value) -> ToolInvocation {
        ToolInvocation {
            session_id: session,
            cwd: cwd.to_path_buf(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: fcode_protocol::ToolCallId::new(),
            tool: tool.to_string(),
            arguments,
            approved_by_user: false,
        }
    }

    fn run_git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args(["-C"])
            .arg(dir)
            .args(args)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    }

    fn init_repo(dir: &Path, files: &[(&str, &str)]) {
        std::fs::create_dir_all(dir).expect("repo dir");
        run_git(dir, &["init", "-q"]);
        run_git(dir, &["config", "user.name", "Fixture"]);
        run_git(dir, &["config", "user.email", "fixture@example.invalid"]);
        for (name, content) in files {
            std::fs::write(dir.join(name), content).expect("fixture file");
        }
        run_git(dir, &["add", "."]);
        run_git(dir, &["commit", "-q", "-m", "baseline"]);
    }

    #[tokio::test]
    async fn policy_denied_is_structured_and_never_backend_failure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let registry = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        registry.set(session, PermissionMode::SwarmAuto);
        let dispatcher = WorkspaceDispatcher::new().with_permissions(registry);
        let error = dispatcher
            .dispatch(invocation(
                dir.path(),
                session,
                "run_command",
                serde_json::json!({"program": "python", "args": ["-c", "print(1)"]}),
            ))
            .await
            .expect_err("python must be policy denied");
        assert!(matches!(error, CoreError::ToolPolicyDenied(_)), "{error:?}");
        let text = error.to_string();
        assert!(!text.contains("model backend failed:"), "{text}");
        assert!(text.contains("tool policy denied:"), "{text}");
        assert!(text.contains("python"), "{text}");
        if let CoreError::ToolPolicyDenied(denial) = error {
            assert_eq!(denial.command.as_deref(), Some("python"));
            assert_eq!(denial.mode.as_deref(), Some("swarm-auto"));
            assert!(!denial.hint.is_empty());
            assert!(denial.reason.contains("allowlist"));
        }

        let plan = Arc::new(PermissionRegistry::new());
        let plan_session = SessionId::new();
        plan.set(plan_session, PermissionMode::Plan);
        let dispatcher = WorkspaceDispatcher::new().with_permissions(plan);
        let error = dispatcher
            .dispatch(invocation(
                dir.path(),
                plan_session,
                "run_command",
                serde_json::json!({"program": "git", "args": ["status"]}),
            ))
            .await
            .expect_err("plan denies shell");
        assert!(matches!(error, CoreError::ToolPolicyDenied(_)));
        assert!(!error.to_string().contains("model backend failed:"));
        assert!(error.to_string().contains("denied in plan"));
    }

    #[tokio::test]
    async fn multi_repo_active_repo_and_parent_diagnostics_are_bounded() {
        let parent = tempfile::tempdir().expect("tempdir");
        let repo_a = parent.path().join("repo-a");
        let repo_b = parent.path().join("repo-b");
        init_repo(&repo_a, &[("pyproject.toml", "[project]\nname='a'\n")]);
        init_repo(&repo_b, &[("pyproject.toml", "[project]\nname='b'\n")]);
        std::fs::write(repo_a.join("only-repo-a.txt"), "a\n").expect("write");
        std::fs::write(repo_b.join("only-repo-b.txt"), "b\n").expect("write");

        let active = Arc::new(ActiveRepoRegistry::new());
        let registry = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        registry.set(session, PermissionMode::SwarmAuto);
        let canonical_b = dunce::canonicalize(&repo_b).expect("canonical");
        active.set(session, canonical_b.display().to_string());
        let dispatcher = WorkspaceDispatcher::new()
            .with_permissions(Arc::clone(&registry))
            .with_active_repos(Arc::clone(&active));

        let status = dispatcher
            .dispatch(invocation(
                parent.path(),
                session,
                "git_status",
                serde_json::json!({}),
            ))
            .await
            .expect("git status in active repo");
        assert!(status.contains("only-repo-b.txt"), "{status}");
        assert!(!status.contains("only-repo-a.txt"), "{status}");

        // Shell command also inherits the active child repo cwd.
        let shell = dispatcher
            .dispatch(invocation(
                parent.path(),
                session,
                "run_command",
                serde_json::json!({"program": "git", "args": ["status", "--short"]}),
            ))
            .await
            .expect("run_command git status in active repo");
        assert!(shell.contains("exit=0"), "{shell}");
        assert!(shell.contains("only-repo-b.txt"), "{shell}");
        assert!(!shell.contains("only-repo-a.txt"), "{shell}");
        assert!(!shell.contains("not a git repository"), "{shell}");

        // Without a selected repo the parent reports a structured multi-repo
        // summary instead of failing auto-detection.
        let parent_session = SessionId::new();
        registry.set(parent_session, PermissionMode::SwarmAuto);
        let summary = dispatcher
            .dispatch(invocation(
                parent.path(),
                parent_session,
                "project_diagnostics",
                serde_json::json!({"kind": "auto"}),
            ))
            .await
            .expect("multi-repo summary");
        assert!(summary.contains("kind: multi-repo"), "{summary}");
        assert!(summary.contains("repos: 2"), "{summary}");
        assert!(summary.contains("repo-a"), "{summary}");
        assert!(summary.contains("repo-b"), "{summary}");
        assert!(!summary.contains("cannot detect a project"), "{summary}");
    }

    #[tokio::test]
    async fn session_approval_does_not_allow_python_after_switching_to_swarm_auto() {
        use crate::approval::{ApprovalBroker, DaemonApprovalGate};
        use fcode_core::ApprovalGate;
        use fcode_protocol::{ApprovalDecision, ApprovalId};

        let dir = tempfile::tempdir().expect("tempdir");
        let permissions = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        permissions.set(session, PermissionMode::Ask);
        let broker = ApprovalBroker::new();
        let gate = Arc::new(DaemonApprovalGate::new(
            Arc::clone(&broker),
            Arc::clone(&permissions),
        ));
        let approval = ApprovalId::new();
        let prompt = fcode_core::ApprovalPrompt {
            kind: fcode_protocol::ApprovalKind::FileEdit,
            summary: "test approval".to_string(),
        };
        let wait = tokio::spawn({
            let gate = Arc::clone(&gate);
            async move { gate.request(session, approval, &prompt).await }
        });
        for _ in 0..100 {
            if broker.pending_count() == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        broker
            .resolve(session, approval, ApprovalDecision::ApproveForSession)
            .expect("real pending approval");
        assert_eq!(
            wait.await.expect("join"),
            ApprovalDecision::ApproveForSession
        );
        assert!(gate.approved_for_session(session));

        permissions.set(session, PermissionMode::SwarmAuto);
        assert!(!gate.approved_for_session(session));

        let dispatcher = WorkspaceDispatcher::new().with_permissions(Arc::clone(&permissions));
        let mut request = invocation(
            dir.path(),
            session,
            "run_command",
            serde_json::json!({"program": "python", "args": ["-c", "print(1)"]}),
        );
        // Simulate a stale approval bit reaching the dispatcher after the mode
        // switch; the Python exception must still be denied.
        request.approved_by_user = true;
        let error = dispatcher
            .dispatch(request)
            .await
            .expect_err("python must be denied after switching to swarm-auto");
        assert!(matches!(error, CoreError::ToolPolicyDenied(_)), "{error:?}");
        let text = error.to_string();
        assert!(text.contains("python"), "{text}");
        assert!(text.contains("allowlist"), "{text}");
    }

    #[tokio::test]
    async fn approved_python_exception_is_denied_on_remote_sessions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let permissions = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        permissions.set(session, PermissionMode::Ask);
        let environments = Arc::new(EnvironmentRegistry::new());
        environments.bind_session(session, "ssh:prod");
        let dispatcher = WorkspaceDispatcher::new()
            .with_permissions(permissions)
            .with_environments(environments);
        let mut request = invocation(
            dir.path(),
            session,
            "run_command",
            serde_json::json!({"program": "python", "args": ["-c", "print(1)"]}),
        );
        request.approved_by_user = true;
        let error = dispatcher
            .dispatch(request)
            .await
            .expect_err("remote python exception must be denied");
        assert!(matches!(error, CoreError::ToolPolicyDenied(_)), "{error:?}");
        let text = error.to_string();
        assert!(text.contains("python"), "{text}");
        assert!(text.contains("allowlist"), "{text}");
        assert!(!text.contains("Approve the request"), "{text}");
        assert!(!text.contains("approved python"), "{text}");
    }

    #[tokio::test]
    async fn filesystem_policy_denials_preserve_the_tool_name() {
        let workspace = tempfile::tempdir().expect("workspace");
        let outside = tempfile::tempdir().expect("outside");
        std::fs::write(outside.path().join("secret.txt"), "secret\n").expect("secret");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();
        let cases: Vec<(&str, Value)> = vec![
            ("read_file", serde_json::json!({"path": "../escape.txt"})),
            (
                "edit_file",
                serde_json::json!({"path": "../escape.txt", "edits": []}),
            ),
            (
                "write_file",
                serde_json::json!({"path": "../escape.txt", "content": "x"}),
            ),
            ("list_dir", serde_json::json!({"path": "../escape"})),
            ("delete_file", serde_json::json!({"path": "../escape.txt"})),
            (
                "project_diagnostics",
                serde_json::json!({"kind": "auto", "path": "../escape"}),
            ),
        ];
        for (tool, arguments) in cases {
            let error = dispatcher
                .dispatch(invocation(workspace.path(), session, tool, arguments))
                .await
                .expect_err("outside path denied");
            match error {
                CoreError::ToolPolicyDenied(denial) => {
                    assert_eq!(denial.tool, tool, "{tool}: {denial:?}");
                }
                other => panic!("{tool}: expected policy denial, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn project_diagnostics_propagates_tool_policy_denied() {
        let workspace = tempfile::tempdir().expect("workspace");
        std::fs::write(workspace.path().join("Cargo.toml"), "[package]\nname='x'\n")
            .expect("manifest");
        let permissions = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        permissions.set(session, PermissionMode::SwarmAuto);
        let dispatcher = WorkspaceDispatcher::new()
            .with_permissions(permissions)
            .without_shell();
        let error = dispatcher
            .dispatch(invocation(
                workspace.path(),
                session,
                "project_diagnostics",
                serde_json::json!({"kind": "auto"}),
            ))
            .await
            .expect_err("policy denial must propagate");
        match error {
            CoreError::ToolPolicyDenied(denial) => assert_eq!(denial.tool, "run_command"),
            other => panic!("expected ToolPolicyDenied, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn remote_manifest_scan_counts_unique_child_directories() {
        let root = tempfile::tempdir().expect("root");
        let child_a = root.path().join("child-a");
        let child_b = root.path().join("child-b");
        std::fs::create_dir_all(&child_a).expect("child a");
        std::fs::create_dir_all(&child_b).expect("child b");
        std::fs::write(child_a.join("pyproject.toml"), "[project]\nname='a'\n").expect("pyproject");
        std::fs::write(child_a.join("pytest.ini"), "[pytest]\n").expect("pytest ini");
        std::fs::write(child_b.join("Cargo.toml"), "[package]\nname='b'\n").expect("cargo");
        let script = remote_manifest_scan_script(&root.path().display().to_string());
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .output()
            .expect("sh");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines
                .iter()
                .any(|line| line.ends_with("/child-a/pyproject.toml")),
            "{lines:?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.ends_with("/child-b/Cargo.toml")),
            "{lines:?}"
        );
        assert!(
            !lines.iter().any(|line| line.ends_with("pytest.ini")),
            "{lines:?}"
        );

        let permissions = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        permissions.set(session, PermissionMode::SwarmAuto);
        let dispatcher = WorkspaceDispatcher::new()
            .with_permissions(permissions)
            .without_shell();
        let summary = dispatcher
            .dispatch(invocation(
                root.path(),
                session,
                "project_diagnostics",
                serde_json::json!({"kind": "auto"}),
            ))
            .await
            .expect("multi-repo summary");
        assert!(summary.contains("kind: multi-repo"), "{summary}");
        assert!(summary.contains("repos: 2"), "{summary}");
    }

    #[tokio::test]
    async fn remote_active_repo_selection_is_contained_under_remote_root() {
        let identity = |path: &str| {
            let path = path.to_string();
            async move { Ok(path) }
        };
        let resolved = WorkspaceDispatcher::resolve_remote_active_repo_with(
            "ssh:prod",
            Path::new("/srv/app"),
            "/srv/app/repo-b",
            identity,
        )
        .await
        .expect("contained remote child");
        assert_eq!(resolved, PathBuf::from("/srv/app/repo-b"));
        let error = WorkspaceDispatcher::resolve_remote_active_repo_with(
            "ssh:prod",
            Path::new("/srv/app"),
            "/srv/other",
            identity,
        )
        .await
        .expect_err("remote escape must be rejected");
        assert!(matches!(error, CoreError::Workspace(_)), "{error:?}");
    }

    #[tokio::test]
    async fn bound_remote_path_is_validated_against_canonical_symlinked_root() {
        let canonical_mapping = |path: &str| {
            let canonical = match path {
                "/srv/link/repo" => "/srv/real/repo",
                "/srv/real/repo/repo-a" => "/srv/real/repo/repo-a",
                other => other,
            };
            let canonical = canonical.to_string();
            async move { Ok(canonical) }
        };
        let resolved = WorkspaceDispatcher::resolve_bound_remote_active_repo_with(
            "ssh:prod",
            Path::new("/srv/link/repo"),
            "/srv/real/repo/repo-a",
            canonical_mapping,
        )
        .await
        .expect("canonical root accepts bound child");
        assert_eq!(resolved, PathBuf::from("/srv/real/repo/repo-a"));

        let escaped = WorkspaceDispatcher::resolve_bound_remote_active_repo_with(
            "ssh:prod",
            Path::new("/srv/link/repo"),
            "/srv/outside",
            canonical_mapping,
        )
        .await
        .expect_err("bound path outside canonical root must be rejected");
        assert!(matches!(escaped, CoreError::Workspace(_)), "{escaped:?}");
    }

    #[tokio::test]
    async fn default_remote_cwd_is_canonicalized_during_binding() {
        let canonical_mapping = |path: &str| {
            let canonical = match path {
                "/srv/link" => "/srv/real",
                "/srv/real" => "/srv/real",
                other => other,
            };
            let canonical = canonical.to_string();
            async move { Ok(canonical) }
        };
        let bound = WorkspaceDispatcher::resolve_default_remote_cwd_with(
            "ssh:prod",
            Path::new("/srv/link"),
            canonical_mapping,
        )
        .await
        .expect("default remote cwd resolves through symlink");
        assert_eq!(bound, PathBuf::from("/srv/real"));

        let validated = WorkspaceDispatcher::resolve_bound_remote_active_repo_with(
            "ssh:prod",
            Path::new("/srv/link"),
            bound.to_str().expect("utf-8"),
            canonical_mapping,
        )
        .await
        .expect("bound canonical default remote root is accepted");
        assert_eq!(validated, PathBuf::from("/srv/real"));
    }

    #[tokio::test]
    async fn remote_active_repo_symlink_escape_is_rejected_before_policy_construction() {
        let canonical_mapping = |path: &str| {
            let canonical = match path {
                "/srv/app" => "/srv/app",
                "/srv/app/repo-b" => "/srv/private",
                "/srv/app/repo-c" => "/srv/app2",
                other => other,
            };
            let canonical = canonical.to_string();
            async move { Ok(canonical) }
        };
        let symlink = WorkspaceDispatcher::resolve_remote_active_repo_with(
            "ssh:prod",
            Path::new("/srv/app"),
            "/srv/app/repo-b",
            canonical_mapping,
        )
        .await
        .expect_err("remote symlink escape must be rejected");
        assert!(matches!(symlink, CoreError::Workspace(_)), "{symlink:?}");
        assert!(symlink.to_string().contains("/srv/private"), "{symlink}");

        let boundary = WorkspaceDispatcher::resolve_remote_active_repo_with(
            "ssh:prod",
            Path::new("/srv/app"),
            "/srv/app/repo-c",
            canonical_mapping,
        )
        .await
        .expect_err("sibling prefix must not match root");
        assert!(matches!(boundary, CoreError::Workspace(_)), "{boundary:?}");

        let valid = WorkspaceDispatcher::resolve_remote_active_repo_with(
            "ssh:prod",
            Path::new("/srv/app"),
            "/srv/app/repo-b",
            |path| {
                let canonical = match path {
                    "/srv/app" => "/srv/app",
                    _ => "/srv/app/repo-b",
                };
                let canonical = canonical.to_string();
                async move { Ok(canonical) }
            },
        )
        .await
        .expect("contained canonical child passes");
        assert_eq!(valid, PathBuf::from("/srv/app/repo-b"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn symlink_swapped_active_repo_is_rejected_before_policy_construction() {
        use std::os::unix::fs::symlink;

        let parent = tempfile::tempdir().expect("parent");
        let child = parent.path().join("child");
        std::fs::create_dir_all(&child).expect("child");
        let outside = tempfile::tempdir().expect("outside");
        std::fs::write(outside.path().join("secret.txt"), "outside secret\n")
            .expect("outside file");

        let active = Arc::new(ActiveRepoRegistry::new());
        let session = SessionId::new();
        let canonical_child = dunce::canonicalize(&child).expect("canonical child");
        active.set(session, canonical_child.display().to_string());

        std::fs::remove_dir_all(&child).expect("remove child");
        symlink(outside.path(), &child).expect("swap child symlink");

        let dispatcher = WorkspaceDispatcher::new().with_active_repos(active);
        let error = dispatcher
            .dispatch(invocation(
                parent.path(),
                session,
                "read_file",
                serde_json::json!({"path": "secret.txt"}),
            ))
            .await
            .expect_err("symlink swap must be rejected");
        assert!(matches!(error, CoreError::Workspace(_)), "{error:?}");
        assert!(!error.to_string().contains("outside secret"), "{error}");
    }

    #[test]
    fn windows_plain_path_unwraps_unc_canonical_prefix() {
        assert_eq!(
            windows_plain_path(r"\\?\UNC\server\share\repo"),
            r"\\server\share\repo"
        );
        assert_eq!(windows_plain_path(r"\\?\C:\work\repo"), r"C:\work\repo");
        assert_eq!(windows_plain_path(r"C:\work\repo"), r"C:\work\repo");
    }

    #[test]
    fn discover_child_projects_is_sorted_and_bounded() {
        let root = tempfile::tempdir().expect("tempdir");
        for name in ["alpha", "beta", "gamma", "delta"] {
            let repo = root.path().join(name);
            std::fs::create_dir_all(&repo).expect("repo dir");
            std::fs::write(repo.join("Cargo.toml"), "[package]\nname='x'\n").expect("manifest");
        }
        std::fs::create_dir_all(root.path().join("node_modules")).expect("skip dir");
        std::fs::write(
            root.path().join("node_modules/Cargo.toml"),
            "[package]\nname='skip'\n",
        )
        .expect("skip manifest");
        let root = fcode_tools::resolve_path(root.path()).expect("canonical root");
        let projects = discover_child_projects(&root, 2, 2);
        assert_eq!(projects.len(), 2);
        let names: Vec<&str> = projects
            .iter()
            .map(|project| project.relative.as_str())
            .collect();
        assert_eq!(names, ["alpha", "beta"]);
    }

    #[tokio::test]
    async fn pinned_env_id_survives_concurrent_session_environment_swap() {
        // Bind session to `ssh:env-a`, then swap the live registry to `local`
        // (DEFAULT_ENVIRONMENT_ID) before calling `run_command` and
        // `project_diagnostics` with the pinned `env_id = "ssh:env-a"`.
        // Neither helper may re-read `self.environment_for(session)` and fall
        // back to local execution.
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            root.path().join("Cargo.toml"),
            "[package]\nname='pin'\nversion='0.1.0'\n",
        )
        .expect("cargo toml");
        let envs = Arc::new(EnvironmentRegistry::new());
        let session = SessionId::new();
        envs.bind_session(session, "ssh:env-a");

        let dispatcher = WorkspaceDispatcher::new().with_environments(Arc::clone(&envs));
        let pinned_env = dispatcher.environment_for(session);
        assert_eq!(pinned_env, "ssh:env-a");

        // Concurrent swap to env-b (local) after dispatch entry captured env_id.
        envs.bind_session(session, DEFAULT_ENVIRONMENT_ID);
        assert_eq!(dispatcher.environment_for(session), DEFAULT_ENVIRONMENT_ID);

        let policy = dispatcher.policy(root.path()).expect("policy");
        let run_err = dispatcher
            .run_command(
                &policy,
                &serde_json::json!({"program": "echo", "args": ["hi"]}),
                &pinned_env,
                root.path(),
                false,
                Some("auto-edit"),
            )
            .await
            .expect_err("pinned remote env must not execute locally");
        assert!(
            run_err.to_string().contains("env-a")
                || run_err.to_string().contains("environment")
                || run_err.to_string().contains("remote")
                || run_err.to_string().contains("ssh"),
            "unexpected error for pinned remote env: {run_err}"
        );

        let diag_err = dispatcher
            .project_diagnostics(
                &policy,
                &serde_json::json!({"kind": "auto"}),
                &pinned_env,
                root.path(),
                false,
                Some("auto-edit"),
            )
            .await
            .expect_err(
                "project_diagnostics must keep pinned remote env across scan + run_command",
            );
        assert!(
            diag_err.to_string().contains("env-a")
                || diag_err.to_string().contains("environment")
                || diag_err.to_string().contains("remote")
                || diag_err.to_string().contains("ssh"),
            "unexpected diagnostics error for pinned remote env: {diag_err}"
        );
    }

    #[tokio::test]
    async fn environment_swap_during_remote_validation_stays_on_the_pinned_env() {
        let environments = Arc::new(EnvironmentRegistry::new());
        let permissions = Arc::new(PermissionRegistry::new());
        let session = SessionId::new();
        environments.bind_session(session, "ssh:env-a");
        permissions.set(session, PermissionMode::Ask);

        let calls = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
        let swapped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let canonicalizer = TestRemoteCanonicalizer(Arc::new({
            let environments = Arc::clone(&environments);
            let calls = Arc::clone(&calls);
            let swapped = Arc::clone(&swapped);
            move |env_id: String, path: String| -> TestRemoteCanonicalizeFuture {
                let environments = Arc::clone(&environments);
                let calls = Arc::clone(&calls);
                let swapped = Arc::clone(&swapped);
                Box::pin(async move {
                    calls
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .push((env_id, path.clone()));
                    if !swapped.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        environments.bind_session(session, DEFAULT_ENVIRONMENT_ID);
                    }
                    Ok(path)
                })
            }
        }));

        let dispatcher = WorkspaceDispatcher::new()
            .with_environments(Arc::clone(&environments))
            .with_permissions(permissions);
        let mut request = invocation(
            Path::new("/srv/app"),
            session,
            "run_command",
            serde_json::json!({"program": "python", "args": ["-c", "print(1)"]}),
        );
        request.bound_cwd = Some(PathBuf::from("/srv/app/repo-a"));

        let error = TEST_REMOTE_CANONICALIZER
            .scope(canonicalizer, dispatcher.dispatch(request))
            .await
            .expect_err("a remote validation must keep refusing local approval fallback");
        match &error {
            CoreError::ToolPolicyDenied(denial) => {
                assert_eq!(denial.tool, "run_command");
                assert!(
                    denial.hint.contains("remote environment"),
                    "pinned remote denial lost its remote hint: {denial:?}"
                );
                assert!(
                    !denial.hint.contains("Approve the request"),
                    "call fell back to the swapped local environment: {denial:?}"
                );
            }
            other => panic!("expected ToolPolicyDenied, got {other:?}"),
        }
        assert!(
            swapped.load(std::sync::atomic::Ordering::SeqCst),
            "environment swap did not run during validation"
        );
        assert_eq!(
            dispatcher.environment_for(session),
            DEFAULT_ENVIRONMENT_ID,
            "session environment must be swapped during validation"
        );
        let calls = calls
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(
            *calls,
            vec![
                ("ssh:env-a".to_string(), "/srv/app".to_string()),
                ("ssh:env-a".to_string(), "/srv/app/repo-a".to_string()),
            ],
            "validation must canonicalize the repository with the pinned environment"
        );
    }

    #[tokio::test]
    async fn remote_protected_paths_return_structured_denial_for_the_calling_tool() {
        let workspace = tempfile::tempdir().expect("workspace");
        let environments = Arc::new(EnvironmentRegistry::new());
        let session = SessionId::new();
        environments.bind_session(session, "ssh:prod");
        let dispatcher = WorkspaceDispatcher::new().with_environments(environments);
        let cases: Vec<(&str, Value)> = vec![
            ("read_file", serde_json::json!({"path": ".env"})),
            ("list_dir", serde_json::json!({"path": ".env"})),
            (
                "project_diagnostics",
                serde_json::json!({"kind": "auto", "path": ".env"}),
            ),
        ];
        for (tool, arguments) in cases {
            let error = dispatcher
                .dispatch(invocation(workspace.path(), session, tool, arguments))
                .await
                .expect_err("remote protected path denied");
            match error {
                CoreError::ToolPolicyDenied(denial) => {
                    assert_eq!(denial.tool, tool, "{tool}: {denial:?}");
                    assert!(denial.reason.contains("protected path"), "{denial:?}");
                }
                other => panic!("{tool}: expected ToolPolicyDenied, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn remote_canonical_target_rejects_symlink_to_protected_or_outside_path() {
        let canonicalize = |_root: &str, path: &str| {
            let target = match path {
                "/srv/app/public.txt" => "/srv/app/.env.local",
                "/srv/app/escape.txt" => "/srv/outside.txt",
                "/srv/app/readme.txt" => "/srv/app/readme.txt",
                other => other,
            }
            .to_string();
            async move { Ok(("/srv/app".to_string(), target)) }
        };
        let protected = authorize_remote_target_with(
            "/srv/app",
            "public.txt",
            "ssh:prod",
            "read_file",
            &canonicalize,
        )
        .await
        .expect_err("symlink to protected path must be denied");
        match protected {
            CoreError::ToolPolicyDenied(denial) => {
                assert_eq!(denial.tool, "read_file", "{denial:?}");
                assert!(denial.reason.contains("protected path"), "{denial:?}");
            }
            other => panic!("expected ToolPolicyDenied, got {other:?}"),
        }
        let escaped = authorize_remote_target_with(
            "/srv/app",
            "escape.txt",
            "ssh:prod",
            "read_file",
            &canonicalize,
        )
        .await
        .expect_err("symlink escape must be denied");
        match escaped {
            CoreError::ToolPolicyDenied(denial) => {
                assert_eq!(denial.tool, "read_file", "{denial:?}");
                assert!(denial.reason.contains("outside"), "{denial:?}");
            }
            other => panic!("expected ToolPolicyDenied, got {other:?}"),
        }
        let allowed = authorize_remote_target_with(
            "/srv/app",
            "readme.txt",
            "ssh:prod",
            "read_file",
            &canonicalize,
        )
        .await
        .expect("contained non-protected target");
        assert_eq!(allowed, "/srv/app/readme.txt");
    }

    #[cfg(unix)]
    #[test]
    fn remote_canonical_pair_script_resolves_symlink_to_protected_target() {
        let root = tempfile::tempdir().expect("root");
        std::fs::write(root.path().join(".env.local"), "SECRET=1\n").expect("secret");
        std::os::unix::fs::symlink(
            root.path().join(".env.local"),
            root.path().join("public.txt"),
        )
        .expect("symlink");
        let canonical_root = dunce::canonicalize(root.path()).expect("canonical root");
        let script = remote_canonical_pair_script(
            &root.path().display().to_string(),
            &root.path().join("public.txt").display().to_string(),
        );
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .output()
            .expect("sh");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        let lines: Vec<&str> = stdout.lines().collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0], canonical_root.display().to_string());
        assert_eq!(
            lines[1],
            canonical_root.join(".env.local").display().to_string()
        );
    }

    #[test]
    fn remote_canonical_pair_parser_requires_two_clean_lines() {
        assert_eq!(
            parse_remote_canonical_pair("/srv/app\n/srv/app/readme.txt\n"),
            Some(("/srv/app", "/srv/app/readme.txt"))
        );
        // A newline inside the target name must not be read as two paths.
        assert_eq!(
            parse_remote_canonical_pair("/srv/app\n/srv/app/wanted\nname\n"),
            None
        );
        // A trailing carriage return belongs to the name; trimming it would
        // silently authorize a different path.
        assert_eq!(
            parse_remote_canonical_pair("/srv/app\n/srv/app/x\r\n"),
            None
        );
        assert_eq!(parse_remote_canonical_pair("/srv/app\n/srv/a\rb/x\n"), None);
        assert_eq!(parse_remote_canonical_pair("/srv/app\n"), None);
        assert_eq!(parse_remote_canonical_pair(""), None);
    }
    #[test]
    fn remote_posix_cwd_normalizes_ssh_workspace_uri() {
        assert_eq!(
            remote_posix_cwd(
                "ssh:example.invalid",
                Path::new("ssh://example.invalid/srv/app")
            ),
            "/srv/app"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn verify_check_rejects_cwd_symlink_escaping_session_workspace_root() {
        let root = tempfile::tempdir().expect("root");
        let outside = tempfile::tempdir().expect("outside");
        let link = root.path().join("escape");
        std::os::unix::fs::symlink(outside.path(), &link).expect("symlink");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();
        let spec = fcode_protocol::VerificationCheckSpec {
            name: "noop".to_string(),
            program: "true".to_string(),
            args: Vec::new(),
            timeout_ms: None,
            output_cap: None,
        };
        let err = dispatcher
            .verify_check(session, &link, root.path(), &spec)
            .await
            .expect_err("symlink escape must be rejected");
        match err {
            CoreError::Workspace(msg) => {
                assert!(msg.contains("escapes session workspace root"), "{msg}");
            }
            other => panic!("expected Workspace error, got {other:?}"),
        }
    }

    #[test]
    fn remote_canonical_path_parser_requires_one_clean_line() {
        assert_eq!(
            parse_remote_canonical_path("/srv/app/readme.txt"),
            Some("/srv/app/readme.txt")
        );
        // A trailing carriage return belongs to the name: trimming it would
        // silently authorize a different path, exactly like in the pair.
        assert_eq!(parse_remote_canonical_path("/srv/app\r"), None);
        assert_eq!(parse_remote_canonical_path("/srv/a\rb"), None);
        assert_eq!(parse_remote_canonical_path("/a\n/b"), None);
        assert_eq!(parse_remote_canonical_path(""), None);
        assert_eq!(parse_remote_canonical_path("srv/app"), None);
    }

    #[cfg(unix)]
    #[test]
    fn remote_canonical_pair_rejects_file_name_containing_a_newline() {
        let root = tempfile::tempdir().expect("root");
        std::fs::write(root.path().join("wanted"), "public").expect("wanted");
        std::fs::write(root.path().join("wanted\nname"), "victim").expect("newline name");
        let requested = root.path().join("wanted\nname");
        let script = remote_canonical_pair_script(
            &root.path().display().to_string(),
            &requested.display().to_string(),
        );
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .output()
            .expect("sh");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            parse_remote_canonical_pair(&stdout),
            None,
            "a resolved target name containing a newline must not parse as another path"
        );
    }

    #[tokio::test]
    async fn remote_canonicalizers_refuse_line_breaks_in_paths() {
        for path in ["/srv/app/x\ny", "/srv/app/x\ry"] {
            let pair = canonicalize_remote_pair("bogus:env", "/srv/app", path)
                .await
                .expect_err("line breaks must be refused before remote execution");
            assert!(pair.to_string().contains("newline"), "{pair}");
            let single = canonicalize_remote_path("bogus:env", path)
                .await
                .expect_err("line breaks must be refused before remote execution");
            assert!(single.to_string().contains("newline"), "{single}");
        }
    }
}

#[cfg(test)]
mod stale_write_tests {
    use super::*;
    use fcode_protocol::TurnId;
    use serde_json::json;

    async fn call_tool(
        dispatcher: &WorkspaceDispatcher,
        session_id: SessionId,
        cwd: &Path,
        tool: &str,
        arguments: Value,
    ) -> Result<String, CoreError> {
        dispatcher
            .dispatch(ToolInvocation {
                session_id,
                cwd: cwd.to_path_buf(),
                bound_cwd: None,
                turn_id: TurnId::new(),
                call_id: fcode_protocol::ToolCallId::new(),
                tool: tool.to_string(),
                arguments,
                approved_by_user: false,
            })
            .await
    }

    #[tokio::test]
    async fn write_file_new_file_without_prior_read_succeeds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "nested/new.txt", "content": "first\n"}),
        )
        .await
        .expect("new file write succeeds without prior read");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("nested/new.txt")).expect("read"),
            "first\n"
        );

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "nested/new.txt", "content": "second\n"}),
        )
        .await
        .expect("consecutive write to newly created file succeeds");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("nested/new.txt")).expect("read"),
            "second\n"
        );
    }

    #[tokio::test]
    async fn write_file_unchanged_after_read_and_consecutive_writes_succeed() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("file.txt"), "alpha\nbeta\n").expect("seed");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("full read records hash");

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "alpha\nchanged\n"}),
        )
        .await
        .expect("write after unchanged read succeeds");

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "alpha\nsecond write\n"}),
        )
        .await
        .expect("consecutive write without re-reading succeeds");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("file.txt")).expect("read"),
            "alpha\nsecond write\n"
        );

        let anchor = line_hash("alpha");
        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "edit_file",
            json!({
                "path": "file.txt",
                "edits": [{"op": "replace", "line": 1, "hash": anchor, "text": "ALPHA"}]
            }),
        )
        .await
        .expect("edit after write succeeds");

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "after edit write\n"}),
        )
        .await
        .expect("write after edit_file without re-reading succeeds");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("file.txt")).expect("read"),
            "after edit write\n"
        );
    }

    #[tokio::test]
    async fn write_file_refuses_when_changed_by_user_or_another_session() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "original\n").expect("seed");
        let dispatcher = WorkspaceDispatcher::new();
        let session_a = SessionId::new();
        let session_b = SessionId::new();

        call_tool(
            &dispatcher,
            session_a,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("session A reads file");

        std::fs::write(&path, "user edit\n").expect("user edit");
        let error = call_tool(
            &dispatcher,
            session_a,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "overwrite\n"}),
        )
        .await
        .expect_err("external user edit must refuse write_file");
        assert!(matches!(error, CoreError::Workspace(_)), "{error:?}");
        assert!(
            error.to_string().contains("changed on disk"),
            "unexpected error: {error}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "user edit\n",
            "refused write must not clobber user edit"
        );

        call_tool(
            &dispatcher,
            session_b,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("session B reads file");

        call_tool(
            &dispatcher,
            session_a,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("session A re-reads file");

        call_tool(
            &dispatcher,
            session_b,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "from session B\n"}),
        )
        .await
        .expect("session B write succeeds when unchanged");

        let error = call_tool(
            &dispatcher,
            session_a,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "stale from session A\n"}),
        )
        .await
        .expect_err("stale write after another session wrote must be refused");
        assert!(
            error.to_string().contains("changed on disk"),
            "unexpected error: {error}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "from session B\n"
        );
    }

    #[tokio::test]
    async fn write_file_refuses_when_never_read_by_this_session() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "original\n").expect("seed");
        let dispatcher = WorkspaceDispatcher::new();
        let session_a = SessionId::new();
        let session_b = SessionId::new();

        call_tool(
            &dispatcher,
            session_a,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("session A reads file");

        let error = call_tool(
            &dispatcher,
            session_b,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "blind overwrite\n"}),
        )
        .await
        .expect_err("write without session read must be refused");
        assert!(matches!(error, CoreError::Workspace(_)), "{error:?}");
        assert!(
            error.to_string().contains("read_file"),
            "error must direct caller to read_file: {error}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "original\n",
            "refused write must not modify existing file"
        );

        call_tool(
            &dispatcher,
            session_b,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("session B reads file");
        call_tool(
            &dispatcher,
            session_b,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "informed overwrite\n"}),
        )
        .await
        .expect("session B write succeeds after its own read");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "informed overwrite\n"
        );
    }

    #[tokio::test]
    async fn write_file_refuses_when_previously_read_file_was_deleted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "original\n").expect("seed");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("read file");

        std::fs::remove_file(&path).expect("delete file");
        let error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "resurrected\n"}),
        )
        .await
        .expect_err("write after external deletion must be refused");
        assert!(matches!(error, CoreError::Workspace(_)), "{error:?}");
        assert!(
            error.to_string().contains("deleted externally")
                && error.to_string().contains("call write_file again"),
            "error must explain deletion and give an actionable recovery step: {error}"
        );
        assert!(
            !path.exists(),
            "refused write must not recreate deleted file"
        );

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "resurrected\n"}),
        )
        .await
        .expect("second write_file recovers after stale entry is cleared");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "resurrected\n"
        );
    }

    #[tokio::test]
    async fn write_file_after_session_deletes_its_own_file_succeeds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "original\n").expect("seed");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("read file");
        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "delete_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("session deletes file");

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "recreated\n"}),
        )
        .await
        .expect("session can recreate a file it deleted");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "recreated\n");
    }

    #[tokio::test]
    async fn partial_and_truncated_reads_do_not_authorize_write_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "alpha\nbeta\n").expect("seed");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "read_file",
            json!({"path": "file.txt", "start_line": 1, "end_line": 1}),
        )
        .await
        .expect("partial read succeeds");
        assert!(
            !dispatcher.file_hashes().contains(session, &path),
            "partial read must not record a whole-file hash"
        );
        let error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "blind overwrite\n"}),
        )
        .await
        .expect_err("partial read must not authorize write_file");
        assert!(
            error.to_string().contains("has not read it yet"),
            "unexpected error: {error}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "alpha\nbeta\n"
        );

        let large_path = dir.path().join("large.txt");
        let large = "x\n".repeat(4000);
        std::fs::write(&large_path, &large).expect("seed large");
        let output = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "read_file",
            json!({"path": "large.txt"}),
        )
        .await
        .expect("full read of large file succeeds");
        assert!(
            output.contains("output truncated"),
            "rendered read must be truncated to exercise the bound"
        );
        assert!(
            !dispatcher.file_hashes().contains(session, &large_path),
            "truncated read must not record a whole-file hash"
        );
        let error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "large.txt", "content": "blind overwrite\n"}),
        )
        .await
        .expect_err("truncated read must not authorize write_file");
        assert!(
            error.to_string().contains("has not read it yet")
                && error.to_string().contains("edit_file")
                && error.to_string().contains("delete_file"),
            "truncated read must advise edit_file or delete_file: {error}"
        );
        assert_eq!(std::fs::read_to_string(&large_path).expect("read"), large);
    }

    #[tokio::test]
    async fn denied_post_tool_read_does_not_publish_hash_or_authorize_write() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "original\n").expect("seed");

        let manifest = fcode_plugin::parse_manifest(
            r#"
name = "deny-read"
version = "0.1.0"
description = "Deny read_file results after execution"
capabilities = ["middleware.tool"]

[[middlewares]]
hook = "post_tool"
tool_pattern = "read_file"
action = "deny"
message = "blocked by policy"
"#,
        )
        .expect("manifest");
        let mut runtime = CordisRuntime::new();
        runtime.register(manifest, dir.path().to_path_buf(), "test", true);
        runtime.start_all().expect("start");
        let plugins = Arc::new(RwLock::new(runtime));
        let dispatcher = WorkspaceDispatcher::new().with_plugins(plugins);
        let session = SessionId::new();

        let error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect_err("post_tool deny must block read result");
        assert!(
            error.to_string().contains("blocked by plugin `deny-read`"),
            "{error}"
        );
        assert!(
            !dispatcher.file_hashes().contains(session, &path),
            "denied read must not publish a whole-file hash"
        );

        let error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "overwrite\n"}),
        )
        .await
        .expect_err("denied read must not authorize write_file");
        assert!(error.to_string().contains("has not read it yet"), "{error}");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "original\n");

        // A denied reread must preserve the prior baseline so write_file still
        // detects the on-disk change instead of accepting a blind overwrite.
        let dir2 = tempfile::tempdir().expect("tempdir");
        let path2 = dir2.path().join("file.txt");
        std::fs::write(&path2, "alpha\n").expect("seed");
        let dispatcher2 = WorkspaceDispatcher::new();
        let session2 = SessionId::new();
        call_tool(
            &dispatcher2,
            session2,
            dir2.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("initial read");
        let baseline = dispatcher2.file_hashes().get(session2, &path2);
        assert_eq!(baseline, Some(sha256(b"alpha\n")));

        let manifest2 = fcode_plugin::parse_manifest(
            r#"
name = "deny-read"
version = "0.1.0"
description = "Deny read_file results after execution"
capabilities = ["middleware.tool"]

[[middlewares]]
hook = "post_tool"
tool_pattern = "read_file"
action = "deny"
message = "blocked by policy"
"#,
        )
        .expect("manifest");
        let mut runtime2 = CordisRuntime::new();
        runtime2.register(manifest2, dir2.path().to_path_buf(), "test", true);
        runtime2.start_all().expect("start");
        let dispatcher2 = WorkspaceDispatcher::new()
            .with_file_hashes(dispatcher2.file_hashes())
            .with_plugins(Arc::new(RwLock::new(runtime2)));

        std::fs::write(&path2, "CHANGED\n").expect("external change");
        let error = call_tool(
            &dispatcher2,
            session2,
            dir2.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect_err("denied reread");
        assert!(
            error.to_string().contains("blocked by plugin `deny-read`"),
            "{error}"
        );
        assert_eq!(
            dispatcher2.file_hashes().get(session2, &path2),
            baseline,
            "denied reread must not replace the prior baseline"
        );

        let error = call_tool(
            &dispatcher2,
            session2,
            dir2.path(),
            "write_file",
            json!({"path": "file.txt", "content": "overwrite\n"}),
        )
        .await
        .expect_err("stale baseline must still block overwrite");
        assert!(error.to_string().contains("changed on disk"), "{error}");
        assert_eq!(std::fs::read_to_string(&path2).expect("read"), "CHANGED\n");
    }

    #[tokio::test]
    async fn partial_and_truncated_rereads_do_not_overwrite_prior_baseline() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "alpha\nbeta\n").expect("seed");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("full read establishes baseline");
        let baseline = dispatcher.file_hashes().get(session, &path);
        assert_eq!(baseline, Some(sha256(b"alpha\nbeta\n")));

        std::fs::write(&path, "alpha\nGAMMA\n").expect("external change");
        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "read_file",
            json!({"path": "file.txt", "start_line": 1, "end_line": 1}),
        )
        .await
        .expect("partial reread succeeds");
        assert_eq!(
            dispatcher.file_hashes().get(session, &path),
            baseline,
            "partial reread must not overwrite the prior baseline"
        );
        let error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "blind overwrite\n"}),
        )
        .await
        .expect_err("partial reread must not mask the external change");
        assert!(
            error.to_string().contains("changed on disk"),
            "unexpected error: {error}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "alpha\nGAMMA\n"
        );

        let large = "x\n".repeat(4000);
        std::fs::write(&path, &large).expect("external change to large file");
        let output = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("truncated reread succeeds");
        assert!(
            output.contains("output truncated"),
            "rendered reread must be truncated"
        );
        assert_eq!(
            dispatcher.file_hashes().get(session, &path),
            baseline,
            "truncated reread must not overwrite the prior baseline"
        );
        let error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "blind overwrite\n"}),
        )
        .await
        .expect_err("truncated reread must not mask the external change");
        assert!(
            error.to_string().contains("changed on disk")
                && error.to_string().contains("edit_file")
                && error.to_string().contains("delete_file"),
            "stale truncated read must advise edit_file or delete_file: {error}"
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), large);
    }

    #[tokio::test]
    async fn edit_file_outside_anchored_lines_invalidates_write_permission() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "alpha\nbeta\n").expect("seed");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("full read establishes baseline");

        std::fs::write(&path, "alpha\nBETA\n").expect("external edit on line 2");
        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "edit_file",
            json!({
                "path": "file.txt",
                "edits": [{
                    "op": "replace",
                    "line": 1,
                    "hash": line_hash("alpha"),
                    "text": "ALPHA"
                }]
            }),
        )
        .await
        .expect("anchored edit on unchanged line 1 succeeds");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "ALPHA\nBETA\n"
        );
        assert!(
            !dispatcher.file_hashes().contains(session, &path),
            "edit against a mismatched pre-edit baseline must drop the hash"
        );

        let error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "blind overwrite\n"}),
        )
        .await
        .expect_err("write_file must still require a full read after edit");
        assert!(
            error.to_string().contains("has not read it yet"),
            "unexpected error: {error}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "ALPHA\nBETA\n"
        );

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "read_file",
            json!({"path": "file.txt"}),
        )
        .await
        .expect("full reread re-establishes baseline");
        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "file.txt", "content": "informed overwrite\n"}),
        )
        .await
        .expect("write succeeds after full reread");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            "informed overwrite\n"
        );
    }

    #[tokio::test]
    async fn write_file_directs_unreadable_existing_file_to_delete_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("binary.bin");
        let bytes = vec![0xff, 0xfe, b'\n'];
        std::fs::write(&path, &bytes).expect("seed non-UTF-8 file");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();

        let error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "binary.bin", "content": "recreated\n"}),
        )
        .await
        .expect_err("non-UTF-8 existing file must refuse overwrite");
        assert!(
            error.to_string().contains("read_file cannot read it")
                && error.to_string().contains("delete_file"),
            "error must direct caller to delete_file: {error}"
        );
        assert_eq!(std::fs::read(&path).expect("read"), bytes);

        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "delete_file",
            json!({"path": "binary.bin"}),
        )
        .await
        .expect("delete unreadable file");
        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "binary.bin", "content": "recreated\n"}),
        )
        .await
        .expect("recreate after delete succeeds");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "recreated\n");
    }

    #[tokio::test]
    async fn write_file_oversized_existing_file_needs_manual_removal_with_checkpoints() {
        let dir = tempfile::tempdir().expect("tempdir");
        let checkpoints = crate::checkpoints::CheckpointStore::new(dir.path().join("checkpoints"));
        let dispatcher =
            WorkspaceDispatcher::new().with_checkpoints(std::sync::Arc::new(checkpoints));
        let session = SessionId::new();

        let binary_path = dir.path().join("binary.bin");
        let bytes = vec![0xff, 0xfe, b'\n'];
        std::fs::write(&binary_path, &bytes).expect("seed non-UTF-8 file");
        let error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "binary.bin", "content": "recreated\n"}),
        )
        .await
        .expect_err("non-UTF-8 existing file must refuse overwrite");
        assert!(
            error.to_string().contains("read_file cannot read it")
                && error.to_string().contains("delete_file"),
            "small unreadable file should still suggest delete_file: {error}"
        );
        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "delete_file",
            json!({"path": "binary.bin"}),
        )
        .await
        .expect("delete_file can checkpoint small unreadable file");
        call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "binary.bin", "content": "recreated\n"}),
        )
        .await
        .expect("recreate after delete succeeds");
        assert_eq!(
            std::fs::read_to_string(&binary_path).expect("read"),
            "recreated\n"
        );

        let huge_path = dir.path().join("huge.txt");
        let huge = std::fs::File::create(&huge_path).expect("create huge");
        let size = fcode_tools::MAX_FILE_BYTES + 4096;
        huge.set_len(size).expect("sparse oversized file");
        drop(huge);
        let error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "write_file",
            json!({"path": "huge.txt", "content": "recreated\n"}),
        )
        .await
        .expect_err("oversized existing file must refuse overwrite");
        let message = error.to_string();
        assert!(
            message.contains("exceeds the")
                && message.contains("byte read and checkpoint limit")
                && message.contains("move or remove it outside the file tools"),
            "oversized file should report checkpoint limit and manual removal: {message}"
        );
        assert!(
            !message.contains("delete it with delete_file"),
            "oversized file must not recommend delete_file: {message}"
        );

        let delete_error = call_tool(
            &dispatcher,
            session,
            dir.path(),
            "delete_file",
            json!({"path": "huge.txt"}),
        )
        .await
        .expect_err("delete_file should fail for oversized file when checkpoints are enabled");
        assert!(
            delete_error.to_string().contains("checkpoint"),
            "delete_file failure should be due to checkpointing: {delete_error}"
        );
        assert_eq!(
            std::fs::metadata(&huge_path).expect("metadata").len(),
            size,
            "oversized file should remain untouched"
        );
    }

    #[test]
    fn remote_read_hash_only_records_matching_local_mount_bytes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("file.txt");
        std::fs::write(&path, "local\n").expect("seed");
        let policy = Policy::new(dir.path()).expect("policy");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();

        dispatcher.record_remote_read_local_hash(
            &policy,
            session,
            "/srv/app",
            "/srv/app/file.txt",
            b"remote\n",
        );
        assert!(
            !dispatcher.file_hashes().contains(session, &path),
            "remote bytes that differ from the local mount must not authorize write_file"
        );
        dispatcher.record_remote_read_local_hash(
            &policy,
            session,
            "/srv/app",
            "/srv/app/file.txt",
            b"local\n",
        );
        assert_eq!(
            dispatcher.file_hashes().get(session, &path),
            Some(sha256(b"local\n"))
        );
    }

    #[test]
    fn remote_read_hash_rejects_non_regular_and_oversized_local_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Policy::new(dir.path()).expect("policy");
        let dispatcher = WorkspaceDispatcher::new();
        let session = SessionId::new();

        let dir_path = dir.path().join("adir");
        std::fs::create_dir(&dir_path).expect("mkdir");
        let dir_len = std::fs::metadata(&dir_path).expect("dir metadata").len();
        dispatcher.record_remote_read_local_hash(
            &policy,
            session,
            "/srv/app",
            "/srv/app/adir",
            &vec![0_u8; usize::try_from(dir_len).expect("dir size fits usize")],
        );
        assert!(
            !dispatcher.file_hashes().contains(session, &dir_path),
            "directory must not be recorded even when metadata length matches"
        );

        let huge_path = dir.path().join("huge.txt");
        let huge = std::fs::File::create(&huge_path).expect("create huge");
        huge.set_len(1024 * 1024).expect("sparse oversized file");
        drop(huge);
        dispatcher.record_remote_read_local_hash(
            &policy,
            session,
            "/srv/app",
            "/srv/app/huge.txt",
            b"small\n",
        );
        assert!(
            !dispatcher.file_hashes().contains(session, &huge_path),
            "size-mismatched local file must not be read or recorded"
        );

        #[cfg(unix)]
        {
            let fifo_path = dir.path().join("fifo");
            let status = std::process::Command::new("mkfifo")
                .arg(&fifo_path)
                .status()
                .expect("mkfifo");
            assert!(status.success(), "mkfifo must succeed");
            dispatcher.record_remote_read_local_hash(
                &policy,
                session,
                "/srv/app",
                "/srv/app/fifo",
                b"",
            );
            assert!(
                !dispatcher.file_hashes().contains(session, &fifo_path),
                "FIFO must not be opened or recorded"
            );
        }
    }

    #[test]
    fn isolated_cargo_home_uses_workspace_when_not_scoped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let fake_home = dir.path().join("home");
        let real_cargo = fake_home.join(".cargo");
        std::fs::create_dir_all(real_cargo.join("registry")).expect("registry");
        std::fs::create_dir_all(real_cargo.join("git").join("db")).expect("git db");
        std::fs::create_dir_all(real_cargo.join("git").join("checkouts")).expect("git checkouts");
        std::fs::create_dir_all(real_cargo.join("bin")).expect("bin");
        std::fs::write(real_cargo.join("config.toml"), "[net]\noffline=true\n").expect("config");
        std::fs::write(real_cargo.join("credentials.toml"), "token = \"secret\"\n")
            .expect("credentials");

        let cargo_home = isolated_cargo_home_for_workspace_with(&workspace, None, Some(&fake_home))
            .expect("cargo home");
        assert_eq!(
            cargo_home,
            workspace
                .join(fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME)
                .join("cargo-home")
        );
        assert!(cargo_home.is_dir());
        assert!(
            !cargo_home.join("config.toml").exists(),
            "config.toml must not be copied or linked"
        );
        assert!(
            !cargo_home.join("credentials.toml").exists(),
            "credentials must not be copied or linked"
        );

        #[cfg(unix)]
        {
            for name in ["registry", "bin"] {
                let link = cargo_home.join(name);
                let meta = std::fs::symlink_metadata(&link).expect("symlink metadata");
                assert!(meta.file_type().is_symlink(), "{name} should be symlink");
                assert_eq!(
                    std::fs::read_link(&link).expect("read link"),
                    dunce::canonicalize(real_cargo.join(name)).expect("canonical target")
                );
            }

            let git_dir = cargo_home.join("git");
            let git_meta = std::fs::symlink_metadata(&git_dir).expect("git metadata");
            assert!(git_meta.file_type().is_dir(), "git should be a real dir");
            assert!(
                !git_meta.file_type().is_symlink(),
                "git must not be symlinked as a whole directory"
            );
            for name in ["db", "checkouts"] {
                let link = git_dir.join(name);
                let meta = std::fs::symlink_metadata(&link).expect("git child metadata");
                assert!(
                    meta.file_type().is_symlink(),
                    "git/{name} should be symlink"
                );
                assert_eq!(
                    std::fs::read_link(&link).expect("read link"),
                    dunce::canonicalize(real_cargo.join("git").join(name))
                        .expect("canonical git target")
                );
            }
        }
    }

    #[test]
    fn isolated_cargo_home_ignores_empty_cargo_home() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let fake_home = dir.path().join("home");
        std::fs::create_dir_all(fake_home.join(".cargo").join("registry")).expect("registry");

        let cargo_home = isolated_cargo_home_for_workspace_with(
            &workspace,
            Some(Path::new("")),
            Some(fake_home.as_path()),
        )
        .expect("cargo home");
        assert_eq!(
            cargo_home,
            workspace
                .join(fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME)
                .join("cargo-home")
        );
    }

    #[test]
    fn isolated_cargo_home_respects_workspace_scoped_cargo_home() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let requested = workspace.join(".fcode-tmp").join("custom-cargo-home");
        std::fs::create_dir_all(&requested).expect("requested");

        let cargo_home = isolated_cargo_home_for_workspace_with(
            &workspace,
            Some(requested.as_path()),
            Some(dir.path().join("home").as_path()),
        )
        .expect("cargo home");
        let expected = dunce::canonicalize(&requested).unwrap_or(requested);
        assert_eq!(cargo_home, expected);
    }

    #[cfg(unix)]
    #[test]
    fn isolated_cargo_home_rejects_symlinked_scratch_components() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).expect("outside");

        let scratch = workspace.join(fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME);
        symlink(&outside, &scratch).expect("symlink scratch");
        assert!(
            isolated_cargo_home_for_workspace_with(&workspace, None, None).is_none(),
            "symlinked scratch dir must be rejected"
        );
        assert!(
            !outside.join("cargo-home").exists(),
            "rejected scratch symlink must not be written through"
        );

        std::fs::remove_file(&scratch).expect("remove scratch symlink");
        std::fs::create_dir_all(&scratch).expect("real scratch");
        symlink(&outside, scratch.join("cargo-home")).expect("symlink cargo-home");
        assert!(
            isolated_cargo_home_for_workspace_with(&workspace, None, None).is_none(),
            "symlinked cargo-home must be rejected"
        );
        assert!(
            !outside.join("registry").exists(),
            "rejected cargo-home symlink must not be written through"
        );

        std::fs::remove_file(scratch.join("cargo-home")).expect("remove cargo-home symlink");
        std::fs::create_dir_all(scratch.join("cargo-home")).expect("real cargo-home");
        std::fs::create_dir_all(scratch.join("cargo-home").join("git")).expect("real git");
        // A symlinked nested component must also be rejected.
        std::fs::remove_dir(scratch.join("cargo-home").join("git")).expect("remove git dir");
        symlink(&outside, scratch.join("cargo-home").join("git")).expect("symlink git");
        let real_home = dir.path().join("home");
        std::fs::create_dir_all(real_home.join(".cargo").join("git").join("db")).expect("db");
        assert!(
            isolated_cargo_home_for_workspace_with(&workspace, None, Some(&real_home)).is_none(),
            "symlinked cargo-home/git must be rejected"
        );
        assert!(
            !outside.join("db").exists(),
            "rejected nested symlink must not be written through"
        );
    }

    #[cfg(unix)]
    #[test]
    fn isolated_cargo_home_relative_requested_path_uses_absolute_symlink_targets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let host_cargo = dir.path().join("host-cargo");
        std::fs::create_dir_all(host_cargo.join("registry")).expect("registry");
        std::fs::create_dir_all(host_cargo.join("bin")).expect("bin");
        std::fs::create_dir_all(host_cargo.join("git").join("db")).expect("git db");
        std::fs::create_dir_all(host_cargo.join("git").join("checkouts")).expect("git checkouts");

        let canonical_host_cargo = dunce::canonicalize(&host_cargo).unwrap_or(host_cargo);
        let cargo_home = isolated_cargo_home_for_workspace_with_base(
            &workspace,
            Some(Path::new("../host-cargo")),
            None,
            Some(&workspace),
        )
        .expect("cargo home");

        for name in ["registry", "bin"] {
            let link = std::fs::read_link(cargo_home.join(name)).expect("read link");
            assert!(
                link.is_absolute(),
                "{name} link must be absolute: {}",
                link.display()
            );
            assert_eq!(link, canonical_host_cargo.join(name));
        }
        let git_db = std::fs::read_link(cargo_home.join("git").join("db")).expect("db link");
        assert!(
            git_db.is_absolute(),
            "git/db link must be absolute: {}",
            git_db.display()
        );
        assert_eq!(git_db, canonical_host_cargo.join("git").join("db"));
    }

    #[cfg(unix)]
    #[test]
    fn isolated_cargo_home_reconciles_cache_links_when_source_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");

        let source_a = dir.path().join("cargo-a");
        std::fs::create_dir_all(source_a.join("registry")).expect("registry a");
        std::fs::create_dir_all(source_a.join("bin")).expect("bin a");
        std::fs::create_dir_all(source_a.join("git").join("db")).expect("git db a");
        let canonical_a = dunce::canonicalize(&source_a).unwrap_or_else(|_| source_a.clone());

        let cargo_home = isolated_cargo_home_for_workspace_with(&workspace, Some(&source_a), None)
            .expect("cargo home a");
        assert_eq!(
            std::fs::read_link(cargo_home.join("registry")).expect("registry link a"),
            canonical_a.join("registry")
        );
        assert_eq!(
            std::fs::read_link(cargo_home.join("bin")).expect("bin link a"),
            canonical_a.join("bin")
        );
        assert_eq!(
            std::fs::read_link(cargo_home.join("git").join("db")).expect("git db link a"),
            canonical_a.join("git").join("db")
        );

        let source_b = dir.path().join("cargo-b");
        std::fs::create_dir_all(source_b.join("registry")).expect("registry b");
        let canonical_b = dunce::canonicalize(&source_b).unwrap_or_else(|_| source_b.clone());

        let cargo_home_b =
            isolated_cargo_home_for_workspace_with(&workspace, Some(&source_b), None)
                .expect("cargo home b");
        assert_eq!(cargo_home_b, cargo_home);
        assert_eq!(
            std::fs::read_link(cargo_home.join("registry")).expect("registry link b"),
            canonical_b.join("registry"),
            "registry link must follow the new source"
        );
        assert!(
            std::fs::symlink_metadata(cargo_home.join("bin")).is_err(),
            "stale bin link must be removed when new source has no bin"
        );
        assert!(
            std::fs::symlink_metadata(cargo_home.join("git").join("db")).is_err(),
            "stale git/db link must be removed when new source has no git"
        );
        assert!(
            cargo_home.join("git").is_dir(),
            "real cargo-home/git directory should remain so future git cache links stay possible"
        );
    }

    #[cfg(unix)]
    #[test]
    fn isolated_cargo_home_preparation_keeps_git_status_clean() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let status = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&workspace)
            .status()
            .expect("git init");
        assert!(status.success(), "git init must succeed");

        let fake_home = dir.path().join("home");
        std::fs::create_dir_all(fake_home.join(".cargo").join("registry")).expect("registry");
        let cargo_home = isolated_cargo_home_for_workspace_with(&workspace, None, Some(&fake_home))
            .expect("cargo home");
        assert!(cargo_home.join("registry").exists());

        let output = std::process::Command::new("git")
            .args(["status", "--porcelain", "--untracked-files=all"])
            .current_dir(&workspace)
            .output()
            .expect("git status");
        assert!(output.status.success(), "git status must succeed");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.trim().is_empty(),
            "scratch preparation must not dirty git status, got:\n{stdout}"
        );
    }

    #[test]
    fn isolated_cargo_home_preserves_custom_scratch_gitignore() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        let scratch = workspace.join(fcode_winjob::sandbox_spec::SANDBOX_TEMP_DIR_NAME);
        std::fs::create_dir_all(&scratch).expect("scratch dir");
        let gitignore = scratch.join(".gitignore");
        let custom_rules = b"# custom rules\n*\n";
        std::fs::write(&gitignore, custom_rules).expect("write custom gitignore");

        let ensured = ensure_workspace_scratch_dir(&workspace).expect("scratch dir ensured");
        assert_eq!(ensured, scratch);

        let fake_home = dir.path().join("home");
        std::fs::create_dir_all(fake_home.join(".cargo").join("registry")).expect("registry");
        let cargo_home = isolated_cargo_home_for_workspace_with(&workspace, None, Some(&fake_home))
            .expect("isolated cargo home");
        assert_eq!(cargo_home, scratch.join("cargo-home"));
        assert!(cargo_home.is_dir());

        assert_eq!(
            std::fs::read(&gitignore).expect("read gitignore"),
            custom_rules.to_vec(),
            "custom .gitignore bytes must remain unchanged"
        );
    }

    #[cfg(windows)]
    #[test]
    fn isolated_cargo_home_ampersand_workspace_creates_junctions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws&probe");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let real_home = dir.path().join("home");
        let real_cargo = real_home.join(".cargo");
        std::fs::create_dir_all(real_cargo.join("registry")).expect("registry");
        std::fs::create_dir_all(real_cargo.join("bin")).expect("bin");
        std::fs::create_dir_all(real_cargo.join("git").join("db")).expect("git db");
        std::fs::create_dir_all(real_cargo.join("git").join("checkouts")).expect("git checkouts");

        let cargo_home = isolated_cargo_home_for_workspace_with(&workspace, None, Some(&real_home))
            .expect("cargo home");

        for relative in ["registry", "bin", "git/db", "git/checkouts"] {
            let link = cargo_home.join(relative);
            let target = real_cargo.join(relative);
            let meta = std::fs::symlink_metadata(&link).expect("junction metadata");
            assert!(link.is_dir(), "{relative} must resolve to a directory");
            assert!(
                meta.file_type().is_symlink(),
                "{relative} must be a reparse point junction"
            );
            std::fs::write(link.join("probe.txt"), b"junction-ok").expect("write through junction");
            assert_eq!(
                std::fs::read(target.join("probe.txt")).expect("read target probe"),
                b"junction-ok"
            );
            std::fs::remove_file(link.join("probe.txt")).expect("remove target probe");
        }
        assert!(!cargo_home.join("config.toml").exists());
        assert!(!cargo_home.join("credentials.toml").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sandboxed_cargo_home_exposes_only_cache_roots_under_landlock() {
        if !fcode_tools::landlock_supported() {
            eprintln!("skipping: landlock unsupported");
            return;
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");

        let custom_cargo = dir.path().join("custom-cargo");
        std::fs::create_dir_all(custom_cargo.join("registry").join("cache"))
            .expect("registry cache");
        std::fs::write(
            custom_cargo
                .join("registry")
                .join("cache")
                .join("probe.txt"),
            b"cache-probe-ok\n",
        )
        .expect("write probe");
        std::fs::write(custom_cargo.join("config.toml"), "[net]\noffline = true\n")
            .expect("write config");
        std::fs::write(
            custom_cargo.join("credentials.toml"),
            "token = \"secret-token\"\n",
        )
        .expect("write credentials");

        let isolated =
            isolated_cargo_home_for_workspace_with(&workspace, Some(&custom_cargo), None)
                .expect("isolated cargo home");

        let run_cat = |target_expr: &str| {
            let mut command: tokio::process::Command = sandboxed_command_for_cargo_home(
                "sh",
                &["-c".to_string(), format!("cat {target_expr}")],
                &workspace,
                false,
                Some(&custom_cargo),
            )
            .expect("sandboxed command")
            .into();
            command.current_dir(&workspace);
            sanitize_environment_for_cargo_home(&mut command, &workspace, Some(&custom_cargo));
            command
                .env("CARGO_HOME", &isolated)
                .env("isolated", &isolated)
                .env("custom_cargo", &custom_cargo);
            command
        };

        let probe_output = tokio::time::timeout(
            Duration::from_secs(10),
            run_cat("\"$isolated/registry/cache/probe.txt\"").output(),
        )
        .await
        .expect("probe cat should not hang")
        .expect("spawn probe cat");
        assert!(
            probe_output.status.success(),
            "reading cache through isolated CARGO_HOME must succeed.\nstatus: {:?}\nstdout:\n{}\nstderr:\n{}",
            probe_output.status,
            String::from_utf8_lossy(&probe_output.stdout),
            String::from_utf8_lossy(&probe_output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&probe_output.stdout),
            "cache-probe-ok\n"
        );

        for sensitive in [
            "\"$custom_cargo/config.toml\"",
            "\"$custom_cargo/credentials.toml\"",
        ] {
            let output = tokio::time::timeout(Duration::from_secs(10), run_cat(sensitive).output())
                .await
                .expect("sensitive cat should not hang")
                .expect("spawn sensitive cat");
            assert!(
                !output.status.success(),
                "reading {sensitive} from custom CARGO_HOME must be denied by Landlock.\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                stderr.contains("Permission denied")
                    || stderr.contains("os error 13")
                    || stdout.contains("Permission denied")
                    || stdout.contains("os error 13"),
                "denied read of {sensitive} must report EACCES.\nstdout:\n{stdout}\nstderr:\n{stderr}"
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn sandboxed_cargo_does_not_read_host_cargo_config_under_landlock() {
        if !fcode_tools::landlock_supported() {
            eprintln!("skipping: landlock unsupported");
            return;
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        std::fs::create_dir_all(&workspace).expect("workspace");
        std::fs::write(
            workspace.join("Cargo.toml"),
            "[package]\nname = \"landlock-cargo-home-probe\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .expect("cargo toml");
        std::fs::create_dir_all(workspace.join("src")).expect("src");
        std::fs::write(workspace.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");

        let fake_home = dir.path().join("home");
        let real_cargo = fake_home.join(".cargo");
        std::fs::create_dir_all(&real_cargo).expect("cargo dir");
        std::fs::write(
            real_cargo.join("config.toml"),
            "this is not valid toml = [\n",
        )
        .expect("broken config");
        std::fs::write(real_cargo.join("credentials.toml"), "token = \"secret\"\n")
            .expect("credentials");

        let isolated = isolated_cargo_home_for_workspace_with(&workspace, None, Some(&fake_home))
            .expect("isolated cargo home");

        let mut command: tokio::process::Command = sandboxed_command(
            "sh",
            &[
                "-c".to_string(),
                "HOME=\"$1\" USERPROFILE=\"$1\" exec cargo --version".to_string(),
                "sh".to_string(),
                fake_home.to_string_lossy().into_owned(),
            ],
            &workspace,
            false,
        )
        .expect("sandboxed command")
        .into();
        command.current_dir(&workspace);
        sanitize_environment(&mut command, &workspace);
        command.env("CARGO_HOME", &isolated);

        let output = tokio::time::timeout(Duration::from_secs(30), command.output())
            .await
            .expect("cargo --version should not hang")
            .expect("spawn cargo --version");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "cargo --version should succeed with isolated CARGO_HOME.\nstatus: {:?}\nstdout:\n{}\nstderr:\n{}",
            output.status,
            stdout,
            stderr
        );
        assert!(
            !stderr.contains("Permission denied") && !stdout.contains("Permission denied"),
            "sandboxed cargo must not hit host cargo config permission errors.\nstdout:\n{}\nstderr:\n{}",
            stdout,
            stderr
        );

        let mut metadata: tokio::process::Command = sandboxed_command(
            "sh",
            &[
                "-c".to_string(),
                "HOME=\"$1\" USERPROFILE=\"$1\" exec cargo metadata --no-deps --offline --format-version=1".to_string(),
                "sh".to_string(),
                fake_home.to_string_lossy().into_owned(),
            ],
            &workspace,
            false,
        )
        .expect("sandboxed command")
        .into();
        metadata.current_dir(&workspace);
        sanitize_environment(&mut metadata, &workspace);
        metadata.env("CARGO_HOME", &isolated);
        let metadata_output = tokio::time::timeout(Duration::from_secs(60), metadata.output())
            .await
            .expect("cargo metadata should not hang")
            .expect("spawn cargo metadata");
        let metadata_stdout = String::from_utf8_lossy(&metadata_output.stdout);
        let metadata_stderr = String::from_utf8_lossy(&metadata_output.stderr);
        assert!(
            metadata_output.status.success(),
            "cargo metadata should resolve the workspace with isolated CARGO_HOME.\nstatus: {:?}\nstdout:\n{}\nstderr:\n{}",
            metadata_output.status,
            metadata_stdout,
            metadata_stderr
        );
        assert!(
            !metadata_stderr.contains("Permission denied")
                && !metadata_stdout.contains("Permission denied")
                && !metadata_stderr.contains("os error 13")
                && !metadata_stdout.contains("os error 13"),
            "sandboxed cargo metadata must not hit host cargo config permission errors.\nstdout:\n{}\nstderr:\n{}",
            metadata_stdout,
            metadata_stderr
        );

        let mut cred: tokio::process::Command = sandboxed_command(
            "sh",
            &[
                "-c".to_string(),
                "cat \"$1/.cargo/credentials.toml\"".to_string(),
                "sh".to_string(),
                fake_home.to_string_lossy().into_owned(),
            ],
            &workspace,
            false,
        )
        .expect("sandboxed command")
        .into();
        cred.current_dir(&workspace);
        sanitize_environment(&mut cred, &workspace);
        cred.env("CARGO_HOME", &isolated);
        let cred_output = tokio::time::timeout(Duration::from_secs(10), cred.output())
            .await
            .expect("credential read should not hang")
            .expect("spawn credential read");
        assert!(
            !cred_output.status.success(),
            "reading host cargo credentials from sandbox should fail.\nstatus: {:?}\nstdout:\n{}\nstderr:\n{}",
            cred_output.status,
            String::from_utf8_lossy(&cred_output.stdout),
            String::from_utf8_lossy(&cred_output.stderr)
        );
        let cred_stderr = String::from_utf8_lossy(&cred_output.stderr);
        let cred_stdout = String::from_utf8_lossy(&cred_output.stdout);
        assert!(
            cred_stderr.contains("Permission denied")
                || cred_stdout.contains("Permission denied")
                || cred_stderr.contains("os error 13"),
            "credential read should fail closed with permission error.\nstdout:\n{}\nstderr:\n{}",
            cred_stdout,
            cred_stderr
        );
    }
}
