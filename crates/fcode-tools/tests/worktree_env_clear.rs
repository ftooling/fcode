// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Managed git must ignore repository redirect variables the calling process
//! carries. Skipping a variable in the environment copy loop does not remove
//! it from the environment the child inherits, so only clearing the
//! environment first keeps `-C` authoritative. The poisoned environment is
//! applied to a re-executed child (this workspace forbids `unsafe`, so
//! process-wide mutation is not available), mirroring the pattern of
//! `tests/sandbox.rs`.

use std::path::Path;

use fcode_tools::WorktreeManager;

fn git(cwd: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        // Never depend on the machine's global identity: the commit in this
        // test must succeed on a host with no user/system git configuration.
        .env("GIT_AUTHOR_NAME", "fcode")
        .env("GIT_AUTHOR_EMAIL", "fcode@example.test")
        .env("GIT_COMMITTER_NAME", "fcode")
        .env("GIT_COMMITTER_EMAIL", "fcode@example.test")
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn managed_git_ignores_inherited_repository_redirect_variables() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("main-repo");
    std::fs::create_dir(&root).expect("repo dir");
    git(&root, &["init", "-q"]);
    std::fs::write(root.join("README.md"), "hello\n").expect("file");
    git(&root, &["add", "."]);
    git(&root, &["commit", "-q", "-m", "initial"]);
    let manager = WorktreeManager::open(&root).expect("manager");
    let worktree = manager.create("lane", "HEAD").expect("create");
    std::fs::write(worktree.path.join("README.md"), "hello\nupdated\n").expect("edit");

    let output = std::process::Command::new(std::env::current_exe().expect("exe"))
        .args([
            "--exact",
            "child_poisoned_worktree_git_probe",
            "--nocapture",
        ])
        .env("FCODE_WORKTREE_ENV_CHILD", "1")
        .env("FCODE_WORKTREE_ENV_REPO", &root)
        .env("GIT_DIR", root.join("definitely-not-a-git-dir"))
        .env("GIT_INDEX_FILE", root.join("definitely-not-an-index"))
        .env("GIT_CONFIG_PARAMETERS", "'core.bigFileThreshold=1'")
        .output()
        .expect("spawn child");
    assert!(
        output.status.success(),
        "child failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn child_poisoned_worktree_git_probe() {
    if std::env::var("FCODE_WORKTREE_ENV_CHILD").as_deref() != Ok("1") {
        return;
    }
    // The harness environment now carries redirect variables that would make
    // every plain `git -C <repo>` call operate on the wrong repository or
    // index. A managed diff must be unaffected by them.
    let root = std::path::PathBuf::from(
        std::env::var("FCODE_WORKTREE_ENV_REPO").expect("poisoned child repo"),
    );
    let manager = WorktreeManager::open(&root).expect("open with poisoned environment");
    let diff = manager
        .diff("lane")
        .expect("managed git must ignore inherited redirect variables");
    assert!(diff.patch.contains("README.md"), "{}", diff.patch);
}
