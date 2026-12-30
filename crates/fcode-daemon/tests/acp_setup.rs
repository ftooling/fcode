// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Non-interactive `fcode acp --setup` guidance.

use std::process::{Command, Stdio};

#[test]
fn acp_setup_without_a_terminal_prints_the_commands_to_run_instead() {
    let dir = tempfile::tempdir().expect("tempdir");
    let data = dir.path().join("data");
    let config = dir.path().join("config");
    let output = Command::new(env!("CARGO_BIN_EXE_fcode"))
        .args(["acp", "--setup"])
        .env("FCODE_DATA_DIR", &data)
        .env("FCODE_CONFIG_DIR", &config)
        .env("HOME", dir.path())
        .env("USERPROFILE", dir.path())
        .env("XDG_DATA_HOME", dir.path().join("xdg-data"))
        .env("XDG_CONFIG_HOME", dir.path().join("xdg-config"))
        .env_remove("VULTR_INFERENCE_API_KEY")
        .stdin(Stdio::null())
        .output()
        .expect("run fcode acp --setup");
    assert!(
        !output.status.success(),
        "non-interactive setup must fail instead of pretending to configure"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("fcode providers connect <id>"),
        "guidance must name the provider connect command: {stderr}"
    );
    assert!(
        stderr.contains("--key-env <ENV>"),
        "guidance must show the non-interactive key option: {stderr}"
    );
    assert!(
        !data.join("daemon.pid").exists(),
        "setup must reject before starting the daemon: {stderr}"
    );
}
