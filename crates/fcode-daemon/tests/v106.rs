// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! v1.0.6 integration tests: vertical packs, declarative panels, session
//! notes, detached turns, workspace locks, and crash recovery.

use std::path::PathBuf;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router, body::Body};
use fcode_core::SessionEngine;
use fcode_daemon::approval::{ApprovalBroker, DaemonApprovalGate};
use fcode_daemon::mcp_session::McpSessionRegistry;
use fcode_daemon::permission::{PermissionMode, PermissionRegistry};
use fcode_daemon::provider_backend::{ProviderBackend, ReqwestTransport};
use fcode_daemon::workspace_lock::{WorkspaceLockError, WorkspaceLockRegistry};
use fcode_daemon::{DaemonState, WorkspaceDispatcher, http};
use fcode_protocol::SessionId;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

type Capture = Arc<Mutex<Vec<Value>>>;

async fn spawn_router(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

fn json_response(body: Value) -> Response {
    (StatusCode::OK, Json(body)).into_response()
}

async fn fake_llm_handler(
    State((requests, delay)): State<(Capture, u64)>,
    Json(body): Json<Value>,
) -> Response {
    requests.lock().expect("llm requests").push(body.clone());
    let has_tool_result = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|message| message["role"] == "tool");
    let last_user = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find(|message| message["role"] == "user")
        .and_then(|message| message["content"].as_str())
        .unwrap_or("")
        .to_string();
    if !has_tool_result && last_user.contains("git-lock") {
        return json_response(json!({
            "id": "chatcmpl-git",
            "model": "model-x",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_git_lock",
                        "type": "function",
                        "function": {
                            "name": "run_command",
                            "arguments": "{\"program\":\"git\",\"args\":[\"commit\",\"--allow-empty\",\"-m\",\"hold\"]}"
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        }));
    }
    if !has_tool_result && last_user.contains("write-shared") {
        return json_response(json!({
            "id": "chatcmpl-write",
            "model": "model-x",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_write_shared",
                        "type": "function",
                        "function": {
                            "name": "write_file",
                            "arguments": "{\"path\":\"shared.txt\",\"content\":\"from session b\"}"
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        }));
    }
    if delay > 0 && !has_tool_result {
        tokio::time::sleep(Duration::from_millis(delay)).await;
    }
    json_response(json!({
        "id": "chatcmpl-final",
        "model": "model-x",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": "final answer"},
            "finish_reason": "stop"
        }]
    }))
}

async fn cwd_bridge_llm_handler(
    State(requests): State<Capture>,
    Json(body): Json<Value>,
) -> Response {
    requests.lock().expect("llm requests").push(body.clone());
    let has_tool_result = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|message| message["role"] == "tool");
    if !has_tool_result {
        return json_response(json!({
            "id": "chatcmpl-cwd-1",
            "model": "model-x",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_cwd_bridge",
                        "type": "function",
                        "function": {
                            "name": "mcp__cwdprobe__fcode_policy_check",
                            "arguments": "{\"path\":\".\"}"
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        }));
    }
    json_response(json!({
        "id": "chatcmpl-cwd-2",
        "model": "model-x",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": "bridge cwd verified"},
            "finish_reason": "stop"
        }]
    }))
}

async fn spawn_fake_llm(delay_ms: u64) -> (String, Capture) {
    let requests: Capture = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/v1/chat/completions", post(fake_llm_handler))
        .with_state((Arc::clone(&requests), delay_ms));
    (spawn_router(app).await, requests)
}

fn load_example_vertical(runtime: &mut fcode_plugin::CordisRuntime) {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let dir = workspace
        .join("examples")
        .join("plugins")
        .join("example-vertical");
    let raw = std::fs::read_to_string(dir.join("fcode-plugin.toml")).expect("read example");
    let manifest = fcode_plugin::parse_manifest(&raw).expect("parse example");
    fcode_plugin::validate_plugin_files(&manifest, &dir).expect("validate files");
    runtime.register(manifest, dir, "builtin", true);
    runtime.start_all().expect("start plugins");
}

struct Harness {
    app: Router,
    state: Arc<DaemonState>,
    base_url: String,
    _dir: tempfile::TempDir,
}

async fn harness(delay_ms: u64, with_example: bool) -> Harness {
    let mut plugins = fcode_plugin::CordisRuntime::new();
    if with_example {
        load_example_vertical(&mut plugins);
    }
    harness_with_runtime(delay_ms, plugins).await
}

async fn harness_with_runtime(delay_ms: u64, plugins: fcode_plugin::CordisRuntime) -> Harness {
    let dir = tempfile::tempdir().expect("tempdir");
    let (llm_url, _requests) = spawn_fake_llm(delay_ms).await;
    let mcp = McpSessionRegistry::new();
    let backend = Arc::new(
        ProviderBackend::new(Arc::new(ReqwestTransport::new().expect("transport")))
            .with_custom_provider(
                "mock",
                format!("{llm_url}/v1"),
                "FCODE_TEST_KEY",
                vec!["model-x".to_string()],
                Vec::new(),
            )
            .expect("custom provider")
            .with_key("FCODE_TEST_KEY", "test-key")
            .with_mcp(Arc::clone(&mcp)),
    );
    let permissions = Arc::new(PermissionRegistry::new());
    let broker = ApprovalBroker::new();
    let gate = Arc::new(
        DaemonApprovalGate::new(Arc::clone(&broker), Arc::clone(&permissions))
            .with_mcp(Arc::clone(&mcp)),
    );
    let locks = Arc::new(WorkspaceLockRegistry::with_config(
        dir.path().join("locks"),
        Duration::from_millis(200),
    ));
    let dispatcher = Arc::new(
        WorkspaceDispatcher::new()
            .with_permissions(Arc::clone(&permissions))
            .with_mcp(Arc::clone(&mcp))
            .with_workspace_locks(Arc::clone(&locks)),
    );
    let engine = SessionEngine::open_with_parts(
        dir.path().join("v106.sqlite3"),
        backend.clone(),
        Some(dispatcher),
        Some(gate),
    )
    .expect("engine");
    let state = Arc::new(
        DaemonState::new(engine)
            .with_provider((*backend).clone())
            .with_mcp(Arc::clone(&mcp))
            .with_mcp_config_file(dir.path().join("mcp.json"))
            .with_permissions(permissions)
            .with_approvals(broker)
            .with_plugins(Arc::new(std::sync::RwLock::new(plugins)))
            .with_workspace_locks(locks),
    );
    let app = http::router(Arc::clone(&state));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let serve_app = app.clone();
    tokio::spawn(async move {
        let _ = axum::serve(listener, serve_app).await;
    });
    Harness {
        app,
        state,
        base_url: format!("http://{addr}"),
        _dir: dir,
    }
}

async fn request_json(
    app: &Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let body = body
        .map(|value| Body::from(value.to_string()))
        .unwrap_or_else(Body::empty);
    let response = app
        .clone()
        .oneshot(builder.body(body).expect("request"))
        .await
        .expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn http_json(
    client: &reqwest::Client,
    method: &str,
    url: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = client.request(
        reqwest::Method::from_bytes(method.as_bytes()).expect("method"),
        url,
    );
    if let Some(body) = body {
        builder = builder.json(&body);
    }
    let response = builder.send().await.expect("request");
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

#[tokio::test]
async fn vertical_pack_listing_activation_prompt_and_action_bar_panel() {
    let harness = harness(0, true).await;
    let (status, listed) = request_json(&harness.app, "GET", "/api/v1/verticals", None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let pack = &listed["vertical_packs"][0];
    assert_eq!(pack["id"], json!("example"));
    assert_eq!(pack["playful_name"], json!("Example Lab"));
    assert_eq!(pack["accent_hex"], json!("#E5484D"));
    assert_eq!(pack["modes"].as_array().expect("modes").len(), 2);
    assert_eq!(pack["panels"].as_array().expect("panels").len(), 5);
    assert_eq!(pack["mcp_bridges"][0]["name"], json!("example-files"));
    assert!(
        pack["system_prompt"]
            .as_str()
            .unwrap_or("")
            .contains("generic example workbench")
    );

    let cwd = harness._dir.path().to_string_lossy().to_string();
    let (status, created) = request_json(
        &harness.app,
        "POST",
        "/api/v1/sessions",
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "auto",
            "vertical": "example",
            "mode": "focus",
            "system_prompt_append": "base rule"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create failed: {created}");
    let session_id = created["session"]["id"].as_str().expect("session id");
    let session_uuid = SessionId::from_str(session_id).expect("uuid");
    assert_eq!(created["vertical"]["vertical"]["id"], json!("example"));
    assert_eq!(created["vertical"]["mode"]["id"], json!("focus"));
    assert_eq!(created["vertical"]["permission_mode"], json!("plan"));
    assert_eq!(
        harness.state.permissions.mode(session_uuid),
        PermissionMode::Plan
    );
    let options = harness.state.engine.session_options(session_uuid);
    let prompt = options.system_prompt_append.expect("combined prompt");
    assert!(prompt.contains("base rule"));
    assert!(prompt.contains("generic example workbench"));
    assert!(prompt.contains("example workbench workflow"));

    let (status, active) = request_json(
        &harness.app,
        "GET",
        &format!("/api/v1/sessions/{session_id}/vertical"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(active["vertical"]["id"], json!("example"));
    assert_eq!(active["mode"]["id"], json!("focus"));

    // Switching modes applies the new permission profile and prompt fragment.
    let (status, switched) = request_json(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/vertical"),
        Some(json!({"vertical": "example", "mode": "execute"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{switched}");
    assert_eq!(switched["permission_mode"], json!("auto-edit"));
    assert_eq!(
        harness.state.permissions.mode(session_uuid),
        PermissionMode::AutoEdit
    );
    assert!(
        harness
            .state
            .engine
            .session_options(session_uuid)
            .system_prompt_append
            .unwrap_or_default()
            .contains("small, verified edits")
    );

    // Permission profiles cannot escalate beyond an explicit runtime mode.
    let (status, denied_create) = request_json(
        &harness.app,
        "POST",
        "/api/v1/sessions",
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "approval-required",
            "vertical": "example",
            "mode": "execute"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{denied_create}");
    assert_eq!(denied_create["code"], json!("permission_profile_denied"));

    let (status, req_session) = request_json(
        &harness.app,
        "POST",
        "/api/v1/sessions",
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "approval-required"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{req_session}");
    let req_id = req_session["session"]["id"].as_str().expect("session id");
    let (status, escalated) = request_json(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{req_id}/permission"),
        Some(json!({"mode": "swarm-auto"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{escalated}");
    assert_eq!(escalated["code"], json!("permission_escalation_denied"));
    let (status, mode_denied) = request_json(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{req_id}/vertical"),
        Some(json!({"vertical": "example", "mode": "execute"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{mode_denied}");
    assert_eq!(mode_denied["code"], json!("permission_profile_denied"));
    assert_eq!(
        harness
            .state
            .permissions
            .mode(SessionId::from_str(req_id).expect("uuid")),
        PermissionMode::Ask
    );

    // Action-bar panel without a source returns its declared actions.
    let (status, panel) = request_json(
        &harness.app,
        "GET",
        &format!("/api/v1/verticals/example/panels/example_badge?cwd={cwd}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{panel}");
    assert_eq!(panel["data"]["kind"], json!("action_bar"));
    assert_eq!(panel["data"]["schema_version"], json!(1));
    assert_eq!(
        panel["data"]["actions"][0]["label"],
        json!("Refresh Status")
    );

    let (status, missing) = request_json(
        &harness.app,
        "GET",
        "/api/v1/verticals/example/panels/nope",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
}

#[tokio::test]
async fn detached_turn_survives_client_disconnect_and_async_completion_is_observable() {
    let harness = harness(450, false).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("client");
    let cwd = harness._dir.path().to_string_lossy().to_string();
    let (status, created) = http_json(
        &client,
        "POST",
        &format!("{}/api/v1/sessions", harness.base_url),
        Some(json!({"cwd": cwd, "model": "mock/model-x", "runtime_mode": "auto"})),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{created}");
    let session_id = created["session"]["id"]
        .as_str()
        .expect("session")
        .to_string();

    // Drop the HTTP request future mid-turn by aborting the request task.
    let prompt_url = format!("{}/api/v1/sessions/{session_id}/prompt", harness.base_url);
    let request_client = client.clone();
    let handle = tokio::spawn(async move {
        let _ = request_client
            .post(prompt_url)
            .json(&json!({"text": "slow disconnect turn"}))
            .send()
            .await;
    });
    tokio::time::sleep(Duration::from_millis(80)).await;
    handle.abort();
    let _ = handle.await;
    assert!(
        harness
            .state
            .turns
            .is_running(SessionId::from_str(&session_id).unwrap())
            || harness
                .state
                .engine
                .events(SessionId::from_str(&session_id).unwrap(), 0, 100)
                .map(|events| events.iter().any(|event| {
                    matches!(
                        event.kind,
                        fcode_protocol::SessionEventKind::AssistantMessage { .. }
                    )
                }))
                .unwrap_or(false),
        "turn must be owned by the daemon task"
    );
    tokio::time::sleep(Duration::from_millis(800)).await;
    let (status, snapshot) = http_json(
        &client,
        "GET",
        &format!("{}/api/v1/sessions/{session_id}", harness.base_url),
        None,
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK);
    let events = snapshot["events"].as_array().expect("events");
    assert!(
        events.iter().any(|event| {
            event["kind"]["type"] == "assistant_message"
                && event["kind"]["data"]["text"] == "final answer"
        }),
        "detached turn must persist final assistant message after client drop: {snapshot}"
    );

    // Async mode returns immediately and the status endpoint exposes completion.
    let (status, accepted) = http_json(
        &client,
        "POST",
        &format!("{}/api/v1/sessions/{session_id}/prompt", harness.base_url),
        Some(json!({"text": "slow async turn", "async": true})),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{accepted}");
    assert_eq!(accepted["accepted"], json!(true));
    let turn_id = accepted["turnId"].as_str().expect("turn id").to_string();
    let mut completed = None;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(80)).await;
        let (_, status_body) = http_json(
            &client,
            "GET",
            &format!(
                "{}/api/v1/sessions/{session_id}/turn?turn_id={turn_id}",
                harness.base_url
            ),
            None,
        )
        .await;
        if status_body["completed"]["status"] == "completed" {
            completed = Some(status_body);
            break;
        }
    }
    let completed = completed.expect("async turn should complete");
    assert_eq!(
        completed["completed"]["outcome"]["assistantText"],
        json!("final answer")
    );
}

#[tokio::test]
async fn session_notes_crud_validation_export_and_delete() {
    let harness = harness(0, false).await;
    let cwd = harness._dir.path().to_string_lossy().to_string();
    let (status, created) = request_json(
        &harness.app,
        "POST",
        "/api/v1/sessions",
        Some(json!({"cwd": cwd, "model": "mock/model-x"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let session_id = created["session"]["id"]
        .as_str()
        .expect("session")
        .to_string();

    let (status, added) = request_json(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/notes"),
        Some(json!({"title": "Stopped before tests", "body": "Run cargo nextest next"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let note_id = added["note"]["id"].as_str().expect("note id").to_string();
    assert_eq!(added["note"]["title"], json!("Stopped before tests"));

    let (status, invalid) = request_json(
        &harness.app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/notes"),
        Some(json!({"title": "   ", "body": ""})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{invalid}");

    let (status, listed) = request_json(
        &harness.app,
        "GET",
        &format!("/api/v1/sessions/{session_id}/notes"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["count"], json!(1));
    assert_eq!(listed["notes"][0]["id"], json!(note_id));

    let (status, exported) = request_json(
        &harness.app,
        "GET",
        &format!("/api/v1/sessions/{session_id}/notes/export"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{exported}");
    let markdown = exported["markdown"].as_str().expect("markdown");
    assert!(markdown.contains("## Session Notes"));
    assert!(markdown.contains("Stopped before tests"));
    assert!(markdown.contains("Run cargo nextest next"));

    let (status, _) = request_json(
        &harness.app,
        "DELETE",
        &format!("/api/v1/sessions/{session_id}/notes/{note_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = request_json(
        &harness.app,
        "DELETE",
        &format!("/api/v1/sessions/{session_id}/notes/{note_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

async fn fake_panel_mcp_handler(
    State((calls, initialize_delay_ms)): State<(Capture, u64)>,
    Json(message): Json<Value>,
) -> Response {
    let method = message["method"].as_str().unwrap_or_default();
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    if method == "initialize" && initialize_delay_ms > 0 {
        tokio::time::sleep(Duration::from_millis(initialize_delay_ms)).await;
    }
    match method {
        "initialize" => json_response(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "fake-panel", "version": "1.0.0"}
            }
        })),
        "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
        "tools/list" => json_response(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": [{
                    "name": "panel",
                    "description": "Return panel JSON",
                    "inputSchema": {"type": "object", "properties": {}}
                }]
            }
        })),
        "tools/call" => {
            calls.lock().expect("mcp calls").push(message.clone());
            let payload = json!({
                "schema_version": 1,
                "kind": "key_value",
                "entries": [{"key": "source", "value": "mcp"}]
            });
            json_response(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{"type": "text", "text": payload.to_string()}]
                }
            }))
        }
        _ => json_response(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": -32601, "message": "method not found"}
        })),
    }
}

#[tokio::test]
async fn vertical_panel_can_fetch_bounded_data_from_a_declared_mcp_tool() {
    let calls: Capture = Arc::new(Mutex::new(Vec::new()));
    let mcp_app = Router::new()
        .route("/mcp", post(fake_panel_mcp_handler))
        .with_state((Arc::clone(&calls), 0u64));
    let mcp_url = format!("{}/mcp", spawn_router(mcp_app).await);

    let plugin_dir = tempfile::tempdir().expect("plugin dir");
    std::fs::write(
        plugin_dir.path().join("fcode-plugin.toml"),
        r##"name = "mcp-vertical"
version = "0.1.0"
description = "MCP panel fixture"
capabilities = ["ui.panels", "mcp.bridge"]

[vertical]
id = "mcpdemo"
display_name = "MCP Demo"
accent_hex = "#E5484D"

[[ui_panels]]
id = "mcp_kv"
title = "MCP Data"
slot = "inspector"
kind = "key_value"
source_mcp_tool = "fake.panel"
refresh_on = "manual"
"##,
    )
    .expect("manifest");
    let raw = std::fs::read_to_string(plugin_dir.path().join("fcode-plugin.toml")).unwrap();
    let manifest = fcode_plugin::parse_manifest(&raw).expect("parse manifest");
    let mut runtime = fcode_plugin::CordisRuntime::new();
    runtime.register(manifest, plugin_dir.path().to_path_buf(), "user", true);
    runtime.start_all().expect("start");
    let harness = harness_with_runtime(0, runtime).await;
    let cwd = harness._dir.path().to_string_lossy().to_string();
    let (status, created) = request_json(
        &harness.app,
        "POST",
        "/api/v1/sessions",
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "auto",
            "trust_mcp": true,
            "mcp_servers": [{
                "name": "fake",
                "transport": "streamable_http",
                "url": mcp_url,
                "timeout_ms": 5000,
                "trusted": true
            }]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create failed: {created}");
    assert_eq!(created["mcp"]["tool_count"], json!(1));
    let session_id = created["session"]["id"].as_str().expect("session");
    let (status, missing) = request_json(
        &harness.app,
        "GET",
        &format!("/api/v1/verticals/mcpdemo/panels/mcp_kv?cwd={cwd}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing}");
    assert_eq!(missing["code"], json!("session_required"));
    let (status, panel) = request_json(
        &harness.app,
        "GET",
        &format!("/api/v1/verticals/mcpdemo/panels/mcp_kv?cwd={cwd}&session_id={session_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "panel failed: {panel}");
    assert_eq!(panel["data"]["entries"][0]["key"], json!("source"));
    assert_eq!(panel["data"]["entries"][0]["value"], json!("mcp"));
    assert_eq!(calls.lock().expect("calls").len(), 1);

    let (status, untrusted_created) = request_json(
        &harness.app,
        "POST",
        "/api/v1/sessions",
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "approval-required",
            "mcp_servers": [{
                "name": "fake",
                "transport": "streamable_http",
                "url": mcp_url,
                "timeout_ms": 5000
            }]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{untrusted_created}");
    assert!(untrusted_created["session"]["id"].as_str().is_some());
    let untrusted_session = untrusted_created["session"]["id"].as_str().unwrap();
    let (status, denied) = request_json(
        &harness.app,
        "GET",
        &format!(
            "/api/v1/verticals/mcpdemo/panels/mcp_kv?cwd={cwd}&session_id={untrusted_session}"
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{denied}");
    assert_eq!(denied["code"], json!("mcp_trust_required"));
    assert_eq!(
        calls.lock().expect("calls").len(),
        1,
        "untrusted panel fetch must not invoke the MCP tool"
    );
    let _ = plugin_dir;
}

#[tokio::test]
async fn vertical_panel_waits_for_mcp_discovery_before_trust_check() {
    let calls: Capture = Arc::new(Mutex::new(Vec::new()));
    let mcp_app = Router::new()
        .route("/mcp", post(fake_panel_mcp_handler))
        .with_state((Arc::clone(&calls), 500u64));
    let mcp_url = format!("{}/mcp", spawn_router(mcp_app).await);

    let plugin_dir = tempfile::tempdir().expect("plugin dir");
    std::fs::write(
        plugin_dir.path().join("fcode-plugin.toml"),
        r##"name = "mcp-vertical"
version = "0.1.0"
description = "MCP panel fixture"
capabilities = ["ui.panels", "mcp.bridge"]

[vertical]
id = "mcpdemo"
display_name = "MCP Demo"
accent_hex = "#E5484D"

[[ui_panels]]
id = "mcp_kv"
title = "MCP Data"
slot = "inspector"
kind = "key_value"
source_mcp_tool = "fake.panel"
refresh_on = "manual"
"##,
    )
    .expect("manifest");
    let raw = std::fs::read_to_string(plugin_dir.path().join("fcode-plugin.toml")).unwrap();
    let manifest = fcode_plugin::parse_manifest(&raw).expect("parse manifest");
    let mut runtime = fcode_plugin::CordisRuntime::new();
    runtime.register(manifest, plugin_dir.path().to_path_buf(), "user", true);
    runtime.start_all().expect("start");
    let harness = harness_with_runtime(0, runtime).await;
    let cwd = harness._dir.path().to_string_lossy().to_string();
    let write_static = |trusted: bool| {
        std::fs::write(
            &harness.state.mcp_config_file,
            json!({
                "servers": [{
                    "name": "fake",
                    "transport": "streamable_http",
                    "url": mcp_url,
                    "timeout_ms": 5000,
                    "trusted": trusted,
                    "enabled": true
                }]
            })
            .to_string(),
        )
        .expect("write mcp.json");
    };
    write_static(true);
    let (status, created) = request_json(
        &harness.app,
        "POST",
        "/api/v1/sessions",
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "approval-required"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create failed: {created}");
    assert_eq!(created["mcp"]["tool_count"], json!(0));
    let session_id = created["session"]["id"].as_str().expect("session");
    let started = std::time::Instant::now();
    let (status, panel) = request_json(
        &harness.app,
        "GET",
        &format!("/api/v1/verticals/mcpdemo/panels/mcp_kv?cwd={cwd}&session_id={session_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "panel failed: {panel}");
    assert!(
        started.elapsed() >= Duration::from_millis(200),
        "panel should wait for pending MCP discovery: {:?}",
        started.elapsed()
    );
    assert_eq!(panel["data"]["entries"][0]["key"], json!("source"));
    assert_eq!(panel["data"]["entries"][0]["value"], json!("mcp"));
    assert_eq!(calls.lock().expect("calls").len(), 1);

    let _ = std::fs::remove_file(fcode_daemon::mcp_session::manifest_cache_path_for(
        &harness.state.mcp_config_file,
    ));
    write_static(false);
    let (status, untrusted_created) = request_json(
        &harness.app,
        "POST",
        "/api/v1/sessions",
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "approval-required"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{untrusted_created}");
    assert_eq!(untrusted_created["mcp"]["tool_count"], json!(0));
    let untrusted_session = untrusted_created["session"]["id"].as_str().unwrap();
    let started = std::time::Instant::now();
    let (status, denied) = request_json(
        &harness.app,
        "GET",
        &format!(
            "/api/v1/verticals/mcpdemo/panels/mcp_kv?cwd={cwd}&session_id={untrusted_session}"
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{denied}");
    assert_eq!(denied["code"], json!("mcp_trust_required"));
    assert!(
        started.elapsed() >= Duration::from_millis(200),
        "panel trust check should wait for pending MCP discovery: {:?}",
        started.elapsed()
    );
    assert_eq!(
        calls.lock().expect("calls").len(),
        1,
        "untrusted panel fetch must not invoke the MCP tool"
    );
    let _ = plugin_dir;
}

#[tokio::test]
async fn vertical_mcp_bridge_uses_canonical_session_workspace_cwd() {
    use std::process::{Command, Stdio};

    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let root = tempfile::tempdir().expect("tempdir");
    let launch_dir = root.path().join("daemon-dir-a");
    let session_dir = root.path().join("session-dir-b");
    let data_dir = root.path().join("data");
    let config_dir = root.path().join("config");
    let plugin_dir = config_dir.join("plugins").join("cwd-vertical");
    std::fs::create_dir_all(&launch_dir).expect("launch dir");
    std::fs::create_dir_all(&session_dir).expect("session dir");
    std::fs::create_dir_all(data_dir.join("ipc")).expect("data dir");
    std::fs::create_dir_all(&plugin_dir).expect("plugin dir");
    // The daemon enables user plugins only from the shared enabled-state file,
    // the same file `fcode plugins enable` writes.
    std::fs::write(
        config_dir.join("plugins-enabled.json"),
        r#"{"enabled":["cwd-vertical"]}"#,
    )
    .expect("enable plugin");
    let canonical_session = dunce::canonicalize(&session_dir).expect("canonical session dir");
    let canonical_launch = dunce::canonicalize(&launch_dir).expect("canonical launch dir");
    assert_ne!(canonical_session, canonical_launch);

    std::fs::write(
        plugin_dir.join("fcode-plugin.toml"),
        r##"name = "cwd-vertical"
version = "0.1.0"
description = "CWD bridge fixture"
capabilities = ["mcp.bridge"]

[vertical]
id = "cwddemo"
display_name = "CWD Demo"
accent_hex = "#E5484D"

[[mcp_bridges]]
name = "cwdprobe"
command = "fcode-mcp"
args = ["--preset", "fcode-filesystem"]
"##,
    )
    .expect("manifest");

    let requests: Capture = Arc::new(Mutex::new(Vec::new()));
    let llm_app = Router::new()
        .route("/v1/chat/completions", post(cwd_bridge_llm_handler))
        .with_state(Arc::clone(&requests));
    let llm_url = spawn_router(llm_app).await;
    std::fs::write(
        config_dir.join("providers.toml"),
        format!(
            "[providers.mock]\nbase_url = \"{llm_url}/v1\"\nwire = \"openai_chat\"\nchat_models = [\"model-x\"]\n"
        ),
    )
    .expect("providers.toml");

    let fcode_bin = PathBuf::from(env!("CARGO_BIN_EXE_fcode"));
    let bin_dir = fcode_bin.parent().expect("bin dir").to_path_buf();
    let mcp_bin = bin_dir.join(if cfg!(windows) {
        "fcode-mcp.exe"
    } else {
        "fcode-mcp"
    });
    assert!(
        mcp_bin.is_file(),
        "expected {} to be built for workspace tests",
        mcp_bin.display()
    );
    let mut path_entries = vec![bin_dir];
    if let Some(existing) = std::env::var_os("PATH") {
        path_entries.extend(std::env::split_paths(&existing));
    }
    let path_env = std::env::join_paths(path_entries).expect("PATH");

    let socket_path = if cfg!(windows) {
        PathBuf::from(format!(r"\\.\pipe\fcode-v106-cwd-{}", std::process::id()))
    } else {
        data_dir.join("ipc").join("fcode.sock")
    };
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("probe port");
        listener.local_addr().expect("addr").port()
    };
    let base = format!("http://127.0.0.1:{port}");
    let mut daemon = KillOnDrop(
        Command::new(env!("CARGO_BIN_EXE_fcode-daemon"))
            .current_dir(&launch_dir)
            .arg("--db")
            .arg(data_dir.join("fcode.sqlite3"))
            .arg("--http")
            .arg(format!("127.0.0.1:{port}"))
            .arg("--socket")
            .arg(&socket_path)
            .env("FCODE_DATA_DIR", &data_dir)
            .env("FCODE_CONFIG_DIR", &config_dir)
            .env("PATH", &path_env)
            .env_remove("VULTR_INFERENCE_API_KEY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(data_dir.join("daemon.err"))
                    .map(Stdio::from)
                    .unwrap_or(Stdio::null()),
            )
            .spawn()
            .expect("spawn daemon"),
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .expect("client");
    let mut healthy = false;
    for _ in 0..300 {
        if let Ok(Some(status)) = daemon.0.try_wait() {
            panic!(
                "daemon exited early with {status}: {}",
                std::fs::read_to_string(data_dir.join("daemon.err")).unwrap_or_default()
            );
        }
        if let Ok(response) = client.get(format!("{base}/healthz")).send().await
            && response.status().is_success()
        {
            healthy = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        healthy,
        "daemon health: {}",
        std::fs::read_to_string(data_dir.join("daemon.err")).unwrap_or_default()
    );

    let (status, created) = http_json(
        &client,
        "POST",
        &format!("{base}/api/v1/sessions"),
        Some(json!({
            "cwd": session_dir.to_string_lossy(),
            "model": "mock/model-x",
            "runtime_mode": "auto",
            "trust_mcp": true,
            "vertical": "cwddemo"
        })),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK, "create failed: {created}");
    assert_eq!(created["vertical"]["vertical"]["id"], json!("cwddemo"));
    assert_eq!(created["vertical"]["mcp_error"], Value::Null, "{created}");
    assert_eq!(
        created["vertical"]["mcp"]["servers"][0]["name"],
        json!("cwdprobe")
    );
    let session_id = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();

    let (status, outcome) = http_json(
        &client,
        "POST",
        &format!("{base}/api/v1/sessions/{session_id}/prompt"),
        Some(json!({
            "text": "verify the vertical bridge working directory",
            "model": "mock/model-x"
        })),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK, "prompt failed: {outcome}");
    assert_eq!(outcome["assistantText"], json!("bridge cwd verified"));

    let captured = requests.lock().expect("llm requests").clone();
    assert!(captured.len() >= 2, "expected MCP tool round trip");
    let last = captured.last().expect("last request");
    let tool_results: Vec<&Value> = last["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|message| message["role"] == "tool")
        .collect();
    assert_eq!(tool_results.len(), 1, "expected one tool result");
    let content = tool_results[0]["content"].as_str().expect("tool content");
    let resolved_text = serde_json::from_str::<Value>(content)
        .ok()
        .and_then(|value| {
            value
                .get("resolved")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| content.trim_matches('"').to_string());
    let resolved = dunce::canonicalize(PathBuf::from(resolved_text)).expect("resolved path");
    assert_eq!(
        resolved, canonical_session,
        "bridge must inherit the session workspace, not the daemon launch directory"
    );
    assert_ne!(resolved, canonical_launch);
    let _ = daemon.0.kill();
}

#[tokio::test]
async fn workspace_lock_queues_bounds_wait_and_cleans_canonical_sidecars() {
    let dir = tempfile::tempdir().expect("tempdir");
    let repo = dir.path().join("repo");
    let nested = repo.join("a").join("b");
    std::fs::create_dir_all(&nested).expect("nested");
    let _ = std::process::Command::new("git")
        .arg("init")
        .arg(&repo)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    let locks = Arc::new(WorkspaceLockRegistry::with_config(
        dir.path().join("locks"),
        Duration::from_millis(150),
    ));
    let first_session = SessionId::new();
    let second_session = SessionId::new();
    let guard = locks
        .acquire(first_session, &nested)
        .await
        .expect("first lock");
    let root = fcode_daemon::workspace_lock::discover_workspace_root(&nested);
    assert_eq!(root, dunce::canonicalize(&repo).unwrap_or(repo.clone()));
    assert!(
        locks.overview()["locks"][0]["locked"]
            .as_bool()
            .unwrap_or(false)
    );
    let busy = locks.acquire(second_session, &repo).await;
    assert!(
        matches!(busy, Err(WorkspaceLockError::Busy { .. })),
        "expected busy"
    );
    let busy_text = busy.expect_err("busy").to_string();
    assert!(busy_text.contains("workspace_lock_busy"), "{busy_text}");
    drop(guard);
    let second = locks
        .acquire(second_session, &repo)
        .await
        .expect("second lock");
    assert!(
        !locks.overview()["locks"][0]["waiters"]
            .as_array()
            .unwrap()
            .contains(&json!(second_session.to_string()))
    );
    drop(second);
    // Unlocked sidecar cleanup removes leftover guard files.
    let sidecars = std::fs::read_dir(locks.dir())
        .map(|entries| entries.flatten().count())
        .unwrap_or(0);
    assert!(sidecars >= 1, "sidecar should exist while lock dir is used");
    locks.cleanup_unlocked_sidecars();
    let remaining = std::fs::read_dir(locks.dir())
        .map(|entries| entries.flatten().count())
        .unwrap_or(0);
    assert_eq!(remaining, 0, "unlocked sidecars must be cleaned");

    assert!(fcode_daemon::workspace_lock::is_mutating_git_command(
        "git",
        &["-C".to_string(), ".".to_string(), "commit".to_string()]
    ));
    assert!(!fcode_daemon::workspace_lock::is_mutating_git_command(
        "git",
        &["status".to_string()]
    ));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn sigkill_mid_mutation_recovers_journal_and_leaves_no_stale_locks() {
    use std::process::{Command, Stdio};

    let root = tempfile::tempdir().expect("tempdir");
    let data_dir = root.path().join("data");
    let config_dir = root.path().join("config");
    let repo = root.path().join("repo");
    let bin_dir = root.path().join("bin");
    std::fs::create_dir_all(data_dir.join("ipc")).expect("data");
    std::fs::create_dir_all(config_dir.join("plugins")).expect("config");
    // The daemon enables user plugins only from the shared enabled-state file,
    // the same file `fcode plugins enable` writes.
    std::fs::write(
        config_dir.join("plugins-enabled.json"),
        r#"{"enabled":["example-vertical"]}"#,
    )
    .expect("enable plugin");
    std::fs::create_dir_all(&repo).expect("repo");
    std::fs::create_dir_all(&bin_dir).expect("bin");

    let fcode_bin = PathBuf::from(env!("CARGO_BIN_EXE_fcode"));
    std::fs::copy(&fcode_bin, bin_dir.join("fcode")).expect("copy fcode bin");

    let example_source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("plugins")
        .join("example-vertical");
    let plugin_target = config_dir.join("plugins").join("example-vertical");
    std::fs::create_dir_all(plugin_target.join("prompts")).expect("plugin dir");
    std::fs::copy(
        example_source.join("fcode-plugin.toml"),
        plugin_target.join("fcode-plugin.toml"),
    )
    .expect("copy manifest");
    std::fs::copy(
        example_source.join("prompts").join("vertical.md"),
        plugin_target.join("prompts").join("vertical.md"),
    )
    .expect("copy prompt");

    let (llm_url, _requests) = spawn_fake_llm(0).await;
    std::fs::write(
        config_dir.join("providers.toml"),
        format!(
            "[providers.mock]\nbase_url = \"{llm_url}/v1\"\nwire = \"openai\"\nchat_models = [\"model-x\"]\ndefault_model = \"model-x\"\n"
        ),
    )
    .expect("providers.toml");

    // Initialize a real git repo with a slow, failing pre-commit hook.
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    };
    git(&["init"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Test"]);
    std::fs::write(repo.join("README.md"), "seed\n").expect("seed");
    git(&["add", "README.md"]);
    let hook = repo.join(".git").join("hooks").join("pre-commit");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\necho started > \"{}\"\nsleep 2\necho done > \"{}\"\nexit 1\n",
            repo.join(".hook-started").display(),
            repo.join(".hook-done").display()
        ),
    )
    .expect("hook");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook).expect("hook meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook, perms).expect("chmod");
    }

    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("probe port");
        listener.local_addr().expect("addr").port()
    };
    let base = format!("http://127.0.0.1:{port}");
    let spawn_daemon = || {
        let mut path = bin_dir.display().to_string();
        if let Ok(existing) = std::env::var("PATH") {
            path.push(':');
            path.push_str(&existing);
        }
        Command::new(env!("CARGO_BIN_EXE_fcode-daemon"))
            .arg("--db")
            .arg(data_dir.join("fcode.sqlite3"))
            .arg("--http")
            .arg(format!("127.0.0.1:{port}"))
            .arg("--socket")
            .arg(data_dir.join("ipc").join("fcode.sock"))
            .env("FCODE_DATA_DIR", &data_dir)
            .env("FCODE_CONFIG_DIR", &config_dir)
            .env("PATH", path)
            .env_remove("VULTR_INFERENCE_API_KEY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .stderr(
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(data_dir.join("daemon.err"))
                    .map(Stdio::from)
                    .unwrap_or(Stdio::null()),
            )
            .spawn()
            .expect("spawn daemon")
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("client");
    let wait_health = |client: reqwest::Client, base: String| async move {
        for _ in 0..300 {
            if let Ok(response) = client.get(format!("{base}/healthz")).send().await
                && response.status().is_success()
            {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    };

    let mut daemon = spawn_daemon();
    assert!(
        wait_health(client.clone(), base.clone()).await,
        "daemon health: {}",
        std::fs::read_to_string(data_dir.join("daemon.err")).unwrap_or_default()
    );
    let cwd = repo.display().to_string();
    let (status, created_a) = http_json(
        &client,
        "POST",
        &format!("{base}/api/v1/sessions"),
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "auto",
            "surface": "cli"
        })),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{created_a}");
    let session_a = created_a["session"]["id"]
        .as_str()
        .expect("session a")
        .to_string();

    // The example vertical panel command is resolved from PATH and validated.
    let (status, panel) = http_json(
        &client,
        "GET",
        &format!("{base}/api/v1/verticals/example/panels/example_status?cwd={cwd}"),
        None,
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK, "panel failed: {panel}");
    assert_eq!(panel["data"]["kind"], json!("status_ledger"));
    assert_eq!(panel["data"]["items"][0]["label"], json!("Pipeline"));

    // Start the slow git mutation turn asynchronously.
    let (status, accepted) = http_json(
        &client,
        "POST",
        &format!("{base}/api/v1/sessions/{session_a}/prompt"),
        Some(json!({"text": "git-lock operation", "async": true})),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{accepted}");
    let started_marker = repo.join(".hook-started");
    let mut started = false;
    for _ in 0..100 {
        if started_marker.exists() {
            started = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(started, "pre-commit hook should start");

    // Second session contends for the same canonical repository lock.
    let (status, created_b) = http_json(
        &client,
        "POST",
        &format!("{base}/api/v1/sessions"),
        Some(json!({
            "cwd": cwd,
            "model": "mock/model-x",
            "runtime_mode": "auto",
            "surface": "cli"
        })),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK, "{created_b}");
    let session_b = created_b["session"]["id"]
        .as_str()
        .expect("session b")
        .to_string();
    let (status, _) = http_json(
        &client,
        "POST",
        &format!("{base}/api/v1/sessions/{session_b}/prompt"),
        Some(json!({"text": "write-shared", "async": true})),
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(250)).await;
    let (_, locks) = http_json(
        &client,
        "GET",
        &format!("{base}/api/v1/workspace-locks"),
        None,
    )
    .await;
    let lock_entry = locks["locks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry["locked"] == json!(true))
        .expect("workspace lock should be held");
    assert_eq!(lock_entry["holder"], json!(session_a));
    assert!(
        lock_entry["waiters"]
            .as_array()
            .is_some_and(|waiters| waiters.contains(&json!(session_b))),
        "second session should queue on the workspace lock: {locks}"
    );
    assert!(
        !repo.join("shared.txt").exists(),
        "queued write must not execute while the lock is held"
    );

    // SIGKILL the daemon mid-mutation (hard crash, no graceful teardown).
    daemon.kill().expect("sigkill daemon");
    let _ = daemon.wait();
    // Let the detached git hook finish its failure path, then confirm no git
    // index lock residue remains.
    for _ in 0..80 {
        if repo.join(".hook-done").exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let git_index_lock = repo.join(".git").join("index.lock");
    assert!(
        !git_index_lock.exists(),
        "git index lock must not remain after crash recovery"
    );

    // Restart the daemon on the same data directory and port.
    let mut restarted = spawn_daemon();
    assert!(
        wait_health(client.clone(), base.clone()).await,
        "restarted daemon health: {}",
        std::fs::read_to_string(data_dir.join("daemon.err")).unwrap_or_default()
    );
    let lock_files: Vec<_> = std::fs::read_dir(data_dir.join("workspace-locks"))
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        lock_files.is_empty(),
        "unlocked workspace lock sidecars must be cleaned on restart: {lock_files:?}"
    );
    assert!(
        !repo.join("shared.txt").exists(),
        "orphan write must not replay"
    );

    for session in [&session_a, &session_b] {
        let (status, snapshot) = http_json(
            &client,
            "GET",
            &format!("{base}/api/v1/sessions/{session}"),
            None,
        )
        .await;
        assert_eq!(status, reqwest::StatusCode::OK, "session recovery failed");
        let events = snapshot["events"].as_array().expect("events");
        assert!(
            events.iter().any(|event| {
                event["kind"]["type"] == "tool_call_completed"
                    && event["kind"]["data"]["ok"] == false
                    && event["kind"]["data"]["output"]
                        .as_str()
                        .unwrap_or("")
                        .contains("indeterminate")
            }),
            "orphaned tool claim must recover as indeterminate: {snapshot}"
        );
    }
    let (status, _) = http_json(
        &client,
        "GET",
        &format!("{base}/api/v1/sessions/{session_a}/notes"),
        None,
    )
    .await;
    assert_eq!(status, reqwest::StatusCode::OK);

    let _ = restarted.kill();
    let _ = restarted.wait();
}
