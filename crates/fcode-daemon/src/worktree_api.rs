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
    ToolsError, Worktree, WorktreeApplication, WorktreeApproval, WorktreeDiff, WorktreeInspection,
    WorktreeManager, WorktreeState,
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
                if let Some(unknown) = map
                    .keys()
                    .find(|key| !matches!(key.as_str(), "enabled" | "name" | "base"))
                {
                    return Err(format!("unknown worktree option `{unknown}`"));
                }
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
    patch_digest: Option<String>,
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
        ToolsError::WorktreeIgnored(_, _) => (StatusCode::CONFLICT, "worktree_ignored"),
        ToolsError::WorktreeUnreadable(_) => (StatusCode::CONFLICT, "worktree_unreadable"),
        ToolsError::WorktreeDetachedUnreachable(_, _) => {
            (StatusCode::CONFLICT, "worktree_detached_unreachable")
        }
        ToolsError::WorktreeApprovalRequired(_) => {
            (StatusCode::BAD_REQUEST, "worktree_approval_required")
        }
        ToolsError::WorktreePatchChanged(_) => (StatusCode::CONFLICT, "worktree_patch_changed"),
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
        "detached": worktree.detached,
    })
}

fn inspection_json(inspection: &WorktreeInspection) -> Value {
    let mut value = json!({
        "name": inspection.name,
        "path": inspection.path,
        "branch": inspection.branch,
        "detached": inspection.detached,
        "state": inspection.state.as_str(),
        "dirty": inspection.dirty,
        "clean": !inspection.dirty && inspection.state.is_readable(),
        "staged": inspection.staged,
        "unstaged": inspection.unstaged,
        "untracked": inspection.untracked,
        "changed_files": inspection.changed_files,
        "head": inspection.head,
    });
    if let Some(error) = &inspection.error {
        value["error"] = json!(error);
    }
    value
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
        "skipped_untracked": diff.skipped_untracked,
        "stat": diff.stat,
        "patch": diff.patch,
        "patch_base64": diff.patch_base64,
        "patch_digest": diff.patch_digest,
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

/// Roll back a worktree created for a session that failed to start.
///
/// Never deletes uncommitted changes or a branch whose tip advanced after
/// creation: on any unexpected state it returns an error so callers can report
/// the retained worktree instead of hiding cleanup failures.
pub(crate) fn cleanup_created(
    manager: Option<&WorktreeManager>,
    worktree: Option<&Worktree>,
    created_tip: Option<&str>,
) -> Result<(), String> {
    let (Some(manager), Some(worktree)) = (manager, worktree) else {
        return Ok(());
    };
    let inspection = manager.inspect_entry(worktree);
    if inspection.state == WorktreeState::Unreadable {
        return Err(format!(
            "cannot inspect worktree `{}`: {}",
            worktree.name,
            inspection
                .error
                .unwrap_or_else(|| "worktree is unreadable".to_string())
        ));
    }
    if inspection.dirty {
        return Err(format!(
            "worktree `{}` has uncommitted changes: {}; keeping it for review",
            worktree.name,
            inspection.changed_files.join(", ")
        ));
    }
    // Gitignored local files never appear in the dirty check but removal
    // would still delete them; keep the worktree for review instead.
    if let Ok(ignored) = manager.ignored_paths(&worktree.name)
        && !ignored.is_empty()
    {
        return Err(format!(
            "worktree `{}` contains gitignored local files: {}; keeping it for review",
            worktree.name,
            ignored.join(", ")
        ));
    }
    if let Err(error) = manager.remove(&worktree.name, false) {
        // `git branch -d` refuses an unmerged branch even when the worktree
        // was just created from an unmerged topic commit. Delete that branch
        // only if its tip is unchanged since creation, so no new work is lost.
        let current_tip = created_tip.and_then(|_| manager.branch_tip(&worktree.branch).ok());
        if let (Some(expected), Some(current)) = (created_tip, current_tip.as_deref())
            && expected == current
            && manager
                .delete_branch_if_unchanged(&worktree.branch, expected)
                .unwrap_or(false)
        {
            return Ok(());
        }
        return Err(format!(
            "failed to clean up worktree `{}`: {error}; branch `{}` was kept",
            worktree.name, worktree.branch
        ));
    }
    Ok(())
}

async fn list_worktrees(
    State(_state): State<Arc<DaemonState>>,
    Query(query): Query<CwdQuery>,
) -> ApiResult<Value> {
    let cwd = resolve_cwd(query.cwd)?;
    let manager = open_manager(&cwd)?;
    let listed = manager
        .list_inspected()
        .map_err(|error| tools_error(&error))?;
    let worktrees = listed.iter().map(inspection_json).collect::<Vec<_>>();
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
    let branch_tip = manager.branch_tip(&worktree.branch).ok();
    let inspection = match manager.inspect(&worktree.name) {
        Ok(inspection) => inspection,
        Err(error) => {
            return Err(
                match cleanup_created(Some(&manager), Some(&worktree), branch_tip.as_deref()) {
                    Ok(()) => tools_error(&error),
                    Err(cleanup_error) => api_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "worktree_rollback_failed",
                        format!(
                            "inspect worktree `{}` failed: {error}; rollback failed: {cleanup_error}",
                            worktree.name
                        ),
                    ),
                },
            );
        }
    };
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
    let approval = WorktreeApproval {
        approved: body.approved.unwrap_or(false) || body.confirm.unwrap_or(false),
        patch_digest: body.patch_digest.as_deref(),
    };
    let _guard = lock_for_root(&state, manager.root()).await?;
    let application = manager
        .apply(&name, approval)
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

#[cfg(test)]
mod tests {
    use super::*;
    use fcode_tools::WorktreeState;
    use serde_json::json;

    #[test]
    fn worktree_selection_rejects_unknown_object_keys() {
        let error = serde_json::from_value::<WorktreeSelection>(json!({
            "name": "lane",
            "base": "HEAD",
            "bogus": true,
        }))
        .expect_err("unknown key must fail");
        assert!(error.to_string().contains("bogus"), "{error}");

        let valid: WorktreeSelection = serde_json::from_value(json!({
            "enabled": true,
            "name": "lane",
            "base": "HEAD~1",
        }))
        .expect("known keys accepted");
        assert_eq!(valid.name.as_deref(), Some("lane"));
        assert_eq!(valid.base.as_deref(), Some("HEAD~1"));
    }

    #[test]
    fn inspection_json_reports_states_and_unreadable_error() {
        let inspection = WorktreeInspection {
            name: "lane".to_string(),
            path: PathBuf::from("/repo/.fcode-worktrees/lane"),
            branch: "fcode/lane".to_string(),
            detached: false,
            state: WorktreeState::Unreadable,
            error: Some("git failed".to_string()),
            dirty: false,
            staged: false,
            unstaged: false,
            untracked: false,
            changed_files: Vec::new(),
            head: String::new(),
        };
        let value = inspection_json(&inspection);
        assert_eq!(value["state"], json!("unreadable"));
        assert_eq!(value["clean"], json!(false));
        assert_eq!(value["error"], json!("git failed"));
    }

    #[test]
    fn diff_json_exposes_exact_patch_base64_and_skipped_entries() {
        let diff = WorktreeDiff {
            name: "lane".to_string(),
            path: PathBuf::from("/repo/.fcode-worktrees/lane"),
            branch: "fcode/lane".to_string(),
            base: "abc".to_string(),
            dirty: true,
            staged: false,
            unstaged: true,
            untracked: true,
            changed_files: vec!["a.txt".to_string()],
            skipped_untracked: vec!["embedded/".to_string()],
            stat: " a.txt | 1 +\n".to_string(),
            patch: "display".to_string(),
            patch_bytes: b"display".to_vec(),
            patch_base64: "ZGlzcGxheQ==".to_string(),
            patch_digest: "sha256:00".to_string(),
        };
        let value = diff_json(&diff);
        assert_eq!(value["patch"], json!("display"));
        assert_eq!(value["patch_base64"], json!("ZGlzcGxheQ=="));
        assert_eq!(value["skipped_untracked"], json!(["embedded/"]));
    }
}
