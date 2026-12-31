// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! GenAI span attribute tests without an external collector.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use fcode_core::backend::{ModelReply, ModelRequest};
use fcode_core::telemetry::{model_span, prompt_capture_enabled, provider_name, record_reply};
use fcode_protocol::{SessionId, TokenUsage, TurnId};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Subscriber};
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::prelude::*;

#[derive(Clone, Default)]
struct Capture {
    spans: Arc<Mutex<BTreeMap<u64, BTreeMap<String, String>>>>,
}

struct Visitor<'a>(&'a mut BTreeMap<String, String>);

impl Visit for Visitor<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0
            .insert(field.name().to_string(), format!("{value:?}"));
    }
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_string(), value.to_string());
    }
    fn record_u64(&mut self, field: &Field, value: u64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.0.insert(field.name().to_string(), value.to_string());
    }
    fn record_bool(&mut self, field: &Field, value: bool) {
        self.0.insert(field.name().to_string(), value.to_string());
    }
}

impl<S: Subscriber> Layer<S> for Capture {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, _ctx: Context<'_, S>) {
        let mut fields = BTreeMap::new();
        fields.insert("__name".to_string(), attrs.metadata().name().to_string());
        attrs.record(&mut Visitor(&mut fields));
        self.spans
            .lock()
            .expect("spans")
            .insert(id.into_u64(), fields);
    }

    fn on_record(&self, id: &Id, values: &Record<'_>, _ctx: Context<'_, S>) {
        let mut spans = self.spans.lock().expect("spans");
        if let Some(fields) = spans.get_mut(&id.into_u64()) {
            values.record(&mut Visitor(fields));
        }
    }

    fn on_event(&self, _event: &Event<'_>, _ctx: Context<'_, S>) {}
}

fn request() -> ModelRequest {
    ModelRequest {
        session_id: SessionId::new(),
        turn_id: TurnId::new(),
        model: "mock-alpha/model-fast".to_string(),
        cwd: std::env::temp_dir(),
        prompt: "secret prompt text".to_string(),
        images: Vec::new(),
        history: Vec::new(),
        tool_context: Vec::new(),
        system_prompt_append: None,
        max_tokens: None,
        workspace_baseline: None,
        workspace_instructions: None,
    }
}

fn reply() -> ModelReply {
    ModelReply {
        text: "secret answer text".to_string(),
        reasoning: None,
        usage: Some(TokenUsage {
            input_tokens: 11,
            output_tokens: 7,
            reasoning_tokens: None,
            cached_input_tokens: None,
        }),
        attempts: 1,
    }
}

fn capture_spans(capture_prompt: bool) -> BTreeMap<String, String> {
    let capture = Capture::default();
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    let request = request();
    tracing::subscriber::with_default(subscriber, || {
        let span = model_span(&request, capture_prompt);
        let _guard = span.enter();
        record_reply(&span, &reply(), capture_prompt, "mock-alpha/model-fast");
    });
    let spans = capture.spans.lock().expect("spans");
    spans
        .values()
        .find(|fields| {
            fields
                .get("__name")
                .is_some_and(|name| name == "gen_ai.chat")
        })
        .cloned()
        .expect("gen_ai.chat span")
}

#[test]
fn gen_ai_span_carries_semantic_convention_attributes() {
    let fields = capture_spans(false);
    assert_eq!(fields["__name"], "gen_ai.chat");
    assert_eq!(fields["gen_ai.operation.name"], "chat");
    assert_eq!(fields["gen_ai.provider.name"], "mock-alpha");
    assert_eq!(fields["gen_ai.request.model"], "mock-alpha/model-fast");
    assert_eq!(fields["gen_ai.usage.input_tokens"], "11");
    assert_eq!(fields["gen_ai.usage.output_tokens"], "7");
    assert!(
        !fields.contains_key("gen_ai.input.messages"),
        "prompt capture is opt-in"
    );
    assert!(!fields.contains_key("gen_ai.output.messages"));
}

#[test]
fn prompt_capture_is_explicit_and_records_messages() {
    let fields = capture_spans(true);
    assert_eq!(fields["gen_ai.input.messages"], "secret prompt text");
    assert_eq!(fields["gen_ai.output.messages"], "secret answer text");
}

#[test]
fn provider_and_capture_helpers_are_stable() {
    assert_eq!(provider_name("mock-gamma/model-critic"), "mock-gamma");
    assert_eq!(provider_name("custom"), "fcode");
    // The test process does not set the variable.
    assert!(!prompt_capture_enabled());
}

#[test]
fn engine_emits_one_gen_ai_span_per_turn() {
    use async_trait::async_trait;
    use fcode_core::{
        CoreError, ModelBackend, ModelReply, ModelRequest, SessionEngine, StartSessionRequest,
    };

    struct OneBackend;

    #[async_trait]
    impl ModelBackend for OneBackend {
        async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
            Ok(ModelReply {
                text: "answer".into(),
                reasoning: None,
                usage: Some(TokenUsage {
                    input_tokens: 5,
                    output_tokens: 3,
                    reasoning_tokens: None,
                    cached_input_tokens: None,
                }),
                attempts: 1,
            })
        }
    }

    let capture = Capture::default();
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    tracing::subscriber::with_default(subscriber, || {
        let dir = tempfile::tempdir().expect("tempdir");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let engine = SessionEngine::open(dir.path().join("db.sqlite3"), Arc::new(OneBackend))
                .expect("engine");
            let started = engine
                .start_session(StartSessionRequest {
                    cwd: dir.path().display().to_string(),
                    model: "mock-alpha/model-fast".into(),
                    title: None,
                    prompt: Some("hello".into()),
                    options: fcode_core::SessionOptions::default(),
                })
                .await
                .expect("turn");
            // SessionStarted + UserMessage + provisional SessionRenamed +
            // StepCompleted + VerificationCompleted + AssistantMessage.
            assert_eq!(started.summary.last_seq, 6);
        });
    });
    let spans = capture.spans.lock().expect("spans");
    let chat = spans
        .values()
        .find(|fields| {
            fields
                .get("__name")
                .is_some_and(|name| name == "gen_ai.chat")
        })
        .expect("engine must emit gen_ai.chat");
    assert_eq!(chat["gen_ai.usage.input_tokens"], "5");
    assert_eq!(chat["gen_ai.usage.output_tokens"], "3");
    assert_eq!(chat["gen_ai.request.model"], "mock-alpha/model-fast");
}
