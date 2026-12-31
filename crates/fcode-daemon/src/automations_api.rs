// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! HTTP endpoints for planning, persisting, and running scheduled automations.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use fcode_core::StartSessionRequest;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config_raw::ConfigRoots;
use crate::schedule::{self, AutomationDraft, ScheduleError};
use crate::state::DaemonState;

#[derive(Clone)]
struct SchedulePath(PathBuf);

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

fn schedule_error(err: ScheduleError) -> ApiError {
    ApiError::bad_request(err.to_string())
}

fn schedule_path() -> PathBuf {
    schedule::default_schedules_path()
}

/// Build the automations management HTTP router.
pub fn router() -> Router<Arc<DaemonState>> {
    router_with_path(schedule_path())
}

fn router_with_path(path: PathBuf) -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/api/v1/automations", get(list_automations))
        .route("/api/v1/automations/plan", post(plan_automation))
        .route("/api/v1/automations/apply", post(apply_automation))
        .route(
            "/api/v1/automations/{id}",
            get(get_automation)
                .patch(update_automation)
                .delete(delete_automation),
        )
        .route("/api/v1/automations/{id}/run", post(run_automation))
        .layer(Extension(SchedulePath(path)))
}

#[derive(Serialize)]
struct StarterRoutine {
    id: &'static str,
    title: &'static str,
    cadence: &'static str,
    prompt: &'static str,
}

fn starter_suggestions() -> Vec<StarterRoutine> {
    vec![
        StarterRoutine {
            id: "daily_pr_test_review",
            title: "Daily PR & Test Review",
            cadence: "0 9 * * 1-5",
            prompt: "Review open pull requests and recent test runs. Summarize risks, failing checks, and recommended next actions without making changes.",
        },
        StarterRoutine {
            id: "weekly_security_scan",
            title: "Weekly Security Scan",
            cadence: "0 10 * * 1",
            prompt: "Audit the repository for dependency advisories, secret exposure, and unsafe permission changes. Report findings with file references and suggested fixes.",
        },
        StarterRoutine {
            id: "branch_changelog_draft",
            title: "Branch Changelog Draft",
            cadence: "0 17 * * 5",
            prompt: "Draft a concise changelog from commits on the current branch since the last tag. Group by feature, fix, and maintenance.",
        },
        StarterRoutine {
            id: "test_failure_triage",
            title: "Test Failure Triage",
            cadence: "*/30 * * * *",
            prompt: "Inspect recent CI test failures and classify each failure by likely root cause, affected component, and reproduction command.",
        },
    ]
}

fn list_impl(path: &Path) -> Result<Json<Value>, ApiError> {
    let file = schedule::load(path).map_err(schedule_error)?;
    Ok(Json(json!({
        "jobs": file.jobs,
        "suggestions": starter_suggestions(),
    })))
}

#[derive(Deserialize)]
struct PlanRequest {
    description: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    existing_id: Option<String>,
    #[serde(default)]
    spawn_planner_session: bool,
}

#[derive(Deserialize)]
struct ApplyRequest {
    draft: AutomationDraft,
    #[serde(default)]
    existing_id: Option<String>,
}

#[derive(Deserialize, Default)]
struct UpdateRequest {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    cron: Option<String>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    permission_mode: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
}

async fn build_plan_response(
    path: &Path,
    request: PlanRequest,
    state: Option<&DaemonState>,
    plugins_json: &Path,
) -> Result<Json<Value>, ApiError> {
    let PlanRequest {
        description,
        cwd,
        model,
        existing_id,
        spawn_planner_session,
    } = request;

    let cwd = cwd
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            std::env::current_dir()
                .map(|dir| dir.to_string_lossy().into_owned())
                .unwrap_or_else(|_| ".".to_string())
        });
    let model = model
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            fcode_provider::config_store::load_settings()
                .ok()
                .and_then(|s| s.default_model)
                .filter(|m| !m.trim().is_empty())
        })
        .unwrap_or_else(|| {
            fcode_provider::router::route(fcode_provider::ModelRole::Scout)
                .label()
                .to_string()
        });

    let file = schedule::load(path).map_err(schedule_error)?;
    let existing = existing_id
        .as_deref()
        .and_then(|id| file.jobs.iter().find(|job| job.id == id));
    let draft = schedule::synthesize_draft_from_nl(&description, &cwd, &model, existing)
        .map_err(schedule_error)?;

    let mut planner_session_id = None;
    let mut planner_session_error = None;
    if spawn_planner_session {
        if let Some(state) = state {
            let draft_json = serde_json::to_string_pretty(&draft).unwrap_or_default();
            let request = StartSessionRequest {
                cwd: cwd.clone(),
                model: model.clone(),
                title: Some("Automation Planner".to_string()),
                prompt: Some(format!(
                    "Refine this automation draft with the user.\nDescription: {description}\nDraft:\n{draft_json}"
                )),
                options: fcode_core::SessionOptions {
                    workspace_instructions: crate::extensions::default_workspace_instructions(
                        plugins_json,
                    ),
                    ..fcode_core::SessionOptions::default()
                },
            };
            match state.engine.start_session(request).await {
                Ok(started) => planner_session_id = Some(started.summary.id.to_string()),
                Err(error) => planner_session_error = Some(error.to_string()),
            }
        } else {
            planner_session_error = Some("planner session unavailable".to_string());
        }
    }

    Ok(Json(json!({
        "draft": draft,
        "planner_session_id": planner_session_id,
        "planner_session_error": planner_session_error,
        "existing_id": existing_id,
    })))
}

fn apply_impl(path: &Path, request: ApplyRequest) -> Result<Json<Value>, ApiError> {
    let job = schedule::apply_draft(path, request.draft, request.existing_id.as_deref())
        .map_err(schedule_error)?;
    Ok(Json(json!({ "job": job })))
}

fn get_impl(path: &Path, id: &str) -> Result<Json<Value>, ApiError> {
    let file = schedule::load(path).map_err(schedule_error)?;
    let job = file
        .jobs
        .into_iter()
        .find(|job| job.id == id)
        .ok_or_else(|| ApiError::not_found(format!("automation `{id}` was not found")))?;
    Ok(Json(json!({ "job": job })))
}

fn update_impl(path: &Path, id: &str, request: UpdateRequest) -> Result<Json<Value>, ApiError> {
    let job = schedule::update_job(
        path,
        id,
        request.title,
        request.cron,
        request.prompt,
        request.model,
        request.permission_mode,
        request.enabled,
    )
    .map_err(schedule_error)?;
    Ok(Json(json!({ "job": job })))
}

fn delete_impl(path: &Path, id: &str) -> Result<Json<Value>, ApiError> {
    schedule::remove(path, id).map_err(schedule_error)?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

async fn list_automations(
    Extension(SchedulePath(path)): Extension<SchedulePath>,
) -> Result<Json<Value>, ApiError> {
    list_impl(&path)
}

async fn plan_automation(
    State(state): State<Arc<DaemonState>>,
    Extension(SchedulePath(path)): Extension<SchedulePath>,
    roots: Option<Extension<ConfigRoots>>,
    Json(request): Json<PlanRequest>,
) -> Result<Json<Value>, ApiError> {
    let roots = roots.map_or_else(|| state.config_roots().clone(), |Extension(roots)| roots);
    build_plan_response(&path, request, Some(state.as_ref()), &roots.plugins_file).await
}

async fn apply_automation(
    Extension(SchedulePath(path)): Extension<SchedulePath>,
    Json(request): Json<ApplyRequest>,
) -> Result<Json<Value>, ApiError> {
    apply_impl(&path, request)
}

async fn get_automation(
    Extension(SchedulePath(path)): Extension<SchedulePath>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<Value>, ApiError> {
    get_impl(&path, &id)
}

async fn update_automation(
    Extension(SchedulePath(path)): Extension<SchedulePath>,
    UrlPath(id): UrlPath<String>,
    Json(request): Json<UpdateRequest>,
) -> Result<Json<Value>, ApiError> {
    update_impl(&path, &id, request)
}

async fn delete_automation(
    Extension(SchedulePath(path)): Extension<SchedulePath>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<Value>, ApiError> {
    delete_impl(&path, &id)
}

async fn run_automation(
    State(state): State<Arc<DaemonState>>,
    Extension(SchedulePath(path)): Extension<SchedulePath>,
    roots: Option<Extension<ConfigRoots>>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<Value>, ApiError> {
    let roots = roots.map_or_else(|| state.config_roots().clone(), |Extension(roots)| roots);
    let session_id = schedule::run_now_with_plugins(
        state.engine.as_ref(),
        &path,
        &id,
        Some(Arc::clone(&state.permissions)),
        &roots.plugins_file,
    )
    .await
    .map_err(schedule_error)?;
    let job = schedule::load(&path)
        .ok()
        .and_then(|file| file.jobs.into_iter().find(|j| j.id == id));
    Ok(Json(json!({
        "ok": true,
        "session_id": session_id,
        "job": job,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::ScheduledJob;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use tempfile::tempdir;
    use tower::ServiceExt;

    async fn test_plan_automation(
        Extension(SchedulePath(path)): Extension<SchedulePath>,
        Json(request): Json<PlanRequest>,
    ) -> Result<Json<Value>, ApiError> {
        build_plan_response(
            &path,
            request,
            None,
            &crate::extensions::plugins_json_path(),
        )
        .await
    }

    fn test_router(path: PathBuf) -> Router {
        Router::new()
            .route("/api/v1/automations", get(list_automations))
            .route("/api/v1/automations/plan", post(test_plan_automation))
            .route("/api/v1/automations/apply", post(apply_automation))
            .route(
                "/api/v1/automations/{id}",
                get(get_automation)
                    .patch(update_automation)
                    .delete(delete_automation),
            )
            .layer(Extension(SchedulePath(path)))
    }

    fn json_request(method: &str, uri: &str, body: Option<&str>) -> Request<Body> {
        let mut builder = Request::builder().method(method).uri(uri);
        if body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        builder
            .body(
                body.map(|value| Body::from(value.to_owned()))
                    .unwrap_or_else(Body::empty),
            )
            .unwrap()
    }

    async fn json_body(response: Response) -> Value {
        let bytes = to_bytes(response.into_body(), 1_048_576).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn plan_apply_patch_delete_roundtrip() {
        let temp = tempdir().unwrap();
        let path = temp.path().join("schedules.json");
        let app = test_router(path);

        let plan_body = json!({
            "description": "Every weekday at 9am review open pull requests and summarize failing tests",
            "cwd": temp.path().display().to_string(),
            "model": "tk-demo-model"
        })
        .to_string();
        let response = app
            .clone()
            .oneshot(json_request(
                "POST",
                "/api/v1/automations/plan",
                Some(&plan_body),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let planned = json_body(response).await;
        let draft: AutomationDraft = serde_json::from_value(planned["draft"].clone()).unwrap();

        let apply_body = json!({ "draft": draft }).to_string();
        let response = app
            .clone()
            .oneshot(json_request(
                "POST",
                "/api/v1/automations/apply",
                Some(&apply_body),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let applied = json_body(response).await;
        let job: ScheduledJob = serde_json::from_value(applied["job"].clone()).unwrap();
        let id = job.id;

        let patch_body = json!({ "title": "Renamed Automation", "enabled": false }).to_string();
        let response = app
            .clone()
            .oneshot(json_request(
                "PATCH",
                &format!("/api/v1/automations/{id}"),
                Some(&patch_body),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let patched = json_body(response).await;
        assert_eq!(patched["job"]["title"], "Renamed Automation");
        assert_eq!(patched["job"]["enabled"], false);

        let response = app
            .clone()
            .oneshot(json_request(
                "DELETE",
                &format!("/api/v1/automations/{id}"),
                None,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let deleted = json_body(response).await;
        assert_eq!(deleted["ok"], true);
        assert_eq!(deleted["id"], id);

        let response = app
            .clone()
            .oneshot(json_request(
                "GET",
                &format!("/api/v1/automations/{id}"),
                None,
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        let response = app
            .oneshot(json_request("GET", "/api/v1/automations", None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let listed = json_body(response).await;
        assert_eq!(listed["suggestions"].as_array().unwrap().len(), 4);
        assert!(listed["jobs"].as_array().unwrap().is_empty());
    }

    struct PlannerBackend;

    #[async_trait::async_trait]
    impl fcode_core::ModelBackend for PlannerBackend {
        async fn complete(
            &self,
            _request: fcode_core::ModelRequest,
        ) -> Result<fcode_core::ModelReply, fcode_core::CoreError> {
            Ok(fcode_core::ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                attempts: 1,
            })
        }
    }

    #[tokio::test]
    async fn automation_planner_session_instructions_honor_global_disable() {
        let temp = tempdir().expect("tempdir");
        let workspace = temp.path().join("workspace");
        std::fs::create_dir_all(&workspace).expect("workspace");
        let plugins = temp.path().join("plugins.json");
        std::fs::write(
            &plugins,
            json!({"plugins": {"workspace_instructions": false}}).to_string(),
        )
        .expect("plugins");
        let engine = fcode_core::SessionEngine::open(
            temp.path().join("planner.sqlite3"),
            Arc::new(PlannerBackend),
        )
        .expect("engine");
        let state = DaemonState::new(engine);
        let schedule_path = temp.path().join("schedules.json");
        let planned = build_plan_response(
            &schedule_path,
            PlanRequest {
                description: "Every weekday at 9am review open pull requests".to_string(),
                cwd: Some(workspace.display().to_string()),
                model: Some("mock-provider/mock-model-fast".to_string()),
                existing_id: None,
                spawn_planner_session: true,
            },
            Some(&state),
            &plugins,
        )
        .await
        .expect("plan");
        let planner_session_id = planned.0["planner_session_id"]
            .as_str()
            .expect("planner session")
            .parse::<fcode_protocol::SessionId>()
            .expect("session id");
        assert_eq!(
            state
                .engine
                .session_options(planner_session_id)
                .workspace_instructions,
            Some(false)
        );
    }
}
