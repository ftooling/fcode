// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Multi-repository workspace scanner.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

/// Directories that are never traversed while discovering repositories.
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    ".venv",
    "dist",
    ".git",
    ".next",
    "build",
];

/// A git repository discovered below a workspace root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredRepo {
    /// Directory name of the repository.
    pub name: String,
    /// Absolute (or root-relative) path to the repository.
    pub path: PathBuf,
    /// Repository path relative to the scanned workspace root.
    pub relative_path: String,
    /// Current branch name, when it can be determined.
    pub branch: Option<String>,
    /// Whether the working tree has uncommitted changes.
    pub dirty: bool,
    /// Whether this repository is the scanned root itself.
    pub is_root: bool,
}

/// Summary of all git repositories found in a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceGitSummary {
    /// Root that was scanned.
    pub root: PathBuf,
    /// Whether the scanned root itself is a git repository.
    pub is_root_git: bool,
    /// Discovered repositories in deterministic traversal order.
    pub repos: Vec<DiscoveredRepo>,
}

/// Scan `root` up to `max_depth` for git repositories.
///
/// Symlinks and common build/dependency directories are skipped. Once a
/// directory is recognized as a git repository its children are not scanned.
#[must_use]
pub fn scan_workspace_repos(root: &Path, max_depth: usize) -> WorkspaceGitSummary {
    let mut repos = Vec::new();
    let root_is_git = is_git_repo(root);
    visit(root, root, 0, max_depth, &mut repos);
    WorkspaceGitSummary {
        root: root.to_path_buf(),
        is_root_git: root_is_git,
        repos,
    }
}

fn visit(root: &Path, dir: &Path, depth: usize, max_depth: usize, repos: &mut Vec<DiscoveredRepo>) {
    let is_root = dir == root;
    if is_git_repo(dir) {
        repos.push(describe_repo(root, dir, is_root));
        return;
    }
    if depth >= max_depth {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if SKIP_DIRS.contains(&name.as_ref()) {
                return None;
            }
            let metadata = fs::symlink_metadata(&path).ok()?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return None;
            }
            Some(path)
        })
        .collect();
    children.sort();
    for child in children {
        visit(root, &child, depth + 1, max_depth, repos);
    }
}

fn is_git_repo(dir: &Path) -> bool {
    dir.join(".git").exists()
}

fn describe_repo(root: &Path, dir: &Path, is_root: bool) -> DiscoveredRepo {
    let name = dir.file_name().map_or_else(
        || dir.to_string_lossy().into_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    let relative_path = dir
        .strip_prefix(root)
        .ok()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| ".".to_string());
    DiscoveredRepo {
        name,
        path: dir.to_path_buf(),
        relative_path,
        branch: read_branch(dir),
        dirty: is_dirty(dir),
        is_root,
    }
}

fn resolve_git_dir(dir: &Path) -> Option<PathBuf> {
    let dot_git = dir.join(".git");
    let metadata = fs::symlink_metadata(&dot_git).ok()?;
    if metadata.is_dir() {
        return Some(dot_git);
    }
    if metadata.is_file() {
        let contents = fs::read_to_string(&dot_git).ok()?;
        let target = contents.trim().strip_prefix("gitdir:")?.trim();
        let target_path = Path::new(target);
        if target_path.is_absolute() {
            Some(target_path.to_path_buf())
        } else {
            Some(dir.join(target_path))
        }
    } else {
        None
    }
}

fn read_branch(dir: &Path) -> Option<String> {
    if let Some(git_dir) = resolve_git_dir(dir)
        && let Ok(head) = fs::read_to_string(git_dir.join("HEAD"))
    {
        let head = head.trim();
        if let Some(reference) = head.strip_prefix("ref:") {
            let reference = reference.trim();
            let branch = reference.strip_prefix("refs/heads/").unwrap_or(reference);
            if !branch.is_empty() {
                return Some(branch.to_string());
            }
        } else if !head.is_empty() {
            return Some(head.chars().take(12).collect());
        }
    }
    let output = Command::new("git")
        .args(["-C"])
        .arg(dir)
        .args(["symbolic-ref", "--short", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!branch.is_empty()).then_some(branch)
}

fn is_dirty(dir: &Path) -> bool {
    Command::new("git")
        .args(["-C"])
        .arg(dir)
        .args(["status", "--porcelain"])
        .output()
        .is_ok_and(|output| output.status.success() && !output.stdout.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_init(path: &Path) {
        fs::create_dir_all(path).expect("create repo dir");
        let status = Command::new("git")
            .args(["init", "-q"])
            .arg(path)
            .status()
            .expect("run git init");
        assert!(status.success());
        let status = Command::new("git")
            .args(["-C"])
            .arg(path)
            .args(["config", "user.email", "test@example.com"])
            .status()
            .expect("set email");
        assert!(status.success());
        let status = Command::new("git")
            .args(["-C"])
            .arg(path)
            .args(["config", "user.name", "Test"])
            .status()
            .expect("set name");
        assert!(status.success());
    }

    #[test]
    fn scans_nested_repositories_and_skips_ignored_dirs() {
        let temp = tempfile::tempdir().expect("tempdir");
        let websites = temp.path().join("Websites");
        git_init(&websites.join("alpha"));
        git_init(&websites.join("beta"));
        git_init(&websites.join("gamma"));
        fs::write(websites.join("alpha").join("dirty.txt"), "change").expect("write dirty file");
        git_init(&websites.join("node_modules").join("ignored_repo"));

        let summary = scan_workspace_repos(temp.path(), 2);
        assert!(!summary.is_root_git);
        assert_eq!(summary.repos.len(), 3);
        let names: Vec<&str> = summary
            .repos
            .iter()
            .map(|repo| repo.name.as_str())
            .collect();
        assert!(names.contains(&"alpha"));
        assert!(names.contains(&"beta"));
        assert!(names.contains(&"gamma"));
        let alpha = summary
            .repos
            .iter()
            .find(|repo| repo.name == "alpha")
            .expect("alpha repo");
        assert!(alpha.dirty);
        assert_eq!(alpha.relative_path, "Websites/alpha");
        assert!(!alpha.is_root);
        assert!(alpha.branch.is_some());
        let beta = summary
            .repos
            .iter()
            .find(|repo| repo.name == "beta")
            .expect("beta repo");
        assert!(!beta.dirty);
    }

    #[test]
    fn detects_single_repository_root() {
        let temp = tempfile::tempdir().expect("tempdir");
        git_init(temp.path());

        let summary = scan_workspace_repos(temp.path(), 2);
        assert!(summary.is_root_git);
        assert_eq!(summary.repos.len(), 1);
        assert!(summary.repos[0].is_root);
        assert_eq!(summary.repos[0].relative_path, ".");
    }

    #[test]
    fn empty_non_git_directory_has_no_repos() {
        let temp = tempfile::tempdir().expect("tempdir");
        let summary = scan_workspace_repos(temp.path(), 2);
        assert!(!summary.is_root_git);
        assert!(summary.repos.is_empty());
    }
}
