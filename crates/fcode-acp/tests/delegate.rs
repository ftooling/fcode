// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! End-to-end launch delegation through the real `fcode-acp` binary.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};

#[test]
fn plain_launch_replaces_process_and_forwards_exit_code() {
    let dir = tempfile::tempdir().expect("tempdir");
    let acp = dir.path().join("fcode-acp");
    let fcode = dir.path().join("fcode");
    let log = dir.path().join("fcode.log");

    std::fs::copy(env!("CARGO_BIN_EXE_fcode-acp"), &acp).expect("copy fcode-acp");
    std::fs::write(
        &fcode,
        "#!/bin/sh\nprintf '%s\\n' \"$$\" \"$@\" > \"$FCODE_ACP_TEST_LOG\"\necho delegated\nexit 42\n",
    )
    .expect("write fake fcode");
    let mut permissions = std::fs::metadata(&fcode).expect("metadata").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&fcode, permissions).expect("chmod fake fcode");

    let child = Command::new(&acp)
        .args(["--protocol", "2"])
        .env("FCODE_ACP_TEST_LOG", &log)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fcode-acp");
    let launcher_pid = child.id();
    let output = child.wait_with_output().expect("wait fcode-acp");

    assert_eq!(
        output.status.code(),
        Some(42),
        "exit status: {}, stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "delegated\n");
    let recorded = std::fs::read_to_string(&log).expect("fake fcode log");
    let lines: Vec<&str> = recorded.lines().collect();
    let launcher_pid = launcher_pid.to_string();
    assert_eq!(
        lines.first().copied(),
        Some(launcher_pid.as_str()),
        "fcode acp must replace the launcher instead of running as a child: {lines:?}"
    );
    assert_eq!(lines.get(1).copied(), Some("acp"));
    assert_eq!(lines.get(2).copied(), Some("--protocol"));
    assert_eq!(lines.get(3).copied(), Some("2"));
}
