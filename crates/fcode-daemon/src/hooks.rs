// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Daemon dispatch bridge for plugin lifecycle hooks.
//!
//! Lifecycle hooks execute off the async executor threads, never hold the
//! plugin runtime lock while running, and return structured visible reports.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use fcode_plugin::{CordisRuntime, HookDispatchReport};
use serde_json::{Map, Value, json};

use crate::state::DaemonState;

/// Maximum characters of prompt text included in a `prompt_sent` payload.
pub const MAX_HOOK_PROMPT_TEXT_CHARS: usize = 8_000;

/// Build a lifecycle hook payload with the canonical `event` field set.
#[must_use]
pub fn event_payload(event: &str, fields: Value) -> Value {
    let mut map = match fields {
        Value::Object(map) => map,
        other => {
            let mut map = Map::new();
            map.insert("data".to_string(), other);
            map
        }
    };
    map.insert("event".to_string(), json!(event));
    Value::Object(map)
}

/// Bound a free-form string for a lifecycle hook payload.
#[must_use]
pub fn bound_hook_text(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

/// Dispatch one lifecycle event through the shared plugin runtime.
///
/// Runs matching hooks in deterministic order on the blocking pool. Every
/// error, timeout, output-limit violation, annotation, and warning is logged
/// and preserved in the returned report. Hooks never widen permissions.
pub async fn dispatch_plugin_hooks(
    plugins: &Arc<RwLock<CordisRuntime>>,
    event: &str,
    payload: Value,
    workspace: &Path,
) -> HookDispatchReport {
    let targets = {
        let guard = plugins
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.lifecycle_hook_targets(event)
    };
    if targets.is_empty() {
        return HookDispatchReport::empty(event);
    }
    let event_owned = event.to_string();
    let workspace = workspace.to_path_buf();
    let outcome = tokio::task::spawn_blocking(move || {
        fcode_plugin::run_lifecycle_hooks(&targets, &event_owned, &payload, &workspace)
    })
    .await;
    let report = match outcome {
        Ok(report) => report,
        Err(error) => return internal_dispatch_error(event, error),
    };
    log_report(&report);
    report
}

fn internal_dispatch_error(event: &str, error: impl std::fmt::Display) -> HookDispatchReport {
    let report = HookDispatchReport::internal_error(
        event,
        "host",
        "dispatch",
        format!("lifecycle hook dispatch failed: {error}"),
        event == "before_compaction",
    );
    log_report(&report);
    report
}

/// Dispatch one lifecycle event using daemon state's plugin runtime.
pub async fn dispatch_state_hooks(
    state: &DaemonState,
    event: &str,
    payload: Value,
    workspace: &Path,
) -> HookDispatchReport {
    dispatch_plugin_hooks(&state.plugins, event, payload, workspace).await
}

/// Log every visible hook note, warning, block, and error.
pub fn log_report(report: &HookDispatchReport) {
    for message in report.visible_messages() {
        tracing::warn!(event = %report.event, "{message}");
    }
    for result in &report.results {
        if !result.ok {
            tracing::warn!(
                event = %result.event,
                plugin = %result.plugin,
                hook = %result.hook,
                status = ?result.status,
                exit_code = ?result.exit_code,
                message = result.message.as_deref().unwrap_or("hook failed"),
                "plugin lifecycle hook reported an error"
            );
        }
    }
}

/// Workspace directory used to run hooks for a session.
#[must_use]
pub fn hook_workspace(cwd: &str) -> PathBuf {
    let path = PathBuf::from(cwd);
    if path.is_dir() {
        path
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }
}

/// Dispatch `session_start` for an already-created session.
///
/// This is the shared entry point used by HTTP session creation, TUI handoff,
/// and IPC `StartSession` paths. Background scheduler, ACP, and automation
/// planner session creation do not dispatch lifecycle hooks.
pub async fn dispatch_session_start_for_session(
    state: &DaemonState,
    session_id: fcode_protocol::SessionId,
    surface: &str,
    vertical: Option<Value>,
) -> HookDispatchReport {
    let Ok(snapshot) = state.engine.snapshot(session_id) else {
        return HookDispatchReport::empty("session_start");
    };
    let summary = snapshot.summary;
    let permission = state.permissions.mode(session_id).as_str().to_string();
    let environment_id = state.environments.for_session(session_id);
    let trust_mcp = state.policies.get(session_id).trust_mcp;
    dispatch_state_hooks(
        state,
        "session_start",
        event_payload(
            "session_start",
            json!({
                "session_id": summary.id.to_string(),
                "cwd": summary.cwd,
                "model": summary.model,
                "title": summary.title,
                "permission": permission,
                "surface": surface,
                "environment_id": environment_id,
                "trust_mcp": trust_mcp,
                "vertical": vertical.unwrap_or(Value::Null),
            }),
        ),
        &hook_workspace(&summary.cwd),
    )
    .await
}

/// Dispatch `prompt_sent` for a prompt submitted to an existing session.
///
/// Used by IPC `SubmitPrompt`. Background scheduler jobs and ACP/automation
/// planner prompts do not dispatch lifecycle hooks.
pub async fn dispatch_prompt_sent_for_session(
    state: &DaemonState,
    session_id: fcode_protocol::SessionId,
    turn_id: fcode_protocol::TurnId,
    text: &str,
    image_count: usize,
) -> HookDispatchReport {
    let Ok(snapshot) = state.engine.snapshot(session_id) else {
        return HookDispatchReport::empty("prompt_sent");
    };
    let summary = snapshot.summary;
    let text_chars = text.chars().count();
    dispatch_state_hooks(
        state,
        "prompt_sent",
        event_payload(
            "prompt_sent",
            json!({
                "session_id": session_id.to_string(),
                "cwd": summary.cwd,
                "model": summary.model,
                "title": summary.title,
                "turn_id": turn_id.to_string(),
                "text": bound_hook_text(text, MAX_HOOK_PROMPT_TEXT_CHARS),
                "text_truncated": text_chars > MAX_HOOK_PROMPT_TEXT_CHARS,
                "image_count": image_count,
            }),
        ),
        &hook_workspace(&summary.cwd),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_payload_sets_canonical_event_and_bound_text() {
        let payload = event_payload("session_start", json!({"session_id": "s1"}));
        assert_eq!(payload["event"], json!("session_start"));
        assert_eq!(payload["session_id"], json!("s1"));
        assert_eq!(
            event_payload("prompt_sent", json!("raw")),
            json!({"event": "prompt_sent", "data": "raw"})
        );
        assert_eq!(bound_hook_text("aébc", 2), "aé");
        assert_eq!(bound_hook_text("short", 10), "short");
    }

    #[test]
    fn internal_dispatch_error_fails_closed_on_before_compaction() {
        let blocked = internal_dispatch_error("before_compaction", "join error");
        assert!(blocked.blocked);
        assert!(blocked.results[0].blocked);
        assert!(
            blocked.results[0]
                .message
                .as_deref()
                .is_some_and(|message| message.contains("dispatch failed"))
        );
        let allowed = internal_dispatch_error("prompt_sent", "join error");
        assert!(!allowed.blocked);
        assert!(!allowed.results[0].blocked);
    }
}

#[cfg(all(test, unix))]
mod prompt_cancel_tests {
    use super::*;
    use async_trait::async_trait;
    use fcode_core::{
        CoreError, ModelBackend, ModelReply, ModelRequest, ModelStep, PromptOptions, SessionEngine,
    };
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn ensure_sandbox_helper() {
        assert!(
            fcode_winjob::sandbox_spec::resolve_sandbox_helper().is_some(),
            "sandbox helper (fcode-daemon) must be available for hook tests; build fcode-daemon first"
        );
    }

    struct CountingBackend {
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl ModelBackend for CountingBackend {
        async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                attempts: 1,
            })
        }

        async fn step(&self, _request: ModelRequest) -> Result<ModelStep, CoreError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(ModelStep {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                calls: Vec::new(),
                attempts: 1,
            })
        }
    }

    fn runtime_from_manifest(manifest: &str, root: &std::path::Path) -> CordisRuntime {
        ensure_sandbox_helper();
        let manifest = fcode_plugin::parse_manifest(manifest).expect("manifest");
        let mut runtime = CordisRuntime::new();
        runtime.register(manifest, root.to_path_buf(), "test", true);
        runtime.start_all().expect("start plugins");
        runtime
    }

    #[tokio::test]
    async fn cancel_during_prompt_sent_hook_skips_model_inference() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let started = workspace.join("started");
        let release = workspace.join("release");
        let script = format!(
            "echo started > {started}; while [ ! -e {release} ]; do sleep 0.05; done",
            started = started.display(),
            release = release.display(),
        );
        let manifest = format!(
            r#"
name = "slow-prompt-hook"
version = "0.1.0"
description = "Slow prompt hook"
capabilities = ["hooks.lifecycle", "process"]

[[hooks]]
name = "on-prompt-sent"
event = "prompt_sent"
action = "observe"
executable = "sh"
args = ["-c", {script:?}]
"#
        );
        let runtime = runtime_from_manifest(&manifest, dir.path());
        let plugins = Arc::new(std::sync::RwLock::new(runtime));
        let calls = Arc::new(AtomicUsize::new(0));
        let engine = SessionEngine::open(
            dir.path().join("engine.sqlite3"),
            Arc::new(CountingBackend {
                calls: Arc::clone(&calls),
            }),
        )
        .expect("engine");
        let state =
            Arc::new(crate::state::DaemonState::new(engine).with_plugins(Arc::clone(&plugins)));
        let session = state
            .engine
            .start_session(fcode_core::StartSessionRequest {
                cwd: workspace.display().to_string(),
                model: "mock/model-x".to_string(),
                title: Some("hook cancel".to_string()),
                prompt: None,
                options: fcode_core::SessionOptions::default(),
            })
            .await
            .expect("session");

        let state_for_prompt = Arc::clone(&state);
        let prompt = tokio::spawn(async move {
            crate::turns::run_or_accept(
                &state_for_prompt,
                session.summary.id,
                crate::turns::RunPrompt {
                    text: "hello".to_string(),
                    images: Vec::new(),
                    options: PromptOptions::default(),
                },
                false,
                false,
                None,
            )
            .await
        });

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while !started.exists() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "prompt hook did not start"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        assert!(
            state
                .engine
                .cancel_active_turn(session.summary.id)
                .is_some()
        );
        std::fs::write(&release, b"go").expect("release hook");

        let result = tokio::time::timeout(Duration::from_secs(2), prompt)
            .await
            .expect("prompt completed")
            .expect("join")
            .expect("prompt result");
        assert_eq!(result["stop"], json!("cancelled"));
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // The cancelled reservation must persist a durable `turn_cancelled`
        // event, so the TUI transcript note and other live clients behave the
        // same as an engine-owned cancellation.
        let turn_id = result["turnId"]
            .as_str()
            .expect("turn id")
            .parse::<fcode_protocol::TurnId>()
            .expect("uuid");
        let events = state
            .engine
            .events(session.summary.id, 0, 512)
            .expect("journal events");
        assert!(
            events.iter().any(|event| {
                matches!(
                    &event.kind,
                    fcode_protocol::SessionEventKind::TurnCancelled { turn_id: cancelled, .. }
                        if *cancelled == turn_id
                )
            }),
            "cancellation during prompt_sent must journal a TurnCancelled event"
        );
    }

    #[tokio::test]
    async fn client_disconnect_during_prompt_sent_hook_still_runs_the_turn() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let started = workspace.join("started");
        let release = workspace.join("release");
        let script = format!(
            "echo started > {started}; while [ ! -e {release} ]; do sleep 0.05; done",
            started = started.display(),
            release = release.display(),
        );
        let manifest = format!(
            r#"
name = "slow-prompt-hook"
version = "0.1.0"
description = "Slow prompt hook"
capabilities = ["hooks.lifecycle", "process"]

[[hooks]]
name = "on-prompt-sent"
event = "prompt_sent"
action = "observe"
executable = "sh"
args = ["-c", {script:?}]
"#
        );
        let runtime = runtime_from_manifest(&manifest, dir.path());
        let plugins = Arc::new(std::sync::RwLock::new(runtime));
        let calls = Arc::new(AtomicUsize::new(0));
        let engine = SessionEngine::open(
            dir.path().join("engine.sqlite3"),
            Arc::new(CountingBackend {
                calls: Arc::clone(&calls),
            }),
        )
        .expect("engine");
        let state =
            Arc::new(crate::state::DaemonState::new(engine).with_plugins(Arc::clone(&plugins)));
        let session = state
            .engine
            .start_session(fcode_core::StartSessionRequest {
                cwd: workspace.display().to_string(),
                model: "mock/model-x".to_string(),
                title: Some("hook disconnect".to_string()),
                prompt: None,
                options: fcode_core::SessionOptions::default(),
            })
            .await
            .expect("session");
        let session_id = session.summary.id;

        // Drive `run_or_accept` the way an HTTP handler does and drop its
        // future while the hook is still running, exactly like Axum dropping
        // a handler after a client disconnect.
        let state_for_prompt = Arc::clone(&state);
        let prompt = async move {
            crate::turns::run_or_accept(
                &state_for_prompt,
                session_id,
                crate::turns::RunPrompt {
                    text: "hello".to_string(),
                    images: Vec::new(),
                    options: PromptOptions::default(),
                },
                false,
                false,
                None,
            )
            .await
        };
        tokio::pin!(prompt);
        let watch_hook_start = async {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while !started.exists() {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "prompt hook did not start"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::pin!(watch_hook_start);
        tokio::select! {
            result = prompt.as_mut() => panic!("prompt completed before the disconnect: {result:?}"),
            () = watch_hook_start.as_mut() => {}
        }
        // The daemon-owned task still owns the reservation, so the session
        // keeps its active turn instead of completing as `SessionBusy`.
        assert!(
            state.turns.is_running(session_id),
            "the reservation must survive the client disconnect"
        );

        // Release the hook: the admitted prompt must still run and finish.
        std::fs::write(&release, b"go").expect("release hook");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while state.turns.is_running(session_id) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the accepted turn never completed"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "the admitted prompt must reach the model after the client left"
        );

        // The queue gate must not be left paused: a queued prompt drains.
        let position = state.turns.queue_prompt(
            session_id,
            "queued".to_string(),
            Vec::new(),
            PromptOptions::default(),
            state.policies.get(session_id),
            state.permissions.mode(session_id),
            None,
            None,
        );
        assert_eq!(position, 1);
        state.turns.drain_queue(&state, session_id);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while calls.load(Ordering::SeqCst) < 2 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the queue gate stayed wedged after the disconnect"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[cfg(all(test, unix))]
mod unix_tests {
    use super::*;

    use async_trait::async_trait;

    fn ensure_sandbox_helper() {
        assert!(
            fcode_winjob::sandbox_spec::resolve_sandbox_helper().is_some(),
            "sandbox helper (fcode-daemon) must be available for hook tests; build fcode-daemon first"
        );
    }
    use axum::Router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use fcode_core::{
        CoreError, ModelBackend, ModelReply, ModelRequest, ModelStep, SessionEngine,
        ToolDispatcher, ToolInvocation,
    };
    use fcode_protocol::{SessionId, ToolCallId, TurnId};
    use fcode_swarm::{AgentId, AgentRole, EventSink, SwarmAgentRequest, SwarmId};
    use tower::ServiceExt;

    use crate::dispatcher::WorkspaceDispatcher;
    use crate::permission::PermissionMode;
    use crate::swarm_runtime::{SubagentEndHook, dispatch_subagent_end_hooks};

    struct DummyBackend;

    #[async_trait]
    impl ModelBackend for DummyBackend {
        async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
            Ok(ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                attempts: 1,
            })
        }

        async fn step(&self, _request: ModelRequest) -> Result<ModelStep, CoreError> {
            Ok(ModelStep {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                calls: Vec::new(),
                attempts: 1,
            })
        }
    }

    fn runtime_from_manifest(manifest: &str, root: &Path) -> CordisRuntime {
        ensure_sandbox_helper();
        let manifest = fcode_plugin::parse_manifest(manifest).expect("manifest");
        let mut runtime = CordisRuntime::new();
        runtime.register(manifest, root.to_path_buf(), "test", true);
        runtime.start_all().expect("start plugins");
        runtime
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
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    #[tokio::test]
    async fn lifecycle_events_deliver_documented_payloads_and_do_not_escalate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let capture = workspace.join("capture.jsonl");
        let script = format!("cat >> {path}; echo >> {path}", path = capture.display());
        let manifest = format!(
            r#"
name = "hook-probe"
version = "0.1.0"
description = "Lifecycle hook probe"
capabilities = ["hooks.lifecycle", "process"]

[[hooks]]
name = "on-session-start"
event = "session_start"
action = "observe"
executable = "sh"
args = ["-c", {script:?}]

[[hooks]]
name = "on-prompt-sent"
event = "prompt_sent"
action = "observe"
executable = "sh"
args = ["-c", {script:?}]

[[hooks]]
name = "on-file-changed"
event = "file_changed"
action = "annotate"
message = "file hook noted"
executable = "sh"
args = ["-c", {script:?}]

[[hooks]]
name = "on-before-compaction"
event = "before_compaction"
action = "annotate"
message = "checked transcript"
executable = "sh"
args = ["-c", {script:?}]

[[hooks]]
name = "on-after-compaction"
event = "after_compaction"
action = "observe"
executable = "sh"
args = ["-c", {script:?}]

[[hooks]]
name = "on-subagent-end"
event = "subagent_end"
action = "observe"
executable = "sh"
args = ["-c", {script:?}]
"#
        );
        let runtime = runtime_from_manifest(&manifest, dir.path());
        let plugins = Arc::new(RwLock::new(runtime));
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("engine");
        let state = Arc::new(DaemonState::new(engine).with_plugins(Arc::clone(&plugins)));
        let app = crate::http::router(Arc::clone(&state));

        let (status, created) = request_json(
            &app,
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": workspace.display().to_string(),
                "model": "mock/model-x",
                "title": "hook probe",
                "permission": "plan",
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        assert_eq!(
            created["hooks"]["session_start"]["results"][0]["status"],
            json!("ok"),
            "{created}"
        );
        let session_id = created["session"]["id"]
            .as_str()
            .expect("session id")
            .parse::<SessionId>()
            .expect("uuid");
        assert_eq!(state.permissions.mode(session_id), PermissionMode::Plan);

        let (status, prompted) = request_json(
            &app,
            "POST",
            &format!("/api/v1/sessions/{session_id}/prompt"),
            Some(json!({"text": "hello hook"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{prompted}");
        assert_eq!(
            prompted["hooks"]["prompt_sent"]["results"][0]["status"],
            json!("ok"),
            "{prompted}"
        );

        let turn_id = TurnId::new();
        let call_id = ToolCallId::new();
        let dispatcher = WorkspaceDispatcher::new().with_plugins(Arc::clone(&plugins));
        let output = dispatcher
            .dispatch(ToolInvocation {
                session_id,
                cwd: workspace.clone(),
                bound_cwd: None,
                turn_id,
                call_id,
                tool: "write_file".to_string(),
                arguments: json!({"path": "note.txt", "content": "hello"}),
                approved_by_user: false,
            })
            .await
            .expect("write");
        assert!(
            output.contains("[hook:hook-probe/on-file-changed] file hook noted"),
            "{output}"
        );

        let (status, compacted) = request_json(
            &app,
            "POST",
            &format!("/api/v1/sessions/{session_id}/compact"),
            Some(json!({
                "dropped_messages": 2,
                "retained_messages": 5,
                "reason": "manual",
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{compacted}");
        assert_eq!(compacted["compacted"], json!(true));
        let visible = compacted["visible_messages"]
            .as_array()
            .expect("visible messages");
        assert!(
            visible.iter().any(|value| value
                .as_str()
                .is_some_and(|text| text.contains("checked transcript"))),
            "{compacted}"
        );

        let run_id = SwarmId::new();
        let agent_id = AgentId::new();
        let request = SwarmAgentRequest {
            run_id,
            agent_id,
            role: AgentRole::Coder,
            model: "mock/model-x".to_string(),
            cwd: workspace.clone(),
            goal: "probe goal".to_string(),
            prompt: "do it".to_string(),
            context: "ctx".to_string(),
            events: EventSink::new(run_id, 32),
        };
        let worker_session = SessionId::new();
        dispatch_subagent_end_hooks(
            Some(&plugins),
            &request,
            SubagentEndHook {
                session_id: worker_session,
                status: "completed",
                stop: Some("completed"),
                tool_count: 0,
                touched_files: &[],
                text: "ok",
                duration_ms: 12,
            },
        )
        .await;

        let raw = std::fs::read_to_string(&capture).expect("capture");
        let payloads: Vec<Value> = raw
            .lines()
            .map(|line| serde_json::from_str(line).expect("payload json"))
            .collect();
        let events: Vec<&str> = payloads
            .iter()
            .filter_map(|payload| payload["event"].as_str())
            .collect();
        assert_eq!(
            events,
            vec![
                "session_start",
                "prompt_sent",
                "file_changed",
                "before_compaction",
                "after_compaction",
                "subagent_end",
            ]
        );
        let payload = |event: &str| {
            payloads
                .iter()
                .find(|payload| payload["event"] == json!(event))
                .unwrap_or_else(|| panic!("missing {event} payload"))
        };

        let started = payload("session_start");
        assert_eq!(started["session_id"], json!(session_id.to_string()));
        assert!(started["cwd"].as_str().is_some());
        assert_eq!(started["model"], json!("mock/model-x"));
        assert_eq!(started["title"], json!("hook probe"));
        assert_eq!(started["permission"], json!("plan"));
        assert!(started.get("surface").is_some());
        assert!(started.get("environment_id").is_some());
        assert_eq!(started["trust_mcp"], json!(false));
        assert!(started.get("vertical").is_some());

        let prompted = payload("prompt_sent");
        assert_eq!(prompted["session_id"], json!(session_id.to_string()));
        assert_eq!(prompted["model"], json!("mock/model-x"));
        assert_eq!(prompted["title"], json!("hook probe"));
        assert!(prompted["turn_id"].as_str().is_some());
        assert_eq!(prompted["text"], json!("hello hook"));
        assert_eq!(prompted["text_truncated"], json!(false));
        assert_eq!(prompted["image_count"], json!(0));

        let changed = payload("file_changed");
        assert_eq!(changed["session_id"], json!(session_id.to_string()));
        assert_eq!(changed["tool"], json!("write_file"));
        assert_eq!(changed["operation"], json!("written"));
        assert_eq!(changed["path"], json!("note.txt"));
        assert_eq!(changed["turn_id"], json!(turn_id.to_string()));
        assert_eq!(changed["call_id"], json!(call_id.to_string()));
        assert!(changed["cwd"].as_str().is_some());

        for (event, phase) in [
            ("before_compaction", "before"),
            ("after_compaction", "after"),
        ] {
            let compact = payload(event);
            assert_eq!(compact["session_id"], json!(session_id.to_string()));
            assert!(compact["event_count"].as_u64().is_some());
            assert!(compact["last_seq"].as_u64().is_some());
            assert_eq!(compact["dropped_messages"], json!(2));
            assert_eq!(compact["retained_messages"], json!(5));
            assert_eq!(compact["reason"], json!("manual"));
            assert_eq!(compact["phase"], json!(phase));
        }

        let ended = payload("subagent_end");
        assert_eq!(ended["run_id"], json!(run_id.to_string()));
        assert_eq!(ended["agent_id"], json!(agent_id.to_string()));
        assert_eq!(ended["role"], json!("coder"));
        assert_eq!(ended["session_id"], json!(worker_session.to_string()));
        assert!(ended["cwd"].as_str().is_some());
        assert_eq!(ended["model"], json!("mock/model-x"));
        assert_eq!(ended["goal"], json!("probe goal"));
        assert_eq!(ended["status"], json!("completed"));
        assert_eq!(ended["stop"], json!("completed"));
        assert_eq!(ended["tool_count"], json!(0));
        assert!(ended["touched_files"].is_array());
        assert_eq!(ended["text"], json!("ok"));
        assert!(ended["duration_ms"].as_u64().is_some());

        assert_eq!(
            state.permissions.mode(session_id),
            PermissionMode::Plan,
            "lifecycle hooks must not widen session permissions"
        );
    }

    #[tokio::test]
    async fn before_compaction_block_fails_closed_with_a_visible_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let manifest = r#"
name = "hook-blocker"
version = "0.1.0"
description = "Blocks compaction"
capabilities = ["hooks.lifecycle", "process"]

[[hooks]]
name = "guard"
event = "before_compaction"
action = "block"
executable = "sh"
args = ["-c", "echo no-room >&2; exit 1"]
"#;
        let runtime = runtime_from_manifest(manifest, dir.path());
        let plugins = Arc::new(RwLock::new(runtime));
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("engine");
        let state = Arc::new(DaemonState::new(engine).with_plugins(plugins));
        let app = crate::http::router(Arc::clone(&state));
        let (status, created) = request_json(
            &app,
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": workspace.display().to_string(),
                "model": "mock/model-x",
                "permission": "plan",
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let session_id = created["session"]["id"]
            .as_str()
            .expect("session id")
            .parse::<SessionId>()
            .expect("uuid");

        let (status, blocked) = request_json(
            &app,
            "POST",
            &format!("/api/v1/sessions/{session_id}/compact"),
            Some(json!({"dropped_messages": 1, "retained_messages": 2})),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
        assert_eq!(blocked["code"], json!("hook_blocked"));
        let message = blocked["message"].as_str().unwrap_or_default();
        assert!(message.contains("blocked before_compaction"), "{message}");
        assert!(message.contains("no-room"), "{message}");
        let before = &blocked["details"]["hooks"]["before_compaction"];
        assert_eq!(before["blocked"], json!(true));
        assert_eq!(before["results"][0]["status"], json!("failed"));
        assert_eq!(before["results"][0]["blocked"], json!(true));
        assert_eq!(state.permissions.mode(session_id), PermissionMode::Plan);
    }

    #[tokio::test]
    async fn before_compaction_block_exit_zero_allows_compaction() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let manifest = r#"
name = "hook-allow"
version = "0.1.0"
description = "Allows compaction"
capabilities = ["hooks.lifecycle", "process"]

[[hooks]]
name = "guard"
event = "before_compaction"
action = "block"
message = "guard active"
executable = "sh"
args = ["-c", "exit 0"]
"#;
        let runtime = runtime_from_manifest(manifest, dir.path());
        let plugins = Arc::new(RwLock::new(runtime));
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("engine");
        let state = Arc::new(DaemonState::new(engine).with_plugins(plugins));
        let app = crate::http::router(Arc::clone(&state));
        let (status, created) = request_json(
            &app,
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": workspace.display().to_string(),
                "model": "mock/model-x",
                "permission": "plan",
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{created}");
        let session_id = created["session"]["id"]
            .as_str()
            .expect("session id")
            .parse::<SessionId>()
            .expect("uuid");

        let (status, compacted) = request_json(
            &app,
            "POST",
            &format!("/api/v1/sessions/{session_id}/compact"),
            Some(json!({"dropped_messages": 1, "retained_messages": 2})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{compacted}");
        assert_eq!(compacted["compacted"], json!(true));
        let before = &compacted["hooks"]["before_compaction"];
        assert_eq!(before["blocked"], json!(false));
        assert_eq!(before["results"][0]["status"], json!("ok"));
        assert_eq!(before["results"][0]["blocked"], json!(false));
        assert_eq!(before["results"][0]["exit_code"], json!(0));
    }

    #[test]
    fn sandbox_exec_quiet_flag_keeps_startup_diagnostic_out_of_stderr() {
        ensure_sandbox_helper();
        let helper = fcode_winjob::sandbox_spec::resolve_sandbox_helper().expect("helper");
        let dir = tempfile::tempdir().expect("tempdir");
        let run = |quiet: bool| {
            let mut command = std::process::Command::new(&helper);
            command
                .arg("sandbox-exec")
                .arg("--no-network")
                .args(if quiet {
                    ["--quiet"].as_slice()
                } else {
                    [].as_slice()
                })
                .arg(dir.path())
                .arg("--")
                .arg("sh")
                .arg("-c")
                .arg("exit 7");
            command.output().expect("run sandbox helper")
        };

        let loud = run(false);
        assert_eq!(
            loud.status.code(),
            Some(7),
            "the helper passes the exit code"
        );
        let loud_stderr = String::from_utf8_lossy(&loud.stderr);
        assert!(
            loud_stderr.contains("fcode sandbox:"),
            "without --quiet the startup diagnostic stays: {loud_stderr}"
        );

        let quiet = run(true);
        assert_eq!(quiet.status.code(), Some(7));
        let quiet_stderr = String::from_utf8_lossy(&quiet.stderr);
        assert!(
            !quiet_stderr.contains("fcode sandbox:"),
            "--quiet must keep the diagnostic out of the captured stderr: {quiet_stderr}"
        );
    }
}
