// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Pre-turn workspace preflight and session baseline integration tests.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use fcode_core::{
    CoreError, DeltaSink, ModelBackend, ModelReply, ModelRequest, SessionEngine,
    StartSessionRequest, TurnStop, WorkspaceBaseline,
};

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
        })
    }

    async fn complete_streaming(
        &self,
        request: ModelRequest,
        _delta: Option<DeltaSink>,
    ) -> Result<ModelReply, CoreError> {
        self.complete(request).await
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

fn request(dir: &Path) -> StartSessionRequest {
    StartSessionRequest {
        cwd: dir.display().to_string(),
        model: "mock-alpha/model-fast".to_string(),
        title: Some("preflight".to_string()),
        prompt: None,
        options: fcode_core::SessionOptions::default(),
    }
}

fn engine(backend: Arc<dyn ModelBackend>) -> (SessionEngine, tempfile::TempDir) {
    let data = tempfile::tempdir().expect("data tempdir");
    let engine = SessionEngine::open(data.path().join("fcode.sqlite3"), backend).expect("engine");
    (engine, data)
}

#[tokio::test]
async fn clean_repo_records_baseline_once_and_exposes_it_to_the_model() {
    let dir = tempfile::tempdir().expect("tempdir");
    init_repo(dir.path());
    let backend = RecordingBackend::new();
    let (engine, _data) = engine(backend.clone());
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let id = started.summary.id;

    let first = engine
        .submit_prompt(id, "first".into())
        .await
        .expect("first turn");
    assert_eq!(first.stop, TurnStop::Completed);
    let baseline = engine.session_baseline(id).expect("baseline");
    assert!(baseline.git);
    assert!(baseline.head.is_some());
    assert!(baseline.dirty_files.is_empty());

    fs::write(dir.path().join("new.txt"), "change\n").expect("write new file");
    let second = engine
        .submit_prompt(id, "second".into())
        .await
        .expect("second turn");
    assert_eq!(second.stop, TurnStop::Completed);
    assert_eq!(engine.session_baseline(id), Some(baseline.clone()));

    let requests = backend.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].workspace_baseline, Some(baseline.clone()));
    assert_eq!(requests[1].workspace_baseline, Some(baseline));
}

#[tokio::test]
async fn dirty_tree_preserves_the_initial_baseline_across_turns() {
    let dir = tempfile::tempdir().expect("tempdir");
    init_repo(dir.path());
    fs::write(dir.path().join("modified.txt"), "dirty\n").expect("write dirty");
    let backend = RecordingBackend::new();
    let (engine, _data) = engine(backend.clone());
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let id = started.summary.id;

    engine
        .submit_prompt(id, "first".into())
        .await
        .expect("first turn");
    let baseline = engine.session_baseline(id).expect("baseline");
    assert_eq!(baseline.dirty_files, vec!["modified.txt".to_string()]);

    fs::write(dir.path().join("later.txt"), "later\n").expect("write later file");
    engine
        .submit_prompt(id, "second".into())
        .await
        .expect("second turn");
    assert_eq!(engine.session_baseline(id), Some(baseline.clone()));
    assert!(
        backend.requests()[1]
            .workspace_baseline
            .as_ref()
            .is_some_and(|recorded| recorded == &baseline)
    );
}

#[tokio::test]
async fn missing_git_directory_fails_the_next_turn_before_inference() {
    let dir = tempfile::tempdir().expect("tempdir");
    init_repo(dir.path());
    let backend = RecordingBackend::new();
    let (engine, _data) = engine(backend.clone());
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let id = started.summary.id;
    engine
        .submit_prompt(id, "first".into())
        .await
        .expect("first turn");

    fs::remove_dir_all(dir.path().join(".git")).expect("remove .git");
    let error = engine
        .submit_prompt(id, "second".into())
        .await
        .expect_err("missing .git must fail fast");
    assert!(matches!(error, CoreError::Workspace(_)), "{error}");
    assert!(error.to_string().contains("git directory"), "{error}");
    assert_eq!(backend.requests().len(), 1);
    assert_eq!(
        engine.snapshot(id).expect("snapshot").summary.status,
        fcode_protocol::SessionStatus::Idle
    );
}

#[tokio::test]
async fn missing_workspace_directory_fails_the_next_turn_before_inference() {
    let dir = tempfile::tempdir().expect("tempdir");
    init_repo(dir.path());
    let backend = RecordingBackend::new();
    let (engine, _data) = engine(backend.clone());
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let id = started.summary.id;
    engine
        .submit_prompt(id, "first".into())
        .await
        .expect("first turn");

    drop(dir);
    let error = engine
        .submit_prompt(id, "second".into())
        .await
        .expect_err("vanished workspace must fail fast");
    assert!(matches!(error, CoreError::Workspace(_)), "{error}");
    assert!(
        error.to_string().contains("missing or inaccessible"),
        "{error}"
    );
    assert_eq!(backend.requests().len(), 1);
}

#[tokio::test]
async fn non_git_tempdir_session_runs_normally() {
    let dir = tempfile::tempdir().expect("tempdir");
    let backend = RecordingBackend::new();
    let (engine, _data) = engine(backend.clone());
    let started = engine
        .start_session(request(dir.path()))
        .await
        .expect("start");
    let id = started.summary.id;

    engine
        .submit_prompt(id, "first".into())
        .await
        .expect("first turn");
    let baseline = engine.session_baseline(id).expect("baseline");
    assert_eq!(baseline, WorkspaceBaseline::default());
    assert_eq!(backend.requests()[0].workspace_baseline, Some(baseline));
    engine
        .submit_prompt(id, "second".into())
        .await
        .expect("second turn");
    assert_eq!(backend.requests().len(), 2);
}

#[tokio::test]
async fn remote_session_skips_local_preflight() {
    let backend = RecordingBackend::new();
    let (engine, _data) = engine(backend.clone());
    let remote = StartSessionRequest {
        cwd: "/nonexistent/remote/workspace".to_string(),
        model: "mock-alpha/model-fast".to_string(),
        title: Some("remote".to_string()),
        prompt: None,
        options: fcode_core::SessionOptions::default(),
    };
    let started = engine
        .start_session_remote(remote)
        .await
        .expect("start remote");
    let id = started.summary.id;
    engine
        .submit_prompt(id, "first".into())
        .await
        .expect("remote turn");
    assert_eq!(engine.session_baseline(id), None);
    assert_eq!(backend.requests()[0].workspace_baseline, None);
}
