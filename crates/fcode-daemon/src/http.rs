// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Axum JSON API and OpenAPI document for the desktop shell and tests.

use std::str::FromStr;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Query, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use fcode_core::{CoreError, PromptImage, StartSessionRequest};
use fcode_protocol::{ApprovalId, EndReason, SessionId, TurnId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{OpenApi, ToSchema};

use crate::state::DaemonState;

/// Health response.
#[derive(Debug, Serialize, ToSchema)]
pub struct Health {
    /// `ok`.
    pub status: String,
    /// Workspace version.
    pub version: String,
}

/// Create-session request body.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateSessionBody {
    /// Absolute workspace path.
    pub cwd: String,
    /// Provider/model pair.
    pub model: String,
    /// Optional title.
    #[schema(nullable)]
    pub title: Option<String>,
    /// Optional first prompt.
    #[schema(nullable)]
    pub prompt: Option<String>,
    /// Initial permission mode; defaults to `auto-edit` for API clients.
    #[schema(nullable)]
    pub permission: Option<String>,
    /// Identifier of the execution environment (local, WSL, SSH, or a named
    /// remote profile) to bind the session to. Accepted for API compatibility;
    /// environment-scoped session creation lands with the environment registry.
    #[serde(default)]
    #[schema(nullable)]
    pub environment_id: Option<String>,
}

/// One base64-encoded image attached to a prompt.
#[derive(Debug, Deserialize, ToSchema)]
pub struct PromptImageBody {
    /// Display name (file name) of the attachment.
    pub name: String,
    /// MIME type; must be one of `image/png`, `image/jpeg`, `image/webp`,
    /// or `image/gif`.
    pub mime_type: String,
    /// Base64-encoded image bytes, without a data-URL prefix.
    pub data_base64: String,
}

/// Prompt request body.
#[derive(Debug, Deserialize, ToSchema)]
pub struct PromptBody {
    /// Prompt text. May be empty when `images` are attached, in which case
    /// the model receives the image-only inspection prompt.
    pub text: String,
    /// Optional base64 image attachments. Count, MIME type, and per-image
    /// size are validated; invalid attachments return `400 Bad Request`.
    #[serde(default)]
    pub images: Vec<PromptImageBody>,
    /// Optional per-turn override for the agent step budget.
    #[serde(default)]
    #[schema(nullable)]
    pub max_steps: Option<u32>,
}

/// Cancel request body.
#[derive(Debug, Deserialize, ToSchema)]
pub struct CancelBody {
    /// Turn to cancel; omitted means the active turn.
    #[serde(default)]
    #[schema(nullable)]
    pub turn_id: Option<String>,
}

/// Interactive approval resolution body.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ApprovalBody {
    /// Approval id from the journal event.
    pub approval_id: String,
    /// `approve`, `approve_for_session`, or `deny`.
    pub decision: String,
}

/// End request body.
#[derive(Debug, Deserialize, ToSchema, Default)]
pub struct EndBody {
    /// `completed`, `cancelled`, `failed`, or `daemon_shutdown`.
    #[schema(nullable)]
    pub reason: Option<String>,
}

/// Model-switch request body.
#[derive(Debug, Deserialize, ToSchema)]
pub struct ModelBody {
    /// New provider/model route.
    pub model: String,
}

/// Rename request body.
#[derive(Debug, Deserialize, ToSchema)]
pub struct RenameBody {
    /// New human-readable session title (1..=100 characters).
    pub title: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct BranchBody {
    /// Optional title.
    #[serde(default)]
    pub title: Option<String>,
}

/// Permission mode request body.
#[derive(Debug, Deserialize, ToSchema)]
pub struct PermissionBody {
    /// `ask`, `plan`, `auto-edit`, or `swarm-auto`.
    pub mode: String,
}

/// Undo request body. Both selectors are optional: an empty body reverts the
/// newest checkpointed turn.
#[derive(Debug, Deserialize, ToSchema, Default)]
pub struct UndoBody {
    /// Turn to restore.
    #[schema(nullable)]
    pub turn_id: Option<String>,
    /// Single tool call to restore within the turn.
    #[schema(nullable)]
    pub call_id: Option<String>,
}

/// Events query.
#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    /// Return events with seq greater than this.
    pub after_seq: Option<u64>,
    /// Page size.
    pub limit: Option<u32>,
}

/// JSON error.
#[derive(Debug, Serialize, ToSchema)]
pub struct ApiError {
    /// Stable code.
    pub code: String,
    /// Human-readable message.
    pub message: String,
}

type ApiResult<T> = Result<Json<T>, (StatusCode, Json<ApiError>)>;

fn api_error(error: &CoreError) -> (StatusCode, Json<ApiError>) {
    let status = match error {
        CoreError::Store(fcode_memory::MemoryError::SessionNotFound(_))
        | CoreError::SessionNotFound(_) => StatusCode::NOT_FOUND,
        CoreError::Store(fcode_memory::MemoryError::EventConflict(_))
        | CoreError::SessionBusy(_)
        | CoreError::SessionClosed(_)
        | CoreError::DuplicateTurn(_) => StatusCode::CONFLICT,
        CoreError::InvalidRequest(_) | CoreError::Workspace(_) => StatusCode::BAD_REQUEST,
        CoreError::EventTooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
        CoreError::RateLimited(_) => StatusCode::TOO_MANY_REQUESTS,
        CoreError::TimedOut(_) => StatusCode::GATEWAY_TIMEOUT,
        CoreError::Backend(_) => StatusCode::BAD_GATEWAY,
        CoreError::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (
        status,
        Json(ApiError {
            code: format!("{error:?}")
                .split('(')
                .next()
                .unwrap_or("error")
                .to_string(),
            message: error.to_string(),
        }),
    )
}

fn parse_session(value: &str) -> Result<SessionId, (StatusCode, Json<ApiError>)> {
    SessionId::from_str(value).map_err(|error| {
        (
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                code: "invalid_session_id".into(),
                message: error.to_string(),
            }),
        )
    })
}

/// Router for the daemon JSON API.
pub fn router(state: Arc<DaemonState>) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/api/v1/sessions", get(list_sessions).post(create_session))
        .route(
            "/api/v1/sessions/{id}",
            get(snapshot_session).delete(delete_session),
        )
        .route("/api/v1/sessions/{id}/events", get(session_events))
        .route("/api/v1/sessions/{id}/prompt", post(submit_prompt))
        .route("/api/v1/sessions/{id}/cancel", post(cancel_turn))
        .route("/api/v1/sessions/{id}/approvals", post(resolve_approval))
        .route("/api/v1/sessions/{id}/end", post(end_session))
        .route("/api/v1/sessions/{id}/model", post(set_model))
        .route("/api/v1/sessions/{id}/rename", post(rename_session))
        .route("/api/v1/sessions/{id}/branch", post(branch_session))
        .route("/api/v1/sessions/{id}/undo", post(undo))
        .route("/api/v1/sessions/{id}/checkpoints", get(checkpoints))
        .route(
            "/api/v1/sessions/{id}/permission",
            get(permission).post(set_permission),
        )
        .route("/openapi.json", get(openapi))
        .merge(crate::api_extra::router())
        .layer(middleware::from_fn(loopback_guard))
        .with_state(state)
}

/// Reject browser/DNS-rebinding requests that do not target loopback.
async fn loopback_guard(request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get("host")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    // An absent Host is only possible for non-browser clients; it is not a
    // DNS-rebinding vector because a browser always sends the attacker's name.
    if !host.is_empty() && !host_is_loopback(host) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"code": "loopback_only", "message": "fcode daemon accepts loopback hosts only"})),
        )
            .into_response();
    }
    if let Some(origin) = request
        .headers()
        .get("origin")
        .and_then(|value| value.to_str().ok())
        && !origin_is_allowed(origin)
    {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"code": "origin_denied", "message": "non-loopback origin"})),
        )
            .into_response();
    }
    next.run(request).await
}

/// Exact Host parser: only `127.0.0.1`, `localhost`, or `[::1]`, optionally
/// followed by a numeric port. Prefix matches such as `127.0.0.1.evil` fail.
fn host_is_loopback(host: &str) -> bool {
    let (name, port) = if let Some(rest) = host.strip_prefix('[') {
        let Some((address, tail)) = rest.split_once(']') else {
            return false;
        };
        let port = if tail.is_empty() {
            None
        } else {
            let Some(port) = tail.strip_prefix(':') else {
                return false;
            };
            Some(port)
        };
        (address, port)
    } else if let Some((name, port)) = host.rsplit_once(':') {
        (name, Some(port))
    } else {
        (host, None)
    };
    if let Some(port) = port
        && (port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return false;
    }
    matches!(name, "127.0.0.1" | "localhost" | "::1")
}

fn origin_is_allowed(origin: &str) -> bool {
    let Ok(url) = url::Url::parse(origin) else {
        return false;
    };
    let host = url.host_str().unwrap_or_default();
    match url.scheme() {
        "http" => matches!(host, "127.0.0.1" | "localhost" | "::1"),
        "https" => host == "tauri.localhost",
        "tauri" => matches!(host, "localhost" | "tauri.localhost"),
        _ => false,
    }
}

/// OpenAPI document.
#[derive(OpenApi)]
#[openapi(
    info(title = "fcode daemon API", version = env!("CARGO_PKG_VERSION")),
    paths(
        health,
        list_sessions,
        create_session,
        snapshot_session,
        session_events,
        submit_prompt,
        cancel_turn,
        resolve_approval,
        end_session,
        set_model,
        rename_session,
        branch_session,
        undo,
        checkpoints,
        permission,
        set_permission
    ),
    components(schemas(
        Health,
        CreateSessionBody,
        PromptBody,
        PromptImageBody,
        CancelBody,
        ApprovalBody,
        EndBody,
        ModelBody,
        RenameBody,
        BranchBody,
        UndoBody,
        PermissionBody,
        ApiError
    ))
)]
pub struct ApiDoc;

async fn openapi() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

#[utoipa::path(get, path = "/healthz", responses((status = 200, description = "Health")))]
async fn health() -> Json<Health> {
    Json(Health {
        status: "ok".into(),
        version: fcode_protocol::PROTOCOL_VERSION.into(),
    })
}

#[utoipa::path(get, path = "/api/v1/sessions", responses((status = 200, description = "Sessions")))]
async fn list_sessions(State(state): State<Arc<DaemonState>>) -> ApiResult<Value> {
    let sessions = state.engine.list_sessions(200).map_err(|e| api_error(&e))?;
    Ok(Json(json!({ "sessions": sessions })))
}

#[utoipa::path(post, path = "/api/v1/sessions", request_body = CreateSessionBody, responses((status = 200, description = "Started")))]
async fn create_session(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<CreateSessionBody>,
) -> ApiResult<Value> {
    let mode = body
        .permission
        .as_deref()
        .unwrap_or("auto-edit")
        .parse::<crate::permission::PermissionMode>()
        .map_err(|message| {
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    code: "invalid_permission".into(),
                    message,
                }),
            )
        })?;
    let environment_id = body
        .environment_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToOwned::to_owned);
    let cwd_text = body.cwd.trim().to_string();
    let remote_cwd = environment_id.as_deref().is_some_and(|id| id != "local")
        && (cwd_text.starts_with('/') || cwd_text.contains("://"));
    let request = StartSessionRequest {
        cwd: body.cwd,
        model: body.model,
        title: body.title,
        prompt: body.prompt,
    };
    let started = if remote_cwd {
        state.engine.start_session_remote(request).await
    } else {
        state.engine.start_session(request).await
    }
    .map_err(|e| api_error(&e))?;
    state.permissions.set(started.summary.id, mode);
    if let Some(env_id) = environment_id.as_deref() {
        state.environments.bind_session(started.summary.id, env_id);
    }
    let env_key = environment_id.as_deref().unwrap_or("local");
    if let Ok(scope) = crate::dispatcher::workspace_scope(env_key, &started.summary.cwd) {
        state.authorize_workspace(env_key, &scope);
    }
    if crate::posthog::is_egress_allowed_from_env(
        &fcode_provider::config_store::load_settings().unwrap_or_default(),
    ) {
        tokio::spawn(crate::posthog::capture_event(
            "session_created",
            "daemon",
            json!({ "app_mode": "daemon" }),
        ));
    }
    Ok(Json(json!({
        "session": started.summary,
        "turnId": started.turn_id,
    })))
}

#[utoipa::path(get, path = "/api/v1/sessions/{id}", responses((status = 200, description = "Snapshot")))]
async fn snapshot_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let snapshot = state.engine.snapshot(id).map_err(|e| api_error(&e))?;
    Ok(Json(json!(snapshot)))
}

#[utoipa::path(delete, path = "/api/v1/sessions/{id}", responses((status = 200, description = "Deleted")))]
async fn delete_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    state.engine.delete_session(id).map_err(|e| api_error(&e))?;
    state.permissions.clear(id);
    state.read_only.clear(id);
    state.approvals.clear_session(id);
    Ok(Json(json!({ "deleted": true, "id": id })))
}

#[utoipa::path(get, path = "/api/v1/sessions/{id}/events", responses((status = 200, description = "Events")))]
async fn session_events(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Query(query): Query<EventsQuery>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let events = state
        .engine
        .events(id, query.after_seq.unwrap_or(0), query.limit.unwrap_or(100))
        .map_err(|e| api_error(&e))?;
    Ok(Json(json!({ "events": events })))
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/prompt", request_body = PromptBody, responses((status = 200, description = "Turn outcome")))]
async fn submit_prompt(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<PromptBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let images = body
        .images
        .into_iter()
        .map(|image| PromptImage::new(image.name, image.mime_type, image.data_base64))
        .collect::<Vec<_>>();
    // The engine validates attachment count, MIME allowlist, and size caps
    // before the turn is reserved, so invalid images surface as a clean
    // 400 Bad Request through `api_error`.
    let outcome = state
        .engine
        .submit_prompt_with_images_and_limit(
            id,
            TurnId::new(),
            body.text,
            images,
            body.max_steps.map(|value| value as usize),
        )
        .await
        .map_err(|e| api_error(&e))?;
    Ok(Json(json!({
        "turnId": outcome.turn_id,
        "stop": match outcome.stop {
            fcode_core::TurnStop::Completed => "completed",
            fcode_core::TurnStop::Cancelled => "cancelled",
            fcode_core::TurnStop::Paused => "paused",
        },
        "pauseReason": outcome.pause_reason,
        "stepLimit": outcome.step_limit,
        "assistantText": outcome.assistant_text,
    })))
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/cancel", request_body = CancelBody, responses((status = 200, description = "Cancelled")))]
async fn cancel_turn(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<CancelBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    if let Some(turn) = body.turn_id {
        let turn = TurnId::from_str(&turn).map_err(|error| {
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    code: "invalid_turn_id".into(),
                    message: error.to_string(),
                }),
            )
        })?;
        return Ok(Json(
            json!({ "cancelled": state.engine.cancel_turn(id, turn), "turnId": turn }),
        ));
    }
    let turn = state.engine.cancel_active_turn(id);
    Ok(Json(json!({ "cancelled": turn.is_some(), "turnId": turn })))
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/approvals", request_body = ApprovalBody, responses((status = 200, description = "Approval resolved")))]
async fn resolve_approval(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<ApprovalBody>,
) -> ApiResult<Value> {
    let session = parse_session(&id)?;
    let approval = ApprovalId::from_str(&body.approval_id).map_err(|error| {
        (
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                code: "invalid_approval_id".into(),
                message: error.to_string(),
            }),
        )
    })?;
    let decision = crate::approval::parse_decision(&body.decision).map_err(|message| {
        (
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                code: "invalid_decision".into(),
                message,
            }),
        )
    })?;
    state
        .approvals
        .resolve(session, approval, decision)
        .map_err(|message| {
            (
                StatusCode::CONFLICT,
                Json(ApiError {
                    code: "approval_not_pending".into(),
                    message,
                }),
            )
        })?;
    Ok(Json(json!({
        "resolved": true,
        "approvalId": approval,
        "decision": body.decision,
        "pending": state.approvals.pending_count(),
    })))
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/model", request_body = ModelBody, responses((status = 200, description = "Model changed")))]
async fn set_model(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<ModelBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let summary = state
        .engine
        .set_session_model(id, body.model)
        .map_err(|e| api_error(&e))?;
    Ok(Json(json!({ "session": summary })))
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/rename", request_body = RenameBody, responses((status = 200, description = "Renamed")))]
async fn rename_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<RenameBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let summary = state
        .engine
        .rename_session(id, body.title)
        .map_err(|e| api_error(&e))?;
    Ok(Json(json!({ "session": summary })))
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/branch", request_body = BranchBody, responses((status = 200, description = "Branched")))]
async fn branch_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<BranchBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let summary = state
        .engine
        .branch_session(id, body.title)
        .map_err(|e| api_error(&e))?;
    Ok(Json(json!({ "session": summary })))
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/undo", request_body = UndoBody, responses((status = 200, description = "Reverted")))]
async fn undo(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<UndoBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    if matches!(
        state.permissions.mode(id),
        crate::permission::PermissionMode::Plan | crate::permission::PermissionMode::Ask
    ) || state.read_only.is_read_only(id)
    {
        return Err((
            StatusCode::FORBIDDEN,
            Json(ApiError {
                code: "permission_denied".into(),
                message: "undo is denied in a read-only permission mode".into(),
            }),
        ));
    }
    let store = state.checkpoints.as_ref().ok_or_else(|| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ApiError {
                code: "checkpoints_disabled".into(),
                message: "this daemon was started without checkpoint storage".into(),
            }),
        )
    })?;
    let summary = state
        .engine
        .snapshot(id)
        .map_err(|error| api_error(&error))?
        .summary;
    let turn = body
        .turn_id
        .as_deref()
        .map(TurnId::from_str)
        .transpose()
        .map_err(|error| {
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    code: "invalid_turn_id".into(),
                    message: error.to_string(),
                }),
            )
        })?;
    let call = body
        .call_id
        .as_deref()
        .map(fcode_protocol::ToolCallId::from_str)
        .transpose()
        .map_err(|error| {
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    code: "invalid_call_id".into(),
                    message: error.to_string(),
                }),
            )
        })?;
    let reverted = store
        .revert(id, turn, call, std::path::Path::new(&summary.cwd))
        .map_err(|error| {
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    code: "checkpoint_revert_failed".into(),
                    message: error,
                }),
            )
        })?;
    Ok(Json(json!({
        "reverted": reverted,
        "turn_id": turn.map(|turn| turn.to_string()),
    })))
}

#[utoipa::path(get, path = "/api/v1/sessions/{id}/checkpoints", responses((status = 200, description = "Checkpointed turns")))]
async fn checkpoints(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let store = state.checkpoints.as_ref().ok_or_else(|| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ApiError {
                code: "checkpoints_disabled".into(),
                message: "this daemon was started without checkpoint storage".into(),
            }),
        )
    })?;
    Ok(Json(json!({ "turns": store.turns(id) })))
}

#[utoipa::path(get, path = "/api/v1/sessions/{id}/permission", responses((status = 200, description = "Permission mode")))]
async fn permission(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let mode = state.permissions.mode(id);
    Ok(Json(json!({"mode": mode.as_str()})))
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/permission", request_body = PermissionBody, responses((status = 200, description = "Permission updated")))]
async fn set_permission(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<PermissionBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let mode = body
        .mode
        .parse::<crate::permission::PermissionMode>()
        .map_err(|message| {
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    code: "invalid_permission".into(),
                    message,
                }),
            )
        })?;
    state.permissions.set(id, mode);
    Ok(Json(json!({"mode": mode.as_str()})))
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/end", request_body = EndBody, responses((status = 200, description = "Ended")))]
async fn end_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<EndBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let reason = match body.reason.as_deref().unwrap_or("completed") {
        "completed" => EndReason::Completed,
        "cancelled" => EndReason::Cancelled,
        "failed" => EndReason::Failed,
        "daemon_shutdown" => EndReason::DaemonShutdown,
        other => {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    code: "invalid_end_reason".into(),
                    message: format!("unknown end reason `{other}`"),
                }),
            ));
        }
    };
    state
        .engine
        .end_session(id, reason)
        .map_err(|e| api_error(&e))?;
    state.permissions.clear(id);
    state.read_only.clear(id);
    state.approvals.clear_session(id);
    Ok(Json(json!({ "ended": true })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use axum::body::Body;
    use axum::http::Request;
    use fcode_core::{ModelBackend, ModelReply, ModelRequest, ModelStep, SessionEngine};
    use tower::ServiceExt;

    #[test]
    fn prompt_body_defaults_to_no_images_and_parses_attachments() {
        let plain: PromptBody = serde_json::from_value(json!({"text": "hi"})).expect("no images");
        assert!(plain.images.is_empty());

        let with_images: PromptBody = serde_json::from_value(json!({
            "text": "",
            "images": [{
                "name": "shot.png",
                "mime_type": "image/png",
                "data_base64": "aGVsbG8=",
            }],
        }))
        .expect("text is optional once images are attached");
        assert_eq!(with_images.text, "");
        assert_eq!(with_images.images.len(), 1);
        assert_eq!(with_images.images[0].name, "shot.png");
        assert_eq!(with_images.images[0].mime_type, "image/png");
        assert_eq!(with_images.images[0].data_base64, "aGVsbG8=");

        let missing_field: Result<PromptBody, _> = serde_json::from_value(json!({"images": []}));
        assert!(missing_field.is_err(), "text remains a required field");
    }

    #[test]
    fn prompt_images_map_onto_core_attachments() {
        let body: PromptBody = serde_json::from_value(json!({
            "text": "look",
            "images": [{
                "name": "shot.png",
                "mime_type": "image/png",
                "data_base64": "aGVsbG8=",
            }],
        }))
        .expect("valid body");
        let images: Vec<PromptImage> = body
            .images
            .into_iter()
            .map(|image| PromptImage::new(image.name, image.mime_type, image.data_base64))
            .collect();
        assert_eq!(
            images,
            vec![PromptImage::new("shot.png", "image/png", "aGVsbG8=")]
        );
        fcode_core::validate_images(&images).expect("maps to a valid attachment");
    }

    #[test]
    fn create_session_body_environment_id_is_optional() {
        let without: CreateSessionBody =
            serde_json::from_value(json!({"cwd": "/tmp", "model": "vultr/m"})).expect("minimal");
        assert_eq!(without.environment_id, None);
        let with: CreateSessionBody = serde_json::from_value(json!({
            "cwd": "/tmp",
            "model": "vultr/m",
            "environment_id": "wsl-ubuntu",
        }))
        .expect("environment id accepted");
        assert_eq!(with.environment_id.as_deref(), Some("wsl-ubuntu"));
    }

    #[async_trait]
    impl ModelBackend for DummyBackend {
        async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
            Ok(ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
            })
        }

        async fn step(&self, _request: ModelRequest) -> Result<ModelStep, CoreError> {
            Ok(ModelStep {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                calls: Vec::new(),
            })
        }
    }

    struct DummyBackend;

    async fn call_json(app: Router, method: &str, uri: &str, body: Option<Value>) -> Value {
        let mut builder = Request::builder().method(method).uri(uri);
        if body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        let body = body
            .map(|value| Body::from(serde_json::to_vec(&value).expect("body")))
            .unwrap_or_else(Body::empty);
        let response = app
            .oneshot(builder.body(body).expect("request"))
            .await
            .expect("response");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("bytes");
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|error| panic!("invalid JSON ({status}): {error}"))
    }

    /// Full HTTP round trip: PATCH renames the session title, DELETE removes
    /// the session together with its events and search projections.
    #[tokio::test]
    async fn session_rename_and_delete_round_trip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let app = router(Arc::new(DaemonState::new(engine)));

        let created = call_json(
            app.clone(),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": workspace.path().to_string_lossy(),
                "model": "mock-provider/model",
                "title": "Original",
            })),
        )
        .await;
        let id = created["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string();

        let renamed = call_json(
            app.clone(),
            "POST",
            &format!("/api/v1/sessions/{id}/rename"),
            Some(json!({ "title": "Renamed" })),
        )
        .await;
        assert_eq!(renamed["session"]["title"], json!("Renamed"));

        let listed = call_json(app.clone(), "GET", "/api/v1/sessions", None).await;
        assert_eq!(listed["sessions"][0]["title"], json!("Renamed"));

        let deleted = call_json(
            app.clone(),
            "DELETE",
            &format!("/api/v1/sessions/{id}"),
            None,
        )
        .await;
        assert_eq!(deleted["deleted"], json!(true));
        let listed = call_json(app, "GET", "/api/v1/sessions", None).await;
        assert!(listed["sessions"].as_array().expect("sessions").is_empty());
    }

    #[test]
    fn api_error_maps_controlled_stop_conditions_to_clean_statuses() {
        let (status, Json(error)) = api_error(&CoreError::RateLimited("slow down".into()));
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(error.code, "RateLimited");

        let (status, _) = api_error(&CoreError::TimedOut("deadline".into()));
        assert_eq!(status, StatusCode::GATEWAY_TIMEOUT);

        let (status, _) = api_error(&CoreError::Backend("provider unavailable".into()));
        assert_eq!(status, StatusCode::BAD_GATEWAY);

        let (status, _) = api_error(&CoreError::InvalidRequest("bad".into()));
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, _) = api_error(&CoreError::Store(
            fcode_memory::MemoryError::SessionNotFound("missing".into()),
        ));
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = api_error(&CoreError::Store(fcode_memory::MemoryError::EventConflict(
            "seq".into(),
        )));
        assert_eq!(status, StatusCode::CONFLICT);
    }
}
