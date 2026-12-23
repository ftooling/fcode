// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Workspace-wide canonical repository mutation locking.
//!
//! Concurrent sessions in the same canonical git work tree (or plain
//! workspace root) serialize mutating tool calls through an in-process FIFO
//! async mutex plus an OS advisory file lock. The file lock is tied to an open
//! file descriptor, so a SIGKILL releases it in the kernel; sidecar files are
//! named `.guard` and are never treated as stale while unlocked.

use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use fcode_protocol::SessionId;
use fs2::FileExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

use crate::state::DaemonState;

/// Default bounded wait for a contended workspace mutation lock.
pub const DEFAULT_WORKSPACE_LOCK_WAIT: Duration = Duration::from_secs(30);
/// Poll interval while waiting on the cross-process advisory file lock.
const FILE_LOCK_POLL: Duration = Duration::from_millis(40);

/// Structured workspace lock failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceLockError {
    /// Bounded wait elapsed while another session/process owns the workspace.
    Busy {
        /// Canonical workspace root.
        root: String,
        /// Current in-process holder, when known.
        holder: Option<String>,
        /// Waiters queued behind the holder.
        waiters: usize,
    },
    /// The lock sidecar could not be opened or locked.
    Io(String),
}

impl std::fmt::Display for WorkspaceLockError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy {
                root,
                holder,
                waiters,
            } => write!(
                formatter,
                "workspace_lock_busy: repository `{root}` is locked by another session{}{}; retry after the current mutation completes",
                holder
                    .as_deref()
                    .map(|id| format!(" ({id})"))
                    .unwrap_or_default(),
                if *waiters > 0 {
                    format!(" with {waiters} queued waiter(s)")
                } else {
                    String::new()
                }
            ),
            Self::Io(message) => write!(formatter, "workspace_lock_io: {message}"),
        }
    }
}

impl std::error::Error for WorkspaceLockError {}

#[derive(Debug, Default)]
struct RootStatus {
    holder: Option<SessionId>,
    waiters: Vec<SessionId>,
    last_error: Option<String>,
}

struct RootState {
    mutex: Arc<AsyncMutex<()>>,
    status: Mutex<RootStatus>,
}

/// Daemon-wide registry serializing mutations per canonical workspace root.
pub struct WorkspaceLockRegistry {
    dir: PathBuf,
    wait_limit: Duration,
    roots: Mutex<HashMap<PathBuf, Arc<RootState>>>,
}

impl std::fmt::Debug for WorkspaceLockRegistry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkspaceLockRegistry")
            .field("dir", &self.dir)
            .field("wait_limit_ms", &self.wait_limit.as_millis())
            .finish()
    }
}

impl Default for WorkspaceLockRegistry {
    fn default() -> Self {
        Self::with_config(
            crate::schedule::data_dir().join("workspace-locks"),
            DEFAULT_WORKSPACE_LOCK_WAIT,
        )
    }
}

/// RAII guard holding both the in-process queue slot and OS file lock.
pub struct WorkspaceLockGuard {
    root: PathBuf,
    session_id: SessionId,
    state: Arc<RootState>,
    _mutex: OwnedMutexGuard<()>,
    file: Option<File>,
}

impl std::fmt::Debug for WorkspaceLockGuard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkspaceLockGuard")
            .field("root", &self.root)
            .field("session_id", &self.session_id)
            .finish()
    }
}

impl Drop for WorkspaceLockGuard {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            let _ = FileExt::unlock(&file);
        }
        let mut status = self
            .state
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if status.holder == Some(self.session_id) {
            status.holder = None;
        }
        status.waiters.retain(|waiter| *waiter != self.session_id);
    }
}

impl WorkspaceLockRegistry {
    /// Create the daemon default registry with cleanup of unlocked sidecars.
    #[must_use]
    pub fn new() -> Self {
        let registry = Self::with_config(
            crate::schedule::data_dir().join("workspace-locks"),
            DEFAULT_WORKSPACE_LOCK_WAIT,
        );
        registry.cleanup_unlocked_sidecars();
        registry
    }

    /// Create an isolated registry for tests.
    #[must_use]
    pub fn with_config(dir: PathBuf, wait_limit: Duration) -> Self {
        Self {
            dir,
            wait_limit,
            roots: Mutex::new(HashMap::new()),
        }
    }

    /// Configured sidecar directory.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Best-effort removal of unlocked sidecar files from previous crashed
    /// runs. A file whose advisory lock is held by a live process is kept.
    pub fn cleanup_unlocked_sidecars(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|value| value.to_str()) != Some("guard") {
                continue;
            }
            let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else {
                continue;
            };
            if file.try_lock_exclusive().is_ok() {
                let _ = FileExt::unlock(&file);
                drop(file);
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    fn state_for(&self, root: &Path) -> Arc<RootState> {
        let mut roots = self
            .roots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        roots
            .entry(root.to_path_buf())
            .or_insert_with(|| {
                Arc::new(RootState {
                    mutex: Arc::new(AsyncMutex::new(())),
                    status: Mutex::new(RootStatus::default()),
                })
            })
            .clone()
    }

    fn sidecar_path(&self, root: &Path) -> PathBuf {
        let digest = Sha256::digest(root.to_string_lossy().as_bytes());
        let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        self.dir.join(format!("{hash}.guard"))
    }

    /// Acquire the canonical workspace lock for one session.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceLockError::Busy`] when the bounded wait expires or
    /// [`WorkspaceLockError::Io`] when the sidecar cannot be opened/locked.
    pub async fn acquire(
        self: &Arc<Self>,
        session_id: SessionId,
        cwd: &Path,
    ) -> Result<WorkspaceLockGuard, WorkspaceLockError> {
        let root = discover_workspace_root(cwd);
        let state = self.state_for(&root);
        let deadline = Instant::now() + self.wait_limit;
        let mut queued = false;
        {
            let mut status = state
                .status
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if status.holder.is_some() && !status.waiters.contains(&session_id) {
                status.waiters.push(session_id);
                queued = true;
            }
        }
        if queued {
            tracing::info!(
                session = %session_id,
                root = %root.display(),
                "workspace_lock_queued"
            );
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let mutex =
            match tokio::time::timeout(remaining, Arc::clone(&state.mutex).lock_owned()).await {
                Ok(guard) => guard,
                Err(_) => {
                    self.remove_waiter(&state, session_id);
                    let (holder, waiters) = self.holder_view(&state);
                    return Err(WorkspaceLockError::Busy {
                        root: root.display().to_string(),
                        holder: holder.map(|id| id.to_string()),
                        waiters,
                    });
                }
            };

        let file = match self.lock_sidecar(&root, deadline, &state, session_id).await {
            Ok(file) => file,
            Err(error) => {
                self.remove_waiter(&state, session_id);
                let mut status = state
                    .status
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                status.last_error = Some(error.to_string());
                return Err(error);
            }
        };

        let mut status = state
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        status.waiters.retain(|waiter| *waiter != session_id);
        status.holder = Some(session_id);
        status.last_error = None;
        drop(status);
        Ok(WorkspaceLockGuard {
            root,
            session_id,
            state,
            _mutex: mutex,
            file: Some(file),
        })
    }

    async fn lock_sidecar(
        &self,
        root: &Path,
        deadline: Instant,
        state: &RootState,
        session_id: SessionId,
    ) -> Result<File, WorkspaceLockError> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|error| WorkspaceLockError::Io(format!("create lock dir: {error}")))?;
        let path = self.sidecar_path(root);
        loop {
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)
                .map_err(|error| WorkspaceLockError::Io(format!("open lock sidecar: {error}")))?;
            match file.try_lock_exclusive() {
                Ok(()) => return Ok(file),
                Err(error) => {
                    if Instant::now() >= deadline {
                        let (holder, waiters) = self.holder_view(state);
                        return Err(WorkspaceLockError::Busy {
                            root: root.display().to_string(),
                            holder: holder.map(|id| id.to_string()),
                            waiters,
                        });
                    }
                    let _ = session_id;
                    let _ = error;
                    tokio::time::sleep(FILE_LOCK_POLL).await;
                }
            }
        }
    }

    fn remove_waiter(&self, state: &RootState, session_id: SessionId) {
        let mut status = state
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        status.waiters.retain(|waiter| *waiter != session_id);
    }

    fn holder_view(&self, state: &RootState) -> (Option<SessionId>, usize) {
        let status = state
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (status.holder, status.waiters.len())
    }

    /// Serializable overview of known workspace locks.
    #[must_use]
    pub fn overview(&self) -> Value {
        let roots = self
            .roots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut entries = Vec::new();
        for (root, state) in roots.iter() {
            let status = state
                .status
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            entries.push(json!({
                "root": root.display().to_string(),
                "locked": status.holder.is_some(),
                "holder": status.holder.map(|id| id.to_string()),
                "waiters": status.waiters.iter().map(ToString::to_string).collect::<Vec<_>>(),
                "last_error": status.last_error,
            }));
        }
        entries.sort_by(|left, right| left["root"].as_str().cmp(&right["root"].as_str()));
        json!({ "locks": entries })
    }
}

/// Discover the canonical repository/worktree root for a workspace path using
/// `gix` with a canonical-cwd fallback.
#[must_use]
pub fn discover_workspace_root(cwd: &Path) -> PathBuf {
    let canonical = dunce::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    if let Ok(repository) = gix::discover(&canonical)
        && let Some(workdir) = repository.workdir()
    {
        let workdir = dunce::canonicalize(workdir).unwrap_or_else(|_| workdir.to_path_buf());
        return workdir;
    }
    canonical
}

/// Whether a shell argv mutates repository state and must hold the workspace
/// lock. Mutating git subcommands are detected after common global flags.
#[must_use]
pub fn is_mutating_git_command(program: &str, args: &[String]) -> bool {
    let program_name = Path::new(program)
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or(program);
    if program_name != "git" {
        return false;
    }
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if matches!(
            arg.as_str(),
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace"
        ) {
            skip_next = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        return matches!(
            arg.as_str(),
            "add"
                | "commit"
                | "checkout"
                | "reset"
                | "stash"
                | "merge"
                | "rebase"
                | "cherry-pick"
                | "revert"
                | "rm"
                | "mv"
                | "switch"
                | "restore"
                | "apply"
                | "am"
                | "pull"
                | "push"
                | "init"
                | "clone"
                | "clean"
                | "gc"
                | "prune"
                | "worktree"
                | "branch"
                | "tag"
                | "remote"
                | "config"
                | "fetch"
                | "notes"
                | "update-ref"
                | "submodule"
                | "bisect"
                | "replace"
                | "filter-branch"
                | "update-index"
                | "write-tree"
                | "commit-tree"
                | "symbolic-ref"
        );
    }
    false
}

/// Whether a tool invocation can mutate workspace files or git state.
#[must_use]
pub fn is_mutating_tool(tool: &str, arguments: &Value) -> bool {
    match tool {
        "write_file" | "edit_file" | "delete_file" => true,
        "run_command" => arguments["program"]
            .as_str()
            .map(|program| {
                let args = arguments["args"]
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|value| value.as_str().map(str::to_string))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                is_mutating_git_command(program, &args)
            })
            .unwrap_or(false),
        _ => false,
    }
}

async fn workspace_locks_overview(State(state): State<Arc<DaemonState>>) -> Json<Value> {
    Json(state.workspace_locks.overview())
}

/// Build the workspace lock status router.
pub fn router() -> Router<Arc<DaemonState>> {
    Router::new().route("/api/v1/workspace-locks", get(workspace_locks_overview))
}

/// Return a sorted map of root -> locked status (used by tests).
#[must_use]
pub fn lock_status_map(registry: &WorkspaceLockRegistry) -> BTreeMap<String, bool> {
    let overview = registry.overview();
    let mut map = BTreeMap::new();
    for entry in overview["locks"].as_array().into_iter().flatten() {
        if let Some(root) = entry["root"].as_str() {
            map.insert(root.to_string(), entry["locked"].as_bool().unwrap_or(false));
        }
    }
    map
}
