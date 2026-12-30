// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! End-to-end ACP v1/v2 tests through the real `fcode-acp` stdio binary.

use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};

struct Server {
    child: Child,
    stdin: ChildStdin,
    lines: tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
}

impl Server {
    async fn start(protocol: u8, executor: &str) -> Self {
        Self::start_with_env(protocol, executor, &[]).await
    }

    async fn start_with_env(
        protocol: u8,
        executor: &str,
        envs: &[(&str, &std::path::Path)],
    ) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fcode-acp"));
        command
            .args(["--protocol", &protocol.to_string(), "--executor", executor])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in envs {
            command.env(name, value);
        }
        let mut child = command.spawn().expect("spawn fcode-acp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        Self {
            child,
            stdin,
            lines: BufReader::new(stdout).lines(),
        }
    }

    async fn send(&mut self, value: Value) {
        self.stdin
            .write_all(format!("{value}\n").as_bytes())
            .await
            .expect("write");
        self.stdin.flush().await.expect("flush");
    }

    async fn read(&mut self) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(10), self.lines.next_line())
            .await
            .expect("read timeout")
            .expect("read")
            .expect("line");
        serde_json::from_str(&line).unwrap_or_else(|error| panic!("bad JSON {line}: {error}"))
    }

    async fn response(&mut self, id: u64, notifications: &mut Vec<Value>) -> Value {
        loop {
            let value = self.read().await;
            if value.get("id").and_then(Value::as_u64) == Some(id) {
                return value;
            }
            if value.get("method").and_then(Value::as_str) == Some("session/update") {
                notifications.push(value);
            }
        }
    }

    async fn shutdown(mut self) {
        drop(self.stdin);
        let status = tokio::time::timeout(Duration::from_secs(10), self.child.wait())
            .await
            .expect("server exits")
            .expect("wait");
        assert!(status.success(), "server exit status: {status}");
    }
}

fn initialize_v1() -> Value {
    initialize_v1_with_terminal(true)
}

fn initialize_v1_with_terminal(terminal: bool) -> Value {
    let client_capabilities = if terminal {
        json!({"auth": {"terminal": true}})
    } else {
        json!({})
    };
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": 1,
            "clientCapabilities": client_capabilities,
            "clientInfo": {"name": "acp-test", "version": "1"}
        }
    })
}

fn initialize_v2() -> Value {
    initialize_v2_with_terminal(true)
}

fn initialize_v2_with_terminal(terminal: bool) -> Value {
    let capabilities = if terminal {
        json!({"auth": {"terminal": {}}})
    } else {
        json!({})
    };
    json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": 2,
            "info": {"name": "acp-test", "version": "1"},
            "capabilities": capabilities
        }
    })
}

fn assert_v1_terminal_auth(init: &Value) {
    let methods = init["result"]["authMethods"]
        .as_array()
        .expect("v1 authMethods");
    let terminal = methods
        .iter()
        .find(|method| method["type"] == "terminal")
        .expect("v1 terminal auth method");
    assert_eq!(terminal["id"], "fcode-setup");
    assert_eq!(terminal["name"], "Terminal setup");
    assert_eq!(terminal["args"], json!(["--setup"]));
    assert!(
        terminal["description"]
            .as_str()
            .is_some_and(|text| !text.is_empty())
    );
}

fn assert_v2_terminal_auth(init: &Value) {
    let methods = init["result"]["authMethods"]
        .as_array()
        .expect("v2 authMethods");
    let terminal = methods
        .iter()
        .find(|method| method["type"] == "terminal")
        .expect("v2 terminal auth method");
    assert_eq!(terminal["methodId"], "fcode-setup");
    assert_eq!(terminal["name"], "Terminal setup");
    assert_eq!(terminal["args"], json!(["--setup"]));
    assert!(
        terminal["description"]
            .as_str()
            .is_some_and(|text| !text.is_empty())
    );
}

fn assert_auth_required(error: &Value) {
    assert_eq!(error["error"]["code"], -32000);
    let method = &error["error"]["data"]["authMethods"][0];
    assert_eq!(method["type"], "terminal");
    assert_eq!(method["args"], json!(["--setup"]));
    assert!(
        error["error"]["data"]["message"]
            .as_str()
            .is_some_and(|text| text.contains("fcode acp --setup"))
    );
}

fn assert_auth_required_without_terminal_methods(error: &Value) {
    assert_eq!(error["error"]["code"], -32000);
    assert!(
        error["error"]["data"]["authMethods"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "no terminal method may be advertised without client opt-in: {error}"
    );
    assert!(
        error["error"]["data"]["message"]
            .as_str()
            .is_some_and(|text| text.contains("fcode acp --setup"))
    );
}

fn assert_no_auth_methods(init: &Value) {
    assert!(
        init["result"]["authMethods"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "no auth method may be advertised without client opt-in: {init}"
    );
}

#[tokio::test]
async fn v1_new_session_prompt_streams_agent_chunk_and_end_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut server = Server::start(1, "echo").await;
    server.send(initialize_v1()).await;
    let init = server.response(1, &mut Vec::new()).await;
    assert_eq!(init["result"]["protocolVersion"], 1);
    assert_eq!(init["result"]["agentInfo"]["name"], "fcode");
    assert_v1_terminal_auth(&init);

    server
        .send(json!({
            "jsonrpc": "2.0", "id": 2, "method": "session/new",
            "params": {"cwd": dir.path(), "mcpServers": []}
        }))
        .await;
    let new = server.response(2, &mut Vec::new()).await;
    let session_id = new["result"]["sessionId"].as_str().expect("session id");

    server
        .send(json!({
            "jsonrpc": "2.0", "id": 3, "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{"type": "text", "text": "hello acp v1"}]
            }
        }))
        .await;
    let mut notifications = Vec::new();
    let prompt = server.response(3, &mut notifications).await;
    assert_eq!(prompt["result"]["stopReason"], "end_turn");
    let chunk = notifications
        .iter()
        .find(|value| value["params"]["update"]["sessionUpdate"] == "agent_message_chunk")
        .expect("agent chunk");
    assert!(
        chunk["params"]["update"]["content"]["text"]
            .as_str()
            .expect("text")
            .contains("hello acp v1")
    );
    server.shutdown().await;
}

#[tokio::test]
async fn v2_prompt_echoes_user_message_and_streams_agent_message() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut server = Server::start(2, "echo").await;
    server.send(initialize_v2()).await;
    let init = server.response(1, &mut Vec::new()).await;
    assert_eq!(init["result"]["protocolVersion"], 2);
    assert_eq!(init["result"]["info"]["name"], "fcode");
    assert_v2_terminal_auth(&init);

    server
        .send(json!({
            "jsonrpc": "2.0", "id": 2, "method": "session/new",
            "params": {"cwd": dir.path(), "mcpServers": []}
        }))
        .await;
    let new = server.response(2, &mut Vec::new()).await;
    let session_id = new["result"]["sessionId"].as_str().expect("session id");

    server
        .send(json!({
            "jsonrpc": "2.0", "id": 3, "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{"type": "text", "text": "hello acp v2"}]
            }
        }))
        .await;
    let mut notifications = Vec::new();
    let prompt = server.response(3, &mut notifications).await;
    let message_id = prompt["result"]["messageId"]
        .as_str()
        .expect("prompt response messageId");

    let user = notifications
        .iter()
        .find(|value| value["params"]["update"]["sessionUpdate"] == "user_message")
        .expect("user message update");
    assert_eq!(user["params"]["update"]["messageId"], message_id);
    assert_eq!(
        user["params"]["update"]["content"][0]["text"],
        "hello acp v2"
    );

    let agent = notifications
        .iter()
        .find(|value| value["params"]["update"]["sessionUpdate"] == "agent_message")
        .expect("agent message update");
    assert!(
        agent["params"]["update"]["content"][0]["text"]
            .as_str()
            .expect("agent text")
            .contains("hello acp v2")
    );

    // The prompt response acknowledges the user message; completion arrives as
    // a subsequent idle state update.
    let idle = server.read().await;
    assert_eq!(idle["params"]["update"]["sessionUpdate"], "state_update");
    assert_eq!(idle["params"]["update"]["state"], "idle");
    assert_eq!(idle["params"]["update"]["stopReason"], "end_turn");
    server.shutdown().await;
}

#[tokio::test]
async fn invalid_workspace_and_unconfigured_executor_fail_closed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut server = Server::start(1, "unconfigured").await;
    server.send(initialize_v1()).await;
    let init = server.response(1, &mut Vec::new()).await;
    assert_v1_terminal_auth(&init);

    server
        .send(json!({
            "jsonrpc": "2.0", "id": 2, "method": "session/new",
            "params": {"cwd": "relative/path", "mcpServers": []}
        }))
        .await;
    let error = server.response(2, &mut Vec::new()).await;
    assert_eq!(error["error"]["code"], -32602);

    server
        .send(json!({
            "jsonrpc": "2.0", "id": 3, "method": "session/new",
            "params": {"cwd": dir.path(), "mcpServers": []}
        }))
        .await;
    let new = server.response(3, &mut Vec::new()).await;
    let session_id = new["result"]["sessionId"].as_str().expect("session id");
    server
        .send(json!({
            "jsonrpc": "2.0", "id": 4, "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{"type": "text", "text": "must not be invented"}]
            }
        }))
        .await;
    let mut notifications = Vec::new();
    let error = server.response(4, &mut notifications).await;
    assert_auth_required(&error);
    assert!(notifications.is_empty(), "no fake answer may be streamed");
    server.shutdown().await;
}

#[tokio::test]
async fn initialize_advertises_terminal_setup_only_when_client_opts_in() {
    let mut v1 = Server::start(1, "echo").await;
    v1.send(initialize_v1()).await;
    let init_v1 = v1.response(1, &mut Vec::new()).await;
    assert_v1_terminal_auth(&init_v1);
    v1.shutdown().await;

    let mut v1_plain = Server::start(1, "echo").await;
    v1_plain.send(initialize_v1_with_terminal(false)).await;
    let init_v1_plain = v1_plain.response(1, &mut Vec::new()).await;
    assert_no_auth_methods(&init_v1_plain);
    v1_plain.shutdown().await;

    let mut v2 = Server::start(2, "echo").await;
    v2.send(initialize_v2()).await;
    let init_v2 = v2.response(1, &mut Vec::new()).await;
    assert_v2_terminal_auth(&init_v2);
    v2.shutdown().await;

    let mut v2_plain = Server::start(2, "echo").await;
    v2_plain.send(initialize_v2_with_terminal(false)).await;
    let init_v2_plain = v2_plain.response(1, &mut Vec::new()).await;
    assert_no_auth_methods(&init_v2_plain);
    v2_plain.shutdown().await;
}

#[tokio::test]
async fn version_mismatches_are_rejected_explicitly() {
    let mut v1 = Server::start(1, "echo").await;
    v1.send(initialize_v2()).await;
    // ACP v1 negotiates down: the agent answers with the version it supports.
    let negotiated = v1.response(1, &mut Vec::new()).await;
    assert_eq!(negotiated["result"]["protocolVersion"], 1);
    v1.shutdown().await;

    let mut v2 = Server::start(2, "echo").await;
    v2.send(initialize_v1()).await;
    let error = v2.response(1, &mut Vec::new()).await;
    assert_eq!(error["error"]["code"], -32022);
    v2.shutdown().await;
}

#[tokio::test]
async fn closed_sessions_reject_later_prompts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut server = Server::start(1, "echo").await;
    server.send(initialize_v1()).await;
    server.response(1, &mut Vec::new()).await;
    server
        .send(json!({
            "jsonrpc": "2.0", "id": 2, "method": "session/new",
            "params": {"cwd": dir.path(), "mcpServers": []}
        }))
        .await;
    let new = server.response(2, &mut Vec::new()).await;
    let session_id = new["result"]["sessionId"].as_str().expect("session id");

    server
        .send(json!({
            "jsonrpc": "2.0", "id": 3, "method": "session/close",
            "params": {"sessionId": session_id}
        }))
        .await;
    let closed = server.response(3, &mut Vec::new()).await;
    assert!(closed.get("result").is_some());

    server
        .send(json!({
            "jsonrpc": "2.0", "id": 4, "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{"type": "text", "text": "after close"}]
            }
        }))
        .await;
    let error = server.response(4, &mut Vec::new()).await;
    assert_eq!(error["error"]["code"], -32002);
    server.shutdown().await;
}

#[tokio::test]
async fn v2_unconfigured_executor_emits_terminal_idle_after_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut server = Server::start(2, "unconfigured").await;
    server.send(initialize_v2()).await;
    let init = server.response(1, &mut Vec::new()).await;
    assert_v2_terminal_auth(&init);
    server
        .send(json!({
            "jsonrpc": "2.0", "id": 2, "method": "session/new",
            "params": {"cwd": dir.path(), "mcpServers": []}
        }))
        .await;
    let new = server.response(2, &mut Vec::new()).await;
    let session_id = new["result"]["sessionId"].as_str().expect("session id");

    // `session/new` emits its own initial idle state; consume it first so the
    // failure assertion cannot be satisfied by that earlier notification.
    let initial = server.read().await;
    assert_eq!(initial["params"]["update"]["sessionUpdate"], "state_update");
    assert_eq!(initial["params"]["update"]["state"], "idle");
    assert!(initial["params"]["update"]["stopReason"].is_null());

    server
        .send(json!({
            "jsonrpc": "2.0", "id": 3, "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{"type": "text", "text": "fail closed"}]
            }
        }))
        .await;
    let mut notifications = Vec::new();
    let error = server.response(3, &mut notifications).await;
    assert_auth_required(&error);

    let running = notifications
        .iter()
        .position(|value| {
            value["params"]["update"]["sessionUpdate"] == "state_update"
                && value["params"]["update"]["state"] == "running"
        })
        .expect("prompt must enter running state");
    let idle = notifications
        .iter()
        .enumerate()
        .filter(|(_, value)| {
            value["params"]["update"]["sessionUpdate"] == "state_update"
                && value["params"]["update"]["state"] == "idle"
        })
        .map(|(index, value)| {
            assert!(index > running, "terminal idle must follow running");
            value
        })
        .next()
        .expect("executor failure must still emit a terminal idle state");
    assert!(
        idle["params"]["update"]["stopReason"].is_null(),
        "failed turn has no successful stop reason"
    );
    assert!(
        notifications
            .iter()
            .all(|value| value["params"]["update"]["sessionUpdate"] != "agent_message"),
        "no assistant message on failure"
    );
    server.shutdown().await;
}

#[tokio::test]
async fn auth_required_respects_terminal_capability_for_v1_and_v2() {
    let dir = tempfile::tempdir().expect("tempdir");
    for protocol in [1_u8, 2_u8] {
        let mut server = Server::start(protocol, "unconfigured").await;
        server
            .send(if protocol == 1 {
                initialize_v1_with_terminal(false)
            } else {
                initialize_v2_with_terminal(false)
            })
            .await;
        let init = server.response(1, &mut Vec::new()).await;
        assert_no_auth_methods(&init);
        server
            .send(json!({
                "jsonrpc": "2.0", "id": 2, "method": "session/new",
                "params": {"cwd": dir.path(), "mcpServers": []}
            }))
            .await;
        let new = server.response(2, &mut Vec::new()).await;
        let session_id = new["result"]["sessionId"].as_str().expect("session id");
        if protocol == 2 {
            let initial = server.read().await;
            assert_eq!(initial["params"]["update"]["state"], "idle");
        }
        server
            .send(json!({
                "jsonrpc": "2.0", "id": 3, "method": "session/prompt",
                "params": {
                    "sessionId": session_id,
                    "prompt": [{"type": "text", "text": "fail closed"}]
                }
            }))
            .await;
        let mut notifications = Vec::new();
        let error = server.response(3, &mut notifications).await;
        assert_auth_required_without_terminal_methods(&error);
        server.shutdown().await;
    }
}

#[tokio::test]
async fn auth_required_respects_terminal_capability_for_v1_and_v2() {
    let dir = tempfile::tempdir().expect("tempdir");
    for protocol in [1_u8, 2_u8] {
        let mut server = Server::start(protocol, "unconfigured").await;
        server
            .send(if protocol == 1 {
                initialize_v1_with_terminal(false)
            } else {
                initialize_v2_with_terminal(false)
            })
            .await;
        let init = server.response(1, &mut Vec::new()).await;
        assert_no_auth_methods(&init);
        server
            .send(json!({
                "jsonrpc": "2.0", "id": 2, "method": "session/new",
                "params": {"cwd": dir.path(), "mcpServers": []}
            }))
            .await;
        let new = server.response(2, &mut Vec::new()).await;
        let session_id = new["result"]["sessionId"].as_str().expect("session id");
        if protocol == 2 {
            let initial = server.read().await;
            assert_eq!(initial["params"]["update"]["state"], "idle");
        }
        server
            .send(json!({
                "jsonrpc": "2.0", "id": 3, "method": "session/prompt",
                "params": {
                    "sessionId": session_id,
                    "prompt": [{"type": "text", "text": "fail closed"}]
                }
            }))
            .await;
        let mut notifications = Vec::new();
        let error = server.response(3, &mut notifications).await;
        assert_auth_required_without_terminal_methods(&error);
        server.shutdown().await;
    }
}

#[tokio::test]
async fn v2_auth_login_rejects_terminal_method_and_logout_is_idempotent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = dir.path().join("config").join("fcode");
    let data = dir.path().join("data").join("fcode");
    std::fs::create_dir_all(&config).expect("config dir");
    std::fs::create_dir_all(&data).expect("data dir");
    let providers = config.join("providers.toml");
    let secrets = config.join("secrets.env");
    std::fs::write(&providers, "# keep provider configuration\n").expect("providers.toml");
    std::fs::write(&secrets, "TEST_PROVIDER_API_KEY=keep-me\n").expect("secrets.env");
    let home = dir.path();
    let mut server = Server::start_with_env(
        2,
        "echo",
        &[
            ("HOME", home),
            ("USERPROFILE", home),
            ("FCODE_CONFIG_DIR", &config),
            ("FCODE_DATA_DIR", &data),
            ("XDG_CONFIG_HOME", &dir.path().join("xdg-config")),
            ("XDG_DATA_HOME", &dir.path().join("xdg-data")),
        ],
    )
    .await;
    server.send(initialize_v2()).await;
    let init = server.response(1, &mut Vec::new()).await;
    assert_v2_terminal_auth(&init);

    server
        .send(json!({
            "jsonrpc": "2.0", "id": 2, "method": "session/new",
            "params": {"cwd": dir.path(), "mcpServers": []}
        }))
        .await;
    let new = server.response(2, &mut Vec::new()).await;
    let session_id = new["result"]["sessionId"].as_str().expect("session id");
    let initial = server.read().await;
    assert_eq!(initial["params"]["update"]["state"], "idle");

    // The configured echo executor answers before logout.
    server
        .send(json!({
            "jsonrpc": "2.0", "id": 3, "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{"type": "text", "text": "before logout"}]
            }
        }))
        .await;
    let mut notifications = Vec::new();
    let prompt = server.response(3, &mut notifications).await;
    assert!(
        prompt.get("result").is_some(),
        "configured session must answer before logout: {prompt}"
    );
    let mut saw_idle = notifications.iter().any(|value| {
        value["params"]["update"]["state"] == "idle"
            && value["params"]["update"]["stopReason"] == "end_turn"
    });
    while !saw_idle {
        let value = server.read().await;
        saw_idle = value["params"]["update"]["state"] == "idle"
            && value["params"]["update"]["stopReason"] == "end_turn";
    }

    for (id, method_id) in [(4_u64, "fcode-setup"), (5, "unknown-method")] {
        server
            .send(json!({
                "jsonrpc": "2.0", "id": id, "method": "auth/login",
                "params": {"methodId": method_id}
            }))
            .await;
        let error = server.response(id, &mut Vec::new()).await;
        assert_eq!(error["error"]["code"], -32602, "auth/login: {error}");
    }

    for id in [6_u64, 7] {
        server
            .send(json!({
                "jsonrpc": "2.0", "id": id, "method": "auth/logout",
                "params": {}
            }))
            .await;
        let logout = server.response(id, &mut Vec::new()).await;
        assert_eq!(logout["result"], json!({}), "auth/logout: {logout}");
    }

    // Logout ends this connection's authenticated state without deleting the
    // stored provider configuration.
    server
        .send(json!({
            "jsonrpc": "2.0", "id": 8, "method": "session/prompt",
            "params": {
                "sessionId": session_id,
                "prompt": [{"type": "text", "text": "after logout"}]
            }
        }))
        .await;
    let mut notifications = Vec::new();
    let error = server.response(8, &mut notifications).await;
    assert_auth_required(&error);
    assert!(
        notifications.is_empty(),
        "post-logout rejection must not insert a user message: {notifications:?}"
    );

    assert_eq!(
        std::fs::read_to_string(&providers).expect("providers.toml"),
        "# keep provider configuration\n"
    );
    assert_eq!(
        std::fs::read_to_string(&secrets).expect("secrets.env"),
        "TEST_PROVIDER_API_KEY=keep-me\n"
    );
    server.shutdown().await;
}
