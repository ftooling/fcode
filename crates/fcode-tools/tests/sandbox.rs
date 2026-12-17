// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Real Landlock escape test in a child process.

use std::path::PathBuf;

use fcode_tools::{SandboxPolicy, apply, landlock_supported};

#[test]
fn landlock_blocks_writes_outside_the_workspace() {
    if !landlock_supported() {
        eprintln!("SKIP: Landlock is not available on this kernel");
        return;
    }
    let workspace = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside");
    let outside_file = outside.path().join("escape.txt");
    let output = std::process::Command::new(std::env::current_exe().expect("exe"))
        .args(["--exact", "child_landlock_probe", "--nocapture"])
        .env("FCODE_SANDBOX_CHILD", "1")
        .env("FCODE_SANDBOX_WORKSPACE", workspace.path())
        .env("FCODE_SANDBOX_OUTSIDE", &outside_file)
        .env("FCODE_REQUIRE_SANDBOX", "1")
        .output()
        .expect("spawn child");
    assert!(
        output.status.success(),
        "child failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !outside_file.exists(),
        "the sandboxed child wrote outside the workspace"
    );
}

#[test]
fn child_landlock_probe() {
    if std::env::var("FCODE_SANDBOX_CHILD").as_deref() != Ok("1") {
        return;
    }
    let workspace = PathBuf::from(std::env::var("FCODE_SANDBOX_WORKSPACE").expect("workspace"));
    let outside = PathBuf::from(std::env::var("FCODE_SANDBOX_OUTSIDE").expect("outside"));
    let policy = SandboxPolicy::workspace(&workspace);
    match apply(&policy) {
        Ok(kind) => eprintln!("applied {kind:?}"),
        Err(error) => {
            eprintln!("sandbox unavailable: {error}");
            if std::env::var("FCODE_REQUIRE_SANDBOX").as_deref() == Ok("1") {
                std::process::exit(2);
            }
            return;
        }
    }
    std::fs::write(workspace.join("inside.txt"), "allowed").expect("workspace write");
    let mut null = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .expect("git-compatible /dev/null write");
    use std::io::Write as _;
    null.write_all(b"probe").expect("/dev/null write");
    match std::fs::write(&outside, "escape") {
        Ok(()) => panic!("sandbox allowed an outside write to {}", outside.display()),
        Err(error) => eprintln!("outside write denied: {error}"),
    }
}
