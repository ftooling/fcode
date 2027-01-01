// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! v1.0.5 integration tests: headless session options, model/variant override,
//! external MCP tool discovery/invocation, structured events, and teardown.

use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum MockCacheMode {
    Online,
    Offline,
    Hang,
}

struct MockCacheMcpState {
    mode: Mutex<MockCacheMode>,
    schema: Mutex<Value>,
    tools: Mutex<Vec<String>>,
    discover_delay_ms: AtomicUsize,
    requests: AtomicUsize,
    initialize_requests: AtomicUsize,
    calls: AtomicUsize,
}

async fn mock_cache_mcp_handler(
    State(state): State<Arc<MockCacheMcpState>>,
    Json(message): Json<Value>,
) -> Response {
    let method = message["method"].as_str().unwrap_or_default();
    if method == "initialize" {
        state.initialize_requests.fetch_add(1, Ordering::SeqCst);
    }
    state.requests.fetch_add(1, Ordering::SeqCst);
    let mode = *state.mode.lock().expect("mock mode");
    match mode {
        MockCacheMode::Offline => {
            return (StatusCode::SERVICE_UNAVAILABLE, "offline").into_response();
        }
        MockCacheMode::Hang => {
            tokio::time::sleep(Duration::from_secs(5)).await;
            return (StatusCode::SERVICE_UNAVAILABLE, "hang").into_response();
        }
        MockCacheMode::Online => {}
    }
    let delay_ms = state.discover_delay_ms.load(Ordering::SeqCst);
    if delay_ms > 0 && matches!(method, "initialize" | "tools/list") {
        tokio::time::sleep(Duration::from_millis(delay_ms as u64)).await;
    }
    let id = message.get("id").cloned().unwrap_or(Value::Null);
    match method {
        "initialize" => json_response(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2025-06-18",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "mock-cache", "version": "1.0.0"}
            }
        })),
        "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
        "tools/list" => {
            let schema = state.schema.lock().expect("schema").clone();
            let tools: Vec<Value> = state
                .tools
                .lock()
                .expect("tools")
                .iter()
                .map(|name| {
                    let description = if name == "echo" {
                        "Echo from mock cache server".to_string()
                    } else {
                        format!("Mock tool {name}")
                    };
                    json!({
                        "name": name,
                        "description": description,
                        "inputSchema": schema
                    })
                })
                .collect();
            json_response(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "tools": tools
                }
            }))
        }
        "tools/call" => {
            state.calls.fetch_add(1, Ordering::SeqCst);
            let text = message["params"]["arguments"]["text"]
                .as_str()
                .unwrap_or_default();
            json_response(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{"type": "text", "text": format!("mock echoed: {text}")}]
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

async fn spawn_mock_cache_mcp() -> (String, Arc<MockCacheMcpState>) {
    let state = Arc::new(MockCacheMcpState {
        mode: Mutex::new(MockCacheMode::Online),
        schema: Mutex::new(json!({
            "type": "object",
            "properties": {"text": {"type": "string"}},
            "required": ["text"]
        })),
        tools: Mutex::new(vec!["echo".to_string()]),
        discover_delay_ms: AtomicUsize::new(0),
        requests: AtomicUsize::new(0),
        initialize_requests: AtomicUsize::new(0),
        calls: AtomicUsize::new(0),
    });
    let app = Router::new()
        .route("/mcp", post(mock_cache_mcp_handler))
        .with_state(Arc::clone(&state));
    (format!("{}/mcp", spawn_http(app).await), state)
}

fn write_static_mcp_server(state: &DaemonState, server: Value) {
    let path = state.mcp_config_file.clone();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create mcp config parent");
    }
    std::fs::write(&path, json!({"servers": [server]}).to_string()).expect("write mcp.json");
}

fn static_http_server(url: &str, disabled_echo: bool) -> Value {
    let mut server = json!({
        "name": "cachefake",
        "transport": "streamable_http",
        "url": url,
        "timeout_ms": 500,
        "trusted": true,
        "auth_mode": "bearer",
        "bearer_token": "super-secret-token"
    });
    if disabled_echo {
        server["disabled_tools"] = json!(["echo"]);
    }
    server
}

async fn create_static_session(app: &Router) -> (StatusCode, Value) {
    let cwd = std::env::temp_dir();
    request_json(
        app,
        "POST",
        "/api/v1/sessions",
        Some(json!({
            "cwd": cwd.display().to_string(),
            "model": "mock/model-x",
            "runtime_mode": "auto"
        })),
    )
    .await
}

async fn wait_for_tool(
    mcp: &Arc<McpSessionRegistry>,
    session: fcode_protocol::SessionId,
    tool: &str,
    timeout: Duration,
) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if mcp
            .tool_definitions(session)
            .iter()
            .any(|descriptor| descriptor.name == tool)
        {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_server_status(
    mcp: &Arc<McpSessionRegistry>,
    session: fcode_protocol::SessionId,
    expected: &str,
    timeout: Duration,
) -> Value {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(view) = mcp.session_view(session)
            && let Some(server) = view.servers.first()
            && server["status"] == expected
        {
            return server.clone();
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for MCP server status `{expected}`"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn static_http_cache_enables_offline_startup_lazy_reconnect_and_toggle_reuse() {
    let (app, state, _llm_requests, _mcp_calls, _mcp_url, _mcp) = harness_with_urls().await;
    let (url, mock) = spawn_mock_cache_mcp().await;
    write_static_mcp_server(&state, static_http_server(&url, false));

    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "create failed: {created}");
    let session_one =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    assert!(
        wait_for_tool(
            &state.mcp,
            session_one,
            "mcp__cachefake__echo",
            Duration::from_secs(30)
        )
        .await,
        "background discovery did not expose the tool"
    );
    wait_for_server_status(
        &state.mcp,
        session_one,
        "connected",
        Duration::from_secs(30),
    )
    .await;

    let cache_path = fcode_daemon::mcp_session::manifest_cache_path_for(&state.mcp_config_file);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !cache_path.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let cache_text = std::fs::read_to_string(&cache_path).expect("manifest cache written");
    assert!(
        !cache_text.contains("super-secret-token"),
        "cache must not store bearer tokens in plain text"
    );
    let cache_json: Value = serde_json::from_str(&cache_text).expect("cache json");
    let entry = &cache_json["cachefake"];
    assert_eq!(entry["server_fingerprint"].as_str().map(str::len), Some(64));
    assert_eq!(
        entry["tools"][0]["input_schema"]["properties"]["text"]["type"],
        json!("string")
    );
    assert_eq!(
        entry["tools"][0]["description"],
        json!("Echo from mock cache server")
    );

    *mock.mode.lock().expect("mode") = MockCacheMode::Offline;
    let started = Instant::now();
    let (status, created) = create_static_session(&app).await;
    let elapsed = started.elapsed();
    assert_eq!(status, StatusCode::OK, "offline create failed: {created}");
    assert!(
        elapsed < Duration::from_millis(700),
        "session creation waited for the offline server: {elapsed:?}"
    );
    assert_eq!(created["mcp"]["tool_count"], json!(1));
    let session_two =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    assert!(
        state
            .mcp
            .tool_definitions(session_two)
            .iter()
            .any(|descriptor| descriptor.name == "mcp__cachefake__echo"),
        "cached tool must be exposed immediately while offline"
    );
    wait_for_server_status(&state.mcp, session_two, "error", Duration::from_secs(30)).await;
    assert_eq!(
        state
            .mcp
            .session_view(session_two)
            .expect("view")
            .tool_count,
        1
    );

    let before_retry = mock.requests.load(Ordering::SeqCst);
    let error = state
        .mcp
        .call_tool(
            session_two,
            "mcp__cachefake__echo",
            json!({"text": "offline"}),
        )
        .await
        .expect_err("offline lazy reconnect must fail");
    let attempts = mock.requests.load(Ordering::SeqCst) - before_retry;
    assert_eq!(attempts, 3, "lazy reconnect must be bounded: {error}");
    assert!(
        error.contains("failed to connect after 3 attempts"),
        "unexpected offline error: {error}"
    );

    *mock.mode.lock().expect("mode") = MockCacheMode::Online;
    let output = state
        .mcp
        .call_tool(session_two, "mcp__cachefake__echo", json!({"text": "hi"}))
        .await
        .expect("lazy reconnect should recover");
    assert_eq!(output, "mock echoed: hi");
    assert_eq!(mock.calls.load(Ordering::SeqCst), 1);
    wait_for_server_status(
        &state.mcp,
        session_two,
        "connected",
        Duration::from_secs(30),
    )
    .await;

    // A cached schema that changed on the server must fail before dispatch,
    // refresh the manifest, and then allow a retry with the new schema.
    *mock.mode.lock().expect("mode") = MockCacheMode::Offline;
    let (_, created) = create_static_session(&app).await;
    let session_three =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    wait_for_server_status(&state.mcp, session_three, "error", Duration::from_secs(30)).await;
    *mock.schema.lock().expect("schema") = json!({
        "type": "object",
        "properties": {
            "text": {"type": "string"},
            "mode": {"type": "string"}
        },
        "required": ["text"]
    });
    *mock.mode.lock().expect("mode") = MockCacheMode::Online;
    let calls_before = mock.calls.load(Ordering::SeqCst);
    let stale_error = state
        .mcp
        .call_tool(
            session_three,
            "mcp__cachefake__echo",
            json!({"text": "stale"}),
        )
        .await
        .expect_err("changed cached schema must not dispatch");
    assert!(
        stale_error.contains("cached manifest is stale"),
        "unexpected schema error: {stale_error}"
    );
    assert_eq!(
        mock.calls.load(Ordering::SeqCst),
        calls_before,
        "stale schema must not invoke the tool"
    );
    let refreshed = state.mcp.tool_definitions(session_three);
    assert_eq!(
        refreshed[0].parameters["properties"]["mode"]["type"],
        json!("string")
    );
    let output = state
        .mcp
        .call_tool(
            session_three,
            "mcp__cachefake__echo",
            json!({"text": "fresh"}),
        )
        .await
        .expect("refreshed schema should dispatch");
    assert_eq!(output, "mock echoed: fresh");

    // Disabled tools are hidden, rejected before reconnect, and a toggle-only
    // config change still reuses the cached full manifest.
    *mock.mode.lock().expect("mode") = MockCacheMode::Offline;
    write_static_mcp_server(&state, static_http_server(&url, true));
    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "disabled create failed: {created}");
    assert_eq!(created["mcp"]["tool_count"], json!(0));
    assert_eq!(created["mcp"]["servers"][0]["disabled_count"], json!(1));
    let session_four =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    assert!(state.mcp.tool_definitions(session_four).is_empty());
    wait_for_server_status(&state.mcp, session_four, "error", Duration::from_secs(30)).await;
    let before_disabled_call = mock.requests.load(Ordering::SeqCst);
    let disabled_error = state
        .mcp
        .call_tool(session_four, "mcp__cachefake__echo", json!({"text": "no"}))
        .await
        .expect_err("disabled tool call must be rejected");
    assert!(
        disabled_error.contains("disabled"),
        "unexpected disabled error: {disabled_error}"
    );
    assert_eq!(
        mock.requests.load(Ordering::SeqCst),
        before_disabled_call,
        "disabled tools must be rejected before any reconnect"
    );

    write_static_mcp_server(&state, static_http_server(&url, false));
    let (status, created) = create_static_session(&app).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "re-enabled create failed: {created}"
    );
    assert_eq!(
        created["mcp"]["tool_count"],
        json!(1),
        "re-enabling a tool must work from the cached full manifest while offline"
    );
    let session_five =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    assert!(
        state
            .mcp
            .tool_definitions(session_five)
            .iter()
            .any(|descriptor| descriptor.name == "mcp__cachefake__echo")
    );
}

#[tokio::test]
async fn direct_panel_call_uses_lookup_snapshot_after_manifest_refresh() {
    let (app, state, _llm_requests, _mcp_calls, _mcp_url, _mcp) = harness_with_urls().await;
    let (url, mock) = spawn_mock_cache_mcp().await;
    write_static_mcp_server(&state, static_http_server(&url, false));

    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "create failed: {created}");
    let session_seed =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    assert!(
        wait_for_tool(
            &state.mcp,
            session_seed,
            "mcp__cachefake__echo",
            Duration::from_secs(30)
        )
        .await,
        "background discovery did not expose the tool"
    );
    wait_for_server_status(
        &state.mcp,
        session_seed,
        "connected",
        Duration::from_secs(30),
    )
    .await;
    let cache_path = fcode_daemon::mcp_session::manifest_cache_path_for(&state.mcp_config_file);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !cache_path.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(cache_path.exists(), "manifest cache was not written");
    state.mcp.disconnect_session(session_seed).await;

    *mock.mode.lock().expect("mode") = MockCacheMode::Offline;
    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "offline create failed: {created}");
    let session =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    wait_for_server_status(&state.mcp, session, "error", Duration::from_secs(30)).await;
    let advertised = state.mcp.tool_definitions(session);
    assert_eq!(advertised.len(), 1);
    assert_eq!(advertised[0].name, "mcp__cachefake__echo");
    assert!(advertised[0].parameters["properties"]["mode"].is_null());

    *mock.schema.lock().expect("schema") = json!({
        "type": "object",
        "properties": {
            "text": {"type": "string"},
            "mode": {"type": "string"}
        },
        "required": ["text"]
    });
    *mock.mode.lock().expect("mode") = MockCacheMode::Online;

    let calls_before = mock.calls.load(Ordering::SeqCst);
    let stale_error = state
        .mcp
        .call_tool(session, "mcp__cachefake__echo", json!({"text": "stale"}))
        .await
        .expect_err("model call must reject the changed schema");
    assert!(
        stale_error.contains("cached manifest is stale"),
        "unexpected model stale error: {stale_error}"
    );
    assert_eq!(
        mock.calls.load(Ordering::SeqCst),
        calls_before,
        "stale model call must not invoke the tool"
    );
    let stale_again = state
        .mcp
        .call_tool(
            session,
            "mcp__cachefake__echo",
            json!({"text": "still stale"}),
        )
        .await
        .expect_err("model call must stay stale until definitions refresh");
    assert!(
        stale_again.contains("cached manifest is stale"),
        "unexpected model stale error: {stale_again}"
    );

    let direct = state
        .mcp
        .call_tool_direct(session, "mcp__cachefake__echo", json!({}))
        .await
        .expect("direct panel call must use its own lookup snapshot after refresh");
    assert_eq!(direct, "mock echoed: ");
    assert_eq!(mock.calls.load(Ordering::SeqCst), calls_before + 1);

    let refreshed = state.mcp.tool_definitions(session);
    assert_eq!(
        refreshed[0].parameters["properties"]["mode"]["type"],
        json!("string")
    );
    let output = state
        .mcp
        .call_tool(session, "mcp__cachefake__echo", json!({"text": "fresh"}))
        .await
        .expect("model call should succeed after refreshed definitions");
    assert_eq!(output, "mock echoed: fresh");
    state.mcp.disconnect_session(session).await;
}

#[tokio::test]
async fn hanging_static_server_does_not_block_startup_or_teardown() {
    let (app, state, _llm_requests, _mcp_calls, _mcp_url, _mcp) = harness_with_urls().await;
    let (url, mock) = spawn_mock_cache_mcp().await;
    *mock.mode.lock().expect("mode") = MockCacheMode::Hang;
    write_static_mcp_server(&state, static_http_server(&url, false));

    let started = Instant::now();
    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "create failed: {created}");
    assert!(
        started.elapsed() < Duration::from_millis(700),
        "startup blocked on a hanging server: {:?}",
        started.elapsed()
    );
    let session_id = created["session"]["id"].as_str().expect("id").to_string();
    let session = fcode_protocol::SessionId::from_str(&session_id).expect("uuid");
    assert!(state.mcp.session_view(session).is_some());

    let init_deadline = Instant::now() + Duration::from_secs(5);
    while mock.initialize_requests.load(Ordering::SeqCst) == 0 && Instant::now() < init_deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        mock.initialize_requests.load(Ordering::SeqCst) >= 1,
        "background connection must reach the hanging server before teardown"
    );

    let finished_before = state.mcp.finished_background_connections();
    let end_started = Instant::now();
    let (status, outcome) = request_json(
        &app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/end"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "end failed: {outcome}");
    assert!(
        end_started.elapsed() < Duration::from_millis(700),
        "teardown waited for the pending connection: {:?}",
        end_started.elapsed()
    );
    assert!(state.mcp.session_view(session).is_none());
    let requests_after_end = mock.requests.load(Ordering::SeqCst);
    // Synchronize with actual worker completion instead of sleeping: if
    // cancellation regressed, the worker would finish only after its timeout
    // and retry attempts, which the request counter assertion then catches.
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.mcp.finished_background_connections() <= finished_before
        && Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        state.mcp.finished_background_connections() > finished_before,
        "cancelled background connection worker must finish"
    );
    assert_eq!(
        mock.requests.load(Ordering::SeqCst),
        requests_after_end,
        "a cancelled background connection must not issue another request"
    );
    assert!(
        state.mcp.session_view(session).is_none(),
        "a cancelled background connection must not resurrect the session"
    );
}

#[tokio::test]
async fn first_model_request_waits_for_bounded_cold_cache_discovery() {
    let (app, state, llm_requests, _mcp_calls, _mcp_url, mcp) = harness_with_urls().await;
    let (url, mock) = spawn_mock_cache_mcp().await;
    mock.discover_delay_ms.store(200, Ordering::SeqCst);
    let mut server = static_http_server(&url, false);
    server["name"] = json!("fake");
    server["timeout_ms"] = json!(2000);
    write_static_mcp_server(&state, server);

    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "create failed: {created}");
    assert_eq!(
        created["mcp"]["tool_count"],
        json!(0),
        "cold-cache session creation must not wait for discovery"
    );
    let session_id = created["session"]["id"].as_str().expect("id").to_string();
    let (status, outcome) = request_json(
        &app,
        "POST",
        &format!("/api/v1/sessions/{session_id}/prompt"),
        Some(json!({
            "text": "use the MCP tool discovered from a cold cache",
            "max_steps": 4
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "prompt failed: {outcome}");
    assert_eq!(outcome["stop"], json!("completed"));
    assert_eq!(outcome["assistantText"], json!("final answer after mcp"));
    let all_requests = llm_requests.lock().expect("llm requests").clone();
    let first_tools = all_requests
        .iter()
        .find_map(|request| {
            request["tools"]
                .as_array()
                .filter(|tools| !tools.is_empty())
        })
        .expect("provider request with tools");
    assert!(
        first_tools
            .iter()
            .any(|tool| tool["function"]["name"] == "mcp__fake__echo"),
        "first provider request must include the discovered MCP tool: {first_tools:?}"
    );
    assert_eq!(mock.calls.load(Ordering::SeqCst), 1);
    mcp.disconnect_session(fcode_protocol::SessionId::from_str(&session_id).expect("uuid"))
        .await;
}

#[tokio::test]
async fn model_call_rejects_alias_that_now_maps_to_a_different_tool() {
    let (app, state, _llm_requests, _mcp_calls, _mcp_url, _mcp) = harness_with_urls().await;
    let (url, mock) = spawn_mock_cache_mcp().await;
    *mock.tools.lock().expect("tools") = vec!["read/file".to_string(), "read_file".to_string()];
    write_static_mcp_server(&state, static_http_server(&url, false));

    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "create failed: {created}");
    let session_one =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    wait_for_server_status(
        &state.mcp,
        session_one,
        "connected",
        Duration::from_secs(30),
    )
    .await;
    assert!(
        state
            .mcp
            .session_view(session_one)
            .expect("view")
            .tool_count
            == 2
    );
    state.mcp.disconnect_session(session_one).await;

    *mock.tools.lock().expect("tools") = vec!["read_file".to_string(), "read/file".to_string()];
    *mock.mode.lock().expect("mode") = MockCacheMode::Offline;
    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "offline create failed: {created}");
    let session_two =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    wait_for_server_status(&state.mcp, session_two, "error", Duration::from_secs(30)).await;
    let advertised = state.mcp.tool_definitions(session_two);
    assert!(
        advertised
            .iter()
            .any(|tool| tool.name == "mcp__cachefake__read_file"),
        "cached alias should exist before refresh: {advertised:?}"
    );
    let suffixed_alias = advertised
        .iter()
        .map(|tool| tool.name.clone())
        .find(|name| name.starts_with("mcp__cachefake__read_file_"))
        .expect("second colliding tool alias");

    *mock.mode.lock().expect("mode") = MockCacheMode::Online;
    state
        .mcp
        .call_tool_direct(session_two, &suffixed_alias, json!({"text": "refresh"}))
        .await
        .expect("direct call should reconnect and refresh the manifest");
    let refreshed = state.mcp.session_view(session_two).expect("view");
    assert_eq!(refreshed.tool_count, 2);
    let calls_before = mock.calls.load(Ordering::SeqCst);
    let error = state
        .mcp
        .call_tool(
            session_two,
            "mcp__cachefake__read_file",
            json!({"text": "stale alias"}),
        )
        .await
        .expect_err("alias that now maps to another original tool must be rejected");
    assert!(
        error.contains("advertised alias") && error.contains("no longer maps"),
        "unexpected stale alias error: {error}"
    );
    assert_eq!(
        mock.calls.load(Ordering::SeqCst),
        calls_before,
        "stale alias must not dispatch a different tool"
    );
    state.mcp.disconnect_session(session_two).await;
}

#[tokio::test]
async fn lazy_reconnect_rechecks_disabled_tool_after_manifest_refresh() {
    let (app, state, _llm_requests, _mcp_calls, _mcp_url, _mcp) = harness_with_urls().await;
    let (url, mock) = spawn_mock_cache_mcp().await;
    *mock.tools.lock().expect("tools") = vec!["read/file".to_string(), "read_file".to_string()];
    let mut server = static_http_server(&url, false);
    server["disabled_tools"] = json!(["mcp__cachefake__read_file"]);
    write_static_mcp_server(&state, server);

    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "create failed: {created}");
    let session_one =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    wait_for_server_status(
        &state.mcp,
        session_one,
        "connected",
        Duration::from_secs(30),
    )
    .await;
    state.mcp.disconnect_session(session_one).await;

    *mock.tools.lock().expect("tools") = vec!["read_file".to_string()];
    *mock.mode.lock().expect("mode") = MockCacheMode::Offline;
    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "offline create failed: {created}");
    let session_two =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    wait_for_server_status(&state.mcp, session_two, "error", Duration::from_secs(30)).await;
    let advertised = state.mcp.tool_definitions(session_two);
    assert_eq!(
        advertised.len(),
        1,
        "unexpected definitions: {advertised:?}"
    );
    let suffixed_alias = advertised[0].name.clone();
    assert!(
        suffixed_alias.starts_with("mcp__cachefake__read_file_"),
        "second colliding tool should use its suffixed alias: {suffixed_alias}"
    );

    *mock.mode.lock().expect("mode") = MockCacheMode::Online;
    let calls_before = mock.calls.load(Ordering::SeqCst);
    let error = state
        .mcp
        .call_tool(
            session_two,
            &suffixed_alias,
            json!({"text": "disabled after refresh"}),
        )
        .await
        .expect_err("refreshed tool that becomes disabled must be rejected");
    assert!(
        error.contains("is disabled for server"),
        "unexpected disabled-after-refresh error: {error}"
    );
    assert_eq!(
        mock.calls.load(Ordering::SeqCst),
        calls_before,
        "disabled refreshed tool must not be dispatched"
    );
    state.mcp.disconnect_session(session_two).await;
}

#[cfg(unix)]
const MOCK_STDIO_MCP_SCRIPT: &str = r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"mock-stdio","version":"1.0.0"}}}\n' "$id"
      ;;
    *'"method":"tools/list"'*)
      id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"stdio_echo","description":"Echo from mock stdio","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}}]}}\n' "$id"
      ;;
    *'"method":"tools/call"'*)
      id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"stdio echoed"}]}}\n' "$id"
      ;;
  esac
done
"#;

#[cfg(unix)]
#[tokio::test]
async fn static_stdio_mock_server_uses_cache_while_offline_and_reconnects_lazily() {
    let (app, state, _llm_requests, _mcp_calls, _mcp_url, _mcp) = harness_with_urls().await;
    let parent = state
        .mcp_config_file
        .parent()
        .expect("config parent")
        .to_path_buf();
    std::fs::create_dir_all(&parent).expect("config dir");
    let script_path = parent.join("mock_mcp_stdio.sh");
    std::fs::write(&script_path, MOCK_STDIO_MCP_SCRIPT).expect("write mock script");
    write_static_mcp_server(
        &state,
        json!({
            "name": "stdiomock",
            "transport": "stdio",
            "command": "/bin/sh",
            "args": [script_path.display().to_string()],
            "timeout_ms": 1500,
            "trusted": true
        }),
    );

    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "create failed: {created}");
    let session_one =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    assert!(
        wait_for_tool(
            &state.mcp,
            session_one,
            "mcp__stdiomock__stdio_echo",
            Duration::from_secs(30)
        )
        .await,
        "mock stdio discovery did not complete"
    );
    let output = state
        .mcp
        .call_tool(
            session_one,
            "mcp__stdiomock__stdio_echo",
            json!({"text": "hi"}),
        )
        .await
        .expect("stdio call");
    assert_eq!(output, "stdio echoed");
    let cache_path = fcode_daemon::mcp_session::manifest_cache_path_for(&state.mcp_config_file);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !cache_path.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let cache_json: Value =
        serde_json::from_str(&std::fs::read_to_string(&cache_path).expect("cache"))
            .expect("cache json");
    assert_eq!(
        cache_json["stdiomock"]["tools"][0]["name"],
        json!("stdio_echo")
    );
    assert_eq!(
        cache_json["stdiomock"]["tools"][0]["input_schema"]["properties"]["text"]["type"],
        json!("string")
    );

    // Same command and args, but the mock server now exits immediately: the
    // connection fingerprint still matches, so the cached manifest is reused.
    std::fs::write(&script_path, "#!/bin/sh\nexit 1\n").expect("offline script");
    let (status, created) = create_static_session(&app).await;
    assert_eq!(status, StatusCode::OK, "offline create failed: {created}");
    assert_eq!(created["mcp"]["tool_count"], json!(1));
    let session_two =
        fcode_protocol::SessionId::from_str(created["session"]["id"].as_str().expect("id"))
            .expect("uuid");
    wait_for_server_status(&state.mcp, session_two, "error", Duration::from_secs(30)).await;
    let error = state
        .mcp
        .call_tool(
            session_two,
            "mcp__stdiomock__stdio_echo",
            json!({"text": "hi"}),
        )
        .await
        .expect_err("offline stdio lazy reconnect must fail");
    assert!(
        error.contains("failed to connect after 3 attempts"),
        "unexpected stdio error: {error}"
    );

    std::fs::write(&script_path, MOCK_STDIO_MCP_SCRIPT).expect("restore script");
    let output = state
        .mcp
        .call_tool(
            session_two,
            "mcp__stdiomock__stdio_echo",
            json!({"text": "hi"}),
        )
        .await
        .expect("stdio lazy reconnect should recover");
    assert_eq!(output, "stdio echoed");
}
