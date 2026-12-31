// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Focused regressions for issue #69 hardening items.

use std::str::FromStr;
use std::sync::Arc;

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use fcode_core::{
    ApprovalGate, ApprovalPrompt, CoreError, ModelBackend, ModelReply, ModelRequest, SessionEngine,
    StartSessionRequest, ToolDispatcher,
};
use fcode_daemon::active_repo::ActiveRepoRegistry;
use fcode_daemon::checkpoints::CheckpointStore;
use fcode_daemon::permission::{PermissionMode, PermissionRegistry};
use fcode_daemon::{DaemonState, WorkspaceDispatcher, http};
use fcode_protocol::{ApprovalDecision, ApprovalKind, SessionId, ToolCallId, TurnId};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

struct NoopBackend;

#[async_trait]
impl ModelBackend for NoopBackend {
    async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
        Ok(ModelReply {
            text: "ok".to_string(),
            reasoning: None,
            usage: None,
            attempts: 1,
        })
    }
}

struct SwitchingGate {
    active: Arc<ActiveRepoRegistry>,
    switch_to: String,
}

#[async_trait]
impl ApprovalGate for SwitchingGate {
    fn classify(
        &self,
        _session_id: SessionId,
        tool: &str,
        _arguments: &Value,
    ) -> Option<ApprovalPrompt> {
        (tool == "write_file").then(|| ApprovalPrompt {
            kind: ApprovalKind::FileEdit,
            summary: "write file".to_string(),
        })
    }

    async fn request(
        &self,
        session_id: SessionId,
        _approval_id: fcode_protocol::ApprovalId,
        _prompt: &ApprovalPrompt,
    ) -> ApprovalDecision {
        self.active.set(session_id, self.switch_to.clone());
        ApprovalDecision::Approve
    }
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
async fn switching_active_repo_during_approval_does_not_redirect_write() {
    let parent = tempfile::tempdir().expect("parent");
    let repo_a = parent.path().join("repo-a");
    let repo_b = parent.path().join("repo-b");
    std::fs::create_dir_all(&repo_a).expect("repo a");
    std::fs::create_dir_all(&repo_b).expect("repo b");
    std::fs::write(repo_a.join("target.txt"), "baseline a\n").expect("a baseline");
    std::fs::write(repo_b.join("target.txt"), "baseline b\n").expect("b baseline");
    let canonical_a = dunce::canonicalize(&repo_a).expect("canonical a");
    let canonical_b = dunce::canonicalize(&repo_b).expect("canonical b");

    let active = Arc::new(ActiveRepoRegistry::new());
    let dispatcher: Arc<dyn ToolDispatcher> =
        Arc::new(WorkspaceDispatcher::new().with_active_repos(Arc::clone(&active)));
    let gate = Arc::new(SwitchingGate {
        active: Arc::clone(&active),
        switch_to: canonical_b.display().to_string(),
    });
    let engine = SessionEngine::open_with_parts(
        parent.path().join("approval.sqlite3"),
        Arc::new(NoopBackend),
        Some(Arc::clone(&dispatcher)),
        Some(gate),
    )
    .expect("engine");
    let started = engine
        .start_session(StartSessionRequest {
            cwd: parent.path().display().to_string(),
            model: "mock/model".to_string(),
            title: Some("approval binding".to_string()),
            prompt: None,
            options: fcode_core::SessionOptions::default(),
        })
        .await
        .expect("start session");
    let session = started.summary.id;
    active.set(session, canonical_a.display().to_string());

    engine
        .execute_tool(
            session,
            TurnId::new(),
            "read_file".to_string(),
            json!({"path": "target.txt"}),
            Arc::clone(&dispatcher),
        )
        .await
        .expect("approved read");

    engine
        .execute_tool(
            session,
            TurnId::new(),
            "write_file".to_string(),
            json!({"path": "target.txt", "content": "approved\n"}),
            dispatcher,
        )
        .await
        .expect("approved write");

    assert_eq!(
        std::fs::read_to_string(repo_a.join("target.txt")).expect("repo a read"),
        "approved\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo_b.join("target.txt")).expect("repo b read"),
        "baseline b\n"
    );
}

#[tokio::test]
async fn undo_refuses_sibling_repo_mismatch_and_restores_original_repo() {
    let temp = tempfile::tempdir().expect("tempdir");
    let parent = temp.path().join("parent");
    let repo_a = parent.join("repo-a");
    let repo_b = parent.join("repo-b");
    std::fs::create_dir_all(&repo_a).expect("repo a");
    std::fs::create_dir_all(&repo_b).expect("repo b");
    std::fs::write(repo_a.join("target.txt"), "baseline a\n").expect("a baseline");
    std::fs::write(repo_b.join("target.txt"), "baseline b\n").expect("b baseline");
    let canonical_a = dunce::canonicalize(&repo_a).expect("canonical a");
    let canonical_b = dunce::canonicalize(&repo_b).expect("canonical b");

    let checkpoints = Arc::new(CheckpointStore::new(temp.path().join("checkpoints")));
    let permissions = Arc::new(PermissionRegistry::new());
    let active = Arc::new(ActiveRepoRegistry::new());
    let engine = SessionEngine::open(temp.path().join("undo.sqlite3"), Arc::new(NoopBackend))
        .expect("engine");
    let state = Arc::new(
        DaemonState::new(engine)
            .with_checkpoints(Arc::clone(&checkpoints))
            .with_permissions(Arc::clone(&permissions))
            .with_active_repos(Arc::clone(&active)),
    );
    let app = http::router(state);
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": parent.display().to_string(),
                        "model": "mock/model",
                        "title": "undo root",
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create session");
    assert_eq!(created.status(), StatusCode::OK);
    let created = body_json(created).await;
    let session = SessionId::from_str(created["session"]["id"].as_str().expect("session id"))
        .expect("session id");
    permissions.set(session, PermissionMode::AutoEdit);
    active.set(session, canonical_a.display().to_string());

    let turn = TurnId::new();
    let call = ToolCallId::new();
    checkpoints
        .save(
            session,
            turn,
            call,
            &repo_a,
            &repo_a.join("target.txt"),
            true,
            b"baseline a\n",
        )
        .expect("save checkpoint");
    std::fs::write(repo_a.join("target.txt"), "edited a\n").expect("edit a");

    active.set(session, canonical_b.display().to_string());
    let refused = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/undo"))
                .header("content-type", "application/json")
                .body(Body::from(json!({}).to_string()))
                .unwrap(),
        )
        .await
        .expect("undo mismatch");
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let refused = body_json(refused).await;
    assert_eq!(refused["code"], "checkpoint_revert_failed");
    assert_eq!(
        std::fs::read_to_string(repo_a.join("target.txt")).expect("a read"),
        "edited a\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo_b.join("target.txt")).expect("b read"),
        "baseline b\n"
    );

    active.set(session, canonical_a.display().to_string());
    let restored = app
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/undo"))
                .header("content-type", "application/json")
                .body(Body::from(json!({}).to_string()))
                .unwrap(),
        )
        .await
        .expect("undo original");
    assert_eq!(restored.status(), StatusCode::OK);
    assert_eq!(
        std::fs::read_to_string(repo_a.join("target.txt")).expect("a restored"),
        "baseline a\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo_b.join("target.txt")).expect("b unchanged"),
        "baseline b\n"
    );
}

#[tokio::test]
async fn undo_invalidates_read_hashes_for_reverted_creation_and_existing_edit() {
    let temp = tempfile::tempdir().expect("tempdir");
    let workspace = temp.path().join("workspace");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let canonical_workspace = dunce::canonicalize(&workspace).expect("canonical workspace");
    std::fs::write(workspace.join("keep.txt"), "before\n").expect("seed");

    let checkpoints = Arc::new(CheckpointStore::new(temp.path().join("checkpoints")));
    let permissions = Arc::new(PermissionRegistry::new());
    let active = Arc::new(ActiveRepoRegistry::new());
    let read_file_hashes = Arc::new(fcode_daemon::dispatcher::ReadFileHashes::new());
    let dispatcher = Arc::new(
        WorkspaceDispatcher::new()
            .with_checkpoints(Arc::clone(&checkpoints))
            .with_file_hashes(Arc::clone(&read_file_hashes)),
    );
    let engine = SessionEngine::open_with_parts(
        temp.path().join("undo-hashes.sqlite3"),
        Arc::new(NoopBackend),
        Some(dispatcher.clone() as Arc<dyn ToolDispatcher>),
        None,
    )
    .expect("engine");
    let state = Arc::new(
        DaemonState::new(engine)
            .with_checkpoints(Arc::clone(&checkpoints))
            .with_permissions(Arc::clone(&permissions))
            .with_active_repos(Arc::clone(&active))
            .with_read_file_hashes(Arc::clone(&read_file_hashes)),
    );
    let app = http::router(state);
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": workspace.display().to_string(),
                        "model": "mock/model",
                        "title": "undo hashes",
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create session");
    assert_eq!(created.status(), StatusCode::OK);
    let created = body_json(created).await;
    let session = SessionId::from_str(created["session"]["id"].as_str().expect("session id"))
        .expect("session id");
    permissions.set(session, PermissionMode::AutoEdit);
    active.set(session, canonical_workspace.display().to_string());

    // Case 1: create foo.txt with write_file, undo reverts it (existed=false),
    // then write_file foo.txt again succeeds instead of being stranded.
    let turn_create = TurnId::new();
    dispatcher
        .dispatch(fcode_core::ToolInvocation {
            session_id: session,
            cwd: canonical_workspace.clone(),
            bound_cwd: None,
            turn_id: turn_create,
            call_id: ToolCallId::new(),
            tool: "write_file".to_string(),
            arguments: json!({"path": "foo.txt", "content": "hello\n"}),
            approved_by_user: false,
        })
        .await
        .expect("create foo.txt");
    assert_eq!(
        std::fs::read_to_string(workspace.join("foo.txt")).expect("foo"),
        "hello\n"
    );

    let undone = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/undo"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"turn_id": turn_create.to_string()}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("undo create");
    assert_eq!(undone.status(), StatusCode::OK);
    assert!(
        !workspace.join("foo.txt").exists(),
        "undo should remove reverted creation"
    );

    dispatcher
        .dispatch(fcode_core::ToolInvocation {
            session_id: session,
            cwd: canonical_workspace.clone(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: ToolCallId::new(),
            tool: "write_file".to_string(),
            arguments: json!({"path": "foo.txt", "content": "recreated\n"}),
            approved_by_user: false,
        })
        .await
        .expect("write after reverted creation must not be stranded");
    assert_eq!(
        std::fs::read_to_string(workspace.join("foo.txt")).expect("foo recreated"),
        "recreated\n"
    );

    // Case 2: existing file read then edited/written, undo reverts content,
    // and the next write_file follows normal read/unchanged semantics.
    dispatcher
        .dispatch(fcode_core::ToolInvocation {
            session_id: session,
            cwd: canonical_workspace.clone(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: ToolCallId::new(),
            tool: "read_file".to_string(),
            arguments: json!({"path": "keep.txt"}),
            approved_by_user: false,
        })
        .await
        .expect("read keep.txt");
    let turn_edit = TurnId::new();
    dispatcher
        .dispatch(fcode_core::ToolInvocation {
            session_id: session,
            cwd: canonical_workspace.clone(),
            bound_cwd: None,
            turn_id: turn_edit,
            call_id: ToolCallId::new(),
            tool: "write_file".to_string(),
            arguments: json!({"path": "keep.txt", "content": "after\n"}),
            approved_by_user: false,
        })
        .await
        .expect("write keep.txt");
    assert_eq!(
        std::fs::read_to_string(workspace.join("keep.txt")).expect("keep after"),
        "after\n"
    );

    let undone_edit = app
        .clone()
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/undo"))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({"turn_id": turn_edit.to_string()}).to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("undo edit");
    assert_eq!(undone_edit.status(), StatusCode::OK);
    assert_eq!(
        std::fs::read_to_string(workspace.join("keep.txt")).expect("keep reverted"),
        "before\n",
        "undo should restore original content"
    );

    let err = dispatcher
        .dispatch(fcode_core::ToolInvocation {
            session_id: session,
            cwd: canonical_workspace.clone(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: ToolCallId::new(),
            tool: "write_file".to_string(),
            arguments: json!({"path": "keep.txt", "content": "stale\n"}),
            approved_by_user: false,
        })
        .await
        .expect_err("stale hash should be invalidated so normal read-first semantics apply");
    assert!(
        !read_file_hashes.contains(session, &canonical_workspace.join("keep.txt")),
        "undo must invalidate the cached hash for keep.txt"
    );
    assert!(
        err.to_string().contains("this session has not read it yet"),
        "unexpected error: {err}"
    );

    dispatcher
        .dispatch(fcode_core::ToolInvocation {
            session_id: session,
            cwd: canonical_workspace.clone(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: ToolCallId::new(),
            tool: "read_file".to_string(),
            arguments: json!({"path": "keep.txt"}),
            approved_by_user: false,
        })
        .await
        .expect("re-read keep.txt after undo");
    dispatcher
        .dispatch(fcode_core::ToolInvocation {
            session_id: session,
            cwd: canonical_workspace.clone(),
            bound_cwd: None,
            turn_id: TurnId::new(),
            call_id: ToolCallId::new(),
            tool: "write_file".to_string(),
            arguments: json!({"path": "keep.txt", "content": "clean\n"}),
            approved_by_user: false,
        })
        .await
        .expect("write after re-read succeeds");
    assert_eq!(
        std::fs::read_to_string(workspace.join("keep.txt")).expect("keep final"),
        "clean\n"
    );

    let cached_path = canonical_workspace.join("keep.txt");
    assert!(
        read_file_hashes.contains(session, &cached_path),
        "successful write must record the exact written bytes hash"
    );
    let deleted = app
        .oneshot(
            Request::delete(format!("/api/v1/sessions/{session}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("delete session");
    assert_eq!(deleted.status(), StatusCode::OK);
    assert!(
        !read_file_hashes.contains(session, &cached_path),
        "session deletion must evict cached file hashes"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn undo_rejects_symlink_swapped_child_repo_without_touching_outside() {
    let temp = tempfile::tempdir().expect("tempdir");
    let parent = temp.path().join("parent");
    let repo_a = parent.join("repo-a");
    let outside = temp.path().join("outside");
    std::fs::create_dir_all(&repo_a).expect("repo a");
    std::fs::create_dir_all(&outside).expect("outside");
    std::fs::write(repo_a.join("target.txt"), "baseline a\n").expect("a baseline");
    std::fs::write(outside.join("target.txt"), "outside safe\n").expect("outside target");
    let canonical_a = dunce::canonicalize(&repo_a).expect("canonical a");

    let checkpoints = Arc::new(CheckpointStore::new(temp.path().join("checkpoints")));
    let permissions = Arc::new(PermissionRegistry::new());
    let active = Arc::new(ActiveRepoRegistry::new());
    let engine = SessionEngine::open(
        temp.path().join("undo-symlink.sqlite3"),
        Arc::new(NoopBackend),
    )
    .expect("engine");
    let state = Arc::new(
        DaemonState::new(engine)
            .with_checkpoints(Arc::clone(&checkpoints))
            .with_permissions(Arc::clone(&permissions))
            .with_active_repos(Arc::clone(&active)),
    );
    let app = http::router(state);
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": parent.display().to_string(),
                        "model": "mock/model",
                        "title": "undo symlink",
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create session");
    assert_eq!(created.status(), StatusCode::OK);
    let created = body_json(created).await;
    let session = SessionId::from_str(created["session"]["id"].as_str().expect("session id"))
        .expect("session id");
    permissions.set(session, PermissionMode::AutoEdit);
    active.set(session, canonical_a.display().to_string());

    let turn = TurnId::new();
    let call = ToolCallId::new();
    checkpoints
        .save(
            session,
            turn,
            call,
            &repo_a,
            &repo_a.join("target.txt"),
            true,
            b"baseline a\n",
        )
        .expect("save checkpoint");
    std::fs::write(repo_a.join("target.txt"), "edited a\n").expect("edit a");

    std::fs::remove_dir_all(&repo_a).expect("remove repo a");
    std::os::unix::fs::symlink(&outside, &repo_a).expect("swap repo a symlink");

    let refused = app
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/undo"))
                .header("content-type", "application/json")
                .body(Body::from(json!({}).to_string()))
                .unwrap(),
        )
        .await
        .expect("undo symlink swap");
    assert!(
        matches!(
            refused.status(),
            StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN
        ),
        "unexpected status {}",
        refused.status()
    );
    let refused = body_json(refused).await;
    assert_eq!(refused["code"], "checkpoint_revert_failed");
    assert_eq!(
        std::fs::read_to_string(outside.join("target.txt")).expect("outside read"),
        "outside safe\n"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn undo_rejects_sibling_symlink_swapped_child_repo_without_touching_sibling() {
    let temp = tempfile::tempdir().expect("tempdir");
    let parent = temp.path().join("parent");
    let repo_a = parent.join("repo-a");
    let repo_b = parent.join("repo-b");
    std::fs::create_dir_all(&repo_a).expect("repo a");
    std::fs::create_dir_all(&repo_b).expect("repo b");
    std::fs::write(repo_a.join("target.txt"), "baseline a\n").expect("a baseline");
    std::fs::write(repo_b.join("target.txt"), "sibling b safe\n").expect("b baseline");
    let canonical_a = dunce::canonicalize(&repo_a).expect("canonical a");

    let checkpoints = Arc::new(CheckpointStore::new(temp.path().join("checkpoints")));
    let permissions = Arc::new(PermissionRegistry::new());
    let active = Arc::new(ActiveRepoRegistry::new());
    let engine = SessionEngine::open(
        temp.path().join("undo-sibling-symlink.sqlite3"),
        Arc::new(NoopBackend),
    )
    .expect("engine");
    let state = Arc::new(
        DaemonState::new(engine)
            .with_checkpoints(Arc::clone(&checkpoints))
            .with_permissions(Arc::clone(&permissions))
            .with_active_repos(Arc::clone(&active)),
    );
    let app = http::router(state);
    let created = app
        .clone()
        .oneshot(
            Request::post("/api/v1/sessions")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "cwd": parent.display().to_string(),
                        "model": "mock/model",
                        "title": "undo sibling symlink",
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .expect("create session");
    assert_eq!(created.status(), StatusCode::OK);
    let created = body_json(created).await;
    let session = SessionId::from_str(created["session"]["id"].as_str().expect("session id"))
        .expect("session id");
    permissions.set(session, PermissionMode::AutoEdit);
    active.set(session, canonical_a.display().to_string());

    let turn = TurnId::new();
    let call = ToolCallId::new();
    checkpoints
        .save(
            session,
            turn,
            call,
            &repo_a,
            &repo_a.join("target.txt"),
            true,
            b"baseline a\n",
        )
        .expect("save checkpoint");
    std::fs::write(repo_a.join("target.txt"), "edited a\n").expect("edit a");

    // Replace repo-a with a symlink pointing to sibling repo-b inside the same parent.
    std::fs::remove_dir_all(&repo_a).expect("remove repo a");
    std::os::unix::fs::symlink(&repo_b, &repo_a).expect("swap repo a symlink to repo b");

    let refused = app
        .oneshot(
            Request::post(format!("/api/v1/sessions/{session}/undo"))
                .header("content-type", "application/json")
                .body(Body::from(json!({}).to_string()))
                .unwrap(),
        )
        .await
        .expect("undo sibling symlink swap");
    assert!(
        matches!(
            refused.status(),
            StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN
        ),
        "unexpected status {}",
        refused.status()
    );
    let refused = body_json(refused).await;
    assert_eq!(refused["code"], "checkpoint_revert_failed");
    assert_eq!(
        std::fs::read_to_string(repo_b.join("target.txt")).expect("sibling read"),
        "sibling b safe\n"
    );
}
