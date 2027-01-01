// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! v1.0.5 core engine tests: session options, per-turn overrides, step usage
//! events, and model-aware request fields.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use fcode_core::{
    CoreError, ModelBackend, ModelReply, ModelRequest, ModelStep, ModelToolCall, PromptOptions,
    SessionEngine, SessionOptions, StartSessionRequest,
};
use fcode_protocol::{SessionEventKind, TokenUsage, TurnPauseReason};
use serde_json::{Value, json};

struct EchoBackend {
    requests: Arc<Mutex<Vec<ModelRequest>>>,
    steps: Mutex<Vec<ModelStep>>,
}

impl EchoBackend {
    fn new(steps: Vec<ModelStep>) -> Self {
        Self {
            requests: Arc::new(Mutex::new(Vec::new())),
            steps: Mutex::new(steps),
        }
    }
}

#[async_trait]
impl ModelBackend for EchoBackend {
    async fn complete(&self, request: ModelRequest) -> Result<ModelReply, CoreError> {
        self.requests.lock().expect("requests").push(request);
        Ok(ModelReply {
            text: "final".to_string(),
            reasoning: None,
            usage: Some(TokenUsage {
                input_tokens: 3,
                output_tokens: 2,
                reasoning_tokens: None,
                cached_input_tokens: Some(1),
            }),
            attempts: 1,
        })
    }

    async fn step(&self, request: ModelRequest) -> Result<ModelStep, CoreError> {
        self.requests.lock().expect("requests").push(request);
        let mut steps = self.steps.lock().expect("steps");
        if steps.is_empty() {
            Ok(ModelStep {
                text: "final".to_string(),
                reasoning: None,
                usage: Some(TokenUsage {
                    input_tokens: 3,
                    output_tokens: 2,
                    reasoning_tokens: Some(1),
                    cached_input_tokens: Some(1),
                }),
                calls: Vec::new(),
                attempts: 1,
            })
        } else {
            Ok(steps.remove(0))
        }
    }
}

struct OkDispatcher;

#[async_trait]
impl fcode_core::ToolDispatcher for OkDispatcher {
    async fn dispatch(&self, _invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        Ok("ok".to_string())
    }
}

fn tool_call_step() -> ModelStep {
    ModelStep {
        text: String::new(),
        reasoning: None,
        usage: Some(TokenUsage {
            input_tokens: 5,
            output_tokens: 1,
            reasoning_tokens: None,
            cached_input_tokens: Some(2),
        }),
        calls: vec![ModelToolCall {
            provider_call_id: "call_1".to_string(),
            tool: "read_file".to_string(),
            arguments: json!({"path": "README.md"}),
            thought_signature: Some("sig-1".to_string()),
        }],
        attempts: 1,
    }
}

#[tokio::test]
async fn session_options_prompt_overrides_and_step_usage_events_are_applied() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(EchoBackend::new(vec![tool_call_step()]));
    let requests = Arc::clone(&backend.requests);
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("v105.sqlite3"),
        backend,
        Some(Arc::new(OkDispatcher)),
    )
    .expect("engine");
    let started = engine
        .start_session(StartSessionRequest {
            cwd: dir.path().display().to_string(),
            model: "mock/model-a".to_string(),
            title: None,
            prompt: None,
            options: SessionOptions {
                max_steps: Some(12),
                max_tokens: Some(2048),
                system_prompt_append: Some("follow workspace rules".to_string()),
                ..SessionOptions::default()
            },
        })
        .await
        .expect("start");
    let session_id = started.summary.id;
    let outcome = engine
        .submit_prompt_with_options(
            session_id,
            fcode_protocol::TurnId::new(),
            "do work".to_string(),
            PromptOptions {
                max_steps: Some(20),
                max_tokens: Some(4096),
                model: Some("mock/model-b#high".to_string()),
                ..PromptOptions::default()
            },
        )
        .await
        .expect("turn");
    assert_eq!(outcome.step_count, 2);
    let usage = outcome.usage.expect("aggregated usage");
    assert_eq!(usage.input_tokens, 8);
    assert_eq!(usage.output_tokens, 3);
    assert_eq!(usage.reasoning_tokens, Some(1));
    assert_eq!(usage.cached_input_tokens, Some(3));

    let requests = requests.lock().expect("requests").clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].model, "mock/model-b#high");
    assert_eq!(
        requests[0].system_prompt_append.as_deref(),
        Some("follow workspace rules")
    );
    assert_eq!(requests[0].max_tokens, Some(4096));
    assert_eq!(
        requests[1].tool_context[0].tool_calls[0]
            .thought_signature
            .as_deref(),
        Some("sig-1")
    );

    let snapshot = engine.snapshot(session_id).expect("snapshot");
    assert_eq!(snapshot.summary.model, "mock/model-b#high");
    let step_events: Vec<&SessionEventKind> = snapshot
        .events
        .iter()
        .map(|event| &event.kind)
        .filter(|kind| matches!(kind, SessionEventKind::StepCompleted { .. }))
        .collect();
    assert_eq!(step_events.len(), 2);
    match step_events[0] {
        SessionEventKind::StepCompleted {
            step,
            usage,
            model,
            tool_calls,
            ..
        } => {
            assert_eq!(*step, 1);
            assert_eq!(*tool_calls, 1);
            assert_eq!(model, "mock/model-b#high");
            assert_eq!(usage.input_tokens, 5);
            assert_eq!(usage.cached_input_tokens, Some(2));
        }
        _ => unreachable!(),
    }
    assert!(snapshot.events.iter().any(|event| {
        matches!(
            &event.kind,
            SessionEventKind::ToolCallRequested {
                thought_signature: Some(signature),
                ..
            } if signature == "sig-1"
        )
    }));
}

#[tokio::test]
async fn per_session_max_steps_applies_and_prompt_override_wins() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(EchoBackend::new(Vec::new()));
    let requests = Arc::clone(&backend.requests);
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("v105-steps.sqlite3"),
        backend,
        Some(Arc::new(OkDispatcher)),
    )
    .expect("engine");
    // Backend returns a tool call every step, so the wrap-up path triggers.
    let looping = Arc::new(LoopingBackend);
    let engine2 = SessionEngine::open_with_dispatcher(
        dir.path().join("v105-loop.sqlite3"),
        looping,
        Some(Arc::new(OkDispatcher)),
    )
    .expect("engine2");
    let started = engine2
        .start_session(StartSessionRequest {
            cwd: dir.path().display().to_string(),
            model: "mock/model-a".to_string(),
            title: None,
            prompt: None,
            options: SessionOptions {
                max_steps: Some(4),
                max_tokens: None,
                system_prompt_append: None,
                ..SessionOptions::default()
            },
        })
        .await
        .expect("start");
    let outcome = engine2
        .submit_prompt(started.summary.id, "loop".to_string())
        .await
        .expect("turn");
    assert_eq!(outcome.stop, fcode_core::TurnStop::Paused);
    assert_eq!(outcome.step_limit, Some(4));
    assert_eq!(outcome.pause_reason, Some(TurnPauseReason::MaxStepsReached));

    let outcome = engine2
        .submit_prompt_with_options(
            started.summary.id,
            fcode_protocol::TurnId::new(),
            "longer".to_string(),
            PromptOptions {
                max_steps: Some(6),
                max_tokens: None,
                model: None,
                ..PromptOptions::default()
            },
        )
        .await
        .expect("second turn");
    assert_eq!(outcome.stop, fcode_core::TurnStop::Paused);
    assert_eq!(outcome.step_limit, Some(6));

    // Session defaults remain untouched by a per-prompt override.
    let started_short = engine
        .start_session(StartSessionRequest {
            cwd: dir.path().display().to_string(),
            model: "mock/model-a".to_string(),
            title: None,
            prompt: Some("hello".to_string()),
            options: SessionOptions {
                max_steps: Some(9),
                max_tokens: None,
                system_prompt_append: None,
                ..SessionOptions::default()
            },
        })
        .await
        .expect("start short");
    assert_eq!(
        started_short.summary.status,
        fcode_protocol::SessionStatus::Idle
    );
    let request = requests.lock().expect("requests").pop().expect("request");
    assert_eq!(request.model, "mock/model-a");
    assert!(request.tool_context.is_empty());
    let value: Value = serde_json::to_value(request.cwd).expect("cwd");
    assert!(value.as_str().is_some());
}

struct LoopingBackend;

#[async_trait]
impl ModelBackend for LoopingBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Ok(ModelReply {
            text: "wrap-up".to_string(),
            reasoning: None,
            usage: None,
            attempts: 1,
        })
    }

    async fn step(&self, _request: ModelRequest) -> Result<ModelStep, CoreError> {
        Ok(ModelStep {
            text: "loop".to_string(),
            reasoning: None,
            usage: None,
            calls: vec![ModelToolCall {
                provider_call_id: "call_loop".to_string(),
                tool: "read_file".to_string(),
                arguments: json!({"path": "README.md"}),
                thought_signature: None,
            }],
            attempts: 1,
        })
    }
}
