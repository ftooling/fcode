// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Event-sourced session-loop integration tests.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use fcode_core::{
    CoreError, DeltaSink, EngineNotification, ModelBackend, ModelDelta, ModelReply, ModelRequest,
    ModelRole, ModelStep, SessionEngine, StartSessionRequest, TurnStop,
};
use fcode_memory::{MemoryStore, new_summary};
use fcode_protocol::{
    EndReason, MAX_PROMPT_BYTES, SessionEvent, SessionEventKind, SessionId, SessionStatus,
    TokenUsage, TurnId,
};
use tokio::sync::Notify;

struct ScriptedBackend {
    replies: Mutex<VecDeque<ModelReply>>,
    requests: Mutex<Vec<ModelRequest>>,
}

impl ScriptedBackend {
    fn new(replies: Vec<ModelReply>) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into()),
            requests: Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> Vec<ModelRequest> {
        self.requests.lock().expect("requests").clone()
    }
}

#[async_trait]
impl ModelBackend for ScriptedBackend {
    async fn complete(&self, request: ModelRequest) -> Result<ModelReply, CoreError> {
        self.requests.lock().expect("requests").push(request);
        self.replies
            .lock()
            .expect("replies")
            .pop_front()
            .ok_or_else(|| CoreError::Backend("no scripted reply".into()))
    }
}

struct TitleBackend {
    title_started: Arc<Notify>,
    title_release: Arc<Notify>,
    title_result: String,
    title_prompts: Mutex<Vec<String>>,
}

impl TitleBackend {
    fn new(title_result: &str) -> Arc<Self> {
        Arc::new(Self {
            title_started: Arc::new(Notify::new()),
            title_release: Arc::new(Notify::new()),
            title_result: title_result.to_string(),
            title_prompts: Mutex::new(Vec::new()),
        })
    }
}

#[async_trait]
impl ModelBackend for TitleBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Ok(reply("answer"))
    }

    async fn generate_title(&self, _model: &str, prompt: &str) -> Result<String, CoreError> {
        self.title_prompts
            .lock()
            .expect("title prompts")
            .push(prompt.to_string());
        self.title_started.notify_one();
        self.title_release.notified().await;
        Ok(self.title_result.clone())
    }
}

struct FailingBackend;

#[async_trait]
impl ModelBackend for FailingBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Err(CoreError::Backend("provider unavailable".into()))
    }
}

struct RetryingBackend;

#[async_trait]
impl ModelBackend for RetryingBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Ok(ModelReply {
            text: "recovered".to_string(),
            reasoning: None,
            usage: None,
            attempts: 2,
        })
    }

    async fn step_streaming_with_retry(
        &self,
        _request: ModelRequest,
        _delta: Option<DeltaSink>,
        retry: Option<fcode_core::RetrySink>,
    ) -> Result<ModelStep, CoreError> {
        if let Some(sink) = retry {
            sink(fcode_core::RetryEvent::AttemptStarted { attempt: 1 });
            sink(fcode_core::RetryEvent::Wait(fcode_core::RetryNotice {
                attempt: 2,
                max_attempts: 3,
                delay_ms: 250,
                reason: "rate limited (HTTP 429)".to_string(),
            }));
            sink(fcode_core::RetryEvent::AttemptStarted { attempt: 2 });
        }
        Ok(ModelStep {
            text: "recovered".to_string(),
            reasoning: None,
            usage: None,
            calls: Vec::new(),
            attempts: 2,
        })
    }
}

struct BlockingBackend {
    started: Arc<Notify>,
}

#[async_trait]
impl ModelBackend for BlockingBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        self.started.notify_waiters();
        std::future::pending::<()>().await;
        Ok(ModelReply {
            text: "never".into(),
            reasoning: None,
            usage: None,
            attempts: 1,
        })
    }
}

fn reply(text: &str) -> ModelReply {
    ModelReply {
        text: text.to_string(),
        reasoning: Some("reasoning".to_string()),
        usage: Some(TokenUsage {
            input_tokens: 3,
            output_tokens: 2,
            reasoning_tokens: Some(1),
            cached_input_tokens: None,
        }),
        attempts: 1,
    }
}

fn request(dir: &std::path::Path) -> StartSessionRequest {
    StartSessionRequest {
        cwd: dir.display().to_string(),
        model: "mock-alpha/model-fast".to_string(),
        title: Some("test".to_string()),
        prompt: None,
        options: fcode_core::SessionOptions::default(),
    }
}

fn engine(dir: &std::path::Path, backend: Arc<dyn ModelBackend>) -> SessionEngine {
    SessionEngine::open(dir.join("fcode.sqlite3"), backend).expect("engine")
}

fn untitled_request(dir: &std::path::Path) -> StartSessionRequest {
    StartSessionRequest {
        cwd: dir.display().to_string(),
        model: "mock-alpha/model-fast".to_string(),
        title: None,
        prompt: None,
        options: fcode_core::SessionOptions::default(),
    }
}

#[tokio::test]
async fn first_prompt_gets_provisional_title_then_background_title() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = TitleBackend::new("Refine Login Retry Flow");
    let engine = engine(dir.path(), backend.clone());
    let started = engine
        .start_session(untitled_request(dir.path()))
        .await
        .expect("start");
    assert_eq!(started.summary.title, "New session");
    let id = started.summary.id;
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(id, "Please fix the login retry flow in auth".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), backend.title_started.notified())
        .await
        .expect("title generation starts");
    let snapshot = engine.snapshot(id).expect("snapshot");
    assert!(
        snapshot
            .summary
            .title
            .starts_with("Please fix the login retry flow"),
        "provisional title expected, got {}",
        snapshot.summary.title
    );
    assert!(
        snapshot
            .events
            .iter()
            .any(|event| matches!(event.kind, SessionEventKind::SessionRenamed { .. }))
    );
    backend.title_release.notify_one();
    let outcome = running.await.expect("join").expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Completed);
    let mut title = String::new();
    for _ in 0..100 {
        title = engine.snapshot(id).expect("snapshot").summary.title;
        if title == "Refine Login Retry Flow" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(title, "Refine Login Retry Flow");
    assert_eq!(
        backend
            .title_prompts
            .lock()
            .expect("title prompts")
            .first()
            .map(String::as_str),
        Some("Please fix the login retry flow in auth")
    );
}

#[tokio::test]
async fn manual_rename_wins_over_late_generated_title_and_failure_keeps_provisional() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = TitleBackend::new("Late Generated Title");
    let engine = engine(dir.path(), backend.clone());
    let started = engine
        .start_session(untitled_request(dir.path()))
        .await
        .expect("start");
    let id = started.summary.id;
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(id, "Build a release checklist".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), backend.title_started.notified())
        .await
        .expect("title generation starts");
    let renamed = engine
        .rename_session(id, "  Manual Title  ".into())
        .expect("rename");
    assert_eq!(renamed.title, "Manual Title");
    backend.title_release.notify_one();
    running.await.expect("join").expect("prompt");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        engine.snapshot(id).expect("snapshot").summary.title,
        "Manual Title"
    );

    // A manual rename that happens to equal the provisional title is recorded
    // as manual provenance and still blocks a late generated title.
    let backend = TitleBackend::new("Generated Overwrite");
    let engine = engine_with_name(dir.path(), "same-title.sqlite3", backend.clone());
    let started = engine
        .start_session(untitled_request(dir.path()))
        .await
        .expect("start");
    let id = started.summary.id;
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(id, "Audit camera permissions".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), backend.title_started.notified())
        .await
        .expect("title generation starts");
    let provisional = engine.snapshot(id).expect("snapshot").summary.title;
    engine
        .rename_session(id, provisional.clone())
        .expect("same-title manual rename");
    backend.title_release.notify_one();
    running.await.expect("join").expect("prompt");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        engine.snapshot(id).expect("snapshot").summary.title,
        provisional
    );

    // A manual rename before the first prompt locks even a placeholder title.
    let backend = TitleBackend::new("Should Not Apply");
    let engine = engine_with_name(dir.path(), "pre-rename.sqlite3", backend.clone());
    let started = engine
        .start_session(untitled_request(dir.path()))
        .await
        .expect("start");
    let id = started.summary.id;
    engine
        .rename_session(id, "New session".into())
        .expect("pre-prompt manual rename");
    engine
        .submit_prompt(id, "Change the deploy pipeline".into())
        .await
        .expect("prompt");
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        engine.snapshot(id).expect("snapshot").summary.title,
        "New session"
    );

    // A backend that does not implement title generation (error) keeps the
    // deterministic provisional title.
    let fallback = ScriptedBackend::new(vec![reply("ok")]);
    let engine = engine_with_name(dir.path(), "fallback.sqlite3", fallback);
    let started = engine
        .start_session(untitled_request(dir.path()))
        .await
        .expect("start");
    engine
        .submit_prompt(started.summary.id, "Ship the billing report".into())
        .await
        .expect("prompt");
    assert_eq!(
        engine
            .snapshot(started.summary.id)
            .expect("snapshot")
            .summary
            .title,
        "Ship the billing report"
    );
}

fn engine_with_name(
    dir: &std::path::Path,
    name: &str,
    backend: Arc<dyn ModelBackend>,
) -> SessionEngine {
    SessionEngine::open(dir.join(name), backend).expect("engine")
}

#[tokio::test]
async fn session_lifecycle_journals_prompt_and_reply_with_history() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = ScriptedBackend::new(vec![reply("first answer"), reply("second answer")]);
    let engine = engine(dir.path(), backend.clone());
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    assert_eq!(started.summary.status, SessionStatus::Idle);
    assert_eq!(started.summary.last_seq, 1);
    assert_eq!(started.summary.event_count, 1);

    let outcome = engine
        .submit_prompt(started.summary.id, "first prompt".into())
        .await
        .expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Completed);
    assert_eq!(outcome.assistant_text.as_deref(), Some("first answer"));
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
    assert_eq!(snapshot.summary.last_seq, 5);
    let kinds: Vec<&str> = snapshot
        .events
        .iter()
        .map(|event| match &event.kind {
            SessionEventKind::SessionStarted { .. } => "started",
            SessionEventKind::UserMessage { .. } => "user",
            SessionEventKind::StepCompleted { step, model, .. } => {
                assert_eq!(*step, 1);
                assert!(!model.is_empty());
                "step"
            }
            SessionEventKind::VerificationCompleted {
                attempt,
                max_attempts,
                status,
                checks,
                ..
            } => {
                assert_eq!(*attempt, 1);
                assert_eq!(*max_attempts, 1);
                assert_eq!(*status, fcode_protocol::VerificationStatus::NotChecked);
                assert!(checks.is_empty());
                "verification"
            }
            SessionEventKind::AssistantMessage { text, usage, .. } => {
                assert_eq!(text, "first answer");
                assert_eq!(usage.expect("usage").reasoning_tokens, Some(1));
                "assistant"
            }
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        vec!["started", "user", "step", "verification", "assistant"]
    );

    let second = engine
        .submit_prompt(started.summary.id, "second prompt".into())
        .await
        .expect("second prompt");
    assert_eq!(second.assistant_text.as_deref(), Some("second answer"));
    let requests = backend.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[0].history.is_empty());
    assert_eq!(requests[1].history.len(), 2);
    assert_eq!(requests[1].history[0].role, ModelRole::User);
    assert_eq!(requests[1].history[0].text, "first prompt");
    assert_eq!(requests[1].history[1].role, ModelRole::Assistant);
    assert_eq!(
        requests[1].history[1].reasoning.as_deref(),
        Some("reasoning")
    );
}

#[tokio::test]
async fn turn_outcome_tracks_retry_attempts_and_journals_retry_notice() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), Arc::new(RetryingBackend));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let outcome = engine
        .submit_prompt(started.summary.id, "retry please".into())
        .await
        .expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Completed);
    assert_eq!(outcome.step_count, 1);
    assert_eq!(outcome.attempts, 2);

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    let retry = snapshot
        .events
        .iter()
        .find_map(|event| match &event.kind {
            SessionEventKind::ProviderRetry {
                turn_id,
                attempt,
                max_attempts,
                delay_ms,
                reason,
            } => Some((*turn_id, *attempt, *max_attempts, *delay_ms, reason.clone())),
            _ => None,
        })
        .expect("provider retry event");
    assert_eq!(retry.0, outcome.turn_id);
    assert_eq!(retry.1, 2);
    assert_eq!(retry.2, 3);
    assert_eq!(retry.3, 250);
    assert_eq!(retry.4, "rate limited (HTTP 429)");

    let step_attempts = snapshot.events.iter().find_map(|event| match &event.kind {
        SessionEventKind::StepCompleted { attempts, .. } => Some(*attempts),
        _ => None,
    });
    assert_eq!(step_attempts, Some(2));
}

#[tokio::test]
async fn overlapping_prompts_are_rejected_and_cancel_returns_to_idle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let started_gate = Arc::new(Notify::new());
    let backend = Arc::new(BlockingBackend {
        started: Arc::clone(&started_gate),
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let id = started.summary.id;

    let running = tokio::spawn({
        let engine = engine.clone();
        async move { engine.submit_prompt(id, "slow".into()).await }
    });
    tokio::time::timeout(Duration::from_secs(5), started_gate.notified())
        .await
        .expect("backend starts");
    let busy = engine.submit_prompt(id, "overlap".into()).await;
    assert!(matches!(busy, Err(CoreError::SessionBusy(_))));

    assert!(engine.cancel_active_turn(id).is_some());
    let outcome = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("turn finishes")
        .expect("task");
    let outcome = outcome.expect("cancel outcome");
    assert_eq!(outcome.stop, TurnStop::Cancelled);
    let snapshot = engine.snapshot(id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
    assert!(matches!(
        snapshot.events.last().expect("event").kind,
        SessionEventKind::TurnCancelled { .. }
    ));
}

#[tokio::test]
async fn backend_errors_are_journaled_and_return_to_idle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), Arc::new(FailingBackend));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let error = engine
        .submit_prompt(started.summary.id, "fail".into())
        .await
        .expect_err("backend failure");
    assert!(error.to_string().contains("provider unavailable"));
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
    assert!(matches!(
        snapshot.events.last().expect("event").kind,
        SessionEventKind::Error { .. }
    ));
}

#[tokio::test]
async fn recovery_resumes_a_stale_active_session() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("fcode.sqlite3");
    let id = SessionId::new();
    let turn_id = TurnId::new();
    {
        let store = MemoryStore::open(&db).expect("store");
        let mut summary = new_summary("stale", dir.path().display().to_string(), "model");
        summary.id = id;
        summary.status = SessionStatus::Active;
        store.upsert_session(&summary).expect("summary");
        let event = SessionEvent::new(
            id,
            1,
            SessionEventKind::UserMessage {
                turn_id,
                text: "unfinished".into(),
            },
        );
        store.append_event(&event).expect("event");
    }
    let engine = engine(dir.path(), ScriptedBackend::new(Vec::new()));
    let snapshot = engine.snapshot(id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
    assert_eq!(snapshot.summary.last_seq, 2);
    match &snapshot.events.last().expect("resume").kind {
        SessionEventKind::SessionResumed { from_seq } => assert_eq!(*from_seq, 1),
        other => panic!("expected SessionResumed, got {other:?}"),
    }
}

#[tokio::test]
async fn end_session_is_terminal_and_oversized_prompts_are_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), ScriptedBackend::new(Vec::new()));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let too_big = "x".repeat(MAX_PROMPT_BYTES + 1);
    assert!(matches!(
        engine.submit_prompt(started.summary.id, too_big).await,
        Err(CoreError::InvalidRequest(_))
    ));
    engine
        .end_session(started.summary.id, EndReason::Completed)
        .expect("end");
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Ended);
    assert!(matches!(
        engine
            .submit_prompt(started.summary.id, "after".into())
            .await,
        Err(CoreError::SessionClosed(_))
    ));

    let mut receiver = engine.subscribe();
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("second session");
    let event = tokio::time::timeout(Duration::from_secs(5), receiver.recv())
        .await
        .expect("event timeout")
        .expect("event");
    match event {
        EngineNotification::Event(update) => {
            assert_eq!(update.summary.id, started.summary.id);
            assert!(matches!(
                update.event.kind,
                SessionEventKind::SessionStarted { .. }
            ));
        }
        other => panic!("unexpected notification: {other:?}"),
    }
}

#[tokio::test]
async fn publish_delta_broadcasts_delta_notification() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), ScriptedBackend::new(Vec::new()));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    // Subscribe after the session exists so the bus carries only deltas.
    let mut rx = engine.subscribe();
    let unknown = SessionId::new();
    let turn = TurnId::new();
    engine.publish_delta(
        started.summary.id,
        turn,
        "hello ",
        Some("thinking".to_string()),
    );
    // A session that does not exist has no client waiting for its text and
    // must not occupy the bus.
    engine.publish_delta(unknown, turn, "ghost ", None);
    let note = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("timeout")
        .expect("notification");
    match note {
        EngineNotification::Delta {
            session_id,
            turn_id,
            text,
            reasoning,
        } => {
            assert_eq!(session_id, started.summary.id);
            assert_eq!(turn_id, turn);
            assert_eq!(text, "hello ");
            assert_eq!(reasoning.as_deref(), Some("thinking"));
        }
        other => panic!("expected Delta notification, got {other:?}"),
    }
    let stray = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await;
    match stray {
        Err(_) => {}
        Ok(Ok(EngineNotification::Delta { session_id, .. })) => {
            panic!("a delta for unknown session {session_id} was published");
        }
        Ok(Ok(other)) => panic!("unexpected notification: {other:?}"),
        Ok(Err(_)) => {}
    }
}

#[test]
fn journal_has_one_exclusive_writer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("fcode.sqlite3");
    let first = SessionEngine::open(&db, ScriptedBackend::new(Vec::new())).expect("first engine");
    let second = SessionEngine::open_with_writer_lock_wait(
        &db,
        ScriptedBackend::new(Vec::new()),
        Duration::from_millis(20),
    );
    assert!(second.is_err(), "a second writer must be rejected");
    drop(first);
    SessionEngine::open(&db, ScriptedBackend::new(Vec::new())).expect("lock released");
}

#[tokio::test]
async fn dropping_the_caller_future_does_not_leak_an_active_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let started_gate = Arc::new(Notify::new());
    let backend = Arc::new(BlockingBackend {
        started: Arc::clone(&started_gate),
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let mut receiver = engine.subscribe();
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(started.summary.id, "detached".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), started_gate.notified())
        .await
        .expect("backend starts");
    drop(running);
    assert!(engine.cancel_active_turn(started.summary.id).is_some());

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
        if matches!(
            snapshot.events.last().map(|event| &event.kind),
            Some(SessionEventKind::TurnCancelled { .. })
        ) {
            assert_eq!(snapshot.summary.status, SessionStatus::Idle);
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "turn did not finish"
        );
        let _ = tokio::time::timeout(Duration::from_millis(20), receiver.recv()).await;
    }
}

#[tokio::test]
async fn oversized_backend_output_is_replaced_by_a_bounded_error_event() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = ScriptedBackend::new(vec![ModelReply {
        text: "x".repeat(5 * 1024 * 1024),
        reasoning: None,
        usage: None,
        attempts: 1,
    }]);
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let error = engine
        .submit_prompt(started.summary.id, "huge".into())
        .await
        .expect_err("frame limit");
    assert!(matches!(error, CoreError::EventTooLarge(_)));
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
    assert!(matches!(
        snapshot.events.last().expect("event").kind,
        SessionEventKind::Error { .. }
    ));
}

#[tokio::test]
async fn ending_a_session_while_a_turn_runs_keeps_session_ended_last() {
    let dir = tempfile::tempdir().expect("tempdir");
    let started_gate = Arc::new(Notify::new());
    let backend = Arc::new(BlockingBackend {
        started: Arc::clone(&started_gate),
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(started.summary.id, "running".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), started_gate.notified())
        .await
        .expect("backend starts");
    engine
        .end_session(started.summary.id, EndReason::DaemonShutdown)
        .expect("end");
    let outcome = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("turn ends")
        .expect("task")
        .expect("outcome");
    assert_eq!(outcome.stop, TurnStop::Cancelled);
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Ended);
    let mut kinds = snapshot.events.iter().rev().map(|event| &event.kind);
    assert!(matches!(
        kinds.next().expect("last"),
        SessionEventKind::SessionEnded { .. }
    ));
    assert!(
        matches!(
            kinds.next().expect("cancel before end"),
            SessionEventKind::TurnCancelled { .. }
        ),
        "a running turn must journal TurnCancelled before SessionEnded"
    );
}

struct RetryWaitBackend {
    started: Arc<Notify>,
}

#[async_trait]
impl ModelBackend for RetryWaitBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Err(CoreError::Backend(
            "retry wait backend is driven by the engine".into(),
        ))
    }

    async fn step_streaming_with_retry(
        &self,
        _request: ModelRequest,
        _delta: Option<DeltaSink>,
        retry: Option<fcode_core::RetrySink>,
    ) -> Result<ModelStep, CoreError> {
        if let Some(sink) = retry {
            sink(fcode_core::RetryEvent::AttemptStarted { attempt: 1 });
            sink(fcode_core::RetryEvent::Wait(fcode_core::RetryNotice {
                attempt: 2,
                max_attempts: 3,
                delay_ms: 60_000,
                reason: "rate limited (HTTP 429)".to_string(),
            }));
        }
        self.started.notify_waiters();
        std::future::pending::<()>().await;
        unreachable!("pending backend future never completes")
    }
}

#[tokio::test]
async fn ending_a_session_during_retry_wait_journals_cancellation_and_attempts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let started_gate = Arc::new(Notify::new());
    let backend = Arc::new(RetryWaitBackend {
        started: Arc::clone(&started_gate),
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(started.summary.id, "retrying".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), started_gate.notified())
        .await
        .expect("backend starts retry wait");
    engine
        .end_session(started.summary.id, EndReason::DaemonShutdown)
        .expect("end");
    let outcome = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("turn ends")
        .expect("task")
        .expect("outcome");
    assert_eq!(outcome.stop, TurnStop::Cancelled);
    assert_eq!(
        outcome.attempts, 1,
        "the started attempt counts even when cancelled during the retry wait"
    );
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert!(matches!(
        snapshot.events.last().expect("last").kind,
        SessionEventKind::SessionEnded { .. }
    ));
    let before_end = snapshot
        .events
        .iter()
        .rev()
        .nth(1)
        .expect("event before session end");
    assert!(
        matches!(before_end.kind, SessionEventKind::TurnCancelled { .. }),
        "a retry-waiting turn must journal TurnCancelled before SessionEnded"
    );
}

struct PanickingBackend;

#[async_trait]
impl ModelBackend for PanickingBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        panic!("backend panic");
    }
}

#[tokio::test]
async fn backend_panics_are_journaled_and_return_to_idle() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), Arc::new(PanickingBackend));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let error = engine
        .submit_prompt(started.summary.id, "panic".into())
        .await
        .expect_err("panic becomes backend error");
    assert!(
        error.to_string().contains("panicked"),
        "unexpected: {error}"
    );
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
    assert!(matches!(
        snapshot.events.last().expect("event").kind,
        SessionEventKind::Error { .. }
    ));
}

#[tokio::test]
async fn oversized_start_metadata_never_creates_a_ghost_session() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), ScriptedBackend::new(Vec::new()));
    let mut oversized = request(dir.path());
    oversized.title = Some("x".repeat(5 * 1024 * 1024));
    let error = engine
        .start_session(oversized)
        .await
        .expect_err("frame limit");
    assert!(matches!(error, CoreError::EventTooLarge(_)));
    assert!(engine.list_sessions(10).expect("list").is_empty());
}

#[tokio::test]
async fn stale_active_projection_is_healed_before_the_next_prompt() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("fcode.sqlite3");
    let backend = ScriptedBackend::new(vec![reply("healed answer")]);
    let engine = SessionEngine::open(&db, backend).expect("engine");
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");

    {
        let side = MemoryStore::open(&db).expect("side store");
        let mut summary = side.session(started.summary.id).expect("summary");
        summary.status = SessionStatus::Active;
        side.upsert_session(&summary).expect("stale status");
    }

    let outcome = engine
        .submit_prompt(started.summary.id, "after failure".into())
        .await
        .expect("prompt heals stale state");
    assert_eq!(outcome.stop, TurnStop::Completed);
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
    assert!(
        snapshot
            .events
            .iter()
            .any(|event| matches!(event.kind, SessionEventKind::SessionResumed { .. }))
    );
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_journal_alias_cannot_bypass_the_writer_lock() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("fcode.sqlite3");
    let engine = SessionEngine::open(&db, ScriptedBackend::new(Vec::new())).expect("first");
    let alias = dir.path().join("alias.sqlite3");
    std::os::unix::fs::symlink(&db, &alias).expect("symlink");
    assert!(
        SessionEngine::open_with_writer_lock_wait(
            &alias,
            ScriptedBackend::new(Vec::new()),
            Duration::from_millis(20),
        )
        .is_err()
    );
    drop(engine);
    SessionEngine::open(&alias, ScriptedBackend::new(Vec::new())).expect("alias works after drop");
}

#[tokio::test]
async fn explicit_cancel_followed_by_end_still_journals_cancellation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let started_gate = Arc::new(Notify::new());
    let backend = Arc::new(BlockingBackend {
        started: Arc::clone(&started_gate),
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(started.summary.id, "cancel then end".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), started_gate.notified())
        .await
        .expect("backend starts");
    assert!(engine.cancel_active_turn(started.summary.id).is_some());
    engine
        .end_session(started.summary.id, EndReason::DaemonShutdown)
        .expect("end");
    let _ = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("turn ends");
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    let kinds: Vec<&SessionEventKind> = snapshot.events.iter().map(|event| &event.kind).collect();
    assert!(matches!(
        kinds[kinds.len() - 2],
        SessionEventKind::TurnCancelled { .. }
    ));
    assert!(matches!(
        kinds[kinds.len() - 1],
        SessionEventKind::SessionEnded { .. }
    ));
}

struct ProbeTool {
    engine: SessionEngine,
    session_id: SessionId,
    inspected: Arc<std::sync::atomic::AtomicBool>,
}

#[async_trait]
impl fcode_core::ToolDispatcher for ProbeTool {
    async fn dispatch(&self, invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        let pending = self
            .engine
            .pending_tool_calls(self.session_id)
            .expect("pending");
        assert!(
            pending
                .iter()
                .any(|claim| claim.call_id == invocation.call_id),
            "the claim must be journaled before dispatch"
        );
        self.inspected
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Ok("probed".into())
    }
}

struct PanickingTool;

#[async_trait]
impl fcode_core::ToolDispatcher for PanickingTool {
    async fn dispatch(&self, _invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        panic!("tool panic");
    }
}

struct FailTool;

#[async_trait]
impl fcode_core::ToolDispatcher for FailTool {
    async fn dispatch(&self, _invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        Err(CoreError::Backend("tool failed".into()))
    }
}

#[tokio::test]
async fn write_ahead_claims_surround_tool_execution() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), ScriptedBackend::new(Vec::new()));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let turn_id = TurnId::new();
    let inspected = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let output = engine
        .execute_tool(
            started.summary.id,
            turn_id,
            "echo".into(),
            serde_json::json!({"value": 7}),
            Arc::new(ProbeTool {
                engine: engine.clone(),
                session_id: started.summary.id,
                inspected: Arc::clone(&inspected),
            }),
        )
        .await
        .expect("execute");
    assert_eq!(output, "probed");
    assert!(inspected.load(std::sync::atomic::Ordering::SeqCst));
    assert!(
        engine
            .pending_tool_calls(started.summary.id)
            .expect("pending")
            .is_empty()
    );

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    let requested = snapshot
        .events
        .iter()
        .position(|event| matches!(event.kind, SessionEventKind::ToolCallRequested { .. }))
        .expect("requested");
    let completed = snapshot
        .events
        .iter()
        .position(|event| matches!(event.kind, SessionEventKind::ToolCallCompleted { .. }))
        .expect("completed");
    assert!(requested < completed, "claim must precede completion");
}

#[tokio::test]
async fn panicking_dispatcher_journals_a_failed_completion() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), ScriptedBackend::new(Vec::new()));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let error = engine
        .execute_tool(
            started.summary.id,
            TurnId::new(),
            "panic".into(),
            serde_json::json!({}),
            Arc::new(PanickingTool),
        )
        .await
        .expect_err("panic becomes error");
    assert!(
        error.to_string().contains("panicked"),
        "unexpected: {error}"
    );
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    match &snapshot.events.last().expect("completion").kind {
        SessionEventKind::ToolCallCompleted { ok, output, .. } => {
            assert!(!ok);
            assert!(output.contains("panicked"));
        }
        other => panic!("expected failed completion, got {other:?}"),
    }
}

#[tokio::test]
async fn failed_tool_calls_journal_a_failed_completion() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), ScriptedBackend::new(Vec::new()));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let error = engine
        .execute_tool(
            started.summary.id,
            TurnId::new(),
            "fail".into(),
            serde_json::json!({}),
            Arc::new(FailTool),
        )
        .await
        .expect_err("dispatcher failure");
    assert!(error.to_string().contains("tool failed"));
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    match &snapshot.events.last().expect("completion").kind {
        SessionEventKind::ToolCallCompleted { ok, output, .. } => {
            assert!(!ok);
            assert!(output.contains("tool failed"));
        }
        other => panic!("expected ToolCallCompleted, got {other:?}"),
    }
}

#[tokio::test]
async fn recovery_reconciles_orphaned_tool_claims_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("fcode.sqlite3");
    let id = SessionId::new();
    {
        let store = MemoryStore::open(&db).expect("store");
        let mut summary = new_summary("orphan", dir.path().display().to_string(), "model");
        summary.id = id;
        summary.status = SessionStatus::Idle;
        summary.last_seq = 1;
        summary.event_count = 1;
        store.upsert_session(&summary).expect("summary");
        let event = SessionEvent::new(
            id,
            1,
            SessionEventKind::ToolCallRequested {
                turn_id: TurnId::new(),
                call_id: fcode_protocol::ToolCallId::new(),
                provider_call_id: None,
                reasoning: None,
                tool: "edit".into(),
                arguments: serde_json::json!({"path": "x"}),
                thought_signature: None,
            },
        );
        store.append_event(&event).expect("claim");
    }
    let engine = SessionEngine::open(&db, ScriptedBackend::new(Vec::new())).expect("engine");
    assert!(engine.pending_tool_calls(id).expect("pending").is_empty());
    let snapshot = engine.snapshot(id).expect("snapshot");
    let completions = snapshot
        .events
        .iter()
        .filter(|event| {
            matches!(
                event.kind,
                SessionEventKind::ToolCallCompleted { ok: false, .. }
            )
        })
        .count();
    assert_eq!(
        completions, 1,
        "recovery must synthesize exactly one completion"
    );
    assert!(matches!(
        snapshot.events.last().expect("last").kind,
        SessionEventKind::ToolCallCompleted { ok: false, .. }
    ));
    let count = snapshot.summary.event_count;
    drop(engine);
    let engine = SessionEngine::open(&db, ScriptedBackend::new(Vec::new())).expect("reopen");
    let snapshot = engine.snapshot(id).expect("snapshot");
    assert_eq!(
        snapshot.summary.event_count, count,
        "reconciliation is idempotent"
    );
}

struct BlockingTool {
    started: Arc<Notify>,
    release: Arc<Notify>,
}

#[async_trait]
impl fcode_core::ToolDispatcher for BlockingTool {
    async fn dispatch(&self, _invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        self.started.notify_waiters();
        self.release.notified().await;
        Ok("late result".into())
    }
}

#[tokio::test]
async fn end_session_resolves_in_flight_tool_claims_exactly_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), ScriptedBackend::new(Vec::new()));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let tool_started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let task = tokio::spawn({
        let engine = engine.clone();
        let tool_started = Arc::clone(&tool_started);
        let release = Arc::clone(&release);
        async move {
            engine
                .execute_tool(
                    started.summary.id,
                    TurnId::new(),
                    "block".into(),
                    serde_json::json!({}),
                    Arc::new(BlockingTool {
                        started: tool_started,
                        release: Arc::clone(&release),
                    }),
                )
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), tool_started.notified())
        .await
        .expect("tool starts");
    engine
        .end_session(started.summary.id, EndReason::DaemonShutdown)
        .expect("end");

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Ended);
    let completions = snapshot
        .events
        .iter()
        .filter(|event| matches!(event.kind, SessionEventKind::ToolCallCompleted { .. }))
        .count();
    assert_eq!(completions, 1, "termination resolves the claim once");
    assert!(matches!(
        snapshot.events.last().expect("last").kind,
        SessionEventKind::SessionEnded { .. }
    ));

    release.notify_waiters();
    let late = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("task ends")
        .expect("join");
    assert_eq!(
        late.expect("late completion is idempotent"),
        "late result",
        "terminal-session tools return their result without failing or writing a second completion"
    );
    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    let completions = snapshot
        .events
        .iter()
        .filter(|event| matches!(event.kind, SessionEventKind::ToolCallCompleted { .. }))
        .count();
    assert_eq!(
        completions, 1,
        "late dispatcher must not append a second completion"
    );
    assert_eq!(
        engine
            .pending_tool_calls(started.summary.id)
            .expect("pending")
            .len(),
        0
    );
}

#[tokio::test]
async fn duplicate_client_turn_ids_are_rejected() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), ScriptedBackend::new(vec![reply("once")]));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let turn = TurnId::new();
    engine
        .submit_prompt_with_turn(started.summary.id, turn, "first".into())
        .await
        .expect("first");
    let duplicate = engine
        .submit_prompt_with_turn(started.summary.id, turn, "retry".into())
        .await;
    assert!(matches!(duplicate, Err(CoreError::DuplicateTurn(_))));
}

#[tokio::test]
async fn dropping_an_unused_prompt_ticket_releases_the_slot() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), ScriptedBackend::new(Vec::new()));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let ticket = engine
        .begin_prompt(started.summary.id, TurnId::new(), "reserved")
        .expect("ticket");
    drop(ticket);
    engine
        .begin_prompt(started.summary.id, TurnId::new(), "second")
        .expect("slot released");
}

struct ToolStepBackend {
    steps: Mutex<VecDeque<fcode_core::ModelStep>>,
    requests: Mutex<Vec<ModelRequest>>,
}

#[async_trait]
impl ModelBackend for ToolStepBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Err(CoreError::Backend(
            "step backend must be driven by the engine".into(),
        ))
    }

    async fn step(&self, request: ModelRequest) -> Result<fcode_core::ModelStep, CoreError> {
        self.requests.lock().expect("requests").push(request);
        self.steps
            .lock()
            .expect("steps")
            .pop_front()
            .ok_or_else(|| CoreError::Backend("no scripted step".into()))
    }
}

struct EchoDispatcher {
    calls: Mutex<Vec<(String, serde_json::Value)>>,
}

#[async_trait]
impl fcode_core::ToolDispatcher for EchoDispatcher {
    async fn dispatch(&self, invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        self.calls
            .lock()
            .expect("calls")
            .push((invocation.tool, invocation.arguments));
        Ok("tool output".to_string())
    }
}

struct HangingTool;

#[async_trait]
impl fcode_core::ToolDispatcher for HangingTool {
    async fn dispatch(&self, _invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        std::future::pending::<()>().await;
        Ok("never".to_string())
    }
}

#[tokio::test(start_paused = true)]
async fn default_tool_timeout_returns_failed_result_without_aborting_turn() {
    use fcode_core::ModelStep;

    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(ToolStepBackend {
        steps: Mutex::new(
            vec![
                ModelStep {
                    text: String::new(),
                    reasoning: None,
                    usage: None,
                    calls: vec![fcode_core::ModelToolCall {
                        provider_call_id: "call_slow".to_string(),
                        tool: "slow_tool".to_string(),
                        arguments: serde_json::json!({}),
                        thought_signature: None,
                    }],
                    attempts: 1,
                },
                ModelStep {
                    text: "recovered after timeout".to_string(),
                    reasoning: None,
                    usage: None,
                    calls: Vec::new(),
                    attempts: 1,
                },
            ]
            .into(),
        ),
        requests: Mutex::new(Vec::new()),
    });
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("timeout-default.sqlite3"),
        backend.clone(),
        Some(Arc::new(HangingTool)),
    )
    .expect("engine");
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let outcome = engine
        .submit_prompt(started.summary.id, "run slow tool".into())
        .await
        .expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Completed);
    assert_eq!(
        outcome.assistant_text.as_deref(),
        Some("recovered after timeout")
    );

    let requests = backend.requests.lock().expect("requests").clone();
    assert_eq!(requests.len(), 2);
    let tool_result = &requests[1].tool_context[1];
    assert_eq!(tool_result.role, ModelRole::Tool);
    assert!(
        tool_result.text.contains("slow_tool"),
        "unexpected tool result: {}",
        tool_result.text
    );
    assert!(
        tool_result.text.contains("timed out after 300s"),
        "unexpected tool result: {}",
        tool_result.text
    );

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    let completed = snapshot
        .events
        .iter()
        .find_map(|event| match &event.kind {
            SessionEventKind::ToolCallCompleted {
                ok,
                output,
                reason,
                timeout_ms,
                ..
            } => Some((*ok, output.clone(), reason.clone(), *timeout_ms)),
            _ => None,
        })
        .expect("tool completion");
    assert!(!completed.0);
    assert!(completed.1.contains("slow_tool"));
    assert!(completed.1.contains("timed out after 300s"));
    assert!(
        completed
            .2
            .as_deref()
            .is_some_and(|reason| reason.contains("timed out after 300s")),
        "missing timeout reason: {:?}",
        completed.2
    );
    assert_eq!(completed.3, Some(300_000));
}

struct OverrideTimeoutTool;

#[async_trait]
impl fcode_core::ToolDispatcher for OverrideTimeoutTool {
    fn timeout(&self, invocation: &fcode_core::ToolInvocation) -> Option<Duration> {
        match invocation.tool.as_str() {
            "slow_override" => Some(Duration::from_millis(50)),
            _ => Some(fcode_core::DEFAULT_TOOL_TIMEOUT),
        }
    }

    async fn dispatch(&self, _invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        std::future::pending::<()>().await;
        Ok("never".to_string())
    }
}

#[tokio::test]
async fn per_tool_timeout_override_wins_and_journals_reason() {
    let dir = tempfile::tempdir().expect("tempdir");
    let engine = engine(dir.path(), ScriptedBackend::new(Vec::new()));
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let error = engine
        .execute_tool(
            started.summary.id,
            TurnId::new(),
            "slow_override".into(),
            serde_json::json!({}),
            Arc::new(OverrideTimeoutTool),
        )
        .await
        .expect_err("override timeout must fail the tool");
    let message = error.to_string();
    assert!(message.contains("slow_override"), "unexpected: {message}");
    assert!(
        message.contains("timed out after 50ms"),
        "unexpected: {message}"
    );

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    match &snapshot.events.last().expect("completion").kind {
        SessionEventKind::ToolCallCompleted {
            ok,
            output,
            duration_ms,
            reason,
            timeout_ms,
            ..
        } => {
            assert!(!ok);
            assert!(output.contains("slow_override"));
            assert!(output.contains("timed out after 50ms"));
            assert!(
                *duration_ms >= 10,
                "duration must be recorded, got {duration_ms}"
            );
            assert!(
                reason
                    .as_deref()
                    .is_some_and(|reason| reason.contains("timed out after 50ms")),
                "missing timeout reason: {reason:?}"
            );
            assert_eq!(*timeout_ms, Some(50));
        }
        other => panic!("expected ToolCallCompleted, got {other:?}"),
    }
}

struct SyncBlockingTool {
    started: Mutex<std::sync::mpsc::Sender<()>>,
    finished: Mutex<std::sync::mpsc::Sender<()>>,
    release: Arc<(Mutex<bool>, std::sync::Condvar)>,
}

struct ReleaseOnDrop(Arc<(Mutex<bool>, std::sync::Condvar)>);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        let (lock, condvar) = &*self.0;
        let mut released = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *released = true;
        condvar.notify_all();
    }
}

#[async_trait]
impl fcode_core::ToolDispatcher for SyncBlockingTool {
    fn timeout(&self, _invocation: &fcode_core::ToolInvocation) -> Option<Duration> {
        Some(Duration::from_millis(60))
    }

    async fn dispatch(&self, _invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        let started = self.started.lock().expect("started sender").clone();
        let finished = self.finished.lock().expect("finished sender").clone();
        let release = Arc::clone(&self.release);
        tokio::task::spawn_blocking(move || {
            let _ = started.send(());
            let (lock, condvar) = &*release;
            let mut released = lock.lock().expect("release lock");
            while !*released {
                released = condvar.wait(released).expect("release wait");
            }
            let _ = finished.send(());
            Ok("finished after deadline".to_string())
        })
        .await
        .map_err(|error| CoreError::Backend(format!("blocking tool task failed: {error}")))?
    }
}

#[tokio::test]
async fn blocking_sync_tool_timeout_fires_on_schedule_and_turn_continues() {
    use fcode_core::ModelStep;

    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(ToolStepBackend {
        steps: Mutex::new(
            vec![
                ModelStep {
                    text: String::new(),
                    reasoning: None,
                    usage: None,
                    calls: vec![fcode_core::ModelToolCall {
                        provider_call_id: "call_blocking".to_string(),
                        tool: "blocking_sync_tool".to_string(),
                        arguments: serde_json::json!({}),
                        thought_signature: None,
                    }],
                    attempts: 1,
                },
                ModelStep {
                    text: "recovered after blocking timeout".to_string(),
                    reasoning: None,
                    usage: None,
                    calls: Vec::new(),
                    attempts: 1,
                },
            ]
            .into(),
        ),
        requests: Mutex::new(Vec::new()),
    });
    let release = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let _release_guard = ReleaseOnDrop(Arc::clone(&release));
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (finished_tx, finished_rx) = std::sync::mpsc::channel();
    let dispatcher = SyncBlockingTool {
        started: Mutex::new(started_tx),
        finished: Mutex::new(finished_tx),
        release: Arc::clone(&release),
    };
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("timeout-blocking.sqlite3"),
        backend.clone(),
        Some(Arc::new(dispatcher)),
    )
    .expect("engine");
    let session = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let started_at = std::time::Instant::now();
    let outcome = tokio::time::timeout(
        Duration::from_secs(5),
        engine.submit_prompt(session.summary.id, "run blocking sync tool".into()),
    )
    .await
    .expect("turn must continue after tool timeout")
    .expect("prompt");
    let elapsed = started_at.elapsed();

    assert_eq!(outcome.stop, TurnStop::Completed);
    assert_eq!(
        outcome.assistant_text.as_deref(),
        Some("recovered after blocking timeout")
    );
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("blocking tool task must start");
    assert!(
        finished_rx.try_recv().is_err(),
        "deadline must fire while the blocking task is still running"
    );
    assert!(
        elapsed >= Duration::from_millis(45),
        "deadline fired too early: {elapsed:?}"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "deadline fired too late: {elapsed:?}"
    );

    let requests = backend.requests.lock().expect("requests").clone();
    assert_eq!(requests.len(), 2);
    let tool_result = &requests[1].tool_context[1];
    assert_eq!(tool_result.role, ModelRole::Tool);
    assert!(
        tool_result.text.contains("blocking_sync_tool"),
        "unexpected tool result: {}",
        tool_result.text
    );
    assert!(
        tool_result.text.contains("timed out after 60ms"),
        "unexpected tool result: {}",
        tool_result.text
    );

    let snapshot = engine.snapshot(session.summary.id).expect("snapshot");
    let completed = snapshot
        .events
        .iter()
        .find_map(|event| match &event.kind {
            SessionEventKind::ToolCallCompleted {
                ok,
                output,
                reason,
                timeout_ms,
                ..
            } => Some((*ok, output.clone(), reason.clone(), *timeout_ms)),
            _ => None,
        })
        .expect("tool completion");
    assert!(!completed.0);
    assert!(completed.1.contains("blocking_sync_tool"));
    assert!(completed.1.contains("timed out after 60ms"));
    assert!(
        completed
            .2
            .as_deref()
            .is_some_and(|reason| reason.contains("timed out after 60ms")),
        "missing timeout reason: {:?}",
        completed.2
    );
    assert_eq!(completed.3, Some(60));

    {
        let (lock, condvar) = &*release;
        *lock.lock().expect("release lock") = true;
        condvar.notify_all();
    }
    finished_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("blocking task must finish after release");
}

#[tokio::test]
async fn engine_owns_the_tool_loop_claim_dispatch_and_history() {
    use fcode_core::ModelStep;

    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(ToolStepBackend {
        steps: Mutex::new(
            vec![
                ModelStep {
                    text: "reading".to_string(),
                    reasoning: Some("need the file".to_string()),
                    usage: None,
                    calls: vec![fcode_core::ModelToolCall {
                        provider_call_id: "call_1".to_string(),
                        tool: "read_file".to_string(),
                        arguments: serde_json::json!({"path": "README.md"}),
                        thought_signature: None,
                    }],
                    attempts: 1,
                },
                ModelStep {
                    text: "final answer".to_string(),
                    reasoning: Some("done".to_string()),
                    usage: Some(TokenUsage {
                        input_tokens: 5,
                        output_tokens: 2,
                        reasoning_tokens: None,
                        cached_input_tokens: None,
                    }),
                    calls: Vec::new(),
                    attempts: 1,
                },
            ]
            .into(),
        ),
        requests: Mutex::new(Vec::new()),
    });
    let dispatcher = Arc::new(EchoDispatcher {
        calls: Mutex::new(Vec::new()),
    });
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("loop.sqlite3"),
        backend.clone(),
        Some(dispatcher.clone()),
    )
    .expect("engine");
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let outcome = engine
        .submit_prompt(started.summary.id, "read then answer".into())
        .await
        .expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Completed);
    assert_eq!(outcome.assistant_text.as_deref(), Some("final answer"));
    assert_eq!(dispatcher.calls.lock().expect("calls").len(), 1);

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    let kinds: Vec<&str> = snapshot
        .events
        .iter()
        .map(|event| match &event.kind {
            SessionEventKind::SessionStarted { .. } => "started",
            SessionEventKind::UserMessage { .. } => "user",
            SessionEventKind::StepCompleted { step, .. } => {
                let _ = step;
                "step"
            }
            SessionEventKind::ToolCallRequested {
                provider_call_id, ..
            } => {
                assert_eq!(provider_call_id.as_deref(), Some("call_1"));
                "requested"
            }
            SessionEventKind::ToolCallCompleted { ok, output, .. } => {
                assert!(*ok);
                assert_eq!(output, "tool output");
                "completed"
            }
            SessionEventKind::VerificationCompleted { status, .. } => {
                assert_eq!(*status, fcode_protocol::VerificationStatus::NotChecked);
                "verification"
            }
            SessionEventKind::AssistantMessage { text, .. } => {
                assert_eq!(text, "final answer");
                "assistant"
            }
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            "started",
            "user",
            "step",
            "requested",
            "completed",
            "step",
            "verification",
            "assistant"
        ]
    );

    let requests = backend.requests.lock().expect("requests").clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].tool_context.len(), 2);
    assert_eq!(
        requests[1].tool_context[0].role,
        fcode_core::ModelRole::Assistant
    );
    assert_eq!(
        requests[1].tool_context[0].tool_calls[0].provider_call_id,
        "call_1"
    );
    assert_eq!(
        requests[1].tool_context[1].role,
        fcode_core::ModelRole::Tool
    );
    assert_eq!(requests[1].tool_context[1].text, "tool output");
}

struct LimitLoopBackend {
    step_calls: Mutex<usize>,
    complete_requests: Mutex<Vec<ModelRequest>>,
}

#[async_trait]
impl ModelBackend for LimitLoopBackend {
    async fn complete(&self, request: ModelRequest) -> Result<ModelReply, CoreError> {
        self.complete_requests
            .lock()
            .expect("complete requests")
            .push(request);
        Ok(ModelReply {
            text: "wrapped up at the step limit".to_string(),
            reasoning: None,
            usage: None,
            attempts: 1,
        })
    }

    async fn step(&self, _request: ModelRequest) -> Result<fcode_core::ModelStep, CoreError> {
        let mut calls = self.step_calls.lock().expect("step calls");
        *calls += 1;
        Ok(fcode_core::ModelStep {
            text: format!("working step {calls}"),
            reasoning: None,
            usage: None,
            calls: vec![fcode_core::ModelToolCall {
                provider_call_id: format!("call_{calls}"),
                tool: "read_file".to_string(),
                arguments: serde_json::json!({"path": "README.md"}),
                thought_signature: None,
            }],
            attempts: 1,
        })
    }
}

#[tokio::test]
async fn step_budget_pauses_cleanly_with_wrap_up_and_resumes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(LimitLoopBackend {
        step_calls: Mutex::new(0),
        complete_requests: Mutex::new(Vec::new()),
    });
    let dispatcher = Arc::new(EchoDispatcher {
        calls: Mutex::new(Vec::new()),
    });
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("limit.sqlite3"),
        backend.clone(),
        Some(dispatcher.clone()),
    )
    .expect("engine");
    engine.set_max_agent_steps(4);
    assert_eq!(engine.max_agent_steps(), 4);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");

    let outcome = engine
        .submit_prompt(started.summary.id, "keep reading".into())
        .await
        .expect("paused outcome must not be an HTTP 500 backend error");
    assert_eq!(outcome.stop, TurnStop::Paused);
    assert_eq!(
        outcome.pause_reason,
        Some(fcode_protocol::TurnPauseReason::MaxStepsReached)
    );
    assert_eq!(outcome.step_limit, Some(4));
    assert_eq!(
        outcome.assistant_text.as_deref(),
        Some("wrapped up at the step limit")
    );
    assert_eq!(*backend.step_calls.lock().expect("step calls"), 4);
    assert_eq!(dispatcher.calls.lock().expect("calls").len(), 3);
    {
        let complete = backend.complete_requests.lock().expect("complete requests");
        assert_eq!(complete.len(), 1);
        assert_eq!(
            complete[0]
                .tool_context
                .last()
                .expect("wrap-up instruction")
                .role,
            ModelRole::User
        );
        assert_eq!(complete[0].tool_context.len(), 7);
    }

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
    assert!(matches!(
        snapshot.events.last().expect("last event").kind,
        SessionEventKind::TurnPaused {
            step_limit: 4,
            reason: fcode_protocol::TurnPauseReason::MaxStepsReached,
            ..
        }
    ));
    assert!(
        snapshot
            .events
            .iter()
            .all(|event| !matches!(event.kind, SessionEventKind::Error { .. })),
        "a clean pause must never journal an Error event"
    );
    assert!(snapshot.events.iter().any(|event| matches!(
        &event.kind,
        SessionEventKind::AssistantMessage { text, .. } if text == "wrapped up at the step limit"
    )));

    // A fresh turn after the pause resumes from the persisted context and
    // gets a fresh step budget.
    let resumed = engine
        .submit_prompt(started.summary.id, "continue".into())
        .await
        .expect("resumed turn");
    assert_eq!(resumed.stop, TurnStop::Paused);
    assert_eq!(*backend.step_calls.lock().expect("step calls"), 8);
}

struct GovernorRejectedWrapUpBackend {
    step_calls: Mutex<usize>,
}

#[async_trait]
impl ModelBackend for GovernorRejectedWrapUpBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Err(CoreError::Backend(
            "governor-rejected wrap-up must be driven by the engine".into(),
        ))
    }

    async fn step(&self, _request: ModelRequest) -> Result<fcode_core::ModelStep, CoreError> {
        let mut calls = self.step_calls.lock().expect("step calls");
        *calls += 1;
        Ok(fcode_core::ModelStep {
            text: format!("working step {calls}"),
            reasoning: None,
            usage: None,
            calls: vec![fcode_core::ModelToolCall {
                provider_call_id: format!("call_{calls}"),
                tool: "read_file".to_string(),
                arguments: serde_json::json!({"path": "README.md"}),
                thought_signature: None,
            }],
            attempts: 1,
        })
    }

    async fn complete_streaming_with_retry(
        &self,
        _request: ModelRequest,
        _delta: Option<DeltaSink>,
        _retry: Option<fcode_core::RetrySink>,
    ) -> Result<ModelReply, CoreError> {
        // A governor rejection happens before admission, so no attempt starts
        // and no AttemptStarted event is reported.
        Err(CoreError::Backend(
            "provider `mock-provider` is rate limited".to_string(),
        ))
    }
}

#[tokio::test]
async fn wrap_up_governor_rejection_on_first_attempt_does_not_overcount() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(GovernorRejectedWrapUpBackend {
        step_calls: Mutex::new(0),
    });
    let dispatcher = Arc::new(EchoDispatcher {
        calls: Mutex::new(Vec::new()),
    });
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("wrap-governor.sqlite3"),
        backend.clone(),
        Some(dispatcher),
    )
    .expect("engine");
    engine.set_max_agent_steps(4);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");

    let outcome = engine
        .submit_prompt(started.summary.id, "keep reading".into())
        .await
        .expect("paused outcome");
    assert_eq!(outcome.stop, TurnStop::Paused);
    assert_eq!(outcome.step_count, 4);
    assert_eq!(*backend.step_calls.lock().expect("step calls"), 4);
    assert_eq!(
        outcome.attempts, 4,
        "a wrap-up attempt rejected before admission must not be counted"
    );
}

#[tokio::test]
async fn model_switch_and_branch_preserve_context() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = ScriptedBackend::new(vec![reply("source answer"), reply("branch answer")]);
    let engine = engine(dir.path(), backend.clone());
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let source = started.summary.id;
    engine
        .submit_prompt(source, "source prompt".into())
        .await
        .expect("prompt");
    let summary = engine
        .set_session_model(source, "mock-gamma/model-critic".to_string())
        .expect("model switch");
    assert_eq!(summary.model, "mock-gamma/model-critic");
    let snapshot = engine.snapshot(source).expect("snapshot");
    assert!(snapshot.events.iter().any(|event| matches!(
        &event.kind,
        SessionEventKind::ModelChanged { from, to }
            if from == "mock-alpha/model-fast" && to == "mock-gamma/model-critic"
    )));
    let events_before_noop = snapshot.events.len();
    let unchanged = engine
        .set_session_model(source, "mock-gamma/model-critic".to_string())
        .expect("same model is a no-op");
    assert_eq!(unchanged.model, "mock-gamma/model-critic");
    assert_eq!(
        engine.snapshot(source).expect("snapshot").events.len(),
        events_before_noop,
        "re-selecting the active model must not emit a fake ModelChanged event"
    );

    let branch = engine
        .branch_session(source, Some("branch title".to_string()), false)
        .expect("branch");
    assert_eq!(branch.parent_id, Some(source));
    assert_eq!(branch.status, SessionStatus::Idle);
    let branch_snapshot = engine.snapshot(branch.id).expect("branch snapshot");
    assert!(branch_snapshot.events.iter().any(|event| matches!(
        &event.kind,
        SessionEventKind::SessionBranched { parent } if *parent == source
    )));
    assert!(branch_snapshot.events.iter().any(|event| matches!(
        &event.kind,
        SessionEventKind::UserMessage { text, .. } if text == "source prompt"
    )));
    let outcome = engine
        .submit_prompt(branch.id, "branch prompt".into())
        .await
        .expect("branch prompt");
    assert_eq!(outcome.assistant_text.as_deref(), Some("branch answer"));
    let requests = backend.requests();
    let last = requests.last().expect("request");
    assert_eq!(last.model, "mock-gamma/model-critic");
    assert!(last.history.iter().any(|turn| turn.text == "source prompt"));
}

struct BlockingDispatcher {
    started: Arc<Notify>,
}

#[async_trait]
impl fcode_core::ToolDispatcher for BlockingDispatcher {
    async fn dispatch(&self, _invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        self.started.notify_waiters();
        std::future::pending::<()>().await;
        Ok("never".to_string())
    }
}

struct OneToolStepBackend {
    step: Mutex<Option<fcode_core::ModelStep>>,
}

#[async_trait]
impl ModelBackend for OneToolStepBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Err(CoreError::Backend("step backend".into()))
    }

    async fn step(&self, _request: ModelRequest) -> Result<fcode_core::ModelStep, CoreError> {
        self.step
            .lock()
            .expect("step")
            .take()
            .ok_or_else(|| CoreError::Backend("no step".into()))
    }
}

struct BlockingBindDispatcher {
    started: Arc<Notify>,
}

#[async_trait]
impl fcode_core::ToolDispatcher for BlockingBindDispatcher {
    async fn bind_invocation_cwd(
        &self,
        _session_id: SessionId,
        _cwd: &std::path::Path,
    ) -> Result<std::path::PathBuf, CoreError> {
        self.started.notify_waiters();
        std::future::pending::<()>().await;
        unreachable!("pending bind never resolves")
    }

    async fn dispatch(&self, _invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        Ok("never".to_string())
    }
}

#[tokio::test]
async fn cancelled_turn_closes_its_claimed_tool_during_stalled_bind() {
    let dir = tempfile::tempdir().expect("tempdir");
    let started = Arc::new(Notify::new());
    let backend = Arc::new(OneToolStepBackend {
        step: Mutex::new(Some(fcode_core::ModelStep {
            text: String::new(),
            reasoning: None,
            usage: None,
            calls: vec![fcode_core::ModelToolCall {
                provider_call_id: "call_bind_cancel".to_string(),
                tool: "read_file".to_string(),
                arguments: serde_json::json!({"path": "README.md"}),
                thought_signature: None,
            }],
            attempts: 1,
        })),
    });
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("bind-cancel.sqlite3"),
        backend,
        Some(Arc::new(BlockingBindDispatcher {
            started: Arc::clone(&started),
        })),
    )
    .expect("engine");
    let started_session = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let ticket = engine
        .begin_prompt(started_session.summary.id, TurnId::new(), "cancel bind")
        .expect("ticket");
    let running = tokio::spawn({
        let engine = engine.clone();
        async move { engine.run_ticket(ticket, "cancel bind".into()).await }
    });
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("bind starts");
    let turn_id = {
        let snapshot = engine
            .snapshot(started_session.summary.id)
            .expect("snapshot");
        snapshot
            .events
            .iter()
            .find_map(|event| match &event.kind {
                SessionEventKind::ToolCallRequested { turn_id, .. } => Some(*turn_id),
                _ => None,
            })
            .expect("tool turn")
    };
    assert!(engine.cancel_turn(started_session.summary.id, turn_id));
    let _ = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("cancelled turn ends despite stalled bind");
    let snapshot = engine
        .snapshot(started_session.summary.id)
        .expect("snapshot");
    assert_eq!(
        snapshot
            .events
            .iter()
            .filter(|event| matches!(event.kind, SessionEventKind::ToolCallRequested { .. }))
            .count(),
        1
    );
    assert_eq!(
        snapshot
            .events
            .iter()
            .filter(|event| matches!(event.kind, SessionEventKind::ToolCallCompleted { .. }))
            .count(),
        1
    );
    assert!(
        engine
            .pending_tool_calls(started_session.summary.id)
            .expect("pending")
            .is_empty()
    );
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
}

#[tokio::test]
async fn cancelled_turn_closes_its_claimed_tool_exactly_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let started = Arc::new(Notify::new());
    let backend = Arc::new(OneToolStepBackend {
        step: Mutex::new(Some(fcode_core::ModelStep {
            text: String::new(),
            reasoning: None,
            usage: None,
            calls: vec![fcode_core::ModelToolCall {
                provider_call_id: "call_cancel".to_string(),
                tool: "read_file".to_string(),
                arguments: serde_json::json!({"path": "README.md"}),
                thought_signature: None,
            }],
            attempts: 1,
        })),
    });
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("cancel.sqlite3"),
        backend,
        Some(Arc::new(BlockingDispatcher {
            started: Arc::clone(&started),
        })),
    )
    .expect("engine");
    let started_session = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let ticket = engine
        .begin_prompt(started_session.summary.id, TurnId::new(), "cancel me")
        .expect("ticket");
    let running = tokio::spawn({
        let engine = engine.clone();
        async move { engine.run_ticket(ticket, "cancel me".into()).await }
    });
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("dispatcher starts");
    assert!(engine.cancel_turn(started_session.summary.id, {
        let snapshot = engine
            .snapshot(started_session.summary.id)
            .expect("snapshot");
        snapshot
            .events
            .iter()
            .find_map(|event| match &event.kind {
                SessionEventKind::ToolCallRequested { turn_id, .. } => Some(*turn_id),
                _ => None,
            })
            .expect("tool turn")
    }));
    let _ = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("turn ends");
    let snapshot = engine
        .snapshot(started_session.summary.id)
        .expect("snapshot");
    let requested = snapshot
        .events
        .iter()
        .filter(|event| matches!(event.kind, SessionEventKind::ToolCallRequested { .. }))
        .count();
    let completed = snapshot
        .events
        .iter()
        .filter(|event| matches!(event.kind, SessionEventKind::ToolCallCompleted { .. }))
        .count();
    assert_eq!(requested, 1);
    assert_eq!(completed, 1, "the claimed tool must be closed");
    assert!(
        engine
            .pending_tool_calls(started_session.summary.id)
            .expect("pending")
            .is_empty()
    );
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
}

struct GateBackend {
    steps: Mutex<VecDeque<fcode_core::ModelStep>>,
}

#[async_trait]
impl ModelBackend for GateBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Err(CoreError::Backend("step backend".into()))
    }

    async fn step(&self, _request: ModelRequest) -> Result<fcode_core::ModelStep, CoreError> {
        self.steps
            .lock()
            .expect("steps")
            .pop_front()
            .ok_or_else(|| CoreError::Backend("no scripted step".into()))
    }
}

struct TestGate {
    requested: tokio::sync::mpsc::UnboundedSender<fcode_protocol::ApprovalId>,
    decisions:
        tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<fcode_protocol::ApprovalDecision>>,
}

#[async_trait]
impl fcode_core::ApprovalGate for TestGate {
    fn classify(
        &self,
        _session_id: SessionId,
        tool: &str,
        _arguments: &serde_json::Value,
    ) -> Option<fcode_core::ApprovalPrompt> {
        (tool == "edit_file").then(|| fcode_core::ApprovalPrompt {
            kind: fcode_protocol::ApprovalKind::FileEdit,
            summary: "edit_file · src/lib.rs".to_string(),
        })
    }

    async fn request(
        &self,
        _session_id: SessionId,
        approval_id: fcode_protocol::ApprovalId,
        _prompt: &fcode_core::ApprovalPrompt,
    ) -> fcode_protocol::ApprovalDecision {
        let _ = self.requested.send(approval_id);
        self.decisions
            .lock()
            .await
            .recv()
            .await
            .unwrap_or(fcode_protocol::ApprovalDecision::Deny)
    }
}

fn gate_engine(
    dir: &std::path::Path,
) -> (
    SessionEngine,
    Arc<EchoDispatcher>,
    tokio::sync::mpsc::UnboundedReceiver<fcode_protocol::ApprovalId>,
    tokio::sync::mpsc::UnboundedSender<fcode_protocol::ApprovalDecision>,
    Arc<GateBackend>,
) {
    let backend = Arc::new(GateBackend {
        steps: Mutex::new(
            vec![
                fcode_core::ModelStep {
                    text: "editing".to_string(),
                    reasoning: None,
                    usage: None,
                    calls: vec![fcode_core::ModelToolCall {
                        provider_call_id: "call_gate".to_string(),
                        tool: "edit_file".to_string(),
                        arguments: serde_json::json!({"path": "src/lib.rs"}),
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
    let dispatcher = Arc::new(EchoDispatcher {
        calls: Mutex::new(Vec::new()),
    });
    let (requested_tx, requested_rx) = tokio::sync::mpsc::unbounded_channel();
    let (decision_tx, decision_rx) = tokio::sync::mpsc::unbounded_channel();
    let gate = Arc::new(TestGate {
        requested: requested_tx,
        decisions: tokio::sync::Mutex::new(decision_rx),
    });
    let engine = SessionEngine::open_with_parts(
        dir.join("approval.sqlite3"),
        backend.clone(),
        Some(dispatcher.clone()),
        Some(gate),
    )
    .expect("engine");
    (engine, dispatcher, requested_rx, decision_tx, backend)
}

#[tokio::test]
async fn engine_suspends_for_approval_and_resumes_after_allow() {
    use fcode_protocol::ApprovalDecision;
    let dir = tempfile::tempdir().expect("tempdir");
    let (engine, dispatcher, mut requested, decisions, _) = gate_engine(dir.path());
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let session = started.summary.id;
    let handle = {
        let engine = engine.clone();
        tokio::spawn(async move { engine.submit_prompt(session, "apply the edit".into()).await })
    };
    let approval = tokio::time::timeout(Duration::from_secs(5), requested.recv())
        .await
        .expect("approval requested")
        .expect("approval id");
    let snapshot = engine.snapshot(session).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::AwaitingApproval);
    assert!(snapshot.events.iter().any(|event| matches!(
        &event.kind,
        SessionEventKind::ApprovalRequested { approval_id, arguments: Some(_), .. }
            if *approval_id == approval
    )));
    assert_eq!(dispatcher.calls.lock().expect("calls").len(), 0);

    decisions.send(ApprovalDecision::Approve).expect("decision");
    let outcome = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("turn finished")
        .expect("join")
        .expect("outcome");
    assert_eq!(outcome.stop, TurnStop::Completed);
    assert_eq!(outcome.assistant_text.as_deref(), Some("final"));
    assert_eq!(dispatcher.calls.lock().expect("calls").len(), 1);
    let snapshot = engine.snapshot(session).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
    assert!(snapshot.events.iter().any(|event| matches!(
        &event.kind,
        SessionEventKind::ApprovalResolved { approval_id, decision }
            if *approval_id == approval && *decision == ApprovalDecision::Approve
    )));
}

#[tokio::test]
async fn engine_denies_the_tool_without_dispatch_and_tells_the_model() {
    use fcode_protocol::ApprovalDecision;
    let dir = tempfile::tempdir().expect("tempdir");
    let (engine, dispatcher, mut requested, decisions, _) = gate_engine(dir.path());
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let session = started.summary.id;
    let handle = {
        let engine = engine.clone();
        tokio::spawn(async move { engine.submit_prompt(session, "apply the edit".into()).await })
    };
    let approval = tokio::time::timeout(Duration::from_secs(5), requested.recv())
        .await
        .expect("approval requested")
        .expect("approval id");
    decisions.send(ApprovalDecision::Deny).expect("decision");
    let outcome = tokio::time::timeout(Duration::from_secs(5), handle)
        .await
        .expect("turn finished")
        .expect("join")
        .expect("outcome");
    assert_eq!(outcome.stop, TurnStop::Completed);
    assert_eq!(outcome.assistant_text.as_deref(), Some("final"));
    assert_eq!(dispatcher.calls.lock().expect("calls").len(), 0);
    let snapshot = engine.snapshot(session).expect("snapshot");
    assert!(snapshot.events.iter().any(|event| matches!(
        &event.kind,
        SessionEventKind::ApprovalResolved { approval_id, decision }
            if *approval_id == approval && *decision == ApprovalDecision::Deny
    )));
    assert!(snapshot.events.iter().any(|event| matches!(
        &event.kind,
        SessionEventKind::ToolCallCompleted { ok: false, output, .. }
            if output.contains("denied by the user")
    )));
}

#[tokio::test]
async fn restart_denies_an_orphaned_approval_request() {
    use fcode_protocol::ApprovalDecision;
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("orphan.sqlite3");
    let mut summary = new_summary(
        "orphan".to_string(),
        dir.path().display().to_string(),
        "mock-alpha/model-fast".to_string(),
    );
    summary.status = SessionStatus::AwaitingApproval;
    let session = summary.id;
    let turn = TurnId::new();
    let started = SessionEvent::new(
        session,
        1,
        SessionEventKind::SessionStarted {
            cwd: summary.cwd.clone(),
            model: summary.model.clone(),
            title: summary.title.clone(),
        },
    );
    summary.last_seq = 1;
    summary.event_count = 1;
    let approval = fcode_protocol::ApprovalId::new();
    {
        let store = MemoryStore::open(&db).expect("store");
        store
            .insert_session_and_event(&summary, &started)
            .expect("session");
        let events = vec![
            SessionEvent::new(
                session,
                2,
                SessionEventKind::UserMessage {
                    turn_id: turn,
                    text: "edit the file".to_string(),
                },
            ),
            SessionEvent::new(
                session,
                3,
                SessionEventKind::ApprovalRequested {
                    turn_id: turn,
                    approval_id: approval,
                    kind: fcode_protocol::ApprovalKind::FileEdit,
                    summary: "edit_file · src/lib.rs".to_string(),
                    arguments: Some(serde_json::json!({"path": "src/lib.rs"})),
                },
            ),
        ];
        summary.last_seq = 3;
        summary.event_count = 3;
        store
            .append_events_and_summary(&events, &summary)
            .expect("events");
    }

    let backend: Arc<dyn ModelBackend> = ScriptedBackend::new(Vec::new());
    let reopened = SessionEngine::open(&db, backend).expect("reopen");
    let snapshot = reopened.snapshot(session).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
    assert!(snapshot.events.iter().any(|event| matches!(
        &event.kind,
        SessionEventKind::ApprovalResolved { approval_id, decision }
            if *approval_id == approval && *decision == ApprovalDecision::Deny
    )));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_submit_prompt_and_end_session_never_deadlocks() {
    for _ in 0..25 {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("fcode.sqlite3");
        let replies = vec![reply("ok")];
        let backend: Arc<dyn ModelBackend> = ScriptedBackend::new(replies);
        let engine = SessionEngine::open(&db, backend).expect("open");
        let started = engine
            .start_session(StartSessionRequest {
                cwd: dir.path().display().to_string(),
                model: "mock-alpha/model-fast".to_string(),
                title: None,
                prompt: None,
                options: fcode_core::SessionOptions::default(),
            })
            .await
            .expect("start");
        let sid = started.summary.id;
        let e1 = engine.clone();
        let e2 = engine.clone();
        let h1 = tokio::spawn(async move {
            let _ = e1.submit_prompt(sid, "hello".to_string()).await;
        });
        let h2 = tokio::task::spawn_blocking(move || {
            let _ = e2.end_session(sid, EndReason::Completed);
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            let _ = h1.await;
            let _ = h2.await;
        })
        .await
        .expect("begin_prompt and end_session must not deadlock");
    }
}

/// Reply with an explicit token usage so a test can price a turn exactly.
fn usage_reply(text: &str, input_tokens: u64, output_tokens: u64) -> ModelReply {
    ModelReply {
        text: text.to_string(),
        reasoning: None,
        usage: Some(TokenUsage {
            input_tokens,
            output_tokens,
            reasoning_tokens: None,
            cached_input_tokens: None,
        }),
        attempts: 1,
    }
}

/// One scripted inference step with an explicit token usage.
fn usage_step(
    text: &str,
    input_tokens: u64,
    output_tokens: u64,
    with_call: bool,
) -> fcode_core::ModelStep {
    fcode_core::ModelStep {
        text: text.to_string(),
        reasoning: None,
        usage: Some(TokenUsage {
            input_tokens,
            output_tokens,
            reasoning_tokens: None,
            cached_input_tokens: None,
        }),
        calls: if with_call {
            vec![fcode_core::ModelToolCall {
                provider_call_id: "call_cap".to_string(),
                tool: "read_file".to_string(),
                arguments: serde_json::json!({"path": "README.md"}),
                thought_signature: None,
            }]
        } else {
            Vec::new()
        },
        attempts: 1,
    }
}

fn priced_request(
    dir: &std::path::Path,
    options: fcode_core::SessionOptions,
) -> StartSessionRequest {
    StartSessionRequest {
        cwd: dir.display().to_string(),
        model: "mock-alpha/model-fast".to_string(),
        title: Some("test".to_string()),
        prompt: None,
        options,
    }
}

/// `$0.60` per reply for `mock-alpha/model-fast`: (100k * $3 + 20k * $15) / 1M.
const REPLY_TOKENS: (u64, u64) = (100_000, 20_000);

#[tokio::test]
async fn cumulative_session_cap_passes_early_turns_and_blocks_later_turns() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = ScriptedBackend::new(vec![
        usage_reply("first answer", REPLY_TOKENS.0, REPLY_TOKENS.1),
        usage_reply("second answer", REPLY_TOKENS.0, REPLY_TOKENS.1),
        usage_reply("third answer", REPLY_TOKENS.0, REPLY_TOKENS.1),
    ]);
    let engine = SessionEngine::open(dir.path().join("cumulative-cap.sqlite3"), backend.clone())
        .expect("engine");
    let started = engine
        .start_session(priced_request(
            dir.path(),
            fcode_core::SessionOptions {
                max_session_cost_usd: Some(1.0),
                ..fcode_core::SessionOptions::default()
            },
        ))
        .await
        .expect("start");
    let id = started.summary.id;

    // Turn 1 spends $0.60, still under the $1.00 session cap.
    let outcome1 = engine
        .submit_prompt(id, "first prompt".into())
        .await
        .expect("turn 1");
    assert_eq!(outcome1.stop, TurnStop::Completed);

    // Turn 2 starts at $0.60 < $1.00, so it is allowed to run and completes.
    let outcome2 = engine
        .submit_prompt(id, "second prompt".into())
        .await
        .expect("turn 2");
    assert_eq!(outcome2.stop, TurnStop::Completed);

    let spend = engine.session_spend(id).expect("spend");
    assert_eq!(spend.input_tokens, 200_000);
    assert_eq!(spend.output_tokens, 40_000);
    assert!(
        (spend.estimated_cost_usd - 1.2).abs() < 1e-9,
        "cumulative spend must be $1.20, got {}",
        spend.estimated_cost_usd
    );

    // Turn 3 is rejected before any provider call: $1.20 >= $1.00.
    let error = engine
        .submit_prompt(id, "third prompt".into())
        .await
        .expect_err("turn 3 must be capped");
    let message = error.to_string();
    assert!(
        message.contains("session spend cap reached"),
        "cap-exceeded status must be explicit, got: {message}"
    );
    assert!(
        message.contains("$1.2000 >= $1.0000"),
        "the message must show cumulative spend and cap, got: {message}"
    );
    assert_eq!(
        backend.requests().len(),
        2,
        "no provider call may run past the session cap"
    );
}

#[tokio::test]
async fn session_spend_survives_restart_and_blocks_the_next_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("restart.sqlite3");
    let session_id = {
        let backend = ScriptedBackend::new(vec![usage_reply(
            "first answer",
            REPLY_TOKENS.0,
            REPLY_TOKENS.1,
        )]);
        let engine = SessionEngine::open(db.clone(), backend).expect("engine");
        let started = engine
            .start_session(priced_request(
                dir.path(),
                fcode_core::SessionOptions {
                    max_session_cost_usd: Some(0.5),
                    ..fcode_core::SessionOptions::default()
                },
            ))
            .await
            .expect("start");
        let outcome = engine
            .submit_prompt(started.summary.id, "first prompt".into())
            .await
            .expect("turn 1");
        assert_eq!(outcome.stop, TurnStop::Completed);
        started.summary.id
    };

    // Reopen the same journal: both the prior turn's spend and the configured
    // cap are reconstructed from SQLite, not from any in-memory state of the
    // first engine. Deliberately do not call configure_session() again.
    let backend = ScriptedBackend::new(Vec::new());
    let engine = SessionEngine::open(db, backend.clone()).expect("reopen");
    let restored_options = engine.session_options(session_id);
    assert_eq!(restored_options.max_session_cost_usd, Some(0.5));
    let spend = engine
        .session_spend(session_id)
        .expect("spend after restart");
    assert_eq!(spend.input_tokens, 100_000);
    assert_eq!(spend.output_tokens, 20_000);
    assert!(
        (spend.estimated_cost_usd - 0.6).abs() < 1e-9,
        "restart must reconstruct $0.60, got {}",
        spend.estimated_cost_usd
    );

    let error = engine
        .submit_prompt(session_id, "blocked after restart".into())
        .await
        .expect_err("the reconstructed spend must enforce the persisted cap");
    let message = error.to_string();
    assert!(
        message.contains("session spend cap reached"),
        "got: {message}"
    );
    assert!(
        backend.requests().is_empty(),
        "the reopened engine must not call the provider once the cap is reached"
    );
}

#[tokio::test]
async fn turn_cap_stops_a_multi_step_turn_before_the_next_call() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(ToolStepBackend {
        steps: Mutex::new(
            vec![
                usage_step("reading", REPLY_TOKENS.0, REPLY_TOKENS.1, true),
                usage_step("final answer", REPLY_TOKENS.0, REPLY_TOKENS.1, false),
            ]
            .into(),
        ),
        requests: Mutex::new(Vec::new()),
    });
    let dispatcher = Arc::new(EchoDispatcher {
        calls: Mutex::new(Vec::new()),
    });
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("turn-cap.sqlite3"),
        backend.clone(),
        Some(dispatcher.clone()),
    )
    .expect("engine");
    let started = engine
        .start_session(priced_request(
            dir.path(),
            fcode_core::SessionOptions {
                max_turn_cost_usd: Some(0.5),
                ..fcode_core::SessionOptions::default()
            },
        ))
        .await
        .expect("start");
    let error = engine
        .submit_prompt(started.summary.id, "read then answer".into())
        .await
        .expect_err("the turn cap must stop the loop");
    let message = error.to_string();
    assert!(
        message.contains("turn spend cap reached"),
        "cap-exceeded status must be explicit, got: {message}"
    );
    assert!(
        message.contains("$0.6000 >= $0.5000"),
        "the message must show turn spend and cap, got: {message}"
    );
    assert_eq!(
        backend.requests.lock().expect("requests").len(),
        1,
        "no second provider call may run past the turn cap"
    );
    assert_eq!(
        dispatcher.calls.lock().expect("calls").len(),
        0,
        "the capped step must not dispatch its tool call"
    );
}

#[tokio::test]
async fn session_cap_adds_prior_turn_spend_before_the_next_call() {
    // Turn 1 spends $0.60 ($0.30 tool step + $0.30 final step). Turn 2 must
    // see that prior $0.60 and stop at the $0.80 session cap after its first
    // step ($0.90 >= $0.80), before dispatching a tool or calling again.
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(ToolStepBackend {
        steps: Mutex::new(
            vec![
                usage_step("reading", 60_000, 8_000, true),
                usage_step("final answer", 60_000, 8_000, false),
                usage_step("reading again", 60_000, 8_000, true),
            ]
            .into(),
        ),
        requests: Mutex::new(Vec::new()),
    });
    let dispatcher = Arc::new(EchoDispatcher {
        calls: Mutex::new(Vec::new()),
    });
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("cumulative-step-cap.sqlite3"),
        backend.clone(),
        Some(dispatcher.clone()),
    )
    .expect("engine");
    let started = engine
        .start_session(priced_request(
            dir.path(),
            fcode_core::SessionOptions {
                max_session_cost_usd: Some(0.8),
                ..fcode_core::SessionOptions::default()
            },
        ))
        .await
        .expect("start");
    let outcome1 = engine
        .submit_prompt(started.summary.id, "first prompt".into())
        .await
        .expect("turn 1");
    assert_eq!(outcome1.stop, TurnStop::Completed);

    let error = engine
        .submit_prompt(started.summary.id, "second prompt".into())
        .await
        .expect_err("prior turn spend must count toward the session cap");
    let message = error.to_string();
    assert!(
        message.contains("session spend cap reached"),
        "cap-exceeded status must be explicit, got: {message}"
    );
    assert!(
        message.contains("$0.9000 >= $0.8000"),
        "prior turns plus current turn must be compared, got: {message}"
    );
    assert_eq!(
        backend.requests.lock().expect("requests").len(),
        3,
        "only the three scripted steps may run: two for turn 1 and one for turn 2"
    );
    assert_eq!(
        dispatcher.calls.lock().expect("calls").len(),
        1,
        "turn 2 must not dispatch its tool call after the cap is hit"
    );
}

struct StreamingBackend {
    delay: Duration,
    chunk_sent: Arc<Notify>,
}

#[async_trait]
impl ModelBackend for StreamingBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Ok(ModelReply {
            text: "Hello".to_string(),
            reasoning: Some("think ".to_string()),
            usage: None,
            attempts: 1,
        })
    }

    async fn step_streaming(
        &self,
        _request: ModelRequest,
        delta: Option<DeltaSink>,
    ) -> Result<ModelStep, CoreError> {
        let sink = delta.expect("streaming delta sink");
        sink(ModelDelta {
            text: "Hel".to_string(),
            reasoning: Some("think ".to_string()),
        });
        self.chunk_sent.notify_one();
        tokio::time::sleep(self.delay).await;
        sink(ModelDelta {
            text: "lo".to_string(),
            reasoning: None,
        });
        Ok(ModelStep {
            text: "Hello".to_string(),
            reasoning: Some("think ".to_string()),
            usage: None,
            calls: Vec::new(),
            attempts: 1,
        })
    }
}

#[tokio::test]
async fn streaming_deltas_arrive_before_turn_completion() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(StreamingBackend {
        delay: Duration::from_millis(120),
        chunk_sent: Arc::new(Notify::new()),
    });
    let engine = engine(dir.path(), backend.clone());
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let subscriber = engine.subscribe();
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(started.summary.id, "stream please".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), backend.chunk_sent.notified())
        .await
        .expect("chunk sent");
    let mut subscriber = subscriber;
    let mut delta_text = String::new();
    let mut delta_reasoning = String::new();
    let mut assistant_message_seen_before_completion = false;
    let first_delta = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match subscriber.recv().await.expect("notification") {
                EngineNotification::Delta {
                    session_id,
                    turn_id,
                    text,
                    reasoning,
                } => {
                    assert_eq!(session_id, started.summary.id);
                    assert!(!turn_id.to_string().is_empty());
                    return (text, reasoning);
                }
                EngineNotification::Event(update) => {
                    if matches!(update.event.kind, SessionEventKind::AssistantMessage { .. }) {
                        assistant_message_seen_before_completion = true;
                    }
                }
                _ => {}
            }
        }
    })
    .await
    .expect("first delta timeout");
    assert_eq!(first_delta.0, "Hel");
    assert_eq!(first_delta.1.as_deref(), Some("think "));
    assert!(
        !running.is_finished(),
        "first delta must arrive before the turn finishes"
    );
    delta_text.push_str(&first_delta.0);
    delta_reasoning.push_str(first_delta.1.as_deref().unwrap_or_default());
    loop {
        match tokio::time::timeout(Duration::from_secs(5), subscriber.recv())
            .await
            .expect("notification timeout")
            .expect("notification")
        {
            EngineNotification::Delta {
                text, reasoning, ..
            } => {
                delta_text.push_str(&text);
                delta_reasoning.push_str(reasoning.as_deref().unwrap_or_default());
            }
            EngineNotification::Event(update) => {
                if let SessionEventKind::AssistantMessage { text, .. } = &update.event.kind {
                    assert_eq!(text, "Hello");
                    break;
                }
            }
            _ => {}
        }
    }
    assert!(
        !assistant_message_seen_before_completion,
        "assistant completion must not precede the first delta"
    );
    assert_eq!(delta_text, "Hello");
    assert_eq!(delta_reasoning, "think ");
    let outcome = running.await.expect("join").expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Completed);
    assert_eq!(outcome.assistant_text.as_deref(), Some("Hello"));
}

#[tokio::test]
async fn non_streaming_backend_emits_no_deltas_and_one_final_message() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = ScriptedBackend::new(vec![reply("plain answer")]);
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let mut subscriber = engine.subscribe();
    let outcome = engine
        .submit_prompt(started.summary.id, "no stream".into())
        .await
        .expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Completed);
    let mut deltas = 0usize;
    let mut final_messages = 0usize;
    while let Ok(notification) =
        tokio::time::timeout(Duration::from_millis(120), subscriber.recv()).await
    {
        let notification = notification.expect("notification");
        match notification {
            EngineNotification::Delta { .. } => deltas += 1,
            EngineNotification::Event(update)
                if matches!(update.event.kind, SessionEventKind::AssistantMessage { .. }) =>
            {
                final_messages += 1;
                let SessionEventKind::AssistantMessage { text, .. } = &update.event.kind else {
                    unreachable!();
                };
                assert_eq!(text, "plain answer");
            }
            EngineNotification::EventBatch { events, .. } => {
                for event in events {
                    if let SessionEventKind::AssistantMessage { .. } = event.kind {
                        final_messages += 1;
                    }
                }
            }
            _ => {}
        }
    }
    assert_eq!(deltas, 0, "non-streaming backend must emit no deltas");
    assert_eq!(
        final_messages, 1,
        "non-streaming backend must emit one final assistant message"
    );
}

/// Models a synchronous provider callback batch that cannot be interrupted:
/// the delta it is publishing lands well after the engine asked for the abort.
struct LateDeltaOnDrop {
    sink: DeltaSink,
    text: &'static str,
}

impl Drop for LateDeltaOnDrop {
    fn drop(&mut self) {
        std::thread::sleep(Duration::from_millis(150));
        (self.sink)(ModelDelta {
            text: self.text.to_string(),
            reasoning: None,
        });
    }
}

struct AbortedStreamBackend {
    entered: Arc<Notify>,
}

#[async_trait]
impl ModelBackend for AbortedStreamBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Ok(ModelReply {
            text: "never".to_string(),
            reasoning: None,
            usage: None,
            attempts: 1,
        })
    }

    async fn step_streaming(
        &self,
        _request: ModelRequest,
        delta: Option<DeltaSink>,
    ) -> Result<ModelStep, CoreError> {
        let sink = delta.expect("engine supplies a delta sink");
        self.entered.notify_waiters();
        let _in_flight_callback = LateDeltaOnDrop { sink, text: "late" };
        loop {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancellation_joins_the_backend_before_publishing_cancellation() {
    let dir = tempfile::tempdir().expect("tempdir");
    let entered = Arc::new(Notify::new());
    let backend = Arc::new(AbortedStreamBackend {
        entered: Arc::clone(&entered),
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let mut receiver = engine.subscribe();
    // Create the waiter before the spawn: the backend notifies waiters when
    // it is entered, and a waiter created after the spawn can miss it.
    let backend_started = entered.notified();
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(started.summary.id, "stream then cancel".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), backend_started)
        .await
        .expect("backend step starts");
    let turn_id = engine
        .cancel_active_turn(started.summary.id)
        .expect("active turn");

    let mut late_delta = None;
    let mut cancelled_at = None;
    let mut index = 0usize;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while (late_delta.is_none() || cancelled_at.is_none()) && tokio::time::Instant::now() < deadline
    {
        let notification = tokio::time::timeout(Duration::from_millis(500), receiver.recv()).await;
        let Ok(Ok(notification)) = notification else {
            continue;
        };
        match notification {
            EngineNotification::Delta {
                turn_id: delta_turn,
                text,
                ..
            } => {
                assert_eq!(delta_turn, turn_id);
                assert_eq!(text, "late");
                assert!(late_delta.is_none(), "late delta published twice");
                late_delta = Some(index);
            }
            EngineNotification::Event(update)
                if matches!(update.event.kind, SessionEventKind::TurnCancelled { .. }) =>
            {
                cancelled_at = Some(index);
            }
            EngineNotification::EventBatch { events, .. } => {
                cancelled_at = events
                    .iter()
                    .any(|event| matches!(&event.kind, SessionEventKind::TurnCancelled { .. }))
                    .then_some(index)
                    .or(cancelled_at);
            }
            _ => {}
        }
        index += 1;
    }
    let late_delta = late_delta.expect("in-flight delta must still be published");
    let cancelled_at = cancelled_at.expect("cancellation must be published");
    assert!(
        late_delta < cancelled_at,
        "the aborted backend task published a delta after the cancellation event"
    );
    let outcome = running.await.expect("join").expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Cancelled);
}

/// Streams one delta when entered, then either hangs until cancelled or
/// fails, modelling a turn that ends while streamed text exists only live.
struct PartialStreamBackend {
    entered: Arc<Notify>,
    text: String,
    fail: bool,
}

#[async_trait]
impl ModelBackend for PartialStreamBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Ok(ModelReply {
            text: "never".to_string(),
            reasoning: None,
            usage: None,
            attempts: 1,
        })
    }

    async fn step_streaming(
        &self,
        _request: ModelRequest,
        delta: Option<DeltaSink>,
    ) -> Result<ModelStep, CoreError> {
        let sink = delta.expect("engine supplies a delta sink");
        if !self.text.is_empty() {
            (sink)(ModelDelta {
                text: self.text.clone(),
                reasoning: None,
            });
        }
        self.entered.notify_waiters();
        if self.fail {
            return Err(CoreError::Backend("backend exploded".into()));
        }
        loop {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

fn journal_kinds(engine: &SessionEngine, session_id: SessionId) -> Vec<SessionEventKind> {
    engine
        .events(session_id, 0, 1_000)
        .expect("journal")
        .into_iter()
        .map(|event| event.kind)
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancellation_journals_the_partial_stream_reply() {
    // The streamed text was visible on every client; when the turn is
    // cancelled it must land in the journal, so a reload keeps showing the
    // same partial answer instead of silently dropping it.
    let dir = tempfile::tempdir().expect("tempdir");
    let entered = Arc::new(Notify::new());
    let backend_started = entered.notified();
    let backend = Arc::new(PartialStreamBackend {
        entered: Arc::clone(&entered),
        text: "Hel".to_string(),
        fail: false,
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(started.summary.id, "stream then cancel".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), backend_started)
        .await
        .expect("backend step starts");
    let turn_id = engine
        .cancel_active_turn(started.summary.id)
        .expect("active turn");
    let outcome = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("prompt joins")
        .expect("join")
        .expect("cancelled outcome");
    assert_eq!(outcome.stop, TurnStop::Cancelled);
    let kinds = journal_kinds(&engine, started.summary.id);
    let assistant = kinds
        .iter()
        .position(|kind| {
            matches!(kind, SessionEventKind::AssistantMessage { turn_id: t, text, .. }
                if *t == turn_id && text == "Hel")
        })
        .expect("the streamed partial text is journaled as the turn's assistant message");
    let cancelled = kinds
        .iter()
        .position(|kind| {
            matches!(kind, SessionEventKind::TurnCancelled { turn_id: t, .. } if *t == turn_id)
        })
        .expect("cancellation is journaled");
    assert!(
        assistant < cancelled,
        "the partial reply must precede the cancellation event"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_turn_journals_the_partial_stream_reply() {
    let dir = tempfile::tempdir().expect("tempdir");
    let entered = Arc::new(Notify::new());
    let backend = Arc::new(PartialStreamBackend {
        entered: Arc::clone(&entered),
        text: "Par".to_string(),
        fail: true,
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let error = engine
        .submit_prompt(started.summary.id, "stream then fail".into())
        .await
        .expect_err("the backend failure surfaces");
    assert!(matches!(error, CoreError::Backend(_)));
    let kinds = journal_kinds(&engine, started.summary.id);
    let assistant = kinds
        .iter()
        .position(
            |kind| matches!(kind, SessionEventKind::AssistantMessage { text, .. } if text == "Par"),
        )
        .expect("the streamed partial text is journaled before the error");
    let failure = kinds
        .iter()
        .position(|kind| matches!(kind, SessionEventKind::Error { .. }))
        .expect("the failure is journaled");
    assert!(
        assistant < failure,
        "the partial reply must precede the error"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deltas_are_dropped_after_the_session_is_ended() {
    // end_session journals TurnCancelled and SessionEnded while a backend
    // callback may still be in flight; a delta must never order after those.
    let dir = tempfile::tempdir().expect("tempdir");
    let entered = Arc::new(Notify::new());
    let backend_started = entered.notified();
    let backend = Arc::new(AbortedStreamBackend {
        entered: Arc::clone(&entered),
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let mut receiver = engine.subscribe();
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(started.summary.id, "stream then end".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), backend_started)
        .await
        .expect("backend step starts");
    engine
        .end_session(started.summary.id, EndReason::Completed)
        .expect("end session");
    // A late in-flight callback (the aborted task drops after ~150 ms) and a
    // direct publish must both be dropped once the session is terminal.
    engine.publish_delta(started.summary.id, TurnId::new(), "after", None);
    let deadline = tokio::time::Instant::now() + Duration::from_millis(800);
    loop {
        let Ok(Ok(notification)) =
            tokio::time::timeout(Duration::from_millis(100), receiver.recv()).await
        else {
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            continue;
        };
        assert!(
            !matches!(notification, EngineNotification::Delta { .. }),
            "a delta was published after the session was ended"
        );
    }
    let kinds = journal_kinds(&engine, started.summary.id);
    assert!(
        kinds
            .iter()
            .any(|kind| matches!(kind, SessionEventKind::SessionEnded { .. })),
        "the session end is journaled"
    );
    let outcome = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("prompt joins")
        .expect("join");
    assert!(outcome.is_ok(), "the turn finishes cleanly: {outcome:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn end_session_journals_the_partial_stream_reply() {
    // end_session is a terminal-event producer of its own: the streamed
    // partial must be journaled before its cancellation and session end, or
    // the clients that already showed the text reload to less than the
    // journal records.
    let dir = tempfile::tempdir().expect("tempdir");
    let entered = Arc::new(Notify::new());
    let backend_started = entered.notified();
    let backend = Arc::new(PartialStreamBackend {
        entered: Arc::clone(&entered),
        text: "Hel".to_string(),
        fail: false,
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let running = tokio::spawn({
        let engine = engine.clone();
        async move {
            engine
                .submit_prompt(started.summary.id, "stream then end".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), backend_started)
        .await
        .expect("backend step starts");
    engine
        .end_session(started.summary.id, EndReason::Completed)
        .expect("end session");
    let kinds = journal_kinds(&engine, started.summary.id);
    let assistant = kinds
        .iter()
        .position(
            |kind| matches!(kind, SessionEventKind::AssistantMessage { text, .. } if text == "Hel"),
        )
        .expect("the streamed partial is journaled by end_session");
    let cancelled = kinds
        .iter()
        .position(|kind| matches!(kind, SessionEventKind::TurnCancelled { .. }))
        .expect("the cancellation is journaled");
    let ended = kinds
        .iter()
        .position(|kind| matches!(kind, SessionEventKind::SessionEnded { .. }))
        .expect("the session end is journaled");
    assert!(
        assistant < cancelled && cancelled < ended,
        "partial, then cancellation, then session end: {assistant} {cancelled} {ended}"
    );
    let outcome = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("prompt joins")
        .expect("join");
    assert!(outcome.is_ok(), "the turn finishes cleanly: {outcome:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_large_partial_is_journaled_whole_when_the_frame_fits_it() {
    // The budget for a durable partial is the journal frame, not a fixed
    // prose cap: text the clients already received must survive a reload in
    // full when the event budget has room for it.
    let dir = tempfile::tempdir().expect("tempdir");
    let streamed = "x".repeat(20_000);
    let entered = Arc::new(Notify::new());
    let backend = Arc::new(PartialStreamBackend {
        entered: Arc::clone(&entered),
        text: streamed.clone(),
        fail: true,
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let error = engine
        .submit_prompt(started.summary.id, "stream a lot then fail".into())
        .await
        .expect_err("the backend failure surfaces");
    assert!(matches!(error, CoreError::Backend(_)));
    let kinds = journal_kinds(&engine, started.summary.id);
    let journaled = kinds
        .iter()
        .find_map(|kind| match kind {
            SessionEventKind::AssistantMessage { text, .. } => Some(text.clone()),
            _ => None,
        })
        .expect("the partial is journaled");
    assert_eq!(
        journaled.len(),
        streamed.len(),
        "a partial that fits the journal frame must not be truncated"
    );
}

#[test]
fn open_waits_for_a_dying_previous_owner_to_release_the_journal() {
    // The journal writer lock releases when the previous owner's last
    // handle closes, which the OS may delay after that owner stopped using
    // the journal: a slow disk during a fast restart can lose the reopen
    // race. Reopening waits for the lagging release, and the release is
    // signalled instead of guessed with a fixed sleep.
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("engine.sqlite3");
    let previous =
        SessionEngine::open(&db, Arc::new(FailingBackend)).expect("open previous engine");
    let (opener_started_tx, opener_started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let dying = std::thread::spawn(move || {
        release_rx.recv().expect("release signal");
        drop(previous);
    });
    let opener_db = db.clone();
    let opener = std::thread::spawn(move || {
        opener_started_tx.send(()).expect("opener started signal");
        SessionEngine::open(&opener_db, Arc::new(FailingBackend))
    });
    opener_started_rx.recv().expect("opener thread started");
    release_tx.send(()).expect("signal dying owner to release");
    let reopened = opener
        .join()
        .expect("opener thread")
        .expect("reopen must wait out a lagging lock release");
    drop(reopened);
    dying.join().expect("dying owner thread");
}

#[test]
fn open_still_refuses_a_journal_a_live_engine_holds() {
    // The bounded wait must not soften the exclusivity contract: an engine
    // that is alive and holding the journal loses the reopen with the same
    // clear error once the wait window closes. The inner wait override keeps
    // this refusal fast while the product default stays five seconds.
    let dir = tempfile::tempdir().expect("tempdir");
    let db = dir.path().join("engine.sqlite3");
    let holder = SessionEngine::open(&db, Arc::new(FailingBackend)).expect("open holder");
    let error = match SessionEngine::open_with_writer_lock_wait(
        &db,
        Arc::new(FailingBackend),
        Duration::from_millis(20),
    ) {
        Ok(_) => panic!("a live engine must keep the journal"),
        Err(error) => error,
    };
    let message = error.to_string();
    assert!(
        message.contains("already owned by another engine"),
        "unexpected error: {error}"
    );
    assert!(
        message.contains("fcode daemon")
            && message.contains("Ctrl+C")
            && message.contains("close the other app")
            && !message.contains("tray"),
        "error should say what holds the journal and how to stop it: {error}"
    );
    drop(holder);
}

struct VerificationDispatcher {
    results: Mutex<VecDeque<Result<fcode_protocol::VerificationCheckResult, CoreError>>>,
    calls: Mutex<Vec<String>>,
}

impl VerificationDispatcher {
    fn new(results: Vec<Result<fcode_protocol::VerificationCheckResult, CoreError>>) -> Arc<Self> {
        Arc::new(Self {
            results: Mutex::new(results.into()),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("verification calls").clone()
    }
}

#[async_trait]
impl fcode_core::ToolDispatcher for VerificationDispatcher {
    async fn dispatch(&self, _invocation: fcode_core::ToolInvocation) -> Result<String, CoreError> {
        Ok("tool output".to_string())
    }

    async fn verify_check(
        &self,
        _session_id: SessionId,
        _cwd: &std::path::Path,
        _session_workspace_root: &std::path::Path,
        spec: &fcode_protocol::VerificationCheckSpec,
    ) -> Result<fcode_protocol::VerificationCheckResult, CoreError> {
        self.calls.lock().expect("calls").push(spec.name.clone());
        self.results
            .lock()
            .expect("results")
            .pop_front()
            .unwrap_or_else(|| Err(CoreError::Backend("no scripted verification".into())))
    }
}

fn verification_result(
    passed: bool,
    exit_code: Option<i32>,
    output: &str,
) -> fcode_protocol::VerificationCheckResult {
    fcode_protocol::VerificationCheckResult {
        name: "placeholder".to_string(),
        program: "placeholder".to_string(),
        args: Vec::new(),
        passed,
        exit_code,
        duration_ms: 7,
        timed_out: false,
        output: output.to_string(),
    }
}

fn final_step(text: &str) -> fcode_core::ModelStep {
    fcode_core::ModelStep {
        text: text.to_string(),
        reasoning: None,
        usage: None,
        calls: Vec::new(),
        attempts: 1,
    }
}

#[tokio::test]
async fn turn_without_checks_is_not_checked_never_passed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(ToolStepBackend {
        steps: Mutex::new(vec![final_step("finished")].into()),
        requests: Mutex::new(Vec::new()),
    });
    let engine = engine(dir.path(), backend);
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let outcome = engine
        .submit_prompt(started.summary.id, "do the task".into())
        .await
        .expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Completed);
    assert_eq!(
        outcome.verification_status,
        fcode_protocol::VerificationStatus::NotChecked
    );
    assert_ne!(
        outcome.verification_status,
        fcode_protocol::VerificationStatus::Passed
    );
    assert!(outcome.verification_checks.is_empty());

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(
        snapshot.summary.verification_status,
        fcode_protocol::VerificationStatus::NotChecked
    );
    assert!(snapshot.summary.verification_checks.is_empty());
    let verification_events = snapshot
        .events
        .iter()
        .filter_map(|event| match &event.kind {
            SessionEventKind::VerificationCompleted {
                attempt,
                max_attempts,
                status,
                checks,
                ..
            } => Some((*attempt, *max_attempts, *status, checks.len())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        verification_events,
        vec![(1, 1, fcode_protocol::VerificationStatus::NotChecked, 0)]
    );
}

#[tokio::test]
async fn passing_check_completes_turn_and_records_bounded_result() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(ToolStepBackend {
        steps: Mutex::new(vec![final_step("done")].into()),
        requests: Mutex::new(Vec::new()),
    });
    let dispatcher = VerificationDispatcher::new(vec![Ok(verification_result(
        true,
        Some(0),
        "all tests passed",
    ))]);
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("verification-pass.sqlite3"),
        backend,
        Some(dispatcher.clone()),
    )
    .expect("engine");
    let started = engine
        .start_session(StartSessionRequest {
            cwd: dir.path().display().to_string(),
            model: "mock-alpha/model-fast".to_string(),
            title: Some("verification".to_string()),
            prompt: None,
            options: fcode_core::SessionOptions {
                verification_checks: vec![fcode_protocol::VerificationCheckSpec {
                    name: "tests".to_string(),
                    program: "cargo".to_string(),
                    args: vec!["test".to_string()],
                    timeout_ms: None,
                    output_cap: None,
                }],
                verification_max_retries: Some(0),
                ..fcode_core::SessionOptions::default()
            },
        })
        .await
        .expect("start");
    let outcome = engine
        .submit_prompt(started.summary.id, "run checks".into())
        .await
        .expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Completed);
    assert_eq!(
        outcome.verification_status,
        fcode_protocol::VerificationStatus::Passed
    );
    assert_eq!(outcome.verification_checks.len(), 1);
    let check = &outcome.verification_checks[0];
    assert_eq!(check.name, "tests");
    assert_eq!(check.program, "cargo");
    assert_eq!(check.args, vec!["test".to_string()]);
    assert!(check.passed);
    assert_eq!(check.exit_code, Some(0));
    assert_eq!(check.output, "all tests passed");
    assert_eq!(dispatcher.calls(), vec!["tests".to_string()]);

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(
        snapshot.summary.verification_status,
        fcode_protocol::VerificationStatus::Passed
    );
    assert_eq!(
        snapshot.summary.verification_checks,
        outcome.verification_checks
    );
    assert!(snapshot.events.iter().any(|event| matches!(
        &event.kind,
        SessionEventKind::VerificationCompleted {
            attempt: 1,
            max_attempts: 1,
            status: fcode_protocol::VerificationStatus::Passed,
            checks,
            ..
        } if checks.len() == 1 && checks[0].passed
    )));
}

#[tokio::test]
async fn failed_check_feeds_back_retries_then_fails_after_cap() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(ToolStepBackend {
        steps: Mutex::new(vec![final_step("first attempt"), final_step("second attempt")].into()),
        requests: Mutex::new(Vec::new()),
    });
    let dispatcher = VerificationDispatcher::new(vec![
        Ok(verification_result(false, Some(101), "first failure")),
        Ok(verification_result(false, Some(101), "second failure")),
    ]);
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("verification-fail.sqlite3"),
        backend.clone(),
        Some(dispatcher.clone()),
    )
    .expect("engine");
    let started = engine
        .start_session(StartSessionRequest {
            cwd: dir.path().display().to_string(),
            model: "mock-alpha/model-fast".to_string(),
            title: Some("verification".to_string()),
            prompt: None,
            options: fcode_core::SessionOptions {
                verification_checks: vec![fcode_protocol::VerificationCheckSpec {
                    name: "tests".to_string(),
                    program: "cargo".to_string(),
                    args: vec!["test".to_string()],
                    timeout_ms: None,
                    output_cap: None,
                }],
                verification_max_retries: Some(1),
                ..fcode_core::SessionOptions::default()
            },
        })
        .await
        .expect("start");
    let outcome = engine
        .submit_prompt(started.summary.id, "run checks".into())
        .await
        .expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Failed);
    assert_eq!(outcome.assistant_text.as_deref(), Some("second attempt"));
    assert_eq!(
        outcome.verification_status,
        fcode_protocol::VerificationStatus::Failed
    );
    assert_eq!(outcome.verification_checks.len(), 1);
    assert!(!outcome.verification_checks[0].passed);
    assert_eq!(outcome.verification_checks[0].output, "second failure");
    assert_eq!(
        dispatcher.calls(),
        vec!["tests".to_string(), "tests".to_string()]
    );

    let requests = backend.requests.lock().expect("requests").clone();
    assert_eq!(
        requests.len(),
        2,
        "one retry after the failed first attempt"
    );
    let feedback = requests[1]
        .tool_context
        .iter()
        .find(|turn| turn.role == ModelRole::User)
        .expect("failed check feedback");
    assert!(
        feedback
            .text
            .contains("Verification checks failed on attempt 1 of 2"),
        "unexpected feedback: {}",
        feedback.text
    );
    assert!(feedback.text.contains("first failure"));

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    assert_eq!(snapshot.summary.status, SessionStatus::Idle);
    assert_eq!(
        snapshot.summary.verification_status,
        fcode_protocol::VerificationStatus::Failed
    );
    assert_eq!(
        snapshot.summary.verification_checks,
        outcome.verification_checks
    );
    let attempts = snapshot
        .events
        .iter()
        .filter_map(|event| match &event.kind {
            SessionEventKind::VerificationCompleted {
                attempt,
                max_attempts,
                status,
                ..
            } => Some((*attempt, *max_attempts, *status)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        attempts,
        vec![
            (1, 2, fcode_protocol::VerificationStatus::Failed),
            (2, 2, fcode_protocol::VerificationStatus::Failed),
        ]
    );
}

#[tokio::test]
async fn denied_verification_check_does_not_trigger_model_retry() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = Arc::new(ToolStepBackend {
        steps: Mutex::new(vec![final_step("first attempt"), final_step("second attempt")].into()),
        requests: Mutex::new(Vec::new()),
    });
    let dispatcher = VerificationDispatcher::new(vec![Err(CoreError::ToolPolicyDenied(
        fcode_core::ToolPolicyDenied::new(
            "verify_check",
            "verification checks require swarm-auto permission",
        ),
    ))]);
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("verification-denied.sqlite3"),
        backend.clone(),
        Some(dispatcher.clone()),
    )
    .expect("engine");
    let started = engine
        .start_session(StartSessionRequest {
            cwd: dir.path().display().to_string(),
            model: "mock-alpha/model-fast".to_string(),
            title: Some("verification".to_string()),
            prompt: None,
            options: fcode_core::SessionOptions {
                verification_checks: vec![fcode_protocol::VerificationCheckSpec {
                    name: "tests".to_string(),
                    program: "cargo".to_string(),
                    args: vec!["test".to_string()],
                    timeout_ms: None,
                    output_cap: None,
                }],
                verification_max_retries: Some(2),
                ..fcode_core::SessionOptions::default()
            },
        })
        .await
        .expect("start");
    let outcome = engine
        .submit_prompt(started.summary.id, "run checks".into())
        .await
        .expect("prompt");
    assert_eq!(outcome.stop, TurnStop::Failed);
    assert_eq!(
        outcome.verification_status,
        fcode_protocol::VerificationStatus::Failed
    );
    assert_eq!(dispatcher.calls(), vec!["tests".to_string()]);
    let requests = backend.requests.lock().expect("requests").clone();
    assert_eq!(requests.len(), 1, "policy denial must not trigger a retry");
    assert!(
        outcome.verification_checks[0]
            .output
            .contains("tool policy denied"),
        "unexpected output: {}",
        outcome.verification_checks[0].output
    );
}
