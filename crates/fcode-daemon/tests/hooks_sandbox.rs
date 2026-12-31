// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

#![cfg(unix)]

use std::process::Command;

#[test]
fn real_daemon_sandbox_exec_confines_hook_writes_to_workspace() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("workspace");
    let outside = dir.path().join("outside.txt");
    std::fs::create_dir_all(&workspace).expect("workspace");

    let script = format!("printf pwned > {}", outside.display());
    let status = Command::new(env!("CARGO_BIN_EXE_fcode-daemon"))
        .arg("sandbox-exec")
        .arg("--no-network")
        .arg(&workspace)
        .arg("--")
        .arg("sh")
        .arg("-c")
        .arg(&script)
        .status()
        .expect("run sandbox-exec");

    assert!(
        !status.success(),
        "sandboxed hook command should fail when writing outside workspace: {status:?}"
    );
    assert!(
        !outside.exists(),
        "hook wrote outside the workspace despite OS sandbox"
    );
}

#[test]
fn real_daemon_sandbox_exec_allows_writes_inside_workspace() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("workspace");
    let inside = workspace.join("inside.txt");
    std::fs::create_dir_all(&workspace).expect("workspace");

    let script = format!("printf ok > {}", inside.display());
    let status = Command::new(env!("CARGO_BIN_EXE_fcode-daemon"))
        .arg("sandbox-exec")
        .arg("--no-network")
        .arg(&workspace)
        .arg("--")
        .arg("sh")
        .arg("-c")
        .arg(&script)
        .status()
        .expect("run sandbox-exec");

    assert!(
        status.success(),
        "sandboxed command should write inside workspace: {status:?}"
    );
    assert_eq!(std::fs::read_to_string(&inside).expect("read inside"), "ok");
}
