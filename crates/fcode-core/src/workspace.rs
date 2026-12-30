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
        if self.dirty_files.is_empty() {
            line.push_str("; clean tree at session start");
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

fn open_repo(cwd: &Path) -> Result<Option<gix::Repository>, CoreError> {
    let dot_git = cwd.join(".git");
    match fs::symlink_metadata(&dot_git) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(workspace_error(
                &dot_git,
                "cannot inspect git metadata at",
                error,
            ));
        }
    }

    match gix::open(cwd) {
        Ok(repo) => Ok(Some(repo)),
        Err(error) => Err(workspace_error(cwd, "cannot open git repository at", error)),
    }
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
                    repo.head_id().ok().map(|id| id.to_string())
                });
            Ok(HeadInfo {
                branch: Some(branch),
                head,
                head_ref: Some(name),
            })
        }
        gix::head::Kind::Detached { target, peeled } => {
            let oid = peeled.unwrap_or(target).to_string();
            Ok(HeadInfo {
                branch: Some(oid.chars().take(12).collect()),
                head: Some(oid),
                head_ref: None,
            })
        }
    }
}

fn dirty_files(repo: &gix::Repository, cwd: &Path) -> Result<Vec<String>, CoreError> {
    let mut platform = repo
        .status(gix::progress::Discard)
        .map_err(|error| workspace_error(cwd, "cannot inspect git status at", error))?;
    platform = platform.untracked_files(gix::status::UntrackedFiles::Files);
    let iter = platform
        .into_iter(Vec::<gix::bstr::BString>::new())
        .map_err(|error| workspace_error(cwd, "cannot inspect git status at", error))?;
    let mut files = BTreeSet::new();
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
        if !path.is_empty() {
            files.insert(path);
        }
        if files.len() >= MAX_BASELINE_DIRTY_FILES {
            break;
        }
    }
    Ok(files.into_iter().collect())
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
    let Some(repo) = open_repo(cwd)? else {
        return Ok(WorkspaceBaseline::default());
    };
    let head = read_head(&repo, cwd)?;
    let dirty_files = dirty_files(&repo, cwd)?;
    Ok(WorkspaceBaseline {
        git: true,
        branch: head.branch,
        head: head.head,
        head_ref: head.head_ref,
        dirty_files,
    })
}

fn check_workspace_sync(cwd: &Path, baseline: &WorkspaceBaseline) -> Result<(), CoreError> {
    check_workspace_dir(cwd)?;
    if !baseline.git {
        return Ok(());
    }
    let repo = open_repo(cwd)?.ok_or_else(|| {
        CoreError::Workspace(format!(
            "git directory `.git` is missing from workspace `{}` after the session baseline was recorded; restore the git repository or start a new session",
            cwd.display()
        ))
    })?;
    let head = read_head(&repo, cwd)?;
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
    run_blocking("workspace baseline capture", &cwd, move || {
        capture_baseline_sync(&cwd_for_job)
    })
    .await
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
