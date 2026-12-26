// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! First-class worktree inspection, review, approval, and teardown APIs.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use fcode_protocol::SessionId;
use fcode_tools::{
    ToolsError, Worktree, WorktreeApplication, WorktreeDiff, WorktreeInspection, WorktreeManager,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::ApiError;
use crate::state::DaemonState;
use crate::workspace_lock::{WorkspaceLockError, WorkspaceLockGuard};

type ApiResult<T> = Result<Json<T>, (StatusCode, Json<ApiError>)>;

/// Session worktree selection parsed from `--worktree [name]` or API JSON.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorktreeSelection {
    /// Whether worktree isolation is enabled.
    pub enabled: bool,
    /// Optional explicit worktree name.
    pub name: Option<String>,
    /// Optional base revision, defaulting to `HEAD`.
    pub base: Option<String>,
}

impl WorktreeSelection {
    /// Build an enabled selection with an optional name.
    #[must_use]
    pub fn enabled(name: Option<String>) -> Self {
        Self {
            enabled: true,
            name,
            base: None,
        }
    }

    fn from_value(value: &Value) -> Result<Self, String> {
        match value {
            Value::Null => Ok(Self::default()),
            Value::Bool(enabled) => Ok(Self {
                enabled: *enabled,
                name: None,
                base: None,
            }),
            Value::String(name) => {
                let name = name.trim();
                Ok(Self {
                    enabled: true,
                    name: (!name.is_empty()).then(|| name.to_string()),
                    base: None,
                })
            }
            Value::Object(map) => {
                let enabled = map.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                let name = map
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_string);
                let base = map
                    .get("base")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|base| !base.is_empty())
                    .map(str::to_string);
                Ok(Self {
                    enabled,
                    name,
                    base,
                })
            }
            _ => Err("worktree must be a boolean, name string, or object".to_string()),
        }
    }
}

impl<'de> Deserialize<'de> for WorktreeSelection {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        Self::from_value(&value).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Deserialize)]
struct CwdQuery {
    cwd: Option<String>,
    force: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct CreateWorktreeBody {
    cwd: Option<String>,
    name: Option<String>,
    base: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct ApplyWorktreeBody {
    cwd: Option<String>,
    approved: Option<bool>,
    confirm: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct RemoveWorktreeBody {
    cwd: Option<String>,
    force: Option<bool>,
}

/// Generate a valid unique worktree name when `--worktree` has no explicit name.
#[must_use]
pub fn auto_worktree_name() -> String {
    let id = uuid::Uuid::new_v4().simple().to_string();
    format!("session-{}", &id[..8])
}

/// Convert a tools failure into a stable API error.
pub fn tools_error(error: &ToolsError) -> (StatusCode, Json<ApiError>) {
    let (status, code) = match error {
        ToolsError::WorktreeNotFound(_) => (StatusCode::NOT_FOUND, "worktree_not_found"),
        ToolsError::WorktreeConflict(_) => (StatusCode::CONFLICT, "worktree_conflict"),
        ToolsError::WorktreeDirty(_, _) => (StatusCode::CONFLICT, "worktree_dirty"),
        ToolsError::WorktreeApprovalRequired(_) => {
            (StatusCode::BAD_REQUEST, "worktree_approval_required")
        }
        ToolsError::NotRepository(_) => (StatusCode::BAD_REQUEST, "not_a_repository"),
        ToolsError::InvalidWorktreeName(_) | ToolsError::InvalidRevision(_) => {
            (StatusCode::BAD_REQUEST, "invalid_worktree")
        }
        ToolsError::Git(_) => (StatusCode::BAD_REQUEST, "git_failed"),
        ToolsError::Io(_) => (StatusCode::INTERNAL_SERVER_ERROR, "worktree_io"),
        _ => (StatusCode::BAD_REQUEST, "invalid_request"),
    };
    api_error(status, code, error.to_string())
}

fn api_error(status: StatusCode, code: &str, message: String) -> (StatusCode, Json<ApiError>) {
    (
        status,
        Json(ApiError {
            code: code.to_string(),
            message,
            retryable: status == StatusCode::CONFLICT,
            details: None,
        }),
    )
}

pub(crate) fn lock_error(error: &WorkspaceLockError) -> (StatusCode, Json<ApiError>) {
    match error {
        WorkspaceLockError::Busy { .. } => api_error(
            StatusCode::CONFLICT,
            "workspace_lock_busy",
            error.to_string(),
        ),
        WorkspaceLockError::Io(_) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "workspace_lock_io",
            error.to_string(),
        ),
    }
}

fn resolve_cwd(cwd: Option<String>) -> Result<PathBuf, (StatusCode, Json<ApiError>)> {
    let path = match cwd
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        Some(value) => PathBuf::from(value),
        None => std::env::current_dir().map_err(|error| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "cwd_unavailable",
                error.to_string(),
            )
        })?,
    };
    dunce::canonicalize(&path).map_err(|error| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_cwd",
            format!("cannot resolve workspace `{}`: {error}", path.display()),
        )
    })
}

fn open_manager(cwd: &Path) -> Result<WorktreeManager, (StatusCode, Json<ApiError>)> {
    WorktreeManager::open(cwd).map_err(|error| tools_error(&error))
}

async fn lock_for_root(
    state: &DaemonState,
    root: &Path,
) -> Result<WorkspaceLockGuard, (StatusCode, Json<ApiError>)> {
    state
        .workspace_locks
        .acquire(SessionId::new(), root)
        .await
        .map_err(|error| lock_error(&error))
}

pub(crate) fn worktree_json(worktree: &Worktree) -> Value {
    json!({
        "name": worktree.name,
        "path": worktree.path,
        "branch": worktree.branch,
    })
}

fn inspection_json(inspection: &WorktreeInspection) -> Value {
    json!({
        "name": inspection.name,
        "path": inspection.path,
        "branch": inspection.branch,
        "dirty": inspection.dirty,
        "clean": !inspection.dirty,
        "staged": inspection.staged,
        "unstaged": inspection.unstaged,
        "untracked": inspection.untracked,
        "changed_files": inspection.changed_files,
        "head": inspection.head,
    })
}

fn diff_json(diff: &WorktreeDiff) -> Value {
    json!({
        "name": diff.name,
        "path": diff.path,
        "branch": diff.branch,
        "base": diff.base,
        "dirty": diff.dirty,
        "staged": diff.staged,
        "unstaged": diff.unstaged,
        "untracked": diff.untracked,
        "changed_files": diff.changed_files,
        "stat": diff.stat,
        "patch": diff.patch,
    })
}

fn application_json(application: &WorktreeApplication) -> Value {
    json!({
        "name": application.name,
        "path": application.path,
        "branch": application.branch,
        "applied": application.applied,
        "changed_files": application.changed_files,
        "merged": false,
    })
}

pub(crate) fn cleanup_created(manager: Option<&WorktreeManager>, worktree: Option<&Worktree>) {
    if let (Some(manager), Some(worktree)) = (manager, worktree) {
        let _ = manager.remove(&worktree.name, false);
    }
}

async fn list_worktrees(
    State(_state): State<Arc<DaemonState>>,
    Query(query): Query<CwdQuery>,
) -> ApiResult<Value> {
    let cwd = resolve_cwd(query.cwd)?;
    let manager = open_manager(&cwd)?;
    let listed = manager.list().map_err(|error| tools_error(&error))?;
    let worktrees = listed
        .into_iter()
        .map(|worktree| {
            let inspection = manager.inspect_entry(&worktree)?;
            Ok(inspection_json(&inspection))
        })
        .collect::<Result<Vec<_>, ToolsError>>()
        .map_err(|error| tools_error(&error))?;
    Ok(Json(json!({
        "repository": manager.root(),
        "worktrees": worktrees,
    })))
}

async fn create_worktree(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<CreateWorktreeBody>,
) -> ApiResult<Value> {
    let cwd = resolve_cwd(body.cwd)?;
    let manager = open_manager(&cwd)?;
    let name = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(auto_worktree_name, str::to_string);
    let base = body
        .base
        .as_deref()
        .map(str::trim)
        .filter(|base| !base.is_empty())
        .unwrap_or("HEAD")
        .to_string();
    let _guard = lock_for_root(&state, manager.root()).await?;
    let worktree = manager
        .create(&name, &base)
        .map_err(|error| tools_error(&error))?;
    let inspection = manager
        .inspect(&worktree.name)
        .map_err(|error| tools_error(&error))?;
    Ok(Json(json!({
        "repository": manager.root(),
        "worktree": worktree_json(&worktree),
        "inspection": inspection_json(&inspection),
    })))
}

async fn inspect_worktree(
    State(_state): State<Arc<DaemonState>>,
    AxumPath(name): AxumPath<String>,
    Query(query): Query<CwdQuery>,
) -> ApiResult<Value> {
    let cwd = resolve_cwd(query.cwd)?;
    let manager = open_manager(&cwd)?;
    let inspection = manager
        .inspect(&name)
        .map_err(|error| tools_error(&error))?;
    Ok(Json(json!({
        "repository": manager.root(),
        "worktree": inspection_json(&inspection),
    })))
}

async fn diff_worktree(
    State(_state): State<Arc<DaemonState>>,
    AxumPath(name): AxumPath<String>,
    Query(query): Query<CwdQuery>,
) -> ApiResult<Value> {
    let cwd = resolve_cwd(query.cwd)?;
    let manager = open_manager(&cwd)?;
    let diff = manager.diff(&name).map_err(|error| tools_error(&error))?;
    Ok(Json(json!({
        "repository": manager.root(),
        "diff": diff_json(&diff),
    })))
}

async fn apply_worktree(
    State(state): State<Arc<DaemonState>>,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<ApplyWorktreeBody>,
) -> ApiResult<Value> {
    let cwd = resolve_cwd(body.cwd)?;
    let manager = open_manager(&cwd)?;
    let approved = body.approved.unwrap_or(false) || body.confirm.unwrap_or(false);
    let _guard = lock_for_root(&state, manager.root()).await?;
    let application = manager
        .apply(&name, approved)
        .map_err(|error| tools_error(&error))?;
    Ok(Json(json!({
        "repository": manager.root(),
        "apply": application_json(&application),
    })))
}

async fn remove_worktree(
    State(state): State<Arc<DaemonState>>,
    AxumPath(name): AxumPath<String>,
    Query(query): Query<CwdQuery>,
) -> ApiResult<Value> {
    remove_worktree_inner(&state, &name, query.cwd, query.force.unwrap_or(false)).await
}

async fn remove_worktree_post(
    State(state): State<Arc<DaemonState>>,
    AxumPath(name): AxumPath<String>,
    Json(body): Json<RemoveWorktreeBody>,
) -> ApiResult<Value> {
    remove_worktree_inner(&state, &name, body.cwd, body.force.unwrap_or(false)).await
}

async fn remove_worktree_inner(
    state: &DaemonState,
    name: &str,
    cwd: Option<String>,
    force: bool,
) -> ApiResult<Value> {
    let cwd = resolve_cwd(cwd)?;
    let manager = open_manager(&cwd)?;
    let _guard = lock_for_root(state, manager.root()).await?;
    manager
        .remove(name, force)
        .map_err(|error| tools_error(&error))?;
    Ok(Json(json!({
        "repository": manager.root(),
        "removed": name,
        "forced": force,
    })))
}

/// Build the worktree management router.
pub fn router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route(
            "/api/v1/worktrees",
            get(list_worktrees).post(create_worktree),
        )
        .route(
            "/api/v1/worktrees/{name}",
            get(inspect_worktree).delete(remove_worktree),
        )
        .route("/api/v1/worktrees/{name}/diff", get(diff_worktree))
        .route("/api/v1/worktrees/{name}/patch", get(diff_worktree))
        .route("/api/v1/worktrees/{name}/apply", post(apply_worktree))
        .route(
            "/api/v1/worktrees/{name}/remove",
            post(remove_worktree_post),
        )
}
