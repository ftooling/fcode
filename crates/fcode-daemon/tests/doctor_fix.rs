// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! CLI coverage for `fcode doctor --fix` and `--yes`: non-interactive runs
//! without `--yes` refuse before writing, `--yes --json` applies safe repairs,
//! and a second run reports nothing to fix.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn binary(baked: PathBuf, name: &str) -> PathBuf {
    if baked.exists() {
        return baked;
    }
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let exe = std::env::current_exe().expect("current exe");
    for dir in exe.ancestors().skip(1).take(2) {
        let candidate = dir.join(&file);
        if candidate.exists() {
            return candidate;
        }
    }
    panic!(
        "cannot find {name}: cargo path {} is not visible from this host and no sibling of {}",
        baked.display(),
        exe.display()
    );
}

fn cli_binary() -> PathBuf {
    binary(PathBuf::from(env!("CARGO_BIN_EXE_fcode")), "fcode")
}

fn run_doctor(root: &Path, args: &[&str]) -> std::process::Output {
    let data = root.join("data");
    let config = root.join("config");
    let runtime = root.join("run");
    Command::new(cli_binary())
        .arg("doctor")
        .args(args)
        .env("FCODE_PROFILE", "rc")
        .env("FCODE_DATA_DIR", &data)
        .env("FCODE_CONFIG_DIR", &config)
        .env("XDG_RUNTIME_DIR", &runtime)
        .stdin(Stdio::null())
        .output()
        .expect("run fcode doctor")
}

#[test]
fn doctor_fix_cli_requires_yes_off_tty_and_is_idempotent() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path();
    let data = root.join("data");
    let config = root.join("config");
    std::fs::create_dir_all(&data).expect("data dir");
    // A pid far outside the range of any real process on every platform.
    let pid_path = data.join("daemon.pid");
    std::fs::write(&pid_path, "4294967290").expect("write stale pid");

    let refused = run_doctor(root, &["--fix", "--json"]);
    assert!(
        !refused.status.success(),
        "non-tty without --yes must fail: {refused:?}"
    );
    let refused_err = String::from_utf8_lossy(&refused.stderr);
    assert!(
        refused_err.contains("interactive terminal"),
        "{refused_err}"
    );
    assert!(refused_err.contains("--yes"), "{refused_err}");
    assert!(!config.exists(), "declined run must not create config");
    assert!(pid_path.exists(), "declined run must not remove pid");

    let applied = run_doctor(root, &["--fix", "--yes", "--json"]);
    assert!(
        applied.status.success(),
        "fix --yes failed: stdout={} stderr={}",
        String::from_utf8_lossy(&applied.stdout),
        String::from_utf8_lossy(&applied.stderr)
    );
    let payload: serde_json::Value =
        serde_json::from_slice(&applied.stdout).expect("doctor fix JSON");
    assert_eq!(payload["ok"], serde_json::json!(true));
    assert_eq!(payload["changed"], serde_json::json!(true));
    assert_eq!(payload["nothing_to_fix"], serde_json::json!(false));
    assert!(config.is_dir(), "config directory created");
    assert!(!pid_path.exists(), "stale pid removed");

    let clean = run_doctor(root, &["--fix", "--yes", "--json"]);
    assert!(clean.status.success(), "second run failed: {clean:?}");
    let clean_payload: serde_json::Value =
        serde_json::from_slice(&clean.stdout).expect("clean JSON");
    assert_eq!(clean_payload["ok"], serde_json::json!(true));
    assert_eq!(clean_payload["changed"], serde_json::json!(false));
    assert_eq!(clean_payload["nothing_to_fix"], serde_json::json!(true));
}
