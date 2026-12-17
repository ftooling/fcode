// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Conflict-safe git worktree lifecycle.
//!
//! Repository discovery uses `gix`; creating/removing worktrees stays on the
//! system `git` CLI because it is a complex write with lock handling.

use std::path::{Path, PathBuf};
use std::process::Command;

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
        let root = canonical_worktree_path(&workdir)?;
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
        validate_name(name)?;
        let expected_path = canonical_worktree_path(&self.base_dir.join(name))?;
        let expected_branch = format!("fcode/{name}");
        let worktree = self
            .list()?
            .into_iter()
            .find(|worktree| worktree.path == expected_path && worktree.branch == expected_branch)
            .ok_or_else(|| ToolsError::WorktreeNotFound(name.to_string()))?;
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
        repo_at(dir.path());
        dir
    }

    #[test]
    fn create_list_and_remove_worktrees() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path()).expect("manager");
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
    fn unmerged_branch_is_not_force_deleted_by_default() {
        let dir = repo();
        let manager = WorktreeManager::open(dir.path()).expect("manager");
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
