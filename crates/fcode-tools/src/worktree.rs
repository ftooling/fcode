// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Conflict-safe git worktree lifecycle.
//!
//! Repository discovery uses `gix`; creating/removing worktrees stays on the
//! system `git` CLI because it is a complex write with lock handling.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::ToolsError;

/// One managed worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// Short name.
    pub name: String,
    /// Absolute path.
    pub path: PathBuf,
    /// Branch created for the worktree.
    pub branch: String,
}

/// Inspection result for one managed worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInspection {
    /// Short name.
    pub name: String,
    /// Absolute worktree path.
    pub path: PathBuf,
    /// `fcode/<name>` branch.
    pub branch: String,
    /// Whether staged, unstaged, or untracked changes exist.
    pub dirty: bool,
    /// Whether the index differs from `HEAD`.
    pub staged: bool,
    /// Whether the working tree differs from the index.
    pub unstaged: bool,
    /// Whether untracked files exist.
    pub untracked: bool,
    /// Porcelain paths reported by git status.
    pub changed_files: Vec<String>,
    /// Current short commit id.
    pub head: String,
}

/// Reviewable diff and patch for one managed worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeDiff {
    /// Short name.
    pub name: String,
    /// Absolute worktree path.
    pub path: PathBuf,
    /// `fcode/<name>` branch.
    pub branch: String,
    /// Base commit used for the comparison.
    pub base: String,
    /// Whether staged, unstaged, or untracked changes exist.
    pub dirty: bool,
    /// Whether the index differs from `HEAD`.
    pub staged: bool,
    /// Whether the working tree differs from the index.
    pub unstaged: bool,
    /// Whether untracked files exist.
    pub untracked: bool,
    /// Porcelain paths reported by git status.
    pub changed_files: Vec<String>,
    /// Diffstat text.
    pub stat: String,
    /// Unified patch text, including untracked files.
    pub patch: String,
}

/// Result of applying an explicitly approved worktree patch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeApplication {
    /// Short name.
    pub name: String,
    /// Worktree path that supplied the patch.
    pub path: PathBuf,
    /// Branch that supplied the patch.
    pub branch: String,
    /// Whether the patch was applied.
    pub applied: bool,
    /// Files touched by the patch.
    pub changed_files: Vec<String>,
}

/// Worktree lifecycle manager.
#[derive(Debug, Clone)]
pub struct WorktreeManager {
    root: PathBuf,
    base_dir: PathBuf,
}

impl WorktreeManager {
    /// Discover the repository containing `path`.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::NotRepository`] when no worktree is found.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, ToolsError> {
        let repository = gix::discover(path.as_ref())
            .map_err(|error| ToolsError::NotRepository(error.to_string()))?;
        let workdir = repository
            .workdir()
            .map(Path::to_path_buf)
            .ok_or_else(|| ToolsError::NotRepository("bare repository".to_string()))?;
        let common_dir = canonical_worktree_path(repository.common_dir())
            .unwrap_or_else(|_| repository.common_dir().to_path_buf());
        let root_dir = if common_dir.file_name().and_then(|name| name.to_str()) == Some(".git") {
            common_dir
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(workdir)
        } else {
            workdir
        };
        let root = canonical_worktree_path(&root_dir)?;
        let base_dir = root
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(".fcode-worktrees");
        Ok(Self { root, base_dir })
    }

    /// Repository root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Create a worktree on a new `fcode/<name>` branch.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::WorktreeConflict`] when the path or branch already
    /// exists, and [`ToolsError::Git`] when git rejects the operation.
    pub fn create(&self, name: &str, base: &str) -> Result<Worktree, ToolsError> {
        validate_name(name)?;
        validate_revision(base)?;
        let path = self.base_dir.join(name);
        if path.exists() {
            return Err(ToolsError::WorktreeConflict(path.display().to_string()));
        }
        let branch = format!("fcode/{name}");
        if self.branch_exists(&branch)? {
            return Err(ToolsError::WorktreeConflict(branch));
        }
        std::fs::create_dir_all(&self.base_dir)?;
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["worktree", "add", "-b", &branch])
            .arg(&path)
            .arg(base)
            .output()?;
        if !output.status.success() {
            return Err(ToolsError::Git(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        let path = canonical_worktree_path(&path)?;
        Ok(Worktree {
            name: name.to_string(),
            path,
            branch,
        })
    }

    /// List worktrees created by this manager.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::Git`] when git fails.
    pub fn list(&self) -> Result<Vec<Worktree>, ToolsError> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["worktree", "list", "--porcelain"])
            .output()?;
        if !output.status.success() {
            return Err(ToolsError::Git(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut worktrees = Vec::new();
        let mut path = None;
        let mut branch = None;
        for line in text.lines().chain(std::iter::once("")) {
            if line.is_empty() {
                if let (Some(raw_path), Some(branch)) = (path.take(), branch.take()) {
                    let resolved_path = canonical_worktree_path(Path::new(&raw_path))?;
                    if let Some(name) = resolved_path.file_name().and_then(|name| name.to_str()) {
                        worktrees.push(Worktree {
                            name: name.to_string(),
                            path: resolved_path,
                            branch,
                        });
                    }
                }
                continue;
            }
            if let Some(value) = line.strip_prefix("worktree ") {
                path = Some(value.to_string());
            } else if let Some(value) = line.strip_prefix("branch ") {
                // Strip exactly one `refs/heads/` prefix. A branch whose short
                // name itself starts with `refs/heads/` must stay distinct.
                branch = Some(
                    value
                        .strip_prefix("refs/heads/")
                        .unwrap_or(value)
                        .to_string(),
                );
            }
        }
        Ok(worktrees)
    }

    /// Inspect one managed worktree without changing its index.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::WorktreeNotFound`] for unmanaged entries and
    /// [`ToolsError::Git`] when git status cannot be read.
    pub fn inspect(&self, name: &str) -> Result<WorktreeInspection, ToolsError> {
        let worktree = self.find_managed(name)?;
        self.inspect_entry(&worktree)
    }

    /// Produce a reviewable diff and patch for one managed worktree.
    ///
    /// The comparison starts at the merge base between the repository root
    /// `HEAD` and the worktree branch, so committed and uncommitted changes
    /// both appear. Untracked files are appended as new-file patches.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::WorktreeNotFound`] for unmanaged entries and
    /// [`ToolsError::Git`] when git diff fails.
    pub fn diff(&self, name: &str) -> Result<WorktreeDiff, ToolsError> {
        let worktree = self.find_managed(name)?;
        let inspection = self.inspect_entry(&worktree)?;
        let base = self.base_commit(&worktree)?;
        let mut stat = git_diff_output(
            &worktree.path,
            &["diff", "--stat", "--no-color", &base, "--"],
        )?;
        let mut patch = git_diff_output(&worktree.path, &["diff", "--no-color", &base, "--"])?;
        let untracked = git_output(
            &worktree.path,
            &["ls-files", "--others", "--exclude-standard"],
        )?;
        for file in untracked
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            let file_stat = git_diff_output(
                &worktree.path,
                &[
                    "diff",
                    "--no-index",
                    "--stat",
                    "--no-color",
                    "--",
                    "/dev/null",
                    file,
                ],
            )?;
            if !file_stat.is_empty() {
                stat.push_str(&file_stat);
                if !stat.ends_with('\n') {
                    stat.push('\n');
                }
            }
            let file_patch = git_diff_output(
                &worktree.path,
                &["diff", "--no-index", "--no-color", "--", "/dev/null", file],
            )?;
            if !file_patch.is_empty() {
                patch.push_str(&file_patch);
                if !patch.ends_with('\n') {
                    patch.push('\n');
                }
            }
        }
        Ok(WorktreeDiff {
            name: worktree.name,
            path: worktree.path,
            branch: worktree.branch,
            base,
            dirty: inspection.dirty,
            staged: inspection.staged,
            unstaged: inspection.unstaged,
            untracked: inspection.untracked,
            changed_files: inspection.changed_files,
            stat,
            patch,
        })
    }

    /// Apply a reviewed worktree patch to the repository root.
    ///
    /// Applying never commits, merges, or force-updates branches. It requires
    /// explicit `approved = true` after the caller has shown the diff to a
    /// human reviewer, and it refuses patches that do not apply cleanly.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::WorktreeApprovalRequired`] without explicit
    /// approval, and [`ToolsError::Git`] for empty or conflicting patches.
    pub fn apply(&self, name: &str, approved: bool) -> Result<WorktreeApplication, ToolsError> {
        if !approved {
            return Err(ToolsError::WorktreeApprovalRequired(name.to_string()));
        }
        let diff = self.diff(name)?;
        if diff.patch.trim().is_empty() {
            return Err(ToolsError::Git(format!(
                "worktree `{name}` has no changes to apply"
            )));
        }
        git_apply(&self.root, &diff.patch, true)?;
        git_apply(&self.root, &diff.patch, false)?;
        Ok(WorktreeApplication {
            name: diff.name,
            path: diff.path,
            branch: diff.branch,
            applied: true,
            changed_files: diff.changed_files,
        })
    }

    /// Inspect any listed worktree entry, including the main worktree.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::Git`] when git status cannot be read.
    pub fn inspect_entry(&self, worktree: &Worktree) -> Result<WorktreeInspection, ToolsError> {
        let status = git_output(
            &worktree.path,
            &["status", "--porcelain=v1", "--untracked-files=all"],
        )?;
        let mut staged = false;
        let mut unstaged = false;
        let mut untracked = false;
        let mut changed_files = Vec::new();
        for line in status.lines() {
            if line.len() < 4 {
                continue;
            }
            let bytes = line.as_bytes();
            let index_status = bytes[0] as char;
            let worktree_status = bytes[1] as char;
            if index_status == '?' && worktree_status == '?' {
                untracked = true;
            } else {
                if index_status != ' ' {
                    staged = true;
                }
                if worktree_status != ' ' {
                    unstaged = true;
                }
            }
            let path = line.get(3..).unwrap_or("").to_string();
            if !path.is_empty() {
                changed_files.push(path);
            }
        }
        let head = git_output(&worktree.path, &["rev-parse", "--short", "HEAD"])
            .map(|value| value.trim().to_string())
            .unwrap_or_default();
        Ok(WorktreeInspection {
            name: worktree.name.clone(),
            path: worktree.path.clone(),
            branch: worktree.branch.clone(),
            dirty: staged || unstaged || untracked,
            staged,
            unstaged,
            untracked,
            changed_files,
            head,
        })
    }

    fn find_managed(&self, name: &str) -> Result<Worktree, ToolsError> {
        validate_name(name)?;
        let expected_path = canonical_worktree_path(&self.base_dir.join(name))?;
        let expected_branch = format!("fcode/{name}");
        self.list()?
            .into_iter()
            .find(|worktree| worktree.path == expected_path && worktree.branch == expected_branch)
            .ok_or_else(|| ToolsError::WorktreeNotFound(name.to_string()))
    }

    fn base_commit(&self, worktree: &Worktree) -> Result<String, ToolsError> {
        let root_head = git_output(&self.root, &["rev-parse", "HEAD"])?
            .trim()
            .to_string();
        let worktree_head = git_output(&worktree.path, &["rev-parse", "HEAD"])
            .map(|value| value.trim().to_string())
            .unwrap_or_else(|_| root_head.clone());
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["merge-base", &root_head, &worktree_head])
            .output()?;
        if output.status.success() {
            let merged = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !merged.is_empty() {
                return Ok(merged);
            }
        }
        Ok(root_head)
    }

    /// Remove a managed worktree and delete its `fcode/<name>` branch.
    ///
    /// Only worktrees created by this manager are eligible: the path must be
    /// exactly `<base_dir>/<name>` and the branch must be exactly
    /// `fcode/<name>`. The main worktree, a nested repository, or a worktree
    /// that merely shares a basename is never removed.
    ///
    /// The branch is deleted with `git branch -d` so unmerged commits stop the
    /// deletion; `force` opts into `git branch -D` and `worktree remove
    /// --force`.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::WorktreeNotFound`] for unmanaged entries and
    /// [`ToolsError::Git`] when removal or branch deletion fails.
    pub fn remove(&self, name: &str, force: bool) -> Result<(), ToolsError> {
        let worktree = self.find_managed(name)?;
        let inspection = self.inspect_entry(&worktree)?;
        if inspection.dirty && !force {
            return Err(ToolsError::WorktreeDirty(
                name.to_string(),
                inspection.changed_files.join(", "),
            ));
        }
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(&self.root)
            .args(["worktree", "remove"]);
        if force {
            command.arg("--force");
        }
        let output = command.arg(&worktree.path).output()?;
        if !output.status.success() {
            return Err(ToolsError::Git(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["branch", if force { "-D" } else { "-d" }, &worktree.branch])
            .output()?;
        if !output.status.success() {
            return Err(ToolsError::Git(format!(
                "worktree removed but branch `{}` was kept: {}",
                worktree.branch,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(())
    }

    fn branch_exists(&self, branch: &str) -> Result<bool, ToolsError> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args([
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ])
            .output()?;
        Ok(output.status.success())
    }
}

fn git_output(cwd: &Path, args: &[&str]) -> Result<String, ToolsError> {
    let output = Command::new("git").arg("-C").arg(cwd).args(args).output()?;
    if !output.status.success() {
        return Err(ToolsError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_diff_output(cwd: &Path, args: &[&str]) -> Result<String, ToolsError> {
    let output = Command::new("git").arg("-C").arg(cwd).args(args).output()?;
    if !output.status.success() && output.status.code() != Some(1) {
        return Err(ToolsError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn git_apply(root: &Path, patch: &str, check_only: bool) -> Result<(), ToolsError> {
    let mut command = Command::new("git");
    command.arg("-C").arg(root).args(["apply"]);
    if check_only {
        command.arg("--check");
    }
    command
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(patch.as_bytes())?;
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(ToolsError::Git(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

fn canonical_worktree_path(path: &Path) -> Result<PathBuf, ToolsError> {
    let resolved = crate::policy::resolve_path(path)?;
    #[cfg(windows)]
    {
        let text = resolved.to_string_lossy();
        if let Some(stripped) = text.strip_prefix(r"\\?\") {
            return Ok(PathBuf::from(stripped));
        }
    }
    Ok(resolved)
}

fn validate_revision(revision: &str) -> Result<(), ToolsError> {
    let valid = !revision.is_empty()
        && revision.len() <= 128
        && !revision.starts_with('-')
        && !revision.contains("..")
        && !revision.chars().any(char::is_whitespace)
        && revision
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'/'));
    if valid {
        Ok(())
    } else {
        Err(ToolsError::InvalidRevision(revision.to_string()))
    }
}

fn validate_name(name: &str) -> Result<(), ToolsError> {
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(ToolsError::InvalidWorktreeName(name.to_string()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .env("GIT_AUTHOR_NAME", "fcode")
            .env("GIT_AUTHOR_EMAIL", "fcode@example.test")
            .env("GIT_COMMITTER_NAME", "fcode")
            .env("GIT_COMMITTER_EMAIL", "fcode@example.test")
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn repo_at(path: &Path) {
        git(path, &["init", "-q"]);
        std::fs::write(path.join("README.md"), "hello\n").expect("file");
        git(path, &["add", "."]);
        git(path, &["commit", "-q", "-m", "initial"]);
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("main-repo");
        std::fs::create_dir(&root).expect("repo dir");
        repo_at(&root);
        dir
    }

    #[test]
    fn create_list_and_remove_worktrees() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("feature-a", "HEAD").expect("create");
        assert!(worktree.path.exists());
        assert_eq!(worktree.branch, "fcode/feature-a");
        let listed = manager.list().expect("list");
        assert!(
            listed
                .iter()
                .any(|entry| entry.name == "feature-a" && entry.path == worktree.path)
        );

        assert!(matches!(
            manager.create("feature-a", "HEAD"),
            Err(ToolsError::WorktreeConflict(_))
        ));
        manager.remove("feature-a", true).expect("remove");
        assert!(
            !manager
                .list()
                .expect("list")
                .iter()
                .any(|entry| entry.name == "feature-a")
        );
        assert!(matches!(
            manager.remove("missing", true),
            Err(ToolsError::WorktreeNotFound(_))
        ));
        assert!(matches!(
            manager.create("../escape", "HEAD"),
            Err(ToolsError::InvalidWorktreeName(_))
        ));
    }

    #[test]
    fn remove_never_touches_the_main_or_foreign_worktree() {
        let outer = tempfile::tempdir().expect("tempdir");
        let root = outer.path().join("main-repo");
        std::fs::create_dir(&root).expect("repo dir");
        repo_at(&root);
        let manager = WorktreeManager::open(&root).expect("manager");
        let main_name = "main-repo";
        let main_remove = manager.remove(main_name, true);
        assert!(
            matches!(main_remove, Err(ToolsError::WorktreeNotFound(_))),
            "unexpected main removal result: {main_remove:?}"
        );
        assert!(root.join("README.md").exists());

        let foreign = manager
            .root()
            .parent()
            .expect("parent")
            .join(".fcode-worktrees");
        std::fs::create_dir_all(&foreign).expect("base");
        let foreign_path = foreign.join("foreign");
        git(
            manager.root(),
            &[
                "worktree",
                "add",
                "-b",
                "foreign",
                foreign_path.to_str().expect("path"),
                "HEAD",
            ],
        );
        assert!(matches!(
            manager.remove("foreign", true),
            Err(ToolsError::WorktreeNotFound(_))
        ));
        assert!(foreign_path.exists());
    }

    #[test]
    fn branch_normalization_strips_exactly_one_refs_heads_prefix() {
        let outer = tempfile::tempdir().expect("tempdir");
        let root = outer.path().join("main-repo");
        std::fs::create_dir(&root).expect("repo dir");
        repo_at(&root);
        let manager = WorktreeManager::open(&root).expect("manager");
        let base = manager
            .root()
            .parent()
            .expect("parent")
            .join(".fcode-worktrees");
        std::fs::create_dir_all(&base).expect("base");
        git(&root, &["branch", "refs/heads/fcode/evil", "HEAD"]);
        let foreign = base.join("evil");
        git(
            &root,
            &[
                "worktree",
                "add",
                foreign.to_str().expect("path"),
                "refs/heads/fcode/evil",
            ],
        );
        let listed = manager.list().expect("list");
        let entry = listed
            .iter()
            .find(|entry| entry.path == foreign)
            .expect("foreign worktree listed");
        assert_eq!(
            entry.branch, "refs/heads/fcode/evil",
            "only one refs/heads prefix is stripped"
        );
        assert!(matches!(
            manager.remove("evil", true),
            Err(ToolsError::WorktreeNotFound(_))
        ));
        assert!(foreign.exists());
    }

    #[test]
    fn inspect_and_diff_show_tracked_and_untracked_changes() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("review", "HEAD").expect("create");
        std::fs::write(worktree.path.join("README.md"), "hello\nupdated\n").expect("write");
        std::fs::write(worktree.path.join("new.txt"), "new file\n").expect("write");

        let inspection = manager.inspect("review").expect("inspect");
        assert!(inspection.dirty);
        assert!(!inspection.staged);
        assert!(inspection.unstaged);
        assert!(inspection.untracked);
        assert!(
            inspection
                .changed_files
                .iter()
                .any(|path| path == "README.md")
        );
        assert!(
            inspection
                .changed_files
                .iter()
                .any(|path| path == "new.txt")
        );

        let diff = manager.diff("review").expect("diff");
        assert!(diff.dirty);
        assert!(diff.patch.contains("updated"));
        assert!(diff.patch.contains("new file"));
        assert!(diff.stat.contains("README.md"));
        assert!(diff.stat.contains("new.txt"));
    }

    #[test]
    fn apply_requires_approval_and_never_merges_or_commits() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let head_before = git(manager.root(), &["rev-parse", "HEAD"]);
        let worktree = manager.create("apply-me", "HEAD").expect("create");
        std::fs::write(worktree.path.join("README.md"), "hello\nreviewed\n").expect("write");
        std::fs::write(worktree.path.join("untracked.txt"), "new\n").expect("write");

        assert!(matches!(
            manager.apply("apply-me", false),
            Err(ToolsError::WorktreeApprovalRequired(_))
        ));
        assert_eq!(
            std::fs::read_to_string(manager.root().join("README.md")).expect("read"),
            "hello\n"
        );

        let application = manager.apply("apply-me", true).expect("apply");
        assert!(application.applied);
        assert_eq!(
            std::fs::read_to_string(manager.root().join("README.md")).expect("read"),
            "hello\nreviewed\n"
        );
        assert_eq!(
            std::fs::read_to_string(manager.root().join("untracked.txt")).expect("read"),
            "new\n"
        );
        assert_eq!(git(manager.root(), &["rev-parse", "HEAD"]), head_before);
        assert!(git(manager.root(), &["status", "--porcelain"]).contains("README.md"));
    }

    #[test]
    fn teardown_guards_uncommitted_work_until_forced() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("dirty", "HEAD").expect("create");
        std::fs::write(worktree.path.join("README.md"), "uncommitted\n").expect("write");

        let error = manager.remove("dirty", false).expect_err("dirty guard");
        assert!(matches!(error, ToolsError::WorktreeDirty(_, _)));
        assert!(
            worktree.path.join("README.md").exists(),
            "dirty worktree must survive refused teardown"
        );
        assert!(
            manager
                .list()
                .expect("list")
                .iter()
                .any(|entry| entry.name == "dirty")
        );
        manager.remove("dirty", true).expect("forced remove");
        assert!(!worktree.path.exists());
    }

    #[test]
    fn open_from_linked_worktree_resolves_main_repository_root() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("linked", "HEAD").expect("create");
        let from_worktree = WorktreeManager::open(&worktree.path).expect("open linked");
        assert_eq!(from_worktree.root(), manager.root());
    }

    #[test]
    fn unmerged_branch_is_not_force_deleted_by_default() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path().join("main-repo")).expect("manager");
        let worktree = manager.create("unmerged", "HEAD").expect("create");
        std::fs::write(worktree.path.join("new.txt"), "new\n").expect("write");
        git(&worktree.path, &["add", "new.txt"]);
        git(&worktree.path, &["commit", "-q", "-m", "unmerged work"]);

        let error = manager.remove("unmerged", false).expect_err("safe delete");
        assert!(
            error
                .to_string()
                .contains("branch `fcode/unmerged` was kept"),
            "unexpected error: {error}"
        );
        let branches = git(manager.root(), &["branch", "--list", "fcode/unmerged"]);
        assert!(branches.contains("fcode/unmerged"));
    }
}
