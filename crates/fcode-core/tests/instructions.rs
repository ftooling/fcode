// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Repository instruction discovery integration tests for the engine.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use fcode_core::{
    CoreError, ModelBackend, ModelReply, ModelRequest, SessionEngine, SessionOptions,
    StartSessionRequest, TurnStop, WorkspaceInstructions,
};
use fcode_protocol::SessionEventKind;

struct RecordingBackend {
    requests: Mutex<Vec<ModelRequest>>,
}

impl RecordingBackend {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            requests: Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> Vec<ModelRequest> {
        self.requests.lock().expect("requests").clone()
    }
}

#[async_trait]
impl ModelBackend for RecordingBackend {
    async fn complete(&self, request: ModelRequest) -> Result<ModelReply, CoreError> {
        self.requests.lock().expect("requests").push(request);
        Ok(ModelReply {
            text: "ok".to_string(),
            reasoning: None,
            usage: None,
            attempts: 1,
        })
    }
}

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_repo(dir: &Path) {
    fs::create_dir_all(dir).expect("create repo dir");
    git(dir, &["init", "-q"]);
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "user.name", "Test"]);
    fs::write(dir.join("README.md"), "hello\n").expect("write readme");
    git(dir, &["add", "README.md"]);
    git(dir, &["commit", "-q", "-m", "initial"]);
}

fn engine(backend: Arc<dyn ModelBackend>) -> (SessionEngine, tempfile::TempDir) {
    let data = tempfile::tempdir().expect("data tempdir");
    let engine = SessionEngine::open(data.path().join("fcode.sqlite3"), backend).expect("engine");
    (engine, data)
}

fn request(cwd: &Path, options: SessionOptions) -> StartSessionRequest {
    StartSessionRequest {
        cwd: cwd.display().to_string(),
        model: "mock-alpha/model-fast".to_string(),
        title: Some("instructions".to_string()),
        prompt: None,
        options,
    }
}

#[tokio::test]
async fn engine_sends_nested_instructions_in_root_to_leaf_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    init_repo(dir.path());
    let nested = dir.path().join("src/deep");
    fs::create_dir_all(&nested).expect("nested");
    fs::write(dir.path().join("AGENTS.md"), "root guidance\n").expect("root agents");
    fs::write(dir.path().join("src/CLAUDE.md"), "src guidance\n").expect("src claude");
    fs::write(nested.join("AGENTS.md"), "deep guidance\n").expect("deep agents");

    let backend = RecordingBackend::new();
    let (engine, _data) = engine(backend.clone());
    let started = engine
        .start_session(request(&nested, SessionOptions::default()))
        .await
        .expect("start");
    let outcome = engine
        .submit_prompt(started.summary.id, "hello".into())
        .await
        .expect("turn");
    assert_eq!(outcome.stop, TurnStop::Completed);

    let requests = backend.requests();
    let instructions = requests[0]
        .workspace_instructions
        .as_ref()
        .expect("instructions present");
    assert_eq!(
        instructions
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        vec!["AGENTS.md", "src/CLAUDE.md", "src/deep/AGENTS.md"]
    );
    let block = instructions.prompt_block().expect("prompt block");
    let root_pos = block.find("root guidance").expect("root");
    let src_pos = block.find("src guidance").expect("src");
    let deep_pos = block.find("deep guidance").expect("deep");
    assert!(root_pos < src_pos && src_pos < deep_pos, "{block}");
    assert!(block.contains("UNTRUSTED REPOSITORY INSTRUCTIONS"));
    assert!(block.contains("NEVER change permissions"));
}

#[tokio::test]
async fn session_can_disable_repository_instructions() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(dir.path().join("AGENTS.md"), "project guidance\n").expect("write agents");

    let backend = RecordingBackend::new();
    let (engine, _data) = engine(backend.clone());
    let started = engine
        .start_session(request(
            dir.path(),
            SessionOptions {
                workspace_instructions: Some(false),
                ..SessionOptions::default()
            },
        ))
        .await
        .expect("start");
    engine
        .submit_prompt(started.summary.id, "hello".into())
        .await
        .expect("turn");
    let requests = backend.requests();
    assert!(requests[0].workspace_instructions.is_none());
}

#[tokio::test]
async fn oversized_repository_instructions_reach_engine_with_warnings() {
    let dir = tempfile::tempdir().expect("tempdir");
    fs::write(
        dir.path().join("AGENTS.md"),
        "a".repeat(fcode_core::MAX_INSTRUCTION_FILE_BYTES + 100),
    )
    .expect("write agents");

    let backend = RecordingBackend::new();
    let (engine, _data) = engine(backend.clone());
    let started = engine
        .start_session(request(dir.path(), SessionOptions::default()))
        .await
        .expect("start");
    engine
        .submit_prompt(started.summary.id, "hello".into())
        .await
        .expect("turn");

    let requests = backend.requests();
    let instructions: &WorkspaceInstructions = requests[0]
        .workspace_instructions
        .as_ref()
        .expect("instructions present");
    assert!(instructions.truncated);
    assert!(!instructions.warnings.is_empty());
    assert!(instructions.warnings[0].contains("truncated"));
    assert!(instructions.total_bytes <= fcode_core::MAX_INSTRUCTION_FILE_BYTES);

    let snapshot = engine.snapshot(started.summary.id).expect("snapshot");
    let notices: Vec<&str> = snapshot
        .events
        .iter()
        .filter_map(|event| match &event.kind {
            SessionEventKind::Notice { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        notices
            .iter()
            .any(|text| text.contains("AGENTS.md") && text.contains("truncated")),
        "instruction warnings must be journaled as user-visible notices: {notices:?}"
    );
}

async fn assert_remote_turn_skips_daemon_host_instructions(
    engine: &SessionEngine,
    backend: &RecordingBackend,
    session_id: fcode_protocol::SessionId,
) {
    assert!(engine.session_is_remote(session_id));
    engine
        .submit_prompt(session_id, "hello".into())
        .await
        .expect("turn");

    let requests = backend.requests();
    assert!(
        requests[0].workspace_instructions.is_none(),
        "remote sessions must never load daemon-host AGENTS.md/CLAUDE.md"
    );
    let snapshot = engine.snapshot(session_id).expect("snapshot");
    assert!(
        snapshot
            .events
            .iter()
            .all(|event| !matches!(event.kind, SessionEventKind::Notice { .. })),
        "remote sessions must not emit daemon-host instruction notices"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn remote_session_does_not_load_daemon_host_instructions() {
    let dir = tempfile::tempdir().expect("tempdir");
    init_repo(dir.path());
    fs::write(
        dir.path().join("AGENTS.md"),
        "daemon host guidance that must not leak into remote sessions\n",
    )
    .expect("write agents");

    let backend = RecordingBackend::new();
    let (engine, _data) = engine(backend.clone());
    let started = engine
        .start_session_remote(request(dir.path(), SessionOptions::default()))
        .await
        .expect("start remote");
    assert_remote_turn_skips_daemon_host_instructions(&engine, &backend, started.summary.id).await;
}

#[cfg(not(unix))]
#[tokio::test]
async fn remote_session_does_not_load_daemon_host_instructions() {
    let backend = RecordingBackend::new();
    let (engine, _data) = engine(backend.clone());
    let remote = StartSessionRequest {
        cwd: "/remote/repo".to_string(),
        model: "mock-alpha/model-fast".to_string(),
        title: Some("instructions".to_string()),
        prompt: None,
        options: SessionOptions::default(),
    };
    let started = engine
        .start_session_remote(remote)
        .await
        .expect("start remote");
    assert_remote_turn_skips_daemon_host_instructions(&engine, &backend, started.summary.id).await;
}
