// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Issue #119 integration tests: the `skill` tool loads enabled skills and
//! reports malformed files as non-fatal tool errors.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use fcode_core::{
    CoreError, ModelBackend, ModelReply, ModelRequest, ModelRole, ModelStep, ModelToolCall,
    SessionEngine, StartSessionRequest, TurnStop,
};
use fcode_daemon::WorkspaceDispatcher;
use fcode_protocol::{SessionEventKind, TokenUsage};

struct ToolStepBackend {
    steps: Mutex<VecDeque<ModelStep>>,
    requests: Mutex<Vec<ModelRequest>>,
}

#[async_trait]
impl ModelBackend for ToolStepBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Err(CoreError::Backend(
            "step backend must be driven by the engine".into(),
        ))
    }

    async fn step(&self, request: ModelRequest) -> Result<ModelStep, CoreError> {
        self.requests.lock().expect("requests").push(request);
        self.steps
            .lock()
            .expect("steps")
            .pop_front()
            .ok_or_else(|| CoreError::Backend("no scripted step".into()))
    }
}

#[tokio::test]
async fn malformed_skill_file_is_a_non_fatal_tool_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let workspace = dir.path().join("ws");
    let plugins_json = dir.path().join("plugins.json");
    let skill_dir = workspace
        .join(".fcode")
        .join("skills")
        .join("workspace-engine-broken-test119");
    std::fs::create_dir_all(&skill_dir).expect("mkdir");
    std::fs::write(skill_dir.join("SKILL.md"), "---\ndescription: broken\n")
        .expect("write malformed skill");

    let backend = Arc::new(ToolStepBackend {
        steps: Mutex::new(
            vec![
                ModelStep {
                    text: String::new(),
                    reasoning: None,
                    usage: None,
                    calls: vec![ModelToolCall {
                        provider_call_id: "call_skill".to_string(),
                        tool: "skill".to_string(),
                        arguments: serde_json::json!({
                            "name": "workspace-engine-broken-test119"
                        }),
                        thought_signature: None,
                    }],
                    attempts: 1,
                },
                ModelStep {
                    text: "recovered after malformed skill".to_string(),
                    reasoning: None,
                    usage: Some(TokenUsage {
                        input_tokens: 8,
                        output_tokens: 4,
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
    let dispatcher = Arc::new(WorkspaceDispatcher::new().with_plugins_json(plugins_json));
    let engine = SessionEngine::open_with_dispatcher(
        dir.path().join("skills-tool.sqlite3"),
        backend.clone(),
        Some(dispatcher),
    )
    .expect("engine");
    let started = engine
        .start_session(StartSessionRequest {
            cwd: workspace.display().to_string(),
            model: "mock/model".to_string(),
            title: None,
            prompt: None,
            options: fcode_core::SessionOptions::default(),
        })
        .await
        .expect("start");
    let outcome = engine
        .submit_prompt(started.summary.id, "use the skill".to_string())
        .await
        .expect("malformed skill must not fail the turn");
    assert_eq!(outcome.stop, TurnStop::Completed);
    assert_eq!(
        outcome.assistant_text.as_deref(),
        Some("recovered after malformed skill")
    );

    let requests = backend.requests.lock().expect("requests").clone();
    assert_eq!(requests.len(), 2);
    let tool_result = &requests[1].tool_context[1];
    assert_eq!(tool_result.role, ModelRole::Tool);
    assert!(
        tool_result.text.contains("malformed SKILL.md"),
        "unexpected tool result: {}",
        tool_result.text
    );
    assert!(
        tool_result.text.contains("not closed"),
        "unexpected tool result: {}",
        tool_result.text
    );

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    let completed = snapshot
        .events
        .iter()
        .find_map(|event| match &event.kind {
            SessionEventKind::ToolCallCompleted { ok, output, .. } => Some((*ok, output.clone())),
            _ => None,
        })
        .expect("tool completion");
    assert!(!completed.0);
    assert!(
        completed.1.contains("malformed SKILL.md"),
        "{}",
        completed.1
    );
}
