// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! The `fcode-mcp` executable must speak JSON-RPC on stdout and keep stderr
//! diagnostic-only.

use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

#[tokio::test]
async fn stdio_binary_answers_initialize_and_tools_list_with_clean_framing() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("hello.txt"), "hello\n").expect("write");
    let mut child = Command::new(env!("CARGO_BIN_EXE_fcode-mcp"))
        .arg("--root")
        .arg(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fcode-mcp");
    let mut stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");
    let mut lines = BufReader::new(stdout).lines();

    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "stdio-test", "version": "1"}
        }
    });
    let initialized = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized"
    });
    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
    for frame in [initialize, initialized, list] {
        stdin
            .write_all(format!("{frame}\n").as_bytes())
            .await
            .expect("write frame");
    }
    stdin.flush().await.expect("flush");

    let first = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
        .await
        .expect("initialize timeout")
        .expect("read initialize")
        .expect("initialize line");
    let first: Value = serde_json::from_str(&first).expect("initialize is JSON");
    assert_eq!(first["id"], 1);
    assert_eq!(first["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(first["result"]["serverInfo"]["name"], "fcode-mcp");

    let second = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
        .await
        .expect("tools/list timeout")
        .expect("read tools/list")
        .expect("tools line");
    let second: Value = serde_json::from_str(&second).expect("tools/list is JSON");
    assert_eq!(second["id"], 2);
    let names: Vec<&str> = second["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    assert!(names.contains(&"fcode_read"));
    assert!(names.contains(&"fcode_edit"));

    drop(stdin);
    let output = tokio::time::timeout(Duration::from_secs(10), child.wait_with_output())
        .await
        .expect("server should exit when stdin closes")
        .expect("wait");
    assert!(output.status.success());
    assert!(
        output.stderr.is_empty(),
        "stderr must stay clean: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn stdio_binary_runs_a_native_preset_instead_of_the_full_catalog() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("hello.txt"), "hello\n").expect("write");
    let mut child = Command::new(env!("CARGO_BIN_EXE_fcode-mcp"))
        .args(["--root"])
        .arg(dir.path())
        .args(["--preset", "fcode-filesystem"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fcode-mcp");
    let mut stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");
    let mut lines = BufReader::new(stdout).lines();
    let initialize = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "stdio-preset-test", "version": "1"}
        }
    });
    let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
    for frame in [initialize, initialized, list] {
        stdin
            .write_all(format!("{frame}\n").as_bytes())
            .await
            .expect("write");
    }
    stdin.flush().await.expect("flush");
    let _ = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
        .await
        .expect("initialize")
        .expect("line")
        .expect("initialize line");
    let list = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
        .await
        .expect("list")
        .expect("line")
        .expect("list line");
    let value: Value = serde_json::from_str(&list).expect("json");
    let names: Vec<&str> = value["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("name"))
        .collect();
    assert!(names.contains(&"fcode_read"));
    assert!(!names.contains(&"fcode_git_status"));
    assert!(!names.contains(&"fcode_web_fetch"));
    drop(stdin);
    let output = tokio::time::timeout(Duration::from_secs(10), child.wait_with_output())
        .await
        .expect("exit")
        .expect("wait");
    assert!(output.status.success());
}
