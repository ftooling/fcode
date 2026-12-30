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
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;

/// Maximum dirty paths recorded in one baseline snapshot.
pub const MAX_BASELINE_DIRTY_FILES: usize = 256;

/// Environment variables that redirect git away from the target workspace.
const GIT_REDIRECT_ENV: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_CEILING_DIRECTORIES",
];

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

struct HeadInfo {
    branch: Option<String>,
    head: Option<String>,
    head_ref: Option<String>,
}

fn is_oid(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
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

/// Resolve `.git` at `cwd` without walking into parent directories.
///
/// Returns `Ok(None)` for a plain non-git directory, and an actionable
/// [`CoreError::Workspace`] when `.git` exists but is broken.
fn resolve_git_dir(cwd: &Path) -> Result<Option<PathBuf>, CoreError> {
    let dot_git = cwd.join(".git");
    let metadata = match fs::symlink_metadata(&dot_git) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(CoreError::Workspace(format!(
                "cannot inspect `{}`: {error}; restore access or start a new session",
                dot_git.display()
            )));
        }
    };
    if metadata.file_type().is_symlink() {
        let target = fs::metadata(&dot_git).map_err(|error| {
            CoreError::Workspace(format!(
                "git directory `{}` is broken or missing: {error}; restore the repository or start a new session",
                dot_git.display()
            ))
        })?;
        if !target.is_dir() {
            return Err(CoreError::Workspace(format!(
                "git directory `{}` does not point to a directory; restore the repository or start a new session",
                dot_git.display()
            )));
        }
        return Ok(Some(dot_git));
    }
    if metadata.is_dir() {
        return Ok(Some(dot_git));
    }
    if metadata.is_file() {
        let contents = fs::read_to_string(&dot_git).map_err(|error| {
            CoreError::Workspace(format!(
                "git file `{}` is unreadable: {error}; restore the repository or start a new session",
                dot_git.display()
            ))
        })?;
        let target = contents
            .lines()
            .find_map(|line| line.trim().strip_prefix("gitdir:"))
            .map(str::trim)
            .ok_or_else(|| {
                CoreError::Workspace(format!(
                    "git file `{}` has no gitdir target; restore the linked worktree or start a new session",
                    dot_git.display()
                ))
            })?;
        let target_path = Path::new(target);
        let resolved = if target_path.is_absolute() {
            target_path.to_path_buf()
        } else {
            cwd.join(target_path)
        };
        if !resolved.is_dir() {
            return Err(CoreError::Workspace(format!(
                "git directory `{}` is missing for workspace `{}`; restore the linked worktree or start a new session",
                resolved.display(),
                cwd.display()
            )));
        }
        return Ok(Some(resolved));
    }
    Err(CoreError::Workspace(format!(
        "git entry `{}` has an unsupported type; restore the repository or start a new session",
        dot_git.display()
    )))
}

fn resolve_ref_oid(git_dir: &Path, reference: &str, depth: usize) -> Option<String> {
    if depth > 8 || reference.is_empty() || reference.contains("..") {
        return None;
    }
    let loose = git_dir.join(reference);
    if let Ok(content) = fs::read_to_string(&loose) {
        let content = content.trim();
        if is_oid(content) {
            return Some(content.to_string());
        }
        if let Some(next) = content.strip_prefix("ref:") {
            return resolve_ref_oid(git_dir, next.trim(), depth + 1);
        }
    }
    let packed = git_dir.join("packed-refs");
    if let Ok(content) = fs::read_to_string(&packed) {
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('^') {
                continue;
            }
            let mut parts = line.splitn(2, char::is_whitespace);
            if let (Some(oid), Some(name)) = (parts.next(), parts.next())
                && name.trim() == reference
                && is_oid(oid)
            {
                return Some(oid.to_string());
            }
        }
    }
    None
}

fn read_head(git_dir: &Path) -> Result<HeadInfo, CoreError> {
    let raw = fs::read_to_string(git_dir.join("HEAD")).map_err(|error| {
        CoreError::Workspace(format!(
            "git HEAD in `{}` is missing or unreadable: {error}; restore the repository or start a new session",
            git_dir.display()
        ))
    })?;
    let head = raw.trim();
    if head.is_empty() {
        return Err(CoreError::Workspace(format!(
            "git HEAD in `{}` is empty; restore the repository or start a new session",
            git_dir.display()
        )));
    }
    if let Some(reference) = head.strip_prefix("ref:") {
        let reference = reference.trim();
        if !reference.starts_with("refs/")
            || reference.contains("..")
            || reference.contains(char::is_whitespace)
        {
            return Err(CoreError::Workspace(format!(
                "git HEAD in `{}` points to invalid ref `{reference}`; restore the repository or start a new session",
                git_dir.display()
            )));
        }
        let branch = reference
            .strip_prefix("refs/heads/")
            .unwrap_or(reference)
            .to_string();
        let oid = resolve_ref_oid(git_dir, reference, 0);
        return Ok(HeadInfo {
            branch: Some(branch),
            head: oid,
            head_ref: Some(reference.to_string()),
        });
    }
    if !is_oid(head) {
        return Err(CoreError::Workspace(format!(
            "git HEAD in `{}` has an invalid format; restore the repository or start a new session",
            git_dir.display()
        )));
    }
    Ok(HeadInfo {
        branch: Some(head.chars().take(12).collect()),
        head: Some(head.to_string()),
        head_ref: None,
    })
}

/// Collect porcelain dirty paths once for the baseline snapshot.
///
/// Git status is gitignore-aware, so a plain directory walk would over-report
/// ignored files. Redirect environment variables are scrubbed so the probe
/// cannot be pointed at another repository. A failed probe leaves the dirty
/// list empty rather than blocking a usable repository.
fn dirty_files(cwd: &Path) -> Vec<String> {
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .args([
            "--no-optional-locks",
            "-c",
            "core.quotePath=false",
            "status",
            "--porcelain=v1",
            "--untracked-files=normal",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    for key in GIT_REDIRECT_ENV {
        command.env_remove(key);
    }
    let Ok(output) = command.output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut files = BTreeSet::new();
    for line in text.lines() {
        let bytes = line.as_bytes();
        if bytes.len() < 4 {
            continue;
        }
        let raw = &line[3..];
        let path = raw.split_once(" -> ").map_or(raw, |(_, dest)| dest);
        let path = path.trim_start_matches('"').trim_end_matches('"');
        if !path.is_empty() {
            files.insert(path.to_string());
        }
        if files.len() >= MAX_BASELINE_DIRTY_FILES {
            break;
        }
    }
    files.into_iter().collect()
}

/// Capture the workspace baseline once, on a session's first turn.
///
/// # Errors
///
/// Returns [`CoreError::Workspace`] when the workspace directory is missing or
/// unreadable, or when an existing `.git` entry is broken.
pub fn capture_baseline(cwd: &Path) -> Result<WorkspaceBaseline, CoreError> {
    check_workspace_dir(cwd)?;
    let Some(git_dir) = resolve_git_dir(cwd)? else {
        return Ok(WorkspaceBaseline::default());
    };
    let head = read_head(&git_dir)?;
    Ok(WorkspaceBaseline {
        git: true,
        branch: head.branch,
        head: head.head,
        head_ref: head.head_ref,
        dirty_files: dirty_files(cwd),
    })
}

/// Capture a baseline that requires the workspace to be a git repository.
///
/// This is the direct helper for callers that treat a missing `.git` directory
/// as broken. Engine sessions use [`capture_baseline`] so non-git workspaces
/// stay usable.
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
/// Uses only `std::fs` metadata and small HEAD/ref reads. No external `git`
/// process is spawned on the per-turn path.
///
/// # Errors
///
/// Returns [`CoreError::Workspace`] with an actionable message when the
/// workspace directory vanished, when `.git` disappeared after a git baseline
/// was recorded, or when HEAD is broken.
pub fn check_workspace(cwd: &Path, baseline: &WorkspaceBaseline) -> Result<(), CoreError> {
    check_workspace_dir(cwd)?;
    if !baseline.git {
        return Ok(());
    }
    let git_dir = resolve_git_dir(cwd)?.ok_or_else(|| {
        CoreError::Workspace(format!(
            "git directory `.git` is missing from workspace `{}` after the session baseline was recorded; restore the git repository or start a new session",
            cwd.display()
        ))
    })?;
    let head = read_head(&git_dir)?;
    if baseline.head.is_some() && head.head.is_none() {
        return Err(CoreError::Workspace(format!(
            "git HEAD in `{}` no longer resolves to a commit (baseline had `{}`); restore the repository or start a new session",
            cwd.display(),
            baseline.head.as_deref().unwrap_or_default()
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn init_repo(dir: &Path) {
        fs::create_dir_all(dir).expect("create repo dir");
        git(dir, &["init", "-q"]);
        git(dir, &["config", "user.email", "test@example.com"]);
        git(dir, &["config", "user.name", "Test"]);
        fs::write(dir.join("README.md"), "hello\n").expect("write readme");
        git(dir, &["add", "README.md"]);
        git(dir, &["commit", "-q", "-m", "initial"]);
    }

    #[test]
    fn clean_repository_records_branch_head_and_passes_preflight() {
        let temp = tempfile::tempdir().expect("tempdir");
        init_repo(temp.path());
        let baseline = capture_baseline(temp.path()).expect("clean baseline");
        assert!(baseline.git);
        assert!(matches!(
            baseline.branch.as_deref(),
            Some("main") | Some("master")
        ));
        assert!(baseline.head.as_ref().is_some_and(|oid| is_oid(oid)));
        assert!(
            baseline
                .head_ref
                .as_ref()
                .is_some_and(|r| r.starts_with("refs/heads/"))
        );
        assert!(baseline.dirty_files.is_empty());
        check_workspace(temp.path(), &baseline).expect("clean preflight");
        assert!(
            baseline
                .prompt_context()
                .contains("clean tree at session start")
        );
        assert!(baseline.prompt_context().contains("HEAD `"));
    }

    #[test]
    fn dirty_tree_records_initial_dirty_files_once() {
        let temp = tempfile::tempdir().expect("tempdir");
        init_repo(temp.path());
        fs::write(temp.path().join("dirty.txt"), "first\n").expect("write dirty");

        let baseline = capture_baseline(temp.path()).expect("dirty baseline");
        assert_eq!(baseline.dirty_files, vec!["dirty.txt".to_string()]);
        fs::write(temp.path().join("second.txt"), "later\n").expect("write later");
        // The captured baseline is immutable; later edits do not rewrite it.
        check_workspace(temp.path(), &baseline).expect("dirty preflight");
        assert_eq!(baseline.dirty_files, vec!["dirty.txt".to_string()]);
        let context = baseline.prompt_context();
        assert!(context.contains("initial dirty files: `dirty.txt`"));
        assert!(!context.contains("second.txt"));
    }

    #[test]
    fn missing_git_directory_fails_fast_when_git_is_expected() {
        let temp = tempfile::tempdir().expect("tempdir");
        init_repo(temp.path());
        let baseline = capture_baseline(temp.path()).expect("baseline");
        fs::remove_dir_all(temp.path().join(".git")).expect("remove .git");

        let error = check_workspace(temp.path(), &baseline).expect_err("missing .git");
        let message = error.to_string();
        assert!(message.contains("git directory"), "{message}");
        assert!(message.contains("missing"), "{message}");
        assert!(
            capture_git_baseline(temp.path())
                .expect_err("git required")
                .to_string()
                .contains("git directory")
        );
    }

    #[test]
    fn broken_head_fails_fast() {
        let temp = tempfile::tempdir().expect("tempdir");
        init_repo(temp.path());
        let baseline = capture_baseline(temp.path()).expect("baseline");
        fs::write(temp.path().join(".git/HEAD"), "not a valid head\n").expect("corrupt HEAD");

        let error = check_workspace(temp.path(), &baseline).expect_err("broken HEAD");
        assert!(error.to_string().contains("HEAD"), "{error}");
    }

    #[test]
    fn deleted_head_ref_fails_fast() {
        let temp = tempfile::tempdir().expect("tempdir");
        init_repo(temp.path());
        let baseline = capture_baseline(temp.path()).expect("baseline");
        let reference = baseline.head_ref.clone().expect("head ref");
        fs::remove_file(temp.path().join(".git").join(reference)).expect("remove ref");

        let error = check_workspace(temp.path(), &baseline).expect_err("missing ref");
        assert!(error.to_string().contains("no longer resolves"), "{error}");
    }

    #[test]
    fn missing_workspace_directory_fails_fast() {
        let temp = tempfile::tempdir().expect("tempdir");
        init_repo(temp.path());
        let baseline = capture_baseline(temp.path()).expect("baseline");
        let cwd = temp.path().to_path_buf();
        drop(temp);

        let error = check_workspace(&cwd, &baseline).expect_err("vanished workspace");
        assert!(
            error.to_string().contains("missing or inaccessible"),
            "{error}"
        );
    }

    #[test]
    fn non_git_directory_is_handled_gracefully() {
        let temp = tempfile::tempdir().expect("tempdir");
        let baseline = capture_baseline(temp.path()).expect("non-git baseline");
        assert!(!baseline.git);
        assert!(baseline.branch.is_none());
        assert!(baseline.head.is_none());
        assert!(baseline.dirty_files.is_empty());
        check_workspace(temp.path(), &baseline).expect("non-git preflight");
        assert_eq!(
            baseline.prompt_context(),
            "Workspace baseline: no git repository."
        );
    }
}
