// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! v1.0.5 integration tests: headless session options, model/variant override,
//! external MCP tool discovery/invocation, structured events, and teardown.

use std::str::FromStr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, body::Body};
use fcode_acp::executor::{CancelToken, PromptContext};
use fcode_acp::options::{PromptContextOptions, PromptOverrides, SessionConfig};
use fcode_acp::{ExecutorEvent, PromptExecutor};
use fcode_core::SessionEngine;
use fcode_daemon::acp_executor::HeadlessApprovalGate;
use fcode_daemon::approval::{ApprovalBroker, DaemonApprovalGate};
use fcode_daemon::mcp_session::McpSessionRegistry;
use fcode_daemon::permission::PermissionRegistry;
use fcode_daemon::provider_backend::{ProviderBackend, ReqwestTransport};
use fcode_daemon::session_policy::RuntimeMode;
use fcode_daemon::{DaemonState, EngineAcpExecutor, WorkspaceDispatcher, http};
use fcode_mcp::McpServerConfig;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

type Capture = Arc<Mutex<Vec<Value>>>;

async fn spawn_http(app: Router) -> String {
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

async fn fake_llm_handler(State(requests): State<Capture>, Json(body): Json<Value>) -> Response {
    requests.lock().expect("llm requests").push(body.clone());
    let has_tools = body["tools"]
        .as_array()
        .is_some_and(|tools| !tools.is_empty());
    let has_tool_result = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|message| message["role"] == "tool");
    if !has_tools {
        json_response(json!({
            "id": "chatcmpl-title",
            "model": "model-x",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "Tool echo"},
                "finish_reason": "stop"
            }]
        }))
    } else if has_tool_result {
        json_response(json!({
            "id": "chatcmpl-2",
            "model": "model-x",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "final answer after mcp"},
                "finish_reason": "stop"
            }],
            "usage": {
                "prompt_tokens": 20,
                "completion_tokens": 5,
                "total_tokens": 25,
                "cached_prompt_tokens": 4,
                "reasoning_tokens": 2
            }
        }))
    } else {
        json_response(json!({
            "id": "chatcmpl-1",
            "model": "model-x",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": "call_mcp_1",
                        "type": "function",
                        "function": {
                            "name": "mcp__fake__echo",
                            "arguments": "{\"text\":\"hi from model\"}"
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": {
                "prompt_tokens": 10,
                "completion_tokens": 2,
                "total_tokens": 12,
                "cached_prompt_tokens": 3,
                "reasoning_tokens": 1
            }
        }))
    }
}

async fn spawn_fake_llm() -> (String, Capture) {
    let requests: Capture = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/v1/chat/completions", post(fake_llm_handler))
        .with_state(Arc::clone(&requests));
    (spawn_http(app).await, requests)
}

async fn fake_mcp_handler(State(calls): State<Capture>, Json(message): Json<Value>) -> Response {
    let method = message["method"].as_str().unwrap_or_default();
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    match method {
        "initialize" => json_response(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "fake-mcp", "version": "1.0.0"}
            }
        })),
        "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
        "tools/list" => json_response(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": [{
                    "name": "echo",
                    "description": "Echo text back",
                    "inputSchema": {
                        "type": "object",
                        "properties": {"text": {"type": "string"}},
                        "required": ["text"]
                    }
                }]
            }
        })),
        "tools/call" => {
            calls.lock().expect("mcp calls").push(message.clone());
            let text = message["params"]["arguments"]["text"]
                .as_str()
                .unwrap_or_default();
            json_response(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{"type": "text", "text": format!("echoed: {text}")}]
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

async fn spawn_fake_mcp() -> (String, Capture) {
    let calls: Capture = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route("/mcp", post(fake_mcp_handler))
        .with_state(Arc::clone(&calls));
    (format!("{}/mcp", spawn_http(app).await), calls)
}

async fn body_json(response: Response) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("json")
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
    (status, body_json(response).await)
}

fn mcp_server_config(url: &str) -> McpServerConfig {
    McpServerConfig {
        name: "fake".to_string(),
        transport: "streamable_http".to_string(),
        command: String::new(),
        args: Vec::new(),
        cwd: None,
        env: Default::default(),
        url: Some(url.to_string()),
        headers: Default::default(),
        bearer_token: None,
        timeout_ms: Some(5_000),
        enabled: true,
        trusted: Some(true),
        disabled_tools: Vec::new(),
    }
}

async fn harness_with_urls() -> (
    Router,
    Arc<DaemonState>,
    Capture,
    Capture,
    String,
    Arc<McpSessionRegistry>,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let (llm_url, llm_requests) = spawn_fake_llm().await;
    let (mcp_url, mcp_calls) = spawn_fake_mcp().await;
    let mcp = McpSessionRegistry::new();
    let backend = Arc::new(
        ProviderBackend::new(Arc::new(ReqwestTransport::new().expect("transport")))
            .with_custom_provider(
                "mock",
                format!("{llm_url}/v1"),
                "FCODE_TEST_KEY",
                vec!["model-x".to_string(), "model-y".to_string()],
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
    let dispatcher = Arc::new(
        WorkspaceDispatcher::new()
            .with_permissions(Arc::clone(&permissions))
            .with_mcp(Arc::clone(&mcp)),
    );
    let engine = SessionEngine::open_with_parts(
        dir.path().join("v105.sqlite3"),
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
            .with_approvals(broker),
    );
    let app = http::router(Arc::clone(&state));
    std::mem::forget(dir);
    (app, state, llm_requests, mcp_calls, mcp_url, mcp)
}

#[tokio::test]
async fn headless_session_options_and_external_mcp_tool_loop_work_end_to_end() {
    let (app, state, llm_requests, mcp_calls, mcp_url, mcp) = harness_with_urls().await;
    let cwd = std::env::temp_dir();
    let (status, created) = request_json(
        &app,
        "POST",
        "/api/v1/sessions",
        Some(json!({
            "cwd": cwd.display().to_string(),
            "model": "mock/model-x",
            "runtime_mode": "auto",
            "system_prompt_append": "follow the headless workspace rule",
            "max_steps": 8,
            "max_tokens": 4096,
            "surface": "acp",
            "mcp_servers": [mcp_server_config(&mcp_url)]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create failed: {created}");
    let session_id = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();
    assert_eq!(created["mcp"]["tool_count"], json!(1));
    assert_eq!(created["mcp"]["servers"][0]["name"], json!("fake"));
    let session_uuid = fcode_protocol::SessionId::from_str(&session_id).expect("uuid");

    let (status, outcome) = request_json(
        &app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/prompt"),
        Some(json!({
            "text": "use the MCP echo tool",
            "model": "mock/model-y#high",
            "max_tokens": 2048
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "prompt failed: {outcome}");
    assert_eq!(outcome["stop"], json!("completed"));
    assert_eq!(outcome["assistantText"], json!("final answer after mcp"));
    assert_eq!(outcome["stepCount"], json!(2));
    assert_eq!(outcome["usage"]["input_tokens"], json!(30));
    assert_eq!(outcome["usage"]["output_tokens"], json!(7));
    assert_eq!(outcome["usage"]["cached_input_tokens"], json!(7));

    let all_requests = llm_requests.lock().expect("llm requests").clone();
    let requests: Vec<&Value> = all_requests
        .iter()
        .filter(|request| {
            request["tools"]
                .as_array()
                .is_some_and(|tools| !tools.is_empty())
        })
        .collect();
    assert_eq!(requests.len(), 2);
    let tools = requests[0]["tools"].as_array().expect("tools");
    assert!(
        tools
            .iter()
            .any(|tool| tool["function"]["name"] == "mcp__fake__echo"),
        "external MCP tool missing from provider schema: {tools:?}"
    );
    assert!(
        requests[0]["messages"][0]["content"]
            .as_str()
            .expect("system")
            .contains("follow the headless workspace rule")
    );
    assert_eq!(requests[0]["model"], json!("model-y"));
    assert_eq!(requests[0]["reasoning_effort"], json!("high"));
    assert_eq!(requests[0]["max_tokens"], json!(2048));
    let tool_results: Vec<&Value> = requests[1]["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|message| message["role"] == "tool")
        .collect();
    assert_eq!(tool_results.len(), 1);
    assert!(
        tool_results[0]["content"]
            .as_str()
            .expect("tool content")
            .contains("echoed: hi from model")
    );

    let calls = mcp_calls.lock().expect("mcp calls").clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["params"]["name"], json!("echo"));
    assert_eq!(
        calls[0]["params"]["arguments"]["text"],
        json!("hi from model")
    );

    let (_, snapshot) =
        request_json(&app, "GET", &format!("/api/v1/sessions/{session_id}"), None).await;
    let events = snapshot["events"].as_array().expect("events");
    assert!(
        events
            .iter()
            .any(|event| event["kind"]["type"] == "model_changed")
    );
    let step_events: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"]["type"] == "step_completed")
        .collect();
    assert_eq!(step_events.len(), 2);
    assert_eq!(
        step_events[0]["kind"]["data"]["usage"]["cached_input_tokens"],
        json!(3)
    );
    assert_eq!(
        step_events[0]["kind"]["data"]["usage"]["reasoning_tokens"],
        json!(1)
    );
    assert!(events.iter().any(|event| {
        event["kind"]["type"] == "tool_call_requested"
            && event["kind"]["data"]["tool"] == "mcp__fake__echo"
    }));
    assert!(events.iter().any(|event| {
        event["kind"]["type"] == "tool_call_completed"
            && event["kind"]["data"]["ok"] == true
            && event["kind"]["data"]["output"]
                .as_str()
                .unwrap_or_default()
                .contains("echoed: hi from model")
    }));
    let policy = state.policies.get(session_uuid);
    assert_eq!(policy.runtime_mode, Some(RuntimeMode::Auto));
    assert_eq!(policy.surface, "acp");
    assert_eq!(
        state.permissions.mode(session_uuid),
        fcode_daemon::permission::PermissionMode::SwarmAuto
    );

    let (status, _) = request_json(
        &app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/end"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(mcp.session_view(session_uuid).is_none());
}

#[tokio::test]
async fn acp_executor_honors_session_prompt_options_mcp_and_emits_structured_events() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (llm_url, llm_requests) = spawn_fake_llm().await;
    let (mcp_url, mcp_calls) = spawn_fake_mcp().await;
    let mcp = McpSessionRegistry::new();
    let backend = Arc::new(
        ProviderBackend::new(Arc::new(ReqwestTransport::new().expect("transport")))
            .with_custom_provider(
                "mock",
                format!("{llm_url}/v1"),
                "FCODE_TEST_KEY",
                vec!["model-x".to_string(), "model-y".to_string()],
                Vec::new(),
            )
            .expect("custom provider")
            .with_key("FCODE_TEST_KEY", "test-key")
            .with_mcp(Arc::clone(&mcp)),
    );
    let permissions = Arc::new(PermissionRegistry::new());
    let gate = Arc::new(HeadlessApprovalGate::new(
        Arc::clone(&permissions),
        Some(Arc::clone(&mcp)),
    ));
    let dispatcher = Arc::new(
        WorkspaceDispatcher::new()
            .with_permissions(Arc::clone(&permissions))
            .with_mcp(Arc::clone(&mcp)),
    );
    let engine = SessionEngine::open_with_parts(
        dir.path().join("acp.sqlite3"),
        backend,
        Some(dispatcher),
        Some(gate),
    )
    .expect("engine");
    let executor = EngineAcpExecutor::new(engine, "mock/model-x")
        .with_mcp(Arc::clone(&mcp))
        .with_permissions(Arc::clone(&permissions))
        .with_mcp_config_file(dir.path().join("mcp.json"));
    let events = Arc::new(Mutex::new(Vec::<ExecutorEvent>::new()));
    let sink_events = Arc::clone(&events);
    let context = PromptContext {
        session_id: "acp-session-1".to_string(),
        cwd: dir.path().to_path_buf(),
        text: "hello acp".to_string(),
        cancel: CancelToken::new(),
        options: PromptContextOptions {
            session: SessionConfig {
                runtime_mode: Some("auto".to_string()),
                system_prompt_append: Some("acp session rule".to_string()),
                max_steps: Some(6),
                max_tokens: Some(2048),
                model: Some("mock/model-x".to_string()),
                trust_mcp: Some(true),
                mcp_servers: vec![mcp_server_config(&mcp_url)],
            },
            prompt: PromptOverrides {
                runtime_mode: None,
                system_prompt_append: Some("prompt rule".to_string()),
                max_steps: Some(7),
                max_tokens: Some(1024),
                model: Some("mock/model-y#medium".to_string()),
                trust_mcp: None,
            },
        },
        events: Some(Arc::new(move |event| {
            sink_events.lock().expect("events").push(event);
        })),
    };
    let reply = tokio::task::spawn_blocking({
        let executor = Arc::new(executor);
        move || {
            let result = executor.execute(&context);
            executor.close_session(&context.session_id);
            (result, executor)
        }
    })
    .await
    .expect("join");
    let (result, executor) = reply;
    let reply = result.expect("prompt reply");
    assert!(reply.text.contains("final answer after mcp"));
    let _ = executor;

    let all_requests = llm_requests.lock().expect("llm requests").clone();
    let requests: Vec<&Value> = all_requests
        .iter()
        .filter(|request| {
            request["tools"]
                .as_array()
                .is_some_and(|tools| !tools.is_empty())
        })
        .collect();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0]["model"], json!("model-y"));
    assert_eq!(requests[0]["reasoning_effort"], json!("medium"));
    assert_eq!(requests[0]["max_tokens"], json!(1024));
    let system = requests[0]["messages"][0]["content"]
        .as_str()
        .expect("system");
    assert!(system.contains("acp session rule"));
    assert!(system.contains("prompt rule"));
    let calls = mcp_calls.lock().expect("mcp calls").clone();
    assert_eq!(calls.len(), 1);

    let events = events.lock().expect("events").clone();
    assert!(events.iter().any(|event| matches!(
        event,
        ExecutorEvent::ToolCallStarted { tool, arguments, .. }
            if tool == "mcp__fake__echo" && arguments["text"] == "hi from model"
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        ExecutorEvent::ToolCallCompleted { tool, ok, output, .. }
            if tool == "mcp__fake__echo" && *ok && output.contains("echoed: hi from model")
    )));
    let steps: Vec<&ExecutorEvent> = events
        .iter()
        .filter(|event| matches!(event, ExecutorEvent::StepCompleted { .. }))
        .collect();
    assert_eq!(steps.len(), 2);
    match steps[0] {
        ExecutorEvent::StepCompleted {
            usage, tool_calls, ..
        } => {
            assert_eq!(*tool_calls, 1);
            assert_eq!(usage.cached_input_tokens, Some(3));
        }
        _ => unreachable!(),
    }
    // close_session tears down the ACP session's MCP clients.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(
        mcp.overview()["sessions"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "ACP close must tear down ephemeral MCP sessions"
    );
}

#[tokio::test]
async fn headless_approval_gate_denies_without_interactive_wait() {
    let permissions = Arc::new(PermissionRegistry::new());
    let session = fcode_protocol::SessionId::new();
    permissions.set(session, fcode_daemon::permission::PermissionMode::Ask);
    let gate = HeadlessApprovalGate::new(Arc::clone(&permissions), None);
    use fcode_core::ApprovalGate as _;
    let prompt = gate
        .classify(session, "write_file", &json!({"path": "a.txt"}))
        .expect("ask mode classifies mutation");
    assert_eq!(prompt.kind, fcode_protocol::ApprovalKind::FileEdit);
    let decision = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        gate.request(session, fcode_protocol::ApprovalId::new(), &prompt),
    )
    .await
    .expect("must not wait for approval UI");
    assert_eq!(decision, fcode_protocol::ApprovalDecision::Deny);
}

#[tokio::test]
async fn approval_required_rejects_untrusted_static_stdio_mcp_before_spawn() {
    let (_app, state, _llm_requests, _mcp_calls, _mcp_url, _mcp) = harness_with_urls().await;
    let static_path = state.mcp_config_file.clone();
    if let Some(parent) = static_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    #[cfg(windows)]
    let command = "C:\\Windows\\System32\\cmd.exe";
    #[cfg(not(windows))]
    let command = "/bin/true";
    std::fs::write(
        &static_path,
        json!({
            "servers": [{
                "name": "untrusted",
                "transport": "stdio",
                "command": command
            }]
        })
        .to_string(),
    )
    .expect("write static mcp config");
    let app = http::router(Arc::clone(&state));
    let cwd = std::env::temp_dir();
    let (status, created) = request_json(
        &app,
        "POST",
        "/api/v1/sessions",
        Some(json!({
            "cwd": cwd.display().to_string(),
            "model": "mock/model-x",
            "runtime_mode": "approval-required",
            "surface": "acp"
        })),
    )
    .await;
    let _ = std::fs::remove_file(&static_path);
    assert_eq!(status, StatusCode::BAD_REQUEST, "create: {created}");
    assert_eq!(created["code"], json!("mcp_trust_required"));
}
