// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Pre-turn workspace preflight and session baseline snapshots.
//!
//! A session records its git baseline once, on its first turn. Every later
//! turn runs a cheap filesystem-only preflight before the first provider call,
//! so a vanished workspace or broken `.git` directory fails fast with an
//! actionable message instead of sending a prompt to a model that cannot edit
//! anything. Plain non-git workspaces are recorded with `git: false` and
//! remain usable, including temporary directories in tests.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gix::bstr::ByteSlice;
use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Maximum dirty paths recorded in one baseline snapshot.
pub const MAX_BASELINE_DIRTY_FILES: usize = 256;
/// Bounded timeout for blocking git metadata reads.
pub const WORKSPACE_GIT_TIMEOUT: Duration = Duration::from_secs(5);

/// Snapshot of a local workspace captured once when a session begins its first
/// turn.
///
/// The baseline is never updated by later turns: edits made during a run must
/// not rewrite the dirty state the run started from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceBaseline {
    /// Whether the workspace had a `.git` directory or gitdir link.
    pub git: bool,
    /// Checked-out branch name, or short detached HEAD OID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Resolved HEAD commit OID, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// Symbolic HEAD ref (for example `refs/heads/main`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_ref: Option<String>,
    /// Workspace-relative paths that were dirty when the baseline was taken.
    #[serde(default)]
    pub dirty_files: Vec<String>,
    /// Whether the dirty path list was capped at [`MAX_BASELINE_DIRTY_FILES`].
    #[serde(default)]
    pub dirty_paths_truncated: bool,
    /// Whether the dirty status scan completed. When `false`, `dirty_files`
    /// is incomplete and must not be presented as a clean-tree claim.
    #[serde(default = "default_dirty_state_known")]
    pub dirty_state_known: bool,
}

fn default_dirty_state_known() -> bool {
    true
}

impl WorkspaceBaseline {
    /// Compact, English system-prompt context describing the initial state.
    #[must_use]
    pub fn prompt_context(&self) -> String {
        if !self.git {
            return "Workspace baseline: no git repository.".to_string();
        }
        let mut parts = Vec::new();
        if let Some(branch) = &self.branch {
            parts.push(format!("branch `{branch}`"));
        }
        if let Some(head) = &self.head {
            parts.push(format!("HEAD `{head}`"));
        }
        if let Some(head_ref) = &self.head_ref {
            parts.push(format!("ref `{head_ref}`"));
        }
        let mut line = format!("Workspace baseline: git {}", parts.join(", "));
        if !self.dirty_state_known {
            line.push_str("; dirty state unknown (status scan failed or timed out)");
        } else if self.dirty_files.is_empty() {
            line.push_str("; clean tree at session start");
        } else if self.dirty_paths_truncated {
            let files = self
                .dirty_files
                .iter()
                .map(|path| format!("`{path}`"))
                .collect::<Vec<_>>()
                .join(", ");
            line.push_str(&format!(
                "; at least {} initial dirty files (truncated): {files}",
                self.dirty_files.len()
            ));
        } else {
            let files = self
                .dirty_files
                .iter()
                .map(|path| format!("`{path}`"))
                .collect::<Vec<_>>()
                .join(", ");
            line.push_str(&format!("; initial dirty files: {files}"));
        }
        line
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HeadInfo {
    branch: Option<String>,
    head: Option<String>,
    head_ref: Option<String>,
}

fn workspace_error(path: &Path, action: &str, error: impl std::fmt::Display) -> CoreError {
    CoreError::Workspace(format!(
        "{action} `{}`: {error}; restore the repository or start a new session",
        path.display()
    ))
}

fn check_workspace_dir(cwd: &Path) -> Result<(), CoreError> {
    let metadata = fs::metadata(cwd).map_err(|error| {
        CoreError::Workspace(format!(
            "workspace `{}` is missing or inaccessible: {error}; restore the directory or start a new session",
            cwd.display()
        ))
    })?;
    if !metadata.is_dir() {
        return Err(CoreError::Workspace(format!(
            "workspace `{}` is not a directory; restore the directory or start a new session",
            cwd.display()
        )));
    }
    fs::read_dir(cwd).map_err(|error| {
        CoreError::Workspace(format!(
            "workspace `{}` cannot be read: {error}; restore access or start a new session",
            cwd.display()
        ))
    })?;
    Ok(())
}

struct OpenRepo {
    repo: gix::Repository,
    /// Workspace path relative to repository workdir, when workspace is a subdirectory.
    workspace_prefix: Option<PathBuf>,
}

fn open_repo(cwd: &Path) -> Result<Option<OpenRepo>, CoreError> {
    let dot_git = cwd.join(".git");
    match fs::symlink_metadata(&dot_git) {
        Ok(_) => {
            let repo = gix::open(cwd)
                .map_err(|error| workspace_error(cwd, "cannot open git repository at", error))?;
            return Ok(Some(OpenRepo {
                repo,
                workspace_prefix: None,
            }));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(workspace_error(
                &dot_git,
                "cannot inspect git metadata at",
                error,
            ));
        }
    }

    let discovered = gix::discover(cwd);
    let repo = match discovered {
        Ok(repo) => repo,
        Err(_) => return Ok(None),
    };
    let workdir = repo.workdir().ok_or_else(|| {
        workspace_error(
            cwd,
            "cannot resolve git workdir for repository at",
            "bare repository",
        )
    })?;
    let workdir = workdir
        .canonicalize()
        .map_err(|error| workspace_error(workdir, "cannot canonicalize git workdir at", error))?;
    let cwd_canon = cwd
        .canonicalize()
        .map_err(|error| workspace_error(cwd, "cannot canonicalize workspace at", error))?;
    let prefix = cwd_canon
        .strip_prefix(&workdir)
        .map_err(|_| {
            workspace_error(
                cwd,
                "selected workspace is outside discovered git workdir for",
                format!("workdir `{}`", workdir.display()),
            )
        })?
        .to_path_buf();
    let workspace_prefix = if prefix.as_os_str().is_empty() {
        None
    } else {
        Some(prefix)
    };
    Ok(Some(OpenRepo {
        repo,
        workspace_prefix,
    }))
}

fn verify_head_object(repo: &gix::Repository, cwd: &Path, oid: &str) -> Result<(), CoreError> {
    let id = gix::ObjectId::from_hex(oid.as_bytes()).map_err(|error| {
        workspace_error(cwd, "git HEAD points to an invalid object id at", error)
    })?;
    repo.find_object(id).map_err(|error| {
        workspace_error(cwd, "git HEAD object is missing from repository at", error)
    })?;
    Ok(())
}

fn read_head(repo: &gix::Repository, cwd: &Path) -> Result<HeadInfo, CoreError> {
    let head = repo
        .head()
        .map_err(|error| workspace_error(cwd, "cannot read git HEAD at", error))?;
    match head.kind {
        gix::head::Kind::Unborn(name) => {
            let reference = name.as_bstr().to_string();
            let branch = reference
                .strip_prefix("refs/heads/")
                .unwrap_or(&reference)
                .to_string();
            Ok(HeadInfo {
                branch: Some(branch),
                head: None,
                head_ref: Some(reference),
            })
        }
        gix::head::Kind::Symbolic(reference) => {
            let name = reference.name.as_bstr().to_string();
            let branch = name
                .strip_prefix("refs/heads/")
                .unwrap_or(&name)
                .to_string();
            let head = reference
                .target
                .try_id()
                .map(|id| id.to_string())
                .or_else(|| {
                    // Resolve through the repository so packed/worktree refs work.
                    repo.head_id().ok().map(|id| id.detach().to_string())
                });
            if let Some(oid) = &head {
                verify_head_object(repo, cwd, oid)?;
            }
            Ok(HeadInfo {
                branch: Some(branch),
                head,
                head_ref: Some(name),
            })
        }
        gix::head::Kind::Detached { target, peeled } => {
            let oid = peeled.unwrap_or(target).to_string();
            verify_head_object(repo, cwd, &oid)?;
            Ok(HeadInfo {
                branch: Some(oid.chars().take(12).collect()),
                head: Some(oid),
                head_ref: None,
            })
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DirtyScan {
    files: Vec<String>,
    truncated: bool,
}

fn dirty_files(
    repo: &gix::Repository,
    cwd: &Path,
    workspace_prefix: Option<&Path>,
) -> Result<DirtyScan, CoreError> {
    let mut platform = repo
        .status(gix::progress::Discard)
        .map_err(|error| workspace_error(cwd, "cannot inspect git status at", error))?;
    platform = platform.untracked_files(gix::status::UntrackedFiles::Files);
    let iter = platform
        .into_iter(Vec::<gix::bstr::BString>::new())
        .map_err(|error| workspace_error(cwd, "cannot inspect git status at", error))?;
    let mut files = BTreeSet::new();
    let mut truncated = false;
    for item in iter {
        let item =
            item.map_err(|error| workspace_error(cwd, "cannot read git status at", error))?;
        let path = match item {
            gix::status::Item::TreeIndex(change) => tree_index_path(&change),
            gix::status::Item::IndexWorktree(item) => index_worktree_path(&item),
        };
        let Some(path) = path else {
            continue;
        };
        if path.is_empty() {
            continue;
        }
        let relative = if let Some(prefix) = workspace_prefix {
            let path = PathBuf::from(&path);
            match path.strip_prefix(prefix) {
                Ok(rel) => rel.to_string_lossy().into_owned(),
                Err(_) => continue,
            }
        } else {
            path
        };
        if relative.is_empty() {
            continue;
        }
        if files.len() >= MAX_BASELINE_DIRTY_FILES {
            truncated = true;
            break;
        }
        files.insert(relative);
    }
    Ok(DirtyScan {
        files: files.into_iter().collect(),
        truncated,
    })
}

fn tree_index_path(change: &gix::diff::index::Change) -> Option<String> {
    use gix::diff::index::Change;
    let path = match change {
        Change::Addition { location, .. }
        | Change::Deletion { location, .. }
        | Change::Modification { location, .. } => location,
        Change::Rewrite { location, .. } => location,
    };
    Some(path.to_str_lossy().into_owned())
}

fn index_worktree_path(item: &gix::status::index_worktree::Item) -> Option<String> {
    use gix::status::index_worktree::Item;
    let path: &gix::bstr::BStr = match item {
        Item::Modification { rela_path, .. } => rela_path.as_ref(),
        Item::DirectoryContents { entry, .. } => entry.rela_path.as_ref(),
        Item::Rewrite { dirwalk_entry, .. } => dirwalk_entry.rela_path.as_ref(),
    };
    Some(path.to_str_lossy().into_owned())
}

fn capture_baseline_sync(cwd: &Path) -> Result<WorkspaceBaseline, CoreError> {
    check_workspace_dir(cwd)?;
    let Some(opened) = open_repo(cwd)? else {
        return Ok(WorkspaceBaseline::default());
    };
    let head = read_head(&opened.repo, cwd)?;
    let dirty = match dirty_files(&opened.repo, cwd, opened.workspace_prefix.as_deref()) {
        Ok(scan) => Some(scan),
        Err(error) => {
            tracing::warn!(%error, path = %cwd.display(), "workspace dirty status scan failed; preserving known HEAD baseline");
            None
        }
    };
    Ok(WorkspaceBaseline {
        git: true,
        branch: head.branch,
        head: head.head,
        head_ref: head.head_ref,
        dirty_files: dirty
            .as_ref()
            .map(|scan| scan.files.clone())
            .unwrap_or_default(),
        dirty_paths_truncated: dirty.as_ref().is_some_and(|scan| scan.truncated),
        dirty_state_known: dirty.is_some(),
    })
}

fn capture_head_sync(cwd: &Path) -> Result<Option<(HeadInfo, Option<PathBuf>)>, CoreError> {
    check_workspace_dir(cwd)?;
    let Some(opened) = open_repo(cwd)? else {
        return Ok(None);
    };
    let head = read_head(&opened.repo, cwd)?;
    Ok(Some((head, opened.workspace_prefix)))
}

fn capture_dirty_sync(
    cwd: &Path,
    workspace_prefix: Option<PathBuf>,
) -> Result<DirtyScan, CoreError> {
    let opened = open_repo(cwd)?.ok_or_else(|| {
        workspace_error(
            cwd,
            "cannot open git repository at",
            "repository disappeared during baseline capture",
        )
    })?;
    dirty_files(&opened.repo, cwd, workspace_prefix.as_deref())
}

fn check_workspace_sync(cwd: &Path, baseline: &WorkspaceBaseline) -> Result<(), CoreError> {
    check_workspace_dir(cwd)?;
    if !baseline.git {
        return Ok(());
    }
    let opened = open_repo(cwd)?.ok_or_else(|| {
        CoreError::Workspace(format!(
            "git directory `.git` is missing from workspace `{}` after the session baseline was recorded; restore the git repository or start a new session",
            cwd.display()
        ))
    })?;
    let head = read_head(&opened.repo, cwd)?;
    if baseline.head.is_some() && head.head.is_none() {
        return Err(CoreError::Workspace(format!(
            "git HEAD in `{}` no longer resolves to a commit (baseline had `{}`); restore the repository or start a new session",
            cwd.display(),
            baseline.head.as_deref().unwrap_or_default()
        )));
    }
    Ok(())
}

async fn run_blocking<T, F>(label: &'static str, cwd: &Path, job: F) -> Result<T, CoreError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CoreError> + Send + 'static,
{
    let cwd_display = cwd.display().to_string();
    let handle = tokio::task::spawn_blocking(job);
    match tokio::time::timeout(WORKSPACE_GIT_TIMEOUT, handle).await {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => Err(CoreError::Workspace(format!(
            "{label} for `{cwd_display}` failed: {error}; restore the repository or start a new session"
        ))),
        Err(_) => Err(CoreError::Workspace(format!(
            "{label} for `{cwd_display}` timed out after {}s; restore the repository or start a new session",
            WORKSPACE_GIT_TIMEOUT.as_secs()
        ))),
    }
}

async fn run_blocking_optional<T, F>(cwd: &Path, job: F) -> Option<Result<T, CoreError>>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CoreError> + Send + 'static,
{
    let cwd_display = cwd.display().to_string();
    let handle = tokio::task::spawn_blocking(job);
    match tokio::time::timeout(WORKSPACE_GIT_TIMEOUT, handle).await {
        Ok(Ok(result)) => Some(result),
        Ok(Err(error)) => Some(Err(CoreError::Workspace(format!(
            "workspace dirty status capture for `{cwd_display}` failed: {error}; restore the repository or start a new session"
        )))),
        Err(_) => {
            tracing::warn!(path = %cwd_display, timeout_secs = WORKSPACE_GIT_TIMEOUT.as_secs(), "workspace dirty status scan timed out; preserving known HEAD baseline");
            None
        }
    }
}

/// Capture the workspace baseline once, on a session's first turn.
///
/// # Errors
///
/// Returns [`CoreError::Workspace`] when the workspace directory is missing or
/// unreadable, or when an existing `.git` entry is broken.
pub fn capture_baseline(cwd: &Path) -> Result<WorkspaceBaseline, CoreError> {
    capture_baseline_sync(cwd)
}

/// Capture the workspace baseline in a bounded blocking task.
///
/// # Errors
///
/// Returns [`CoreError::Workspace`] when the workspace is missing, broken, or
/// the git metadata read times out or panics.
pub async fn capture_baseline_async(cwd: PathBuf) -> Result<WorkspaceBaseline, CoreError> {
    let cwd_for_job = cwd.clone();
    let head = run_blocking("workspace baseline capture", &cwd, move || {
        capture_head_sync(&cwd_for_job)
    })
    .await?;
    let Some((head, workspace_prefix)) = head else {
        return Ok(WorkspaceBaseline::default());
    };
    let cwd_for_dirty = cwd.clone();
    let dirty = run_blocking_optional(&cwd, move || {
        capture_dirty_sync(&cwd_for_dirty, workspace_prefix)
    })
    .await;
    let dirty = match dirty {
        Some(Ok(scan)) => Some(scan),
        Some(Err(error)) => {
            // Dirty scan failed (not timeout): keep baseline capture resilient but
            // surface a warning by recording unknown dirty state.
            tracing::warn!(%error, path = %cwd.display(), "workspace dirty status scan failed; preserving known HEAD baseline");
            None
        }
        None => None,
    };
    Ok(WorkspaceBaseline {
        git: true,
        branch: head.branch,
        head: head.head,
        head_ref: head.head_ref,
        dirty_files: dirty
            .as_ref()
            .map(|scan| scan.files.clone())
            .unwrap_or_default(),
        dirty_paths_truncated: dirty.as_ref().is_some_and(|scan| scan.truncated),
        dirty_state_known: dirty.is_some(),
    })
}

/// Capture a baseline that requires the workspace to be a git repository.
///
/// # Errors
///
/// Returns [`CoreError::Workspace`] when the workspace is missing, broken, or
/// has no `.git` directory.
pub fn capture_git_baseline(cwd: &Path) -> Result<WorkspaceBaseline, CoreError> {
    let baseline = capture_baseline(cwd)?;
    if baseline.git {
        return Ok(baseline);
    }
    Err(CoreError::Workspace(format!(
        "git directory `.git` is missing from workspace `{}`; initialize or clone a git repository before starting a git workspace run",
        cwd.display()
    )))
}

/// Cheap pre-turn check against the recorded baseline.
///
/// # Errors
///
/// Returns [`CoreError::Workspace`] with an actionable message when the
/// workspace directory vanished, when `.git` disappeared after a git baseline
/// was recorded, or when HEAD is broken.
pub fn check_workspace(cwd: &Path, baseline: &WorkspaceBaseline) -> Result<(), CoreError> {
    check_workspace_sync(cwd, baseline)
}

/// Cheap pre-turn check in a bounded blocking task.
///
/// # Errors
///
/// Returns [`CoreError::Workspace`] with an actionable message when the
/// workspace is unavailable, broken, or the check times out or panics.
pub async fn check_workspace_async(
    cwd: PathBuf,
    baseline: WorkspaceBaseline,
) -> Result<(), CoreError> {
    let cwd_for_job = cwd.clone();
    run_blocking("workspace preflight", &cwd, move || {
        check_workspace_sync(&cwd_for_job, &baseline)
    })
    .await
}
