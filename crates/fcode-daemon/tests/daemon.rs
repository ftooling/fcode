// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! HTTP, OpenAPI, in-process IPC, and UDS integration tests.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use fcode_core::SessionEngine;
use fcode_daemon::{DaemonState, http, ipc};
use fcode_protocol::{ClientRequest, IpcFrame, ServerResponse};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

struct TestBackend;

#[async_trait::async_trait]
impl fcode_core::ModelBackend for TestBackend {
    async fn complete(
        &self,
        request: fcode_core::ModelRequest,
    ) -> Result<fcode_core::ModelReply, fcode_core::CoreError> {
        Ok(fcode_core::ModelReply {
            text: format!("test reply: {}", request.prompt),
            reasoning: None,
            usage: None,
            attempts: 1,
        })
    }
}

fn engine(dir: &std::path::Path) -> SessionEngine {
    SessionEngine::open(dir.join("daemon.sqlite3"), Arc::new(TestBackend)).expect("engine")
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("json")
}

#[tokio::test]
async fn session_rename_endpoint_validates_and_persists() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(DaemonState::new(engine(dir.path())));
    let app = http::router(state);
    let create = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": dir.path(),
                        "model": "mock-provider/mock-model-fast",
                        "title": "New session"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create");
    let created = body_json(create).await;
    let id = created["session"]["id"].as_str().expect("session id");
    assert_eq!(created["session"]["title"], "New session");

    let renamed = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{id}/rename"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"title": "  Fix login flow  "}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("rename");
    assert_eq!(renamed.status(), StatusCode::OK);
    let body = body_json(renamed).await;
    assert_eq!(body["session"]["title"], "Fix login flow");

    let snapshot = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/sessions/{id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("snapshot");
    let snapshot = body_json(snapshot).await;
    assert_eq!(snapshot["summary"]["title"], "Fix login flow");
    assert!(
        snapshot["events"]
            .as_array()
            .is_some_and(|events| events.iter().any(|event| {
                event["kind"]["type"] == "session_renamed"
                    && event["kind"]["data"]["title"] == "Fix login flow"
            }))
    );

    let empty = app
        .oneshot(
            Request::post(format!("/api/v1/sessions/{id}/rename"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"title": "   "}).to_string()))
                .unwrap(),
        )
        .await
        .expect("rename empty");
    assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn non_loopback_host_and_origin_are_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(DaemonState::new(engine(dir.path())));
    let app = http::router(state);
    let evil_host = app
        .clone()
        .oneshot(
            Request::get("/healthz")
                .header("host", "evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("host guard");
    assert_eq!(evil_host.status(), StatusCode::FORBIDDEN);
    for host in [
        "127.0.0.1.attacker.example:8899",
        "localhost.attacker.example",
        "[::1].attacker.example",
        "127.0.0.1:8899@attacker.example",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::get("/healthz")
                    .header("host", host)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .expect("host guard");
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{host}");
    }
    for origin in [
        "https://evil.example",
        "http://127.0.0.1.attacker.example:8899",
        "http://localhost.attacker.example",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::get("/healthz")
                    .header("host", "127.0.0.1:8899")
                    .header("origin", origin)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .expect("origin guard");
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{origin}");
    }
    let good = app
        .oneshot(
            Request::get("/healthz")
                .header("host", "127.0.0.1:8899")
                .header("origin", "http://127.0.0.1:8899")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("loopback accepted");
    assert_eq!(good.status(), StatusCode::OK);
}

#[tokio::test]
async fn http_health_openapi_and_session_lifecycle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(DaemonState::new(engine(dir.path())));
    let app = http::router(state);

    let health = app
        .clone()
        .oneshot(Request::get("/healthz").body(Body::empty()).unwrap())
        .await
        .expect("health");
    assert_eq!(health.status(), StatusCode::OK);
    assert_eq!(body_json(health).await["status"], "ok");

    let openapi = app
        .clone()
        .oneshot(Request::get("/openapi.json").body(Body::empty()).unwrap())
        .await
        .expect("openapi");
    let spec = body_json(openapi).await;
    assert!(spec["paths"]["/api/v1/sessions"].is_object());
    assert!(spec["paths"]["/api/v1/sessions/{id}/prompt"].is_object());

    let create_body = json!({
        "cwd": dir.path(),
        "model": "mock-provider/mock-model-fast",
        "title": "http test"
    });
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(create_body.to_string()))
                .unwrap(),
        )
        .await
        .expect("create");
    assert_eq!(created.status(), StatusCode::OK);
    let created = body_json(created).await;
    let session_id = created["session"]["id"].as_str().expect("session id");

    let prompt = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session_id}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"text": "hello"}).to_string()))
                .unwrap(),
        )
        .await
        .expect("prompt");
    assert_eq!(prompt.status(), StatusCode::OK);
    let outcome = body_json(prompt).await;
    assert_eq!(outcome["stop"], "completed");
    assert!(
        outcome["assistantText"]
            .as_str()
            .expect("text")
            .contains("test reply: hello")
    );

    let events = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/sessions/{session_id}/events"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("events");
    let events = body_json(events).await;
    let all_events = events["events"].as_array().expect("events");
    assert_eq!(all_events.len(), 5);

    let tail = app
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/v1/sessions/{session_id}/events?tail=true&limit=2"
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .expect("tail events");
    assert_eq!(tail.status(), StatusCode::OK);
    let tail = body_json(tail).await;
    let tail_events = tail["events"].as_array().expect("tail events");
    assert_eq!(tail_events.len(), 2);
    assert_eq!(tail_events[0]["seq"], all_events[3]["seq"]);
    assert_eq!(tail_events[1]["seq"], all_events[4]["seq"]);

    let snapshot = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/sessions/{session_id}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("snapshot");
    let snapshot = body_json(snapshot).await;
    assert_eq!(snapshot["summary"]["status"], "idle");
}

#[tokio::test]
async fn http_verification_configuration_returns_normalized_options() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(DaemonState::new(engine(dir.path())));
    let app = http::router(state);

    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": dir.path(),
                        "model": "mock-provider/mock-model-fast",
                        "title": "verification config"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create");
    let created = body_json(created).await;
    let session_id = created["session"]["id"].as_str().expect("session id");

    let configured = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session_id}/verification"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "max_retries": 99,
                        "checks": [{
                            "name": "  tests  ",
                            "program": " cargo ",
                            "args": ["test"],
                            "timeout_ms": 5,
                            "output_cap": 1_000_000
                        }]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("configure verification");
    assert_eq!(configured.status(), StatusCode::OK);
    let configured = body_json(configured).await;
    let checks = configured["checks"].as_array().expect("checks");
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0]["name"], "tests");
    assert_eq!(checks[0]["program"], "cargo");
    assert_eq!(
        checks[0]["timeout_ms"],
        json!(fcode_protocol::MIN_VERIFICATION_TIMEOUT_MS)
    );
    assert_eq!(
        checks[0]["output_cap"],
        json!(fcode_protocol::MAX_VERIFICATION_OUTPUT_CAP)
    );
    assert_eq!(
        configured["max_retries"],
        json!(fcode_protocol::MAX_VERIFICATION_MAX_RETRIES)
    );

    let loaded = app
        .oneshot(
            Request::get(format!("/api/v1/sessions/{session_id}/verification"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("load verification");
    assert_eq!(loaded.status(), StatusCode::OK);
    let loaded = body_json(loaded).await;
    assert_eq!(loaded["checks"], configured["checks"]);
    assert_eq!(loaded["max_retries"], configured["max_retries"]);
}

#[tokio::test]
async fn ipc_requires_hello_and_answers_ping_and_sessions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = DaemonState::new(engine(dir.path()));
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let shutdown = CancellationToken::new();
    let task = tokio::spawn({
        let state = state.clone();
        let shutdown = shutdown.clone();
        async move {
            ipc::serve_connection(
                server_io,
                state,
                shutdown.clone(),
                shutdown,
                CancellationToken::new(),
            )
            .await
        }
    });

    let (reader, mut writer) = tokio::io::split(client_io);
    let mut lines = BufReader::new(reader).lines();

    // Before hello, a ping is rejected.
    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 1,
            request: ClientRequest::Ping { nonce: None },
        },
    )
    .await;
    let frame = read(&mut lines).await;
    assert!(matches!(
        frame,
        IpcFrame::Response {
            response: ServerResponse::Error(_),
            ..
        }
    ));

    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 2,
            request: ipc::test_hello(fcode_protocol::ClientKind::Test),
        },
    )
    .await;
    let frame = read(&mut lines).await;
    match frame {
        IpcFrame::Response {
            response: ServerResponse::Hello(hello),
            ..
        } => {
            assert_eq!(hello.protocol_version, fcode_protocol::PROTOCOL_VERSION);
            assert!(
                hello.capabilities.streaming,
                "IPC advertises assistant delta streaming"
            );
        }
        other => panic!("expected hello, got {other:?}"),
    }

    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 3,
            request: ClientRequest::Ping {
                nonce: Some("x".into()),
            },
        },
    )
    .await;
    let frame = read(&mut lines).await;
    match frame {
        IpcFrame::Response {
            response: ServerResponse::Pong { nonce },
            ..
        } => {
            assert_eq!(nonce.as_deref(), Some("x"));
        }
        other => panic!("expected pong, got {other:?}"),
    }

    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 4,
            request: ClientRequest::StartSession {
                cwd: dir.path().display().to_string(),
                model: "mock-provider/mock-model-fast".into(),
                title: Some("ipc".into()),
                prompt: None,
            },
        },
    )
    .await;
    let frame = read(&mut lines).await;
    let session_id = match frame {
        IpcFrame::Response {
            response: ServerResponse::SessionStarted { session_id, .. },
            ..
        } => session_id,
        other => panic!("expected started, got {other:?}"),
    };
    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 5,
            request: ClientRequest::SubmitPrompt {
                session_id,
                turn_id: fcode_protocol::TurnId::new(),
                text: "ipc prompt".into(),
            },
        },
    )
    .await;
    let ack = read_until_response(&mut lines, 5).await;
    assert!(matches!(
        ack,
        IpcFrame::Response {
            request_id: 5,
            response: ServerResponse::Ack { .. }
        }
    ));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let frame = read(&mut lines).await;
        if let IpcFrame::Event { event } = frame
            && let fcode_protocol::SessionEventKind::AssistantMessage { text, .. } = event.kind
        {
            assert!(text.contains("test reply: ipc prompt"));
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "assistant event missing"
        );
    }

    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 7,
            request: ClientRequest::GetEvents {
                session_id,
                after_seq: None,
                limit: Some(1),
            },
        },
    )
    .await;
    let page = read_until_response(&mut lines, 7).await;
    match page {
        IpcFrame::Response {
            response:
                ServerResponse::Events {
                    events,
                    next_seq,
                    has_more,
                    ..
                },
            ..
        } => {
            assert_eq!(events.len(), 1);
            assert!(has_more);
            assert!(next_seq.is_some());
        }
        other => panic!("expected events page, got {other:?}"),
    }

    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 6,
            request: ClientRequest::ListSessions { limit: Some(10) },
        },
    )
    .await;
    // The session-started status notification may arrive first.
    let frame = read_until_response(&mut lines, 6).await;
    match frame {
        IpcFrame::Response {
            response: ServerResponse::Sessions { sessions },
            ..
        } => {
            assert_eq!(sessions[0].id, session_id);
        }
        other => panic!("expected sessions, got {other:?}"),
    }

    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
}

struct GatedStreamingBackend {
    release: Arc<tokio::sync::Notify>,
}

#[async_trait::async_trait]
impl fcode_core::ModelBackend for GatedStreamingBackend {
    async fn complete(
        &self,
        request: fcode_core::ModelRequest,
    ) -> Result<fcode_core::ModelReply, fcode_core::CoreError> {
        Ok(fcode_core::ModelReply {
            text: format!("test reply: {}", request.prompt),
            reasoning: None,
            usage: None,
            attempts: 1,
        })
    }

    async fn step_streaming(
        &self,
        _request: fcode_core::ModelRequest,
        delta: Option<fcode_core::DeltaSink>,
    ) -> Result<fcode_core::ModelStep, fcode_core::CoreError> {
        let sink = delta.expect("engine supplies a delta sink");
        sink(fcode_core::ModelDelta {
            text: "Hel".to_string(),
            reasoning: None,
        });
        self.release.notified().await;
        sink(fcode_core::ModelDelta {
            text: "lo".to_string(),
            reasoning: None,
        });
        Ok(fcode_core::ModelStep {
            text: "Hello".to_string(),
            reasoning: None,
            usage: None,
            calls: Vec::new(),
            attempts: 1,
        })
    }
}

#[tokio::test]
async fn ipc_forwards_assistant_deltas_before_turn_completion() {
    let dir = tempfile::tempdir().expect("tempdir");
    let release = Arc::new(tokio::sync::Notify::new());
    let backend = Arc::new(GatedStreamingBackend {
        release: Arc::clone(&release),
    });
    let engine = SessionEngine::open(dir.path().join("daemon.sqlite3"), backend).expect("engine");
    let state = DaemonState::new(engine);
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let shutdown = CancellationToken::new();
    let task = tokio::spawn({
        let state = state.clone();
        let shutdown = shutdown.clone();
        async move {
            ipc::serve_connection(
                server_io,
                state,
                shutdown.clone(),
                shutdown,
                CancellationToken::new(),
            )
            .await
        }
    });

    let (reader, mut writer) = tokio::io::split(client_io);
    let mut lines = BufReader::new(reader).lines();
    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 1,
            request: ipc::test_hello(fcode_protocol::ClientKind::Test),
        },
    )
    .await;
    let hello = read_until_response(&mut lines, 1).await;
    match hello {
        IpcFrame::Response {
            response: ServerResponse::Hello(hello),
            ..
        } => assert!(hello.capabilities.streaming),
        other => panic!("expected hello, got {other:?}"),
    }

    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 2,
            request: ClientRequest::StartSession {
                cwd: dir.path().display().to_string(),
                model: "mock-provider/mock-model-fast".into(),
                title: Some("stream".into()),
                prompt: None,
            },
        },
    )
    .await;
    let started = read_until_response(&mut lines, 2).await;
    let session_id = match started {
        IpcFrame::Response {
            response: ServerResponse::SessionStarted { session_id, .. },
            ..
        } => session_id,
        other => panic!("expected started, got {other:?}"),
    };
    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 3,
            request: ClientRequest::SubmitPrompt {
                session_id,
                turn_id: fcode_protocol::TurnId::new(),
                text: "stream prompt".into(),
            },
        },
    )
    .await;
    let mut prompt_acked = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let first_delta = loop {
        let frame = read(&mut lines).await;
        match frame {
            IpcFrame::Response {
                request_id: 3,
                response: ServerResponse::Ack { .. },
            } => prompt_acked = true,
            IpcFrame::Notification {
                notification: fcode_protocol::ServerNotification::AssistantDelta { text, .. },
            } => {
                assert!(prompt_acked, "prompt must be acknowledged before deltas");
                break text;
            }
            IpcFrame::Event { event }
                if matches!(
                    event.kind,
                    fcode_protocol::SessionEventKind::AssistantMessage { .. }
                ) =>
            {
                panic!("final assistant message arrived before the first delta");
            }
            _ => {}
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "first delta missing"
        );
    };
    assert_eq!(first_delta, "Hel");
    assert!(
        state
            .engine
            .snapshot(session_id)
            .expect("snapshot")
            .summary
            .last_seq
            > 0
    );
    // The backend is still blocked, so no final assistant message can exist.
    assert!(
        !state
            .engine
            .events(session_id, 0, 100)
            .expect("events")
            .iter()
            .any(|event| matches!(
                event.kind,
                fcode_protocol::SessionEventKind::AssistantMessage { .. }
            )),
        "final assistant message must not be journaled before the backend returns"
    );

    release.notify_one();
    let mut deltas = String::from("Hel");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        match read(&mut lines).await {
            IpcFrame::Notification {
                notification: fcode_protocol::ServerNotification::AssistantDelta { text, .. },
            } => deltas.push_str(&text),
            IpcFrame::Event { event }
                if matches!(
                    event.kind,
                    fcode_protocol::SessionEventKind::AssistantMessage { .. }
                ) =>
            {
                let fcode_protocol::SessionEventKind::AssistantMessage { text, .. } = event.kind
                else {
                    unreachable!();
                };
                assert_eq!(deltas, "Hello");
                assert_eq!(text, "Hello");
                break;
            }
            _ => {}
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "final assistant message missing"
        );
    }

    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
}

#[tokio::test]
async fn http_session_stream_forwards_deltas_before_turn_completion() {
    let dir = tempfile::tempdir().expect("tempdir");
    let release = Arc::new(tokio::sync::Notify::new());
    let backend = Arc::new(GatedStreamingBackend {
        release: Arc::clone(&release),
    });
    let engine = SessionEngine::open(dir.path().join("daemon.sqlite3"), backend).expect("engine");
    let state = Arc::new(DaemonState::new(engine));
    let app = http::router(Arc::clone(&state));
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": dir.path(),
                        "model": "mock-provider/mock-model-fast",
                        "title": "stream sse"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create");
    let created = body_json(created).await;
    let session_id = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();
    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/sessions/{session_id}/stream"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("stream");
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();
    let mut text = String::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = body.frame().await {
            let frame = frame.expect("frame");
            if let Some(data) = frame.data_ref() {
                text.push_str(&String::from_utf8_lossy(data));
                if text.contains("session_started") {
                    break;
                }
            }
        }
    })
    .await
    .expect("initial replay");

    let prompt = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session_id}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "stream prompt", "async": true}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("prompt");
    assert_eq!(prompt.status(), StatusCode::OK);

    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = body.frame().await {
            let frame = frame.expect("frame");
            if let Some(data) = frame.data_ref() {
                text.push_str(&String::from_utf8_lossy(data));
                if text.contains("event: delta") && text.contains("\"text\":\"Hel\"") {
                    break;
                }
            }
        }
    })
    .await
    .expect("first delta");
    assert!(
        !text.contains("assistant_message"),
        "final assistant message arrived before the provider returned: {text}"
    );
    let parsed = session_id
        .parse::<fcode_protocol::SessionId>()
        .expect("session id");
    assert!(
        !state
            .engine
            .events(parsed, 0, 100)
            .expect("events")
            .iter()
            .any(|event| matches!(
                event.kind,
                fcode_protocol::SessionEventKind::AssistantMessage { .. }
            )),
        "final assistant message must not be journaled before the backend returns"
    );

    release.notify_one();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = body.frame().await {
            let frame = frame.expect("frame");
            if let Some(data) = frame.data_ref() {
                text.push_str(&String::from_utf8_lossy(data));
                if text.contains("\"type\":\"assistant_message\"") {
                    break;
                }
            }
        }
    })
    .await
    .expect("final assistant message");
    assert!(
        text.contains("\"text\":\"lo\""),
        "second delta missing: {text}"
    );
    assert!(
        text.contains("\"text\":\"Hello\""),
        "final assistant text missing: {text}"
    );
}

async fn send<W: AsyncWrite + Unpin>(writer: &mut W, frame: IpcFrame) {
    writer
        .write_all(format!("{}\n", serde_json::to_string(&frame).expect("frame")).as_bytes())
        .await
        .expect("write");
    writer.flush().await.expect("flush");
}

async fn read<R: AsyncBufRead + Unpin>(lines: &mut tokio::io::Lines<R>) -> IpcFrame {
    let line = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
        .await
        .expect("read timeout")
        .expect("read")
        .expect("line");
    serde_json::from_str(&line).expect("frame json")
}

async fn read_until_response<R: AsyncBufRead + Unpin>(
    lines: &mut tokio::io::Lines<R>,
    id: u64,
) -> IpcFrame {
    loop {
        let frame = read(lines).await;
        if matches!(frame, IpcFrame::Response { request_id, .. } if request_id == id) {
            return frame;
        }
    }
}

#[cfg(unix)]
#[tokio::test]
async fn unix_socket_listener_serves_hello_and_ping() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("daemon.sock");
    let state = DaemonState::new(engine(dir.path()));
    let shutdown = CancellationToken::new();
    let server = tokio::spawn({
        let socket = socket.clone();
        let state = state.clone();
        let shutdown = shutdown.clone();
        async move {
            ipc::serve_listener(&socket, state, shutdown, CancellationToken::new(), None).await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        while !socket.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("socket appears");

    let stream = tokio::net::UnixStream::connect(&socket)
        .await
        .expect("connect");
    let (reader, mut writer) = tokio::io::split(stream);
    let mut lines = BufReader::new(reader).lines();
    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 1,
            request: ipc::test_hello(fcode_protocol::ClientKind::Test),
        },
    )
    .await;
    assert!(matches!(
        read(&mut lines).await,
        IpcFrame::Response {
            response: ServerResponse::Hello(_),
            ..
        }
    ));
    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 2,
            request: ClientRequest::Ping {
                nonce: Some("uds".into()),
            },
        },
    )
    .await;
    assert!(matches!(
        read(&mut lines).await,
        IpcFrame::Response {
            response: ServerResponse::Pong { .. },
            ..
        }
    ));
    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 3,
            request: ClientRequest::Shutdown { force: false },
        },
    )
    .await;
    assert!(matches!(
        read(&mut lines).await,
        IpcFrame::Response {
            response: ServerResponse::ShuttingDown,
            ..
        }
    ));
    let result = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .expect("listener exits")
        .expect("task");
    assert!(result.is_ok(), "listener error: {result:?}");
    assert!(!socket.exists(), "listener removes its socket");
    drop(shutdown);
}

#[tokio::test]
async fn ipc_rejects_an_unsupported_protocol_version() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = DaemonState::new(engine(dir.path()));
    let (client_io, server_io) = tokio::io::duplex(16 * 1024);
    let shutdown = CancellationToken::new();
    let task = tokio::spawn({
        let shutdown = shutdown.clone();
        async move {
            ipc::serve_connection(
                server_io,
                state,
                shutdown.clone(),
                shutdown,
                CancellationToken::new(),
            )
            .await
        }
    });
    let (reader, mut writer) = tokio::io::split(client_io);
    let mut lines = BufReader::new(reader).lines();
    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 1,
            request: ClientRequest::Hello(fcode_protocol::HelloRequest {
                protocol_version: "0.0.0".into(),
                client: fcode_protocol::ClientKind::Test,
            }),
        },
    )
    .await;
    match read(&mut lines).await {
        IpcFrame::Response {
            response: ServerResponse::Error(error),
            ..
        } => assert_eq!(error.code, fcode_protocol::ErrorCode::UnsupportedVersion),
        other => panic!("expected unsupported version, got {other:?}"),
    }
    shutdown.cancel();
    let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
}

#[test]
fn unified_fcode_binary_reports_the_version() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_fcode"))
        .arg("--version")
        .output()
        .expect("run fcode");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains(fcode_protocol::PROTOCOL_VERSION));
}

#[cfg(unix)]
#[tokio::test]
async fn daemon_process_shuts_down_and_removes_its_socket() {
    use std::process::Stdio;
    use tokio::process::Command;

    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("daemon.sqlite3");
    let socket = dir.path().join("daemon.sock");
    let mut child = Command::new(env!("CARGO_BIN_EXE_fcode-daemon"))
        .arg("--db")
        .arg(&db)
        .arg("--socket")
        .arg(&socket)
        .arg("--http")
        .arg("127.0.0.1:0")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn daemon");

    tokio::time::timeout(Duration::from_secs(30), async {
        while !socket.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("socket appears");

    let stream = tokio::net::UnixStream::connect(&socket)
        .await
        .expect("connect");
    let (reader, mut writer) = tokio::io::split(stream);
    let mut lines = BufReader::new(reader).lines();
    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 1,
            request: ipc::test_hello(fcode_protocol::ClientKind::Test),
        },
    )
    .await;
    assert!(matches!(
        read(&mut lines).await,
        IpcFrame::Response {
            response: ServerResponse::Hello(_),
            ..
        }
    ));
    send(
        &mut writer,
        IpcFrame::Request {
            request_id: 2,
            request: ClientRequest::Shutdown { force: true },
        },
    )
    .await;
    assert!(matches!(
        read(&mut lines).await,
        IpcFrame::Response {
            response: ServerResponse::ShuttingDown,
            ..
        }
    ));

    let status = tokio::time::timeout(Duration::from_secs(30), child.wait())
        .await
        .expect("daemon exits")
        .expect("wait");
    assert!(status.success(), "daemon exit: {status}");
    assert!(!socket.exists(), "daemon removes its socket");
}

#[tokio::test]
async fn session_sse_replays_terminal_batch_events() {
    use http_body_util::BodyExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(DaemonState::new(engine(dir.path())));
    let app = http::router(state);
    let create_body = json!({
        "cwd": dir.path(),
        "model": "mock-provider/mock-model-fast",
        "title": "sse test"
    });
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(create_body.to_string()))
                .unwrap(),
        )
        .await
        .expect("create");
    let created = body_json(created).await;
    let session_id = created["session"]["id"].as_str().expect("session id");
    let ended = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session_id}/end"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"reason": "completed"}).to_string()))
                .unwrap(),
        )
        .await
        .expect("end");
    assert_eq!(ended.status(), StatusCode::OK);

    let response = app
        .oneshot(
            Request::get(format!("/api/v1/sessions/{session_id}/stream"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("stream");
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();
    let mut text = String::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = body.frame().await {
            let frame = frame.expect("frame");
            if let Some(data) = frame.data_ref() {
                text.push_str(&String::from_utf8_lossy(data));
                if text.contains("session_ended") {
                    break;
                }
            }
        }
    })
    .await
    .expect("terminal event replay");
    assert!(
        text.contains("session_ended"),
        "missing terminal event: {text}"
    );
}

#[tokio::test]
async fn live_session_stream_forwards_terminal_event_batches() {
    use http_body_util::BodyExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(DaemonState::new(engine(dir.path())));
    let app = http::router(state);
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": dir.path(),
                        "model": "mock-provider/mock-model-fast",
                        "title": "live sse"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create");
    let created = body_json(created).await;
    let session_id = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();
    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/sessions/{session_id}/stream"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("stream");
    let mut body = response.into_body();
    let mut text = String::new();
    // Consume the initial replay frame before ending the session. The terminal
    // event must then arrive through the live EventBatch path.
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = body.frame().await {
            let frame = frame.expect("frame");
            if let Some(data) = frame.data_ref() {
                text.push_str(&String::from_utf8_lossy(data));
                if text.contains("session_started") {
                    break;
                }
            }
        }
    })
    .await
    .expect("initial replay");
    let end = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session_id}/end"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"reason": "completed"}).to_string()))
                .unwrap(),
        )
        .await
        .expect("end");
    assert_eq!(end.status(), StatusCode::OK);
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = body.frame().await {
            let frame = frame.expect("frame");
            if let Some(data) = frame.data_ref() {
                text.push_str(&String::from_utf8_lossy(data));
                if text.contains("session_ended") {
                    break;
                }
            }
        }
    })
    .await
    .expect("live terminal event");
    assert!(
        text.contains("session_ended"),
        "missing live terminal event: {text}"
    );
}

struct ApprovalBackend {
    steps: std::sync::Mutex<std::collections::VecDeque<fcode_core::ModelStep>>,
}

#[async_trait::async_trait]
impl fcode_core::ModelBackend for ApprovalBackend {
    async fn complete(
        &self,
        _request: fcode_core::ModelRequest,
    ) -> Result<fcode_core::ModelReply, fcode_core::CoreError> {
        Err(fcode_core::CoreError::Backend("step backend".into()))
    }

    async fn step(
        &self,
        _request: fcode_core::ModelRequest,
    ) -> Result<fcode_core::ModelStep, fcode_core::CoreError> {
        self.steps
            .lock()
            .expect("steps")
            .pop_front()
            .ok_or_else(|| fcode_core::CoreError::Backend("no step".into()))
    }
}

struct RecordingDispatcher {
    calls: std::sync::Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl fcode_core::ToolDispatcher for RecordingDispatcher {
    async fn dispatch(
        &self,
        invocation: fcode_core::ToolInvocation,
    ) -> Result<String, fcode_core::CoreError> {
        self.calls
            .lock()
            .expect("calls")
            .push(invocation.tool.clone());
        Ok("dispatched".to_string())
    }
}

struct ApprovalHarness {
    app: axum::Router,
    broker: Arc<fcode_daemon::approval::ApprovalBroker>,
    permissions: Arc<fcode_daemon::permission::PermissionRegistry>,
    dispatcher: Arc<RecordingDispatcher>,
    dir: tempfile::TempDir,
}

fn approval_harness() -> ApprovalHarness {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(ApprovalBackend {
        steps: std::sync::Mutex::new(
            vec![
                fcode_core::ModelStep {
                    text: "editing".to_string(),
                    reasoning: None,
                    usage: None,
                    calls: vec![fcode_core::ModelToolCall {
                        provider_call_id: "call_approval".to_string(),
                        tool: "edit_file".to_string(),
                        arguments: json!({"path": "src/lib.rs"}),
                        thought_signature: None,
                    }],
                    attempts: 1,
                },
                fcode_core::ModelStep {
                    text: "final".to_string(),
                    reasoning: None,
                    usage: None,
                    calls: Vec::new(),
                    attempts: 1,
                },
            ]
            .into(),
        ),
    });
    let permissions = Arc::new(fcode_daemon::permission::PermissionRegistry::new());
    let broker = fcode_daemon::approval::ApprovalBroker::new();
    let gate = Arc::new(fcode_daemon::approval::DaemonApprovalGate::new(
        Arc::clone(&broker),
        Arc::clone(&permissions),
    ));
    let dispatcher = Arc::new(RecordingDispatcher {
        calls: std::sync::Mutex::new(Vec::new()),
    });
    let engine = SessionEngine::open_with_parts(
        dir.path().join("approval.sqlite3"),
        backend,
        Some(dispatcher.clone()),
        Some(gate),
    )
    .expect("engine");
    let state = Arc::new(
        DaemonState::new(engine)
            .with_permissions(Arc::clone(&permissions))
            .with_approvals(Arc::clone(&broker)),
    );
    ApprovalHarness {
        app: http::router(state),
        broker,
        permissions,
        dispatcher,
        dir,
    }
}

async fn create_ask_session(harness: &ApprovalHarness) -> String {
    let created = harness
        .app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": harness.dir.path(),
                        "model": "mock-provider/mock-model-fast",
                        "title": "approval",
                        "permission": "ask"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create");
    assert_eq!(created.status(), StatusCode::OK);
    body_json(created).await["session"]["id"]
        .as_str()
        .expect("session")
        .to_string()
}

async fn wait_for_approval(harness: &ApprovalHarness, session: &str) -> Value {
    for _ in 0..100 {
        let events = harness
            .app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/v1/sessions/{session}/events?after_seq=0&limit=100"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .expect("events");
        let value = body_json(events).await;
        if let Some(event) = value["events"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|event| event["kind"]["type"].as_str() == Some("approval_requested"))
        {
            return event.clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("approval was never journaled");
}

#[tokio::test]
async fn http_ask_mode_suspends_the_tool_until_allow() {
    let harness = approval_harness();
    let session = create_ask_session(&harness).await;
    let app = harness.app.clone();
    let session_for_prompt = session.clone();
    let prompt = tokio::spawn(async move {
        app.oneshot(
            Request::post(format!("/api/v1/sessions/{session_for_prompt}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"text": "edit the file"}).to_string()))
                .unwrap(),
        )
        .await
        .expect("prompt")
    });
    let event = wait_for_approval(&harness, &session).await;
    let approval = event["kind"]["data"]["approval_id"]
        .as_str()
        .expect("approval id")
        .to_string();
    assert_eq!(
        event["kind"]["data"]["arguments"]["path"].as_str(),
        Some("src/lib.rs")
    );
    assert!(harness.dispatcher.calls.lock().expect("calls").is_empty());
    let resolved = harness
        .app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/approvals"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"approval_id": approval, "decision": "approve"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("resolve");
    assert_eq!(resolved.status(), StatusCode::OK);
    let outcome = prompt.await.expect("prompt task");
    assert_eq!(outcome.status(), StatusCode::OK);
    assert_eq!(
        harness.dispatcher.calls.lock().expect("calls").as_slice(),
        ["edit_file"]
    );
    assert_eq!(harness.broker.pending_count(), 0);
}

#[tokio::test]
async fn http_deny_never_dispatches_and_allow_session_marks_the_session() {
    use std::str::FromStr;
    let harness = approval_harness();
    let session = create_ask_session(&harness).await;
    let app = harness.app.clone();
    let session_for_prompt = session.clone();
    let prompt = tokio::spawn(async move {
        app.oneshot(
            Request::post(format!("/api/v1/sessions/{session_for_prompt}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"text": "edit the file"}).to_string()))
                .unwrap(),
        )
        .await
        .expect("prompt")
    });
    let event = wait_for_approval(&harness, &session).await;
    let approval = event["kind"]["data"]["approval_id"]
        .as_str()
        .expect("approval id")
        .to_string();
    let resolved = harness
        .app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/approvals"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"approval_id": approval, "decision": "deny"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("resolve");
    assert_eq!(resolved.status(), StatusCode::OK);
    let outcome = prompt.await.expect("prompt task");
    assert_eq!(outcome.status(), StatusCode::OK);
    assert!(harness.dispatcher.calls.lock().expect("calls").is_empty());
    let parsed = fcode_protocol::SessionId::from_str(&session).expect("session id");
    assert_eq!(
        harness.permissions.mode(parsed),
        fcode_daemon::permission::PermissionMode::Ask
    );
    let _ = parsed;
}

#[tokio::test]
async fn http_allow_session_requires_a_real_request_and_dispatches() {
    let harness = approval_harness();
    let session = create_ask_session(&harness).await;
    let app = harness.app.clone();
    let prompt_session = session.clone();
    let prompt = tokio::spawn(async move {
        app.oneshot(
            Request::post(format!("/api/v1/sessions/{prompt_session}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"text": "edit the file"}).to_string()))
                .unwrap(),
        )
        .await
        .expect("prompt")
    });
    let event = wait_for_approval(&harness, &session).await;
    let approval = event["kind"]["data"]["approval_id"]
        .as_str()
        .expect("approval");
    let response = harness
        .app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/approvals"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"approval_id": approval, "decision": "approve_for_session"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("resolve");
    assert_eq!(response.status(), StatusCode::OK);
    let outcome = prompt.await.expect("prompt");
    assert_eq!(outcome.status(), StatusCode::OK);
    assert_eq!(
        harness.dispatcher.calls.lock().expect("calls").as_slice(),
        ["edit_file"]
    );
}

#[tokio::test]
async fn approved_write_file_reaches_the_real_dispatcher_in_ask_mode() {
    use std::str::FromStr;
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(ApprovalBackend {
        steps: std::sync::Mutex::new(
            vec![
                fcode_core::ModelStep {
                    text: "writing".to_string(),
                    reasoning: None,
                    usage: None,
                    calls: vec![fcode_core::ModelToolCall {
                        provider_call_id: "call_write".to_string(),
                        tool: "write_file".to_string(),
                        arguments: json!({"path": "approved.txt", "content": "approved by engine\n"}),
                        thought_signature: None,
                    }],
                    attempts: 1,
                },
                fcode_core::ModelStep {
                    text: "final".to_string(),
                    reasoning: None,
                    usage: None,
                    calls: Vec::new(),
                    attempts: 1,
                },
            ]
            .into(),
        ),
    });
    let permissions = Arc::new(fcode_daemon::permission::PermissionRegistry::new());
    let broker = fcode_daemon::approval::ApprovalBroker::new();
    let gate = Arc::new(fcode_daemon::approval::DaemonApprovalGate::new(
        Arc::clone(&broker),
        Arc::clone(&permissions),
    ));
    let dispatcher = Arc::new(
        fcode_daemon::WorkspaceDispatcher::new().with_permissions(Arc::clone(&permissions)),
    );
    let engine = SessionEngine::open_with_parts(
        dir.path().join("write.sqlite3"),
        backend,
        Some(dispatcher),
        Some(gate),
    )
    .expect("engine");
    let state = Arc::new(
        DaemonState::new(engine)
            .with_permissions(Arc::clone(&permissions))
            .with_approvals(Arc::clone(&broker)),
    );
    let app = http::router(state);
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": dir.path(),
                        "model": "mock-provider/mock-model-fast",
                        "title": "write approval",
                        "permission": "ask"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create");
    let session = body_json(created).await["session"]["id"]
        .as_str()
        .expect("session")
        .to_string();
    let app_for_prompt = app.clone();
    let prompt_session = session.clone();
    let prompt = tokio::spawn(async move {
        app_for_prompt
            .oneshot(
                Request::post(format!("/api/v1/sessions/{prompt_session}/prompt"))
                    .header("content-type", "application/json")
                    .body(Body::from(json!({"text": "write the file"}).to_string()))
                    .unwrap(),
            )
            .await
            .expect("prompt")
    });
    let mut approval_id = None;
    for _ in 0..100 {
        let events = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/v1/sessions/{session}/events?after_seq=0&limit=100"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .expect("events");
        let value = body_json(events).await;
        if let Some(id) = value["events"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|event| event["kind"]["type"].as_str() == Some("approval_requested"))
            .and_then(|event| event["kind"]["data"]["approval_id"].as_str())
        {
            approval_id = Some(id.to_string());
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let approval_id = approval_id.expect("approval requested");
    let resolved = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/approvals"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"approval_id": approval_id, "decision": "approve"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("resolve");
    assert_eq!(resolved.status(), StatusCode::OK);
    let outcome = prompt.await.expect("prompt");
    assert_eq!(outcome.status(), StatusCode::OK);
    let text = std::fs::read_to_string(dir.path().join("approved.txt")).expect("written file");
    assert_eq!(text, "approved by engine\n");
    let _ = fcode_protocol::SessionId::from_str(&session).expect("session");
}

#[tokio::test]
async fn fabricated_approval_id_cannot_disarm_ask_mode() {
    let harness = approval_harness();
    let session = create_ask_session(&harness).await;
    let response = harness
        .app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/approvals"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "approval_id": "00000000-0000-7000-8000-000000000001",
                        "decision": "approve_for_session"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("resolve");
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let app = harness.app.clone();
    let prompt_session = session.clone();
    let prompt = tokio::spawn(async move {
        app.oneshot(
            Request::post(format!("/api/v1/sessions/{prompt_session}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"text": "edit the file"}).to_string()))
                .unwrap(),
        )
        .await
        .expect("prompt")
    });
    let event = wait_for_approval(&harness, &session).await;
    assert_eq!(event["kind"]["type"], "approval_requested");
    let approval = event["kind"]["data"]["approval_id"]
        .as_str()
        .expect("approval");
    let response = harness
        .app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/approvals"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"approval_id": approval, "decision": "deny"}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("resolve");
    assert_eq!(response.status(), StatusCode::OK);
    let _ = prompt.await.expect("prompt");
}

struct SlowBackend;

#[async_trait::async_trait]
impl fcode_core::ModelBackend for SlowBackend {
    async fn complete(
        &self,
        _request: fcode_core::ModelRequest,
    ) -> Result<fcode_core::ModelReply, fcode_core::CoreError> {
        Ok(fcode_core::ModelReply {
            text: "title".to_string(),
            reasoning: None,
            usage: None,
            attempts: 1,
        })
    }

    async fn step(
        &self,
        request: fcode_core::ModelRequest,
    ) -> Result<fcode_core::ModelStep, fcode_core::CoreError> {
        if request.prompt.contains("SLOW_EVAL_TURN") || request.prompt.contains("FAIL_EVAL_TURN") {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        if request.prompt.contains("FAIL_EVAL_TURN") {
            return Err(fcode_core::CoreError::Backend("fatal backend".into()));
        }
        Ok(fcode_core::ModelStep {
            text: format!("slow reply: {}", request.prompt),
            reasoning: None,
            usage: None,
            calls: Vec::new(),
            attempts: 1,
        })
    }
}

async fn create_session_for_test(app: &axum::Router, dir: &std::path::Path, title: &str) -> String {
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": dir,
                        "model": "mock-provider/mock-model-fast",
                        "title": title,
                        "permission": "swarm-auto"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create");
    assert_eq!(created.status(), StatusCode::OK);
    body_json(created).await["session"]["id"]
        .as_str()
        .expect("session")
        .to_string()
}

async fn events_for_test(app: &axum::Router, session: &str) -> Vec<Value> {
    let response = app
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/v1/sessions/{session}/events?after_seq=0&limit=100"
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .expect("events");
    assert_eq!(response.status(), StatusCode::OK);
    body_json(response).await["events"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

async fn wait_for_event_type(app: &axum::Router, session: &str, kind: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if events_for_test(app, session)
            .await
            .iter()
            .any(|event| event["kind"]["type"] == kind)
        {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {kind}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn cancel_pauses_queued_prompt_and_delete_clears_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = SessionEngine::open(dir.path().join("queue.sqlite3"), Arc::new(SlowBackend))
        .expect("engine");
    let state = Arc::new(DaemonState::new(engine));
    let app = http::router(Arc::clone(&state));
    let session = create_session_for_test(&app, dir.path(), "cancel queue").await;
    let session_id = session.parse::<fcode_protocol::SessionId>().expect("id");

    let first = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "SLOW_EVAL_TURN cancel me", "async": true}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("first prompt");
    assert_eq!(first.status(), StatusCode::OK);
    let queued = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "QUEUED_AFTER_CANCEL", "async": true, "enqueue": true})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("queued prompt");
    assert_eq!(queued.status(), StatusCode::OK);
    assert_eq!(state.turns.queued_len(session_id), 1);

    let cancel = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/cancel"))
                .header("content-type", "application/json")
                .body(Body::from(json!({}).to_string()))
                .unwrap(),
        )
        .await
        .expect("cancel");
    assert_eq!(cancel.status(), StatusCode::OK);
    wait_for_event_type(&app, &session, "turn_cancelled").await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    // An enqueue-triggered drain after cancellation must honor the same pause
    // gate as the finish guard and leave the queued prompt untouched.
    state.turns.drain_queue(&state, session_id);
    tokio::time::sleep(Duration::from_millis(250)).await;

    assert_eq!(state.turns.queued_len(session_id), 1);
    let events = events_for_test(&app, &session).await;
    assert!(!events.iter().any(|event| {
        event["kind"]["type"] == "user_message"
            && event["kind"]["data"]["text"] == "QUEUED_AFTER_CANCEL"
    }));

    let deleted = app
        .clone()
        .oneshot(
            Request::delete(format!("/api/v1/sessions/{session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("delete");
    assert_eq!(deleted.status(), StatusCode::OK);
    assert_eq!(state.turns.queued_len(session_id), 0);
}

#[tokio::test]
async fn fatal_backend_error_does_not_auto_fire_queued_prompt() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = SessionEngine::open(dir.path().join("queue.sqlite3"), Arc::new(SlowBackend))
        .expect("engine");
    let state = Arc::new(DaemonState::new(engine));
    let app = http::router(Arc::clone(&state));
    let session = create_session_for_test(&app, dir.path(), "fatal queue").await;
    let session_id = session.parse::<fcode_protocol::SessionId>().expect("id");

    let first = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "FAIL_EVAL_TURN first", "async": true}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("first prompt");
    assert_eq!(first.status(), StatusCode::OK);
    let queued = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "QUEUED_AFTER_FATAL", "async": true, "enqueue": true})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("queued prompt");
    assert_eq!(queued.status(), StatusCode::OK);
    assert_eq!(state.turns.queued_len(session_id), 1);

    wait_for_event_type(&app, &session, "error").await;
    tokio::time::sleep(Duration::from_millis(350)).await;

    assert_eq!(state.turns.queued_len(session_id), 1);
    let events = events_for_test(&app, &session).await;
    assert!(!events.iter().any(|event| {
        event["kind"]["type"] == "user_message"
            && event["kind"]["data"]["text"] == "QUEUED_AFTER_FATAL"
    }));

    let ended = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/end"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"reason": "failed"}).to_string()))
                .unwrap(),
        )
        .await
        .expect("end");
    assert_eq!(ended.status(), StatusCode::OK);
    assert_eq!(state.turns.queued_len(session_id), 0);
}

#[tokio::test]
async fn end_session_clears_queued_prompts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = SessionEngine::open(dir.path().join("queue.sqlite3"), Arc::new(SlowBackend))
        .expect("engine");
    let state = Arc::new(DaemonState::new(engine));
    let app = http::router(Arc::clone(&state));
    let session = create_session_for_test(&app, dir.path(), "end queue").await;
    let session_id = session.parse::<fcode_protocol::SessionId>().expect("id");

    let first = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "SLOW_EVAL_TURN end me", "async": true}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("first prompt");
    assert_eq!(first.status(), StatusCode::OK);
    let queued = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "QUEUED_BEFORE_END", "async": true, "enqueue": true})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("queued prompt");
    assert_eq!(queued.status(), StatusCode::OK);
    assert_eq!(state.turns.queued_len(session_id), 1);

    let ended = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/end"))
                .header("content-type", "application/json")
                .body(Body::from(json!({"reason": "cancelled"}).to_string()))
                .unwrap(),
        )
        .await
        .expect("end");
    assert_eq!(ended.status(), StatusCode::OK);
    assert_eq!(state.turns.queued_len(session_id), 0);
    tokio::time::sleep(Duration::from_millis(350)).await;
    let events = events_for_test(&app, &session).await;
    assert!(!events.iter().any(|event| {
        event["kind"]["type"] == "user_message"
            && event["kind"]["data"]["text"] == "QUEUED_BEFORE_END"
    }));
}

#[tokio::test]
async fn concurrent_prompt_returns_structured_busy_and_opt_in_enqueue_drains_fifo() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = SessionEngine::open(dir.path().join("busy.sqlite3"), Arc::new(SlowBackend))
        .expect("engine");
    let state = Arc::new(DaemonState::new(engine));
    let app = http::router(state);
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": dir.path(),
                        "model": "mock-provider/mock-model-fast",
                        "title": "busy",
                        "permission": "swarm-auto"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create");
    assert_eq!(created.status(), StatusCode::OK);
    let session = body_json(created).await["session"]["id"]
        .as_str()
        .expect("session")
        .to_string();

    let first_app = app.clone();
    let first_session = session.clone();
    let first = tokio::spawn(async move {
        first_app
            .oneshot(
                Request::post(format!("/api/v1/sessions/{first_session}/prompt"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"text": "SLOW_EVAL_TURN first", "async": true}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .expect("first prompt")
    });
    assert_eq!(first.await.expect("first task").status(), StatusCode::OK);

    let busy = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "concurrent without enqueue", "async": true}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("busy prompt");
    assert_eq!(busy.status(), StatusCode::CONFLICT);
    let busy = body_json(busy).await;
    assert_eq!(busy["code"], json!("SessionBusy"));
    assert_eq!(busy["retryable"], json!(true));
    assert!(
        !busy["message"]
            .as_str()
            .unwrap_or("")
            .contains("model backend failed:")
    );

    let queued = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "QUEUED_FOLLOW_UP", "async": true, "enqueue": true}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("queued prompt");
    assert_eq!(queued.status(), StatusCode::OK);
    let queued = body_json(queued).await;
    assert_eq!(queued["queued"], json!(true));

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let events = app
            .clone()
            .oneshot(
                Request::get(format!(
                    "/api/v1/sessions/{session}/events?after_seq=0&limit=100"
                ))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .expect("events");
        let events = body_json(events).await;
        let assistant = events["events"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|event| event["kind"]["type"] == "assistant_message")
            .count();
        if assistant >= 2 {
            let users: Vec<String> = events["events"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|event| event["kind"]["type"] == "user_message")
                .filter_map(|event| event["kind"]["data"]["text"].as_str().map(str::to_string))
                .collect();
            let first_index = users
                .iter()
                .position(|text| text.contains("SLOW_EVAL_TURN"))
                .expect("first user message");
            let queued_index = users
                .iter()
                .position(|text| text == "QUEUED_FOLLOW_UP")
                .expect("queued user message");
            assert!(first_index < queued_index, "{users:?}");
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "queued turn drained"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let deleted = app
        .clone()
        .oneshot(
            Request::delete(format!("/api/v1/sessions/{session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("delete");
    assert_eq!(deleted.status(), StatusCode::OK);
}

fn first_stream_turn_id(text: &str) -> fcode_protocol::TurnId {
    use std::str::FromStr;
    let marker = "\"turn_id\":\"";
    let start = text.find(marker).expect("delta frame carries the turn id") + marker.len();
    fcode_protocol::TurnId::from_str(&text[start..start + 36]).expect("turn id parses")
}

async fn read_until(body: &mut Body, text: &mut String, needle: &str) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while !text.contains(needle) {
            let frame = body
                .frame()
                .await
                .expect("stream stays open")
                .expect("frame");
            if let Some(data) = frame.data_ref() {
                text.push_str(&String::from_utf8_lossy(data));
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("stream never contained {needle}: {text}"));
}

#[tokio::test]
async fn http_session_stream_suppresses_deltas_for_settled_turns() {
    let dir = tempfile::tempdir().expect("tempdir");
    let release = Arc::new(tokio::sync::Notify::new());
    let backend = Arc::new(GatedStreamingBackend {
        release: Arc::clone(&release),
    });
    let engine = SessionEngine::open(dir.path().join("daemon.sqlite3"), backend).expect("engine");
    let state = Arc::new(DaemonState::new(engine));
    let app = http::router(Arc::clone(&state));
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"cwd": dir.path(), "model": "mock-provider/mock-model-fast"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create");
    let created = body_json(created).await;
    let session_id = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();
    let response = app
        .clone()
        .oneshot(
            Request::get(format!("/api/v1/sessions/{session_id}/stream"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("stream");
    let mut body = response.into_body();
    let mut text = String::new();
    read_until(&mut body, &mut text, "session_started").await;
    app.clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session_id}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "stream prompt", "async": true}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("prompt");
    read_until(&mut body, &mut text, "\"text\":\"Hel\"").await;
    let turn_id = first_stream_turn_id(&text);
    release.notify_one();
    read_until(&mut body, &mut text, "\"type\":\"assistant_message\"").await;

    // The client already received this turn's authoritative text. A delta
    // published afterwards for the same (now durable) turn is stale replay and
    // must not be forwarded, or the client would duplicate part of the answer.
    let parsed = session_id
        .parse::<fcode_protocol::SessionId>()
        .expect("session id");
    state.engine.publish_delta(parsed, turn_id, "LATE", None);
    // A delta for a turn the stream has never settled still streams live.
    let fresh = fcode_protocol::TurnId::new();
    state.engine.publish_delta(parsed, fresh, "FRESH", None);
    read_until(&mut body, &mut text, "FRESH").await;
    assert!(
        !text.contains("LATE"),
        "delta for a durably settled turn must be suppressed: {text}"
    );
}

#[tokio::test]
async fn http_session_stream_normalizes_a_cursor_beyond_the_tail() {
    // A client opening the stream with a live-only sentinel cursor must still
    // receive durable events published after subscribing. Sending the raw
    // sentinel downstream would make the live sequence filter reject every
    // event and hang the subscription.
    let dir = tempfile::tempdir().expect("tempdir");
    let release = Arc::new(tokio::sync::Notify::new());
    let backend = Arc::new(GatedStreamingBackend {
        release: Arc::clone(&release),
    });
    let engine = SessionEngine::open(dir.path().join("daemon.sqlite3"), backend).expect("engine");
    let state = Arc::new(DaemonState::new(engine));
    let app = http::router(Arc::clone(&state));
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"cwd": dir.path(), "model": "mock-provider/mock-model-fast"})
                        .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create");
    let created = body_json(created).await;
    let session_id = created["session"]["id"]
        .as_str()
        .expect("session id")
        .to_string();
    app.clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session_id}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"text": "stream prompt", "async": true}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("prompt");
    let response = app
        .clone()
        .oneshot(
            Request::get(format!(
                "/api/v1/sessions/{session_id}/stream?after_seq={}",
                u64::MAX
            ))
            .body(Body::empty())
            .unwrap(),
        )
        .await
        .expect("stream");
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body();
    let mut text = String::new();
    release.notify_one();
    read_until(&mut body, &mut text, "\"type\":\"assistant_message\"").await;
    assert!(
        text.contains("\"text\":\"lo\""),
        "live deltas must keep streaming for a normalized cursor: {text}"
    );
}

#[tokio::test]
async fn bind_environment_endpoint_rejects_unknown_session_without_mutating_state() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(DaemonState::new(engine(dir.path())));
    let app = http::router(state.clone());

    let missing_id = "00000000-0000-0000-0000-000000000000";
    let response = app
        .oneshot(
            Request::post(format!("/api/v1/sessions/{missing_id}/environment"))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "environment_id": "local" }).to_string()))
                .unwrap(),
        )
        .await
        .expect("bind");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let payload = body_json(response).await;
    assert_eq!(payload["code"], "not_found");
    assert_eq!(
        state
            .environments
            .for_session(missing_id.parse().expect("id")),
        "local"
    );
}

#[tokio::test]
async fn bind_environment_endpoint_syncs_remote_workspace_marker() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(DaemonState::new(engine(dir.path())));
    let app = http::router(state.clone());

    let create = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": dir.path(),
                        "model": "mock-provider/mock-model-fast",
                        "title": "local"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create");
    let created = body_json(create).await;
    let id = created["session"]["id"].as_str().expect("session id");
    let session_id: fcode_protocol::SessionId = id.parse().expect("session id parse");

    // Force remote marker (simulates a prior remote bind) then rebind to local.
    state
        .engine
        .set_remote_workspace(session_id, true)
        .expect("set remote");
    assert!(state.engine.session_is_remote(session_id));

    let rebound = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{id}/environment"))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "environment_id": "local" }).to_string()))
                .unwrap(),
        )
        .await
        .expect("rebind");
    assert_eq!(rebound.status(), StatusCode::OK);
    let rebound_json = body_json(rebound).await;
    assert_eq!(rebound_json["environment_id"], "local");
    assert_eq!(rebound_json["remote_workspace"], false);
    assert!(!state.engine.session_is_remote(session_id));

    // Flipping back to remote via engine then local again keeps preflight local.
    state
        .engine
        .set_remote_workspace(session_id, true)
        .expect("set remote again");
    let rebound_local = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{id}/environment"))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "environment_id": "local" }).to_string()))
                .unwrap(),
        )
        .await
        .expect("rebind local");
    assert_eq!(rebound_local.status(), StatusCode::OK);
    assert!(!state.engine.session_is_remote(session_id));
}

#[tokio::test]
async fn branch_and_handoff_from_remote_session_preserve_remote_marker() {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = Arc::new(DaemonState::new(engine(dir.path())));
    let app = http::router(state.clone());

    let started = state
        .engine
        .start_session_remote(fcode_core::StartSessionRequest {
            cwd: "/nonexistent/remote/workspace".to_string(),
            model: "mock-provider/mock-model-fast".to_string(),
            title: Some("remote parent".to_string()),
            prompt: None,
            options: fcode_core::SessionOptions::default(),
        })
        .await
        .expect("remote start");
    let parent_id = started.summary.id.to_string();
    state
        .environments
        .bind_session(started.summary.id, "ssh:remote-test");

    let branched = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{parent_id}/branch"))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "title": "remote branch" }).to_string()))
                .unwrap(),
        )
        .await
        .expect("branch");
    assert_eq!(branched.status(), StatusCode::OK);
    let branched_json = body_json(branched).await;
    let branch_id: fcode_protocol::SessionId = branched_json["session"]["id"]
        .as_str()
        .expect("branch id")
        .parse()
        .expect("parse branch id");
    assert!(state.engine.session_is_remote(branch_id));
    assert_eq!(state.environments.for_session(branch_id), "ssh:remote-test");

    let handoff = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{parent_id}/handoff"))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "title": "remote handoff" }).to_string()))
                .unwrap(),
        )
        .await
        .expect("handoff");
    assert_eq!(handoff.status(), StatusCode::OK);
    let handoff_json = body_json(handoff).await;
    let child_id: fcode_protocol::SessionId = handoff_json["session"]["id"]
        .as_str()
        .expect("handoff id")
        .parse()
        .expect("parse handoff id");
    assert!(state.engine.session_is_remote(child_id));
    assert_eq!(handoff_json["remote_workspace"], true);
    assert_eq!(state.environments.for_session(child_id), "ssh:remote-test");

    // Turns on both children skip local workspace preflight.
    state
        .engine
        .submit_prompt(branch_id, "branch prompt".to_string())
        .await
        .expect("branch turn");
    state
        .engine
        .submit_prompt(child_id, "handoff prompt".to_string())
        .await
        .expect("handoff turn");
    assert_eq!(state.engine.session_baseline(branch_id), None);
    assert_eq!(state.engine.session_baseline(child_id), None);

    // Remote marker survives restart/reopen.
    let db = dir.path().join("daemon.sqlite3");
    drop(app);
    drop(state);
    let reopened = SessionEngine::open(&db, Arc::new(TestBackend)).expect("reopen");
    assert!(reopened.session_is_remote(branch_id));
    assert!(reopened.session_is_remote(child_id));
}

#[tokio::test]
async fn branch_and_handoff_reject_remote_marker_without_binding_after_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("daemon.sqlite3");
    let engine = SessionEngine::open(&db, Arc::new(TestBackend)).expect("engine");
    let state = Arc::new(DaemonState::new(engine));
    let parent = state
        .engine
        .start_session_remote(fcode_core::StartSessionRequest {
            cwd: "/srv/remote/repo".to_string(),
            model: "mock-provider/mock-model-fast".to_string(),
            title: Some("remote parent".to_string()),
            prompt: None,
            options: fcode_core::SessionOptions::default(),
        })
        .await
        .expect("start remote parent")
        .summary
        .id;

    // Simulate restart: persisted remote marker remains, but no explicit in-memory binding.
    state.environments.unbind_session(parent);
    assert!(state.engine.session_is_remote(parent));
    assert_eq!(state.environments.explicit_for_session(parent), None);

    let app = http::router(Arc::clone(&state));

    let branched = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{parent}/branch"))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "title": "child" }).to_string()))
                .unwrap(),
        )
        .await
        .expect("branch");
    assert_eq!(branched.status(), StatusCode::CONFLICT);
    let branched_json = body_json(branched).await;
    assert_eq!(branched_json["code"], "environment_rebind_required");
    assert!(
        state
            .engine
            .list_sessions(20)
            .expect("list")
            .iter()
            .all(|s| s.id == parent)
    );

    let handoff = app
        .oneshot(
            Request::post(format!("/api/v1/sessions/{parent}/handoff"))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "title": "handoff" }).to_string()))
                .unwrap(),
        )
        .await
        .expect("handoff");
    assert_eq!(handoff.status(), StatusCode::CONFLICT);
    let handoff_json = body_json(handoff).await;
    assert_eq!(handoff_json["code"], "environment_rebind_required");
    assert!(
        state
            .engine
            .list_sessions(20)
            .expect("list")
            .iter()
            .all(|s| s.id == parent)
    );
}

#[tokio::test]
async fn restarted_remote_session_without_binding_rejects_prompt_branch_handoff_until_rebound() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let db = dir.path().join("daemon.sqlite3");
    let engine = SessionEngine::open(&db, Arc::new(TestBackend)).expect("engine");
    let state = Arc::new(DaemonState::new(engine));
    let app = http::router(Arc::clone(&state));

    let parent = state
        .engine
        .start_session(fcode_core::StartSessionRequest {
            cwd: workspace.display().to_string(),
            model: "mock-provider/mock-model-fast".to_string(),
            title: Some("remote parent".to_string()),
            prompt: None,
            options: fcode_core::SessionOptions::default(),
        })
        .await
        .expect("start session")
        .summary
        .id;

    // Simulate a restored remote session that lost its explicit environment binding.
    // Mark remote in the engine and bind/unbind to leave no explicit binding.
    state
        .engine
        .set_remote_workspace(parent, true)
        .expect("mark remote");
    state.environments.bind_session(parent, "ssh:B");
    state.environments.unbind_session(parent);
    state.environments.set_active("ssh:B");
    assert!(state.engine.session_is_remote(parent));
    assert_eq!(state.environments.explicit_for_session(parent), None);

    let prompt = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{parent}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "text": "hello" }).to_string()))
                .unwrap(),
        )
        .await
        .expect("prompt");
    assert_eq!(prompt.status(), StatusCode::CONFLICT);
    let prompt_json = body_json(prompt).await;
    assert_eq!(prompt_json["code"], "environment_rebind_required");
    assert_eq!(
        prompt_json["details"]["session_id"].as_str(),
        Some(parent.to_string().as_str())
    );

    let branched = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{parent}/branch"))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "title": "child" }).to_string()))
                .unwrap(),
        )
        .await
        .expect("branch");
    assert_eq!(branched.status(), StatusCode::CONFLICT);
    let branched_json = body_json(branched).await;
    assert_eq!(branched_json["code"], "environment_rebind_required");

    let handoff = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{parent}/handoff"))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "title": "handoff" }).to_string()))
                .unwrap(),
        )
        .await
        .expect("handoff");
    assert_eq!(handoff.status(), StatusCode::CONFLICT);
    let handoff_json = body_json(handoff).await;
    assert_eq!(handoff_json["code"], "environment_rebind_required");

    let rebound = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{parent}/environment"))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "environment_id": "local" }).to_string()))
                .unwrap(),
        )
        .await
        .expect("rebind");
    assert_eq!(rebound.status(), StatusCode::OK);
    let rebound_json = body_json(rebound).await;
    assert_eq!(rebound_json["remote_workspace"], false);
    assert_eq!(
        state.environments.explicit_for_session(parent),
        Some("local".to_string())
    );
    assert!(!state.engine.session_is_remote(parent));

    let prompt_after = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{parent}/prompt"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({ "text": "hello after rebind", "async": true }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("prompt after rebind");
    assert_eq!(prompt_after.status(), StatusCode::OK);
    let prompt_after_json = body_json(prompt_after).await;
    assert_eq!(prompt_after_json["accepted"], true);
    let turn_id = prompt_after_json["turnId"].as_str().expect("turn id");
    assert!(!turn_id.is_empty());
}
