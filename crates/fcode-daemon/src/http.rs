// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Axum JSON API and OpenAPI document for the desktop shell and tests.

use std::str::FromStr;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use fcode_core::{CoreError, PromptImage, PromptOptions, SessionOptions, StartSessionRequest};
use fcode_mcp::McpServerConfig;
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
    /// Optional single-session worktree isolation (`true`, name, or config).
    #[serde(default)]
    #[schema(value_type = Option<serde_json::Value>)]
    pub worktree: Option<crate::worktree_api::WorktreeSelection>,
    /// Initial permission mode; defaults to `auto-edit` for API clients.
    #[schema(nullable)]
    pub permission: Option<String>,
    /// Identifier of the execution environment (local, WSL, SSH, or a named
    /// remote profile) to bind the session to. Accepted for API compatibility;
    /// environment-scoped session creation lands with the environment registry.
    #[serde(default)]
    #[schema(nullable)]
    pub environment_id: Option<String>,
    /// Optional headless runtime/approval mode: `approval-required`,
    /// `auto-accept-edits`, `auto`, or `full-access`.
    #[serde(default, alias = "approval_policy")]
    #[schema(nullable)]
    pub runtime_mode: Option<String>,
    /// Optional per-session instructions appended to the system prompt.
    #[serde(default)]
    #[schema(nullable)]
    pub system_prompt_append: Option<String>,
    /// Optional vertical workbench pack id or plugin name to activate.
    #[serde(default)]
    #[schema(nullable)]
    pub vertical: Option<String>,
    /// Optional vertical mode id or slash command to activate.
    #[serde(default)]
    #[schema(nullable)]
    pub mode: Option<String>,
    /// Optional per-session agent step budget override (4..=512).
    #[serde(default)]
    #[schema(nullable)]
    pub max_steps: Option<u32>,
    /// Optional per-session output-token cap override.
    #[serde(default)]
    #[schema(nullable)]
    pub max_tokens: Option<u32>,
    /// Optional per-turn estimated USD spend cap.
    #[serde(default)]
    #[schema(nullable)]
    pub max_turn_cost_usd: Option<f64>,
    /// Optional per-session cumulative estimated USD spend cap.
    #[serde(default)]
    #[schema(nullable)]
    pub max_session_cost_usd: Option<f64>,
    /// Ephemeral per-session external MCP servers.
    #[serde(default)]
    #[schema(value_type = Vec<serde_json::Value>)]
    pub mcp_servers: Vec<McpServerConfig>,
    /// Calling surface for anonymous telemetry (`cli`, `tui`, `desktop`, `acp`).
    #[serde(default)]
    #[schema(nullable)]
    pub surface: Option<String>,
    /// Trust host-injected MCP servers for headless auto-approval.
    #[serde(default)]
    #[schema(nullable)]
    pub trust_mcp: Option<bool>,
    /// Return immediately when the inline prompt turn is detached instead of
    /// waiting for completion.
    #[serde(default, rename = "async")]
    #[schema(nullable)]
    pub r#async: Option<bool>,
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
    /// Optional per-turn output-token cap override.
    #[serde(default)]
    #[schema(nullable)]
    pub max_tokens: Option<u32>,
    /// Optional per-turn estimated USD spend cap override.
    #[serde(default)]
    #[schema(nullable)]
    pub max_turn_cost_usd: Option<f64>,
    /// Optional per-session cumulative estimated USD spend cap override.
    #[serde(default)]
    #[schema(nullable)]
    pub max_session_cost_usd: Option<f64>,
    /// Optional per-turn provider/model route (`provider/model#variant`).
    #[serde(default)]
    #[schema(nullable)]
    pub model: Option<String>,
    /// Return immediately with the accepted turn id instead of waiting for the
    /// detached turn outcome.
    #[serde(default, rename = "async")]
    #[schema(nullable)]
    pub r#async: Option<bool>,
    /// Queue the prompt behind the active turn when the session is busy
    /// instead of returning HTTP 409.
    #[serde(default)]
    #[schema(nullable)]
    pub enqueue: Option<bool>,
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
    /// Return the newest events instead of the oldest page after `after_seq`.
    #[serde(default)]
    pub tail: Option<bool>,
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
    /// Whether retrying the same request later can succeed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retryable: bool,
    /// Optional structured details safe for clients.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<serde_json::Value>)]
    pub details: Option<Box<Value>>,
}

type ApiResult<T> = Result<Json<T>, (StatusCode, Json<ApiError>)>;

fn api_error(error: &CoreError) -> (StatusCode, Json<ApiError>) {
    let status = match error {
        CoreError::Store(fcode_memory::MemoryError::SessionNotFound(_))
        | CoreError::SessionNotFound(_) => StatusCode::NOT_FOUND,
        CoreError::Store(fcode_memory::MemoryError::InvalidNote(_)) => StatusCode::BAD_REQUEST,
        CoreError::Store(fcode_memory::MemoryError::EventConflict(_))
        | CoreError::SessionClosed(_)
        | CoreError::DuplicateTurn(_)
        | CoreError::EnvironmentRebindRequired(_) => StatusCode::CONFLICT,
        CoreError::SessionBusy(_) => StatusCode::CONFLICT,
        CoreError::ToolPolicyDenied(_) => StatusCode::FORBIDDEN,
        CoreError::InvalidRequest(_) | CoreError::Workspace(_) => StatusCode::BAD_REQUEST,
        CoreError::EventTooLarge(_) => StatusCode::PAYLOAD_TOO_LARGE,
        CoreError::RateLimited(_) => StatusCode::TOO_MANY_REQUESTS,
        CoreError::TimedOut(_) => StatusCode::GATEWAY_TIMEOUT,
        CoreError::Backend(_) => StatusCode::BAD_GATEWAY,
        CoreError::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    let retryable = matches!(error, CoreError::SessionBusy(_));
    let details = match error {
        CoreError::SessionBusy(session) => {
            Some(Box::new(json!({ "sessionId": session.to_string() })))
        }
        CoreError::EnvironmentRebindRequired(session) => Some(Box::new(json!({
            "session_id": session.to_string(),
            "code": "environment_rebind_required",
        }))),
        CoreError::ToolPolicyDenied(denial) => Some(Box::new(denial.details())),
        _ => None,
    };
    let code = match error {
        CoreError::EnvironmentRebindRequired(_) => "environment_rebind_required".to_string(),
        _ => format!("{error:?}")
            .split('(')
            .next()
            .unwrap_or("error")
            .to_string(),
    };
    (
        status,
        Json(ApiError {
            code,
            message: error.to_string(),
            retryable,
            details,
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
                retryable: false,
                details: None,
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
        .route("/api/v1/sessions/{id}/spend", get(session_spend))
        .route("/api/v1/sessions/{id}/prompt", post(submit_prompt))
        .route("/api/v1/sessions/{id}/turn", get(session_turn_status))
        .route("/api/v1/sessions/{id}/cancel", post(cancel_turn))
        .route("/api/v1/sessions/{id}/approvals", post(resolve_approval))
        .route("/api/v1/sessions/{id}/end", post(end_session))
        .route("/api/v1/sessions/{id}/model", post(set_model))
        .route("/api/v1/sessions/{id}/rename", post(rename_session))
        .route("/api/v1/sessions/{id}/branch", post(branch_session))
        .route("/api/v1/sessions/{id}/handoff", post(handoff_session))
        .route("/api/v1/sessions/{id}/undo", post(undo))
        .route("/api/v1/sessions/{id}/checkpoints", get(checkpoints))
        .route(
            "/api/v1/sessions/{id}/workspace-baseline",
            get(workspace_baseline),
        )
        .route("/api/v1/sessions/{id}/mcp", get(session_mcp))
        .route(
            "/api/v1/sessions/{id}/permission",
            get(permission).post(set_permission),
        )
        .route("/api/v1/daemon/shutdown", post(shutdown_daemon))
        .route("/openapi.json", get(openapi))
        .merge(crate::api_extra::router())
        .layer(middleware::from_fn(loopback_guard))
        .with_state(state)
}

/// Reject browser/DNS-rebinding requests that do not target loopback.
async fn loopback_guard(request: Request, next: Next) -> Response {
    if let Ok(expected) = std::env::var("FCODE_API_TOKEN")
        && !expected.trim().is_empty()
    {
        let provided = request
            .headers()
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .unwrap_or_default();
        let expected = expected.trim();
        let matches = provided.len() == expected.len()
            && provided
                .bytes()
                .zip(expected.bytes())
                .fold(0u8, |acc, (left, right)| acc | (left ^ right))
                == 0;
        if !matches {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"code": "invalid_api_token", "message": "daemon API token required"})),
            )
                .into_response();
        }
    }
    if let Some(site) = request
        .headers()
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        && !matches!(site, "none" | "same-origin" | "same-site")
    {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"code": "cross_site_denied", "message": "cross-site browser request denied"})),
        )
            .into_response();
    }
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
        session_spend,
        submit_prompt,
        session_turn_status,
        cancel_turn,
        resolve_approval,
        end_session,
        set_model,
        rename_session,
        branch_session,
        undo,
        checkpoints,
        workspace_baseline,
        session_mcp,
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

#[derive(Debug, Deserialize, Default)]
struct ShutdownBody {
    #[serde(default)]
    reason: Option<String>,
}

const UPDATER_TOKEN_HEADER: &str = "x-fcode-updater-token";

fn shutdown_requested_by_updater(body: &ShutdownBody) -> bool {
    body.reason
        .as_deref()
        .is_some_and(|reason| reason.trim().eq_ignore_ascii_case("update"))
}

fn tokens_match(expected: &str, provided: &str) -> bool {
    let expected = expected.as_bytes();
    let provided = provided.as_bytes();
    if expected.is_empty() || expected.len() != provided.len() {
        return false;
    }
    expected
        .iter()
        .zip(provided)
        .fold(0u8, |acc, (left, right)| acc | (left ^ right))
        == 0
}

fn updater_shutdown_authorized(state: &DaemonState, headers: &HeaderMap) -> bool {
    let Some(expected) = state.updater_token() else {
        return false;
    };
    let provided = headers
        .get(UPDATER_TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    tokens_match(expected, provided)
}

fn shutdown_is_safe(state: &DaemonState, body: &ShutdownBody) -> bool {
    if shutdown_requested_by_updater(body) {
        return true;
    }
    // Without an explicit updater request, only an idle daemon may stop.
    state
        .engine
        .list_sessions(fcode_protocol::MAX_SESSION_PAGE)
        .map(|sessions| {
            sessions.iter().all(|session| {
                !matches!(
                    session.status,
                    fcode_protocol::SessionStatus::Active
                        | fcode_protocol::SessionStatus::AwaitingApproval
                )
            })
        })
        .unwrap_or(false)
}

async fn shutdown_daemon(
    State(state): State<Arc<DaemonState>>,
    headers: HeaderMap,
    Json(body): Json<ShutdownBody>,
) -> Result<Json<Value>, (StatusCode, Json<ApiError>)> {
    if !updater_shutdown_authorized(&state, &headers) {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(ApiError {
                code: "unauthorized".into(),
                message: "shutdown requires the per-process updater token".into(),
                retryable: false,
                details: None,
            }),
        ));
    }
    if !shutdown_is_safe(&state, &body) {
        return Err((
            StatusCode::CONFLICT,
            Json(ApiError {
                code: "daemon_busy".into(),
                message: "active turns are running; retry when the daemon is idle".into(),
                retryable: false,
                details: None,
            }),
        ));
    }
    let token = state.shutdown_token();
    tokio::spawn(async move {
        // Let the HTTP response flush before the graceful shutdown begins.
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        token.cancel();
    });
    Ok(Json(json!({
        "ok": true,
        "shutting_down": true,
        "reason": body.reason.unwrap_or_else(|| "idle".to_string()),
    })))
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
    let runtime_mode = body
        .runtime_mode
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::parse::<crate::session_policy::RuntimeMode>)
        .transpose()
        .map_err(|message| {
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    code: "invalid_runtime_mode".into(),
                    message,
                    retryable: false,
                    details: None,
                }),
            )
        })?;
    let mode = match runtime_mode {
        Some(runtime) => runtime.permission_mode(),
        None => body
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
                        retryable: false,
                        details: None,
                    }),
                )
            })?,
    };
    let system_prompt_append = body
        .system_prompt_append
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if let Some(append) = &system_prompt_append
        && append.len() > 32 * 1024
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                code: "invalid_system_prompt_append".into(),
                message: "system_prompt_append exceeds 32768 bytes".into(),
                retryable: false,
                details: None,
            }),
        ));
    }
    let session_options = SessionOptions {
        max_steps: body.max_steps.map(|value| value as usize),
        max_tokens: body.max_tokens,
        system_prompt_append: system_prompt_append.clone(),
        max_turn_cost_usd: body.max_turn_cost_usd,
        max_session_cost_usd: body.max_session_cost_usd,
    };
    let headless_trust = body.trust_mcp.unwrap_or_else(|| {
        runtime_mode.is_some_and(crate::session_policy::RuntimeMode::is_non_interactive)
    });
    let static_mcp_configs = crate::mcp_session::load_static_mcp_configs(&state.mcp_config_file);
    if runtime_mode == Some(crate::session_policy::RuntimeMode::ApprovalRequired) {
        let candidates = static_mcp_configs
            .iter()
            .map(|server| (server, false))
            .chain(
                body.mcp_servers
                    .iter()
                    .map(|server| (server, headless_trust)),
            );
        for (server, default_trusted) in candidates {
            if !server.enabled || server.trusted.unwrap_or(default_trusted) {
                continue;
            }
            if server.transport_kind().ok() == Some(fcode_mcp::McpTransportKind::Stdio) {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(ApiError {
                        code: "mcp_trust_required".into(),
                        message: "stdio MCP servers require trust_mcp=true or trusted=true in approval-required runtime mode".into(),
            retryable: false,
            details: None,
        }),
                ));
            }
        }
    }
    let environment_id = body
        .environment_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToOwned::to_owned);
    let cwd_text = body.cwd.trim().to_string();
    let remote_cwd = environment_id.as_deref().is_some_and(|id| id != "local")
        && (cwd_text.starts_with('/') || cwd_text.contains("://"));
    // A CLI-created worktree is forwarded as `--cwd <local path>` without a
    // `worktree` selection, so guard both explicit isolation requests and
    // worktree paths against the effective (session or active) environment.
    let active_environment = state.environments.active();
    // An explicit `environment_id` overrides the active environment, `local`
    // included: session binding below honors the explicit id the same way.
    let effective_environment = environment_id
        .as_deref()
        .unwrap_or(active_environment.as_str());
    let worktree_selected = body
        .worktree
        .as_ref()
        .is_some_and(|selection| selection.enabled);
    let forwarded_worktree_cwd = crate::environments::session_cwd_is_managed_worktree(&cwd_text);
    if (worktree_selected || forwarded_worktree_cwd)
        && effective_environment != crate::environments::DEFAULT_ENVIRONMENT_ID
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                code: "worktree_requires_local".into(),
                message: "worktree isolation requires the local environment".into(),
                retryable: false,
                details: None,
            }),
        ));
    }
    let mut effective_cwd = body.cwd.clone();
    let mut created_worktree = None;
    let mut created_branch_tip = None;
    let mut worktree_manager = None;
    let mut worktree_lock = None;
    if let Some(selection) = body.worktree.as_ref().filter(|selection| selection.enabled) {
        let cwd_path = dunce::canonicalize(body.cwd.trim()).map_err(|error| {
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    code: "invalid_cwd".into(),
                    message: format!("cannot resolve workspace `{}`: {error}", body.cwd),
                    retryable: false,
                    details: None,
                }),
            )
        })?;
        let manager = fcode_tools::WorktreeManager::open(&cwd_path)
            .map_err(|error| crate::worktree_api::tools_error(&error))?;
        let lock = state
            .workspace_locks
            .acquire(SessionId::new(), manager.root())
            .await
            .map_err(|error| crate::worktree_api::lock_error(&error))?;
        let name = selection
            .name
            .clone()
            .unwrap_or_else(crate::worktree_api::auto_worktree_name);
        let base = selection.base.as_deref().unwrap_or("HEAD");
        let worktree = manager
            .create(&name, base)
            .map_err(|error| crate::worktree_api::tools_error(&error))?;
        effective_cwd = worktree.path.display().to_string();
        created_branch_tip = manager.branch_tip(&worktree.branch).ok();
        created_worktree = Some(worktree);
        worktree_manager = Some(manager);
        worktree_lock = Some(lock);
    }
    let request = StartSessionRequest {
        cwd: effective_cwd,
        model: body.model,
        title: body.title,
        prompt: None,
        options: session_options.clone(),
    };
    let started = match if remote_cwd {
        state.engine.start_session_remote(request).await
    } else {
        state.engine.start_session(request).await
    } {
        Ok(started) => started,
        Err(error) => {
            if let Err(cleanup_error) = crate::worktree_api::cleanup_created(
                worktree_manager.as_ref(),
                created_worktree.as_ref(),
                created_branch_tip.as_deref(),
            ) {
                tracing::warn!(%cleanup_error, "worktree rollback failed");
            }
            return Err(api_error(&error));
        }
    };
    drop(worktree_lock);
    let session_id = started.summary.id;
    state.permissions.set(session_id, mode);
    let surface = crate::session_policy::normalize_surface(body.surface.as_deref());
    state.policies.set(
        session_id,
        crate::session_policy::SessionPolicy {
            runtime_mode,
            surface: surface.to_string(),
            trust_mcp: headless_trust,
        },
    );
    state
        .verticals
        .set_base(session_id, system_prompt_append.clone());
    let session_local_only = worktree_selected
        || forwarded_worktree_cwd
        || crate::environments::session_cwd_is_managed_worktree(&started.summary.cwd);
    if session_local_only {
        // Worktree isolation is local-only and the worktree exists solely on
        // this filesystem: constrain the session to local so switching the
        // active environment, rebinding, or restarting cannot move it onto a
        // remote host.
        state.environments.restrict_local(session_id);
    } else if let Some(env_id) = environment_id.as_deref() {
        state.environments.bind_session(session_id, env_id);
    }
    let env_key = environment_id.as_deref().unwrap_or("local");
    if let Ok(scope) = crate::dispatcher::workspace_scope(env_key, &started.summary.cwd) {
        state.authorize_workspace(env_key, &scope);
    }

    // Connect static mcp.json servers (best effort) and ephemeral host-injected
    // servers (fail fast) before the first prompt so model tools are available.
    if !static_mcp_configs.is_empty()
        && let Err(error) = state
            .mcp
            .connect_servers(session_id, &static_mcp_configs, false, false)
            .await
    {
        tracing::warn!(%error, "static MCP server connection failed");
    }
    if !body.mcp_servers.is_empty()
        && let Err(error) = state
            .mcp
            .connect_servers(session_id, &body.mcp_servers, headless_trust, true)
            .await
    {
        let _ = state.engine.delete_session(session_id);
        state.permissions.clear(session_id);
        state.policies.clear(session_id);
        state.mcp.disconnect_session(session_id).await;
        if let Err(cleanup_error) = crate::worktree_api::cleanup_created(
            worktree_manager.as_ref(),
            created_worktree.as_ref(),
            created_branch_tip.as_deref(),
        ) {
            tracing::warn!(%cleanup_error, "worktree rollback failed");
        }
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                code: "mcp_connect_failed".into(),
                message: error,
                retryable: false,
                details: None,
            }),
        ));
    }

    let mut vertical_activation = None;
    if let Some(activation) = crate::verticals::create_activation(body.vertical, body.mode) {
        match crate::verticals::activate_vertical_for_session(&state, session_id, activation).await
        {
            Ok(value) => vertical_activation = Some(value),
            Err(error) => {
                let _ = state.engine.delete_session(session_id);
                state.permissions.clear(session_id);
                state.policies.clear(session_id);
                state.verticals.remove(session_id);
                state.mcp.disconnect_session(session_id).await;
                if let Err(cleanup_error) = crate::worktree_api::cleanup_created(
                    worktree_manager.as_ref(),
                    created_worktree.as_ref(),
                    created_branch_tip.as_deref(),
                ) {
                    tracing::warn!(%cleanup_error, "worktree rollback failed");
                }
                return Err((
                    error.status,
                    Json(ApiError {
                        code: error.code.to_string(),
                        message: error.message,
                        retryable: false,
                        details: None,
                    }),
                ));
            }
        }
    }
    let turn_id = if let Some(prompt) = body.prompt {
        let result = match crate::turns::run_or_accept(
            &state,
            session_id,
            prompt,
            Vec::new(),
            PromptOptions {
                max_steps: body.max_steps.map(|value| value as usize),
                max_tokens: body.max_tokens,
                model: None,
                max_turn_cost_usd: body.max_turn_cost_usd,
                max_session_cost_usd: body.max_session_cost_usd,
            },
            body.r#async.unwrap_or(false),
            false,
        )
        .await
        {
            Ok(result) => result,
            Err(error) => {
                let (status, Json(mut body)) = api_error(&error);
                let mut details = serde_json::Map::new();
                details.insert("sessionId".to_string(), json!(session_id.to_string()));
                if let Some(worktree) = &created_worktree {
                    details.insert(
                        "worktree".to_string(),
                        json!({
                            "name": worktree.name,
                            "branch": worktree.branch,
                            "path": worktree.path,
                        }),
                    );
                    body.message = format!(
                        "{} (session {session_id}, worktree {})",
                        body.message, worktree.name
                    );
                } else {
                    body.message = format!("{} (session {session_id})", body.message);
                }
                body.details = Some(Box::new(Value::Object(details)));
                return Err((status, Json(body)));
            }
        };
        result["turnId"]
            .as_str()
            .and_then(|value| TurnId::from_str(value).ok())
    } else {
        None
    };
    let summary = state
        .engine
        .snapshot(session_id)
        .map(|snapshot| snapshot.summary)
        .unwrap_or(started.summary);
    if crate::posthog::is_egress_allowed_from_env(
        &fcode_provider::config_store::load_settings().unwrap_or_default(),
    ) {
        tokio::spawn(crate::posthog::capture_event(
            "session_created",
            surface,
            json!({ "app_mode": "daemon", "surface": surface }),
        ));
    }
    Ok(Json(json!({
        "session": summary,
        "turnId": turn_id,
        "mcp": state.mcp.session_view(session_id),
        "vertical": vertical_activation,
        "worktree": created_worktree
            .as_ref()
            .map(crate::worktree_api::worktree_json),
    })))
}

#[utoipa::path(get, path = "/api/v1/sessions/{id}", responses((status = 200, description = "Snapshot")))]
async fn snapshot_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let snapshot = state.engine.snapshot(id).map_err(|e| api_error(&e))?;
    let baseline = state.engine.session_baseline(id);
    Ok(Json(json!({
        "summary": snapshot.summary,
        "events": snapshot.events,
        "workspace_baseline": baseline,
    })))
}

#[utoipa::path(get, path = "/api/v1/sessions/{id}/workspace-baseline", responses((status = 200, description = "Session workspace baseline")))]
async fn workspace_baseline(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    state
        .engine
        .snapshot(id)
        .map_err(|error| api_error(&error))?;
    Ok(Json(
        json!({ "baseline": state.engine.session_baseline(id) }),
    ))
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
    state.read_file_hashes.clear_session(id);
    state.approvals.clear_session(id);
    state.policies.clear(id);
    state.active_repos.clear(id);
    state.turns.clear_queue(id);
    state.verticals.remove(id);
    state.mcp.disconnect_session(id).await;
    Ok(Json(json!({ "deleted": true, "id": id })))
}

#[utoipa::path(get, path = "/api/v1/sessions/{id}/events", responses((status = 200, description = "Events")))]
async fn session_events(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Query(query): Query<EventsQuery>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let limit = query.limit.unwrap_or(100);
    let events = if query.tail.unwrap_or(false) {
        state.engine.recent_events(id, limit)
    } else {
        state.engine.events(id, query.after_seq.unwrap_or(0), limit)
    }
    .map_err(|e| api_error(&e))?;
    Ok(Json(json!({ "events": events })))
}

#[utoipa::path(get, path = "/api/v1/sessions/{id}/spend", responses((status = 200, description = "Session spend")))]
async fn session_spend(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let spend = state.engine.session_spend(id).map_err(|e| api_error(&e))?;
    Ok(Json(json!({
        "session_id": id,
        "input_tokens": spend.input_tokens,
        "output_tokens": spend.output_tokens,
        "cached_input_tokens": spend.cached_input_tokens,
        "estimated_cost_usd": spend.estimated_cost_usd,
    })))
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
    let value = crate::turns::run_or_accept(
        &state,
        id,
        body.text,
        images,
        PromptOptions {
            max_steps: body.max_steps.map(|value| value as usize),
            max_tokens: body.max_tokens,
            model: body.model,
            max_turn_cost_usd: body.max_turn_cost_usd,
            max_session_cost_usd: body.max_session_cost_usd,
        },
        body.r#async.unwrap_or(false),
        body.enqueue.unwrap_or(false),
    )
    .await
    .map_err(|error| api_error(&error))?;
    Ok(Json(value))
}

#[utoipa::path(get, path = "/api/v1/sessions/{id}/turn", responses((status = 200, description = "Turn status")))]
async fn session_turn_status(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Query(query): Query<TurnStatusQuery>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    state
        .engine
        .snapshot(id)
        .map_err(|error| api_error(&error))?;
    let active = crate::turns::active_json(&state.turns, id);
    let completed = query
        .turn_id
        .as_deref()
        .and_then(|value| TurnId::from_str(value).ok())
        .and_then(|turn_id| state.turns.completed(id, turn_id));
    let completed_json = completed.map(|completion| match completion {
        Ok(outcome) => json!({
            "status": "completed",
            "outcome": crate::turns::outcome_json(&outcome),
        }),
        Err(error) => {
            let (status, Json(body)) = api_error(error.as_ref());
            json!({
                "status": "failed",
                "code": body.code,
                "error": body.message,
                "httpStatus": status.as_u16(),
            })
        }
    });
    Ok(Json(json!({
        "sessionId": id,
        "active": active,
        "completed": completed_json,
    })))
}

#[derive(Debug, Deserialize)]
pub struct TurnStatusQuery {
    #[serde(default)]
    pub turn_id: Option<String>,
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/cancel", request_body = CancelBody, responses((status = 200, description = "Cancelled")))]
async fn cancel_turn(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<CancelBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    // Cancellation deliberately leaves any queued prompts paused: the cancelled
    // turn finishes as Cancelled and the finish guard does not auto-drain.
    if let Some(turn) = body.turn_id {
        let turn = TurnId::from_str(&turn).map_err(|error| {
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    code: "invalid_turn_id".into(),
                    message: error.to_string(),
                    retryable: false,
                    details: None,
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
                retryable: false,
                details: None,
            }),
        )
    })?;
    let decision = crate::approval::parse_decision(&body.decision).map_err(|message| {
        (
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                code: "invalid_decision".into(),
                message,
                retryable: false,
                details: None,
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
                    retryable: false,
                    details: None,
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
    let (parent_env_id, is_remote, parent_local_only) = {
        let _bind_guard = state.environments.lock_bind_sync();
        let parent_local_only = state.session_is_local_only(id);
        let parent_env_id = if parent_local_only {
            crate::environments::DEFAULT_ENVIRONMENT_ID.to_string()
        } else {
            state.environments.for_session(id)
        };
        if !parent_local_only
            && state.engine.session_is_remote(id)
            && state.environments.explicit_for_session(id).is_none()
        {
            return Err((
                StatusCode::CONFLICT,
                Json(ApiError {
                    code: "environment_rebind_required".into(),
                    message: "parent session has a remote workspace marker but no environment binding after restart; rebind the session environment before branching".into(),
                    retryable: false,
                    details: None,
                }),
            ));
        }
        let is_remote = parent_env_id != crate::environments::DEFAULT_ENVIRONMENT_ID;
        (parent_env_id, is_remote, parent_local_only)
    };
    let summary = state
        .engine
        .branch_session(id, body.title, is_remote)
        .map_err(|e| api_error(&e))?;
    {
        let _bind_guard = state.environments.lock_bind_sync();
        // A concurrent rebind may have happened after creation; preserve it.
        if state
            .environments
            .explicit_for_session(summary.id)
            .is_none()
        {
            if parent_local_only {
                state.environments.restrict_local(summary.id);
            } else {
                state.environments.bind_session(summary.id, &parent_env_id);
            }
        }
        let effective_env = state.environments.for_session(summary.id);
        let want_remote = effective_env != crate::environments::DEFAULT_ENVIRONMENT_ID;
        state
            .engine
            .set_remote_workspace(summary.id, want_remote)
            .map_err(|e| api_error(&e))?;
    }
    Ok(Json(json!({ "session": summary })))
}

/// Request body for creating a clean handoff child session (#62).
#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct HandoffBody {
    /// Optional title for the new child session.
    #[serde(default)]
    #[schema(nullable)]
    pub title: Option<String>,
    /// Optional operator-edited handoff summary overriding auto-extraction.
    #[serde(default)]
    #[schema(nullable)]
    pub summary_override: Option<String>,
    /// Optional model override for the child session.
    #[serde(default)]
    #[schema(nullable)]
    pub model: Option<String>,
}

fn normalize_handoff_cwd_for_environment(env_id: &str, cwd: &str) -> String {
    let trimmed = cwd.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Preserve already-normal remote POSIX paths; only translate Windows/URI forms.
    let looks_windows_drive = {
        let bytes = trimmed.as_bytes();
        bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
    };
    let looks_windows_unc = trimmed.starts_with("\\");
    let lower = trimmed.to_ascii_lowercase();
    let looks_wsl_uri = lower.starts_with("wsl://") || lower.starts_with("wsl:");
    let looks_ssh_uri = lower.starts_with("ssh://") || lower.starts_with("ssh:");
    if looks_windows_drive || looks_windows_unc || looks_wsl_uri || looks_ssh_uri {
        return crate::environments::normalize_remote_posix_path(env_id, trimmed);
    }
    if trimmed.starts_with('/') {
        return crate::environments::normalize_remote_posix_path(env_id, trimmed);
    }
    crate::environments::normalize_remote_posix_path(env_id, trimmed)
}

fn build_handoff_summary(snapshot: &fcode_protocol::SessionSnapshot) -> String {
    let mut user_goals = Vec::new();
    let mut touched_paths = std::collections::BTreeSet::new();
    for event in &snapshot.events {
        match &event.kind {
            fcode_protocol::SessionEventKind::UserMessage { text, .. } => {
                let snippet: String = text.trim().chars().take(160).collect();
                if !snippet.is_empty() {
                    user_goals.push(snippet);
                }
            }
            fcode_protocol::SessionEventKind::ToolCallRequested { arguments, .. } => {
                if let Some(path) = arguments.get("path").and_then(Value::as_str) {
                    touched_paths.insert(path.to_string());
                }
            }
            _ => {}
        }
    }
    let recent_goals = user_goals.into_iter().rev().take(5).collect::<Vec<_>>();
    let mut lines = vec![
        format!(
            "Handoff from session `{}` ({})",
            snapshot.summary.id, snapshot.summary.title
        ),
        format!("Workspace: `{}`", snapshot.summary.cwd),
        format!("Model: `{}`", snapshot.summary.model),
    ];
    if !recent_goals.is_empty() {
        lines.push("Recent goals:".to_string());
        for goal in recent_goals.into_iter().rev() {
            lines.push(format!("- {goal}"));
        }
    }
    if !touched_paths.is_empty() {
        lines.push("Touched paths:".to_string());
        for path in touched_paths.into_iter().take(20) {
            lines.push(format!("- `{path}`"));
        }
    }
    lines.push("Parent session SQLite journal remains intact and unmodified.".to_string());
    lines.join("\n")
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/handoff", request_body = HandoffBody, responses((status = 200, description = "Handoff child session created")))]
async fn handoff_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<HandoffBody>,
) -> ApiResult<Value> {
    let parent_id = parse_session(&id)?;
    let snapshot = state
        .engine
        .snapshot(parent_id)
        .map_err(|error| api_error(&error))?;
    let summary = body
        .summary_override
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| build_handoff_summary(&snapshot));
    let child_title = body
        .title
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("handoff: {}", snapshot.summary.title));
    let model = body
        .model
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| snapshot.summary.model.clone());
    let base_options = state.engine.session_options(parent_id);
    let append = match base_options.system_prompt_append {
        Some(existing) if !existing.trim().is_empty() => format!("{existing}\n\n{summary}"),
        _ => summary.clone(),
    };
    let (parent_env_id, is_remote, parent_local_only) = {
        let _bind_guard = state.environments.lock_bind_sync();
        let parent_local_only = state.session_is_local_only(parent_id);
        let parent_env_id = if parent_local_only {
            crate::environments::DEFAULT_ENVIRONMENT_ID.to_string()
        } else {
            state.environments.for_session(parent_id)
        };
        if !parent_local_only
            && state.engine.session_is_remote(parent_id)
            && state.environments.explicit_for_session(parent_id).is_none()
        {
            return Err((
                StatusCode::CONFLICT,
                Json(ApiError {
                    code: "environment_rebind_required".into(),
                    message: "parent session has a remote workspace marker but no environment binding after restart; rebind the session environment before handoff".into(),
                    retryable: false,
                    details: None,
                }),
            ));
        }
        let is_remote = parent_env_id != crate::environments::DEFAULT_ENVIRONMENT_ID;
        (parent_env_id, is_remote, parent_local_only)
    };
    let inherited_cwd = if is_remote {
        normalize_handoff_cwd_for_environment(&parent_env_id, &snapshot.summary.cwd)
    } else {
        snapshot.summary.cwd.clone()
    };
    let request = StartSessionRequest {
        cwd: inherited_cwd,
        model,
        title: Some(child_title),
        prompt: None,
        options: SessionOptions {
            system_prompt_append: Some(append),
            ..base_options
        },
    };
    let started = if is_remote {
        state.engine.start_session_remote(request).await
    } else {
        state.engine.start_session(request).await
    }
    .map_err(|error| api_error(&error))?;
    let child_id = started.summary.id;
    let mode = state.permissions.mode(parent_id);
    state.permissions.set(child_id, mode);
    let policy = state.policies.get(parent_id);
    state.policies.set(child_id, policy);
    {
        let _bind_guard = state.environments.lock_bind_sync();
        // A concurrent rebind may have happened after creation; preserve it.
        if state.environments.explicit_for_session(child_id).is_none() {
            if parent_local_only {
                state.environments.restrict_local(child_id);
            } else {
                state.environments.bind_session(child_id, &parent_env_id);
            }
        }
        let effective_env = state.environments.for_session(child_id);
        let want_remote = effective_env != crate::environments::DEFAULT_ENVIRONMENT_ID;
        state
            .engine
            .set_remote_workspace(child_id, want_remote)
            .map_err(|error| api_error(&error))?;
    }
    let effective_env = state.environments.for_session(child_id);
    let remote_workspace = effective_env != crate::environments::DEFAULT_ENVIRONMENT_ID;
    Ok(Json(json!({
        "parent_session_id": parent_id,
        "session": started.summary,
        "handoff_summary": summary,
        "remote_workspace": remote_workspace,
    })))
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
                retryable: false,
                details: None,
            }),
        ));
    }
    let store = state.checkpoints.as_ref().ok_or_else(|| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ApiError {
                code: "checkpoints_disabled".into(),
                message: "this daemon was started without checkpoint storage".into(),
                retryable: false,
                details: None,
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
                    retryable: false,
                    details: None,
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
                    retryable: false,
                    details: None,
                }),
            )
        })?;
    let active_cwd = state
        .active_repos
        .get(id)
        .unwrap_or_else(|| summary.cwd.clone());
    // Re-validate the bound active repo against the canonical session
    // workspace before revert so a symlink swap cannot redirect `/undo` to an
    // outside directory.
    let validated_cwd = crate::checkpoints::canonicalize_workspace_selection(
        std::path::Path::new(&summary.cwd),
        std::path::Path::new(&active_cwd),
    )
    .map_err(|error| {
        (
            StatusCode::BAD_REQUEST,
            Json(ApiError {
                code: "checkpoint_revert_failed".into(),
                message: error,
                retryable: false,
                details: None,
            }),
        )
    })?;
    let reverted = store
        .revert(id, turn, call, &validated_cwd)
        .map_err(|error| {
            // `revert` can restore earlier files before failing on a later
            // one; drop the whole session's hashes so partially reverted files
            // never keep a stale write baseline.
            state.read_file_hashes.clear_session(id);
            (
                StatusCode::BAD_REQUEST,
                Json(ApiError {
                    code: "checkpoint_revert_failed".into(),
                    message: error,
                    retryable: false,
                    details: None,
                }),
            )
        })?;
    let reverted_paths = reverted
        .iter()
        .map(|relative| validated_cwd.join(relative))
        .collect::<Vec<_>>();
    state.read_file_hashes.invalidate_paths(id, reverted_paths);
    Ok(Json(json!({
        "reverted": reverted,
        "turn_id": turn.map(|turn| turn.to_string()),
    })))
}

#[utoipa::path(get, path = "/api/v1/sessions/{id}/mcp", responses((status = 200, description = "Connected MCP tools")))]
async fn session_mcp(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let view = state
        .mcp
        .session_view(id)
        .unwrap_or(crate::mcp_session::SessionMcpView {
            servers: Vec::new(),
            tool_count: 0,
        });
    Ok(Json(json!(view)))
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
                retryable: false,
                details: None,
            }),
        )
    })?;
    Ok(Json(json!({
        "turns": store.turns(id),
        "workspace_baseline": state.engine.session_baseline(id),
    })))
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
                    retryable: false,
                    details: None,
                }),
            )
        })?;
    let policy = state.policies.get(id);
    if let Some(runtime_mode) = policy.runtime_mode {
        let rank = |value: crate::permission::PermissionMode| match value {
            crate::permission::PermissionMode::Ask | crate::permission::PermissionMode::Plan => 0u8,
            crate::permission::PermissionMode::AutoEdit => 1,
            crate::permission::PermissionMode::SwarmAuto => 2,
        };
        if rank(mode) > rank(runtime_mode.permission_mode()) {
            return Err((
                StatusCode::FORBIDDEN,
                Json(ApiError {
                    code: "permission_escalation_denied".into(),
                    message: format!(
                        "permission mode `{}` exceeds runtime mode `{}`",
                        mode.as_str(),
                        runtime_mode.as_str()
                    ),
                    retryable: false,
                    details: None,
                }),
            ));
        }
    }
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
                    retryable: false,
                    details: None,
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
    state.policies.clear(id);
    state.active_repos.clear(id);
    state.turns.clear_queue(id);
    state.mcp.disconnect_session(id).await;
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

    #[test]
    fn normalize_handoff_cwd_translates_windows_and_wsl_forms_for_remote_envs() {
        assert_eq!(
            normalize_handoff_cwd_for_environment("wsl:Ubuntu-24.04", r"C:\Users\user\work\repo"),
            "/mnt/c/Users/user/work/repo"
        );
        assert_eq!(
            normalize_handoff_cwd_for_environment(
                "wsl:Ubuntu-24.04",
                r"\\wsl.localhost\Ubuntu-24.04\home\user\work\repo"
            ),
            "/home/user/work/repo"
        );
        assert_eq!(
            normalize_handoff_cwd_for_environment(
                "wsl:Ubuntu-24.04",
                "wsl://Ubuntu-24.04/home/user/work/repo"
            ),
            "/home/user/work/repo"
        );
        // Already-normal POSIX paths stay stable (no accidental mangling).
        assert_eq!(
            normalize_handoff_cwd_for_environment("ssh:devbox", "/srv/app"),
            "/srv/app"
        );
        assert_eq!(
            normalize_handoff_cwd_for_environment("wsl:Ubuntu-24.04", "  /home/user  "),
            "/home/user"
        );
    }

    #[tokio::test]
    async fn branch_and_handoff_preserve_local_only_parent_binding() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let state = Arc::new(DaemonState::new(engine));
        let app = router(state.clone());

        let created = call_json(
            app.clone(),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": workspace.path().to_string_lossy(),
                "model": "mock-provider/model",
                "title": "parent",
                "environment_id": "local",
            })),
        )
        .await;
        let parent = created["session"]["id"]
            .as_str()
            .expect("parent id")
            .to_string();
        let parent_id: fcode_protocol::SessionId = parent.parse().expect("uuid");
        state.environments.restrict_local(parent_id);

        let branched = call_json(
            app.clone(),
            "POST",
            &format!("/api/v1/sessions/{parent}/branch"),
            Some(json!({ "title": "child-branch" })),
        )
        .await;
        let branch_id: fcode_protocol::SessionId = branched["session"]["id"]
            .as_str()
            .expect("branch id")
            .parse()
            .expect("uuid");
        assert!(state.environments.is_local_only(branch_id));
        assert_eq!(
            state.environments.for_session(branch_id),
            crate::environments::DEFAULT_ENVIRONMENT_ID
        );
        assert!(!state.engine.session_is_remote(branch_id));

        let handoff = call_json(
            app,
            "POST",
            &format!("/api/v1/sessions/{parent}/handoff"),
            Some(json!({ "title": "child-handoff" })),
        )
        .await;
        let handoff_id: fcode_protocol::SessionId = handoff["session"]["id"]
            .as_str()
            .expect("handoff id")
            .parse()
            .expect("uuid");
        assert!(state.environments.is_local_only(handoff_id));
        assert_eq!(
            state.environments.for_session(handoff_id),
            crate::environments::DEFAULT_ENVIRONMENT_ID
        );
        assert_eq!(handoff["remote_workspace"], json!(false));
        assert!(!state.engine.session_is_remote(handoff_id));
    }

    #[tokio::test]
    async fn branch_preserves_post_creation_child_rebind() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let state = Arc::new(DaemonState::new(engine));

        let created = call_json(
            router(state.clone()),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": workspace.path().to_string_lossy(),
                "model": "mock-provider/model",
                "title": "parent",
            })),
        )
        .await;
        let parent_id: fcode_protocol::SessionId = created["session"]["id"]
            .as_str()
            .expect("parent id")
            .parse()
            .expect("uuid");

        // Create child directly, then simulate a concurrent rebind + stale marker.
        let child = state
            .engine
            .branch_session(parent_id, Some("child".into()), false)
            .expect("branch");
        state.environments.bind_session(child.id, "ssh:devbox");
        state
            .engine
            .set_remote_workspace(child.id, false)
            .expect("marker");

        // Apply the same post-create reconciliation the handlers use.
        {
            let _bind_guard = state.environments.lock_bind_sync();
            if state.environments.explicit_for_session(child.id).is_none() {
                state.environments.bind_session(child.id, "local");
            }
            let effective_env = state.environments.for_session(child.id);
            let want_remote = effective_env != crate::environments::DEFAULT_ENVIRONMENT_ID;
            state
                .engine
                .set_remote_workspace(child.id, want_remote)
                .expect("reconcile");
        }

        assert_eq!(
            state.environments.explicit_for_session(child.id).as_deref(),
            Some("ssh:devbox")
        );
        assert_eq!(state.environments.for_session(child.id), "ssh:devbox");
        assert!(
            state.engine.session_is_remote(child.id),
            "marker must follow the preserved binding"
        );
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

    /// Backend that reports a priced token usage so `/spend` can be verified.
    struct PricedBackend;

    #[async_trait]
    impl ModelBackend for PricedBackend {
        async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
            Ok(ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: Some(fcode_protocol::TokenUsage {
                    input_tokens: 60_000,
                    output_tokens: 8_000,
                    reasoning_tokens: None,
                    cached_input_tokens: None,
                }),
            })
        }
    }

    struct FailingBackend;

    #[async_trait]
    impl ModelBackend for FailingBackend {
        async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
            Err(CoreError::Backend("prompt boom".to_string()))
        }

        async fn step(&self, _request: ModelRequest) -> Result<ModelStep, CoreError> {
            Err(CoreError::Backend("prompt boom".to_string()))
        }
    }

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

    /// `GET /spend` reconstructs cumulative usage from the journal: a fresh
    /// session is free, and a prompted session reports the priced turn spend
    /// that the `max_session_cost_usd` cap enforces.
    #[tokio::test]
    async fn session_spend_endpoint_reports_journal_totals() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let engine =
            SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(PricedBackend))
                .expect("open engine");
        let app = router(Arc::new(DaemonState::new(engine)));

        let created = call_json(
            app.clone(),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": workspace.path().to_string_lossy(),
                "model": "mock-provider/model",
                "title": "Spend",
            })),
        )
        .await;
        let id = created["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string();

        let fresh = call_json(
            app.clone(),
            "GET",
            &format!("/api/v1/sessions/{id}/spend"),
            None,
        )
        .await;
        assert_eq!(fresh["input_tokens"], json!(0));
        assert_eq!(fresh["estimated_cost_usd"], json!(0.0));

        let prompted = call_json(
            app.clone(),
            "POST",
            &format!("/api/v1/sessions/{id}/prompt"),
            Some(json!({ "text": "hello" })),
        )
        .await;
        assert_eq!(prompted["stop"], json!("completed"));

        let spend = call_json(app, "GET", &format!("/api/v1/sessions/{id}/spend"), None).await;
        assert_eq!(spend["input_tokens"], json!(60_000));
        assert_eq!(spend["output_tokens"], json!(8_000));
        assert_eq!(spend["estimated_cost_usd"], json!(0.3));
    }

    /// A workspace preflight failure must reach `/prompt` as a structured 400
    /// (bad local workspace), never as a 502 backend/provider failure.
    #[tokio::test]
    async fn prompt_workspace_preflight_failure_returns_400_not_502() {
        let dir = tempfile::tempdir().expect("tempdir");
        let git_workspace = tempfile::tempdir().expect("git workspace");
        let status = std::process::Command::new("git")
            .current_dir(git_workspace.path())
            .args(["init", "-q"])
            .status()
            .expect("git init");
        assert!(status.success());

        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let app = router(Arc::new(DaemonState::new(engine)));

        let created = call_json(
            app.clone(),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": git_workspace.path().to_string_lossy(),
                "model": "mock-provider/model",
                "title": "git preflight",
            })),
        )
        .await;
        let id = created["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string();
        let first = call_json(
            app.clone(),
            "POST",
            &format!("/api/v1/sessions/{id}/prompt"),
            Some(json!({ "text": "hello" })),
        )
        .await;
        assert_eq!(first["stop"], json!("completed"));
        std::fs::remove_dir_all(git_workspace.path().join(".git")).expect("remove .git");

        let request = Request::builder()
            .method("POST")
            .uri(format!("/api/v1/sessions/{id}/prompt"))
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::to_vec(&json!({ "text": "second" })).expect("body"),
            ))
            .expect("request");
        let response = app.oneshot(request).await.expect("response");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("bytes");
        let body: Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(body["code"], json!("Workspace"));
        let msg = body["message"].as_str().unwrap_or("<null>").to_string();
        assert!(
            msg.contains("git directory"),
            "unexpected message: {msg:?} full body: {body}"
        );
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

        let (status, Json(busy)) = api_error(&CoreError::SessionBusy(SessionId::new()));
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(busy.code, "SessionBusy");
        assert!(busy.retryable);
        assert!(busy.details.is_some());

        let denial = CoreError::ToolPolicyDenied(fcode_core::ToolPolicyDenied::new(
            "run_command",
            "command `python` is not on the shell allowlist",
        ));
        let (status, Json(policy)) = api_error(&denial);
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(policy.code, "ToolPolicyDenied");
        assert!(!policy.retryable);
        assert!(!policy.message.contains("model backend failed:"));
        assert_eq!(policy.details.as_deref().unwrap()["tool"], "run_command");

        let (status, _) = api_error(&CoreError::Store(
            fcode_memory::MemoryError::SessionNotFound("missing".into()),
        ));
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = api_error(&CoreError::Store(fcode_memory::MemoryError::EventConflict(
            "seq".into(),
        )));
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[test]
    fn updater_shutdown_token_matching_is_exact() {
        assert!(tokens_match("abc123", "abc123"));
        assert!(!tokens_match("abc123", "abc124"));
        assert!(!tokens_match("abc123", ""));
        assert!(!tokens_match("", ""));
    }

    fn git_in(root: &std::path::Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .env("GIT_AUTHOR_NAME", "fcode")
            .env("GIT_AUTHOR_EMAIL", "fcode@example.test")
            .env("GIT_COMMITTER_NAME", "fcode")
            .env("GIT_COMMITTER_EMAIL", "fcode@example.test")
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn init_git_repo(root: &std::path::Path) {
        std::fs::create_dir_all(root).expect("repo dir");
        git_in(root, &["init", "-q"]);
        std::fs::write(root.join("README.md"), "seed\n").expect("seed");
        git_in(root, &["add", "README.md"]);
        git_in(root, &["commit", "-q", "-m", "initial"]);
    }

    #[tokio::test]
    async fn create_session_rejects_forwarded_worktree_path_on_remote_environment() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("main-repo");
        init_git_repo(&repo);
        let manager = fcode_tools::WorktreeManager::open(&repo).expect("manager");
        let worktree = manager.create("lane", "HEAD").expect("worktree");
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let state = Arc::new(DaemonState::new(engine));
        state.environments.set_active("ssh:dev");
        let app = router(state);

        let rejected = call_json(
            app.clone(),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": worktree.path,
                "model": "mock-provider/model",
            })),
        )
        .await;
        assert_eq!(
            rejected["code"],
            json!("worktree_requires_local"),
            "{rejected}"
        );

        let created = call_json(
            app,
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": repo,
                "model": "mock-provider/model",
            })),
        )
        .await;
        assert!(created["session"]["id"].is_string(), "{created}");
    }

    #[tokio::test]
    async fn worktree_sessions_honor_explicit_local_and_stay_pinned_across_switches() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("main-repo");
        init_git_repo(&repo);
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let state = Arc::new(DaemonState::new(engine));

        // With an active remote environment, an explicitly requested `local`
        // environment is an override and must not be refused by the guard.
        state.environments.set_active("ssh:dev");
        let app = router(state.clone());
        let created = call_json(
            app.clone(),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": repo,
                "model": "mock-provider/model",
                "environment_id": "local",
                "worktree": {"name": "override-lane"},
            })),
        )
        .await;
        assert!(created["session"]["id"].is_string(), "{created}");
        assert_eq!(created["worktree"]["name"], json!("override-lane"));

        // With the environment omitted, a worktree session is pinned to local
        // so a later active-environment switch cannot move it to a remote.
        state.environments.set_active("local");
        let pinned = call_json(
            app.clone(),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": repo,
                "model": "mock-provider/model",
                "worktree": {"name": "pinned-lane"},
            })),
        )
        .await;
        assert!(pinned["session"]["id"].is_string(), "{pinned}");
        let plain = call_json(
            app,
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": repo,
                "model": "mock-provider/model",
            })),
        )
        .await;
        assert!(plain["session"]["id"].is_string(), "{plain}");

        state.environments.set_active("ssh:dev");
        let pinned_id: fcode_protocol::SessionId = pinned["session"]["id"]
            .as_str()
            .expect("pinned id")
            .parse()
            .expect("pinned uuid");
        let plain_id: fcode_protocol::SessionId = plain["session"]["id"]
            .as_str()
            .expect("plain id")
            .parse()
            .expect("plain uuid");
        assert_eq!(
            state.environments.for_session(pinned_id),
            "local",
            "worktree sessions must stay on the local environment"
        );
        assert_eq!(
            state.environments.for_session(plain_id),
            "ssh:dev",
            "ordinary sessions keep following the active environment"
        );
    }

    #[tokio::test]
    async fn worktree_session_refuses_remote_environment_rebinding() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("main-repo");
        init_git_repo(&repo);
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let state = Arc::new(DaemonState::new(engine));
        let app = router(state.clone());
        let created = call_json(
            app.clone(),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": repo,
                "model": "mock-provider/model",
                "worktree": {"name": "switch-lane"},
            })),
        )
        .await;
        let id: fcode_protocol::SessionId = created["session"]["id"]
            .as_str()
            .expect("session id")
            .parse()
            .expect("uuid");
        let rejected = call_json(
            app.clone(),
            "POST",
            &format!("/api/v1/sessions/{id}/environment"),
            Some(json!({ "environment_id": "ssh:dev" })),
        )
        .await;
        assert_eq!(
            rejected["code"],
            json!("worktree_requires_local"),
            "{rejected}"
        );
        assert!(
            rejected["error"]
                .as_str()
                .is_some_and(|text| text.contains("local")),
            "{rejected}"
        );
        assert_eq!(state.environments.for_session(id), "local");
        state.environments.set_active("ssh:dev");
        assert_eq!(
            state.environments.for_session(id),
            "local",
            "rebinding and active-environment switches must not move a worktree session"
        );
        let local = call_json(
            app,
            "POST",
            &format!("/api/v1/sessions/{id}/environment"),
            Some(json!({ "environment_id": "local" })),
        )
        .await;
        assert_eq!(local["environment_id"], json!("local"));
    }

    #[tokio::test]
    async fn worktree_session_constraint_survives_daemon_restart() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("main-repo");
        init_git_repo(&repo);
        let db = dir.path().join("engine.sqlite3");
        let id = {
            let engine =
                SessionEngine::open(&db, Arc::new(DummyBackend)).expect("open first engine");
            let state = Arc::new(DaemonState::new(engine));
            let app = router(state.clone());
            let created = call_json(
                app,
                "POST",
                "/api/v1/sessions",
                Some(json!({
                    "cwd": repo,
                    "model": "mock-provider/model",
                    "worktree": {"name": "restart-lane"},
                })),
            )
            .await;
            let id: fcode_protocol::SessionId = created["session"]["id"]
                .as_str()
                .expect("session id")
                .parse()
                .expect("uuid");
            assert_eq!(state.environments.for_session(id), "local");
            id
        };

        let engine =
            SessionEngine::open(&db, Arc::new(DummyBackend)).expect("reopen persisted engine");
        let state = Arc::new(DaemonState::new(engine));
        state.environments.set_active("ssh:dev");
        assert_eq!(
            state.environments.for_session(id),
            "local",
            "restored worktree sessions must stay local even when the active environment is remote"
        );
        let app = router(state.clone());
        let rejected = call_json(
            app,
            "POST",
            &format!("/api/v1/sessions/{id}/environment"),
            Some(json!({ "environment_id": "ssh:dev" })),
        )
        .await;
        assert_eq!(
            rejected["code"],
            json!("worktree_requires_local"),
            "{rejected}"
        );
        assert_eq!(state.environments.for_session(id), "local");
    }

    #[tokio::test]
    async fn worktree_session_branch_inherits_local_only_constraint() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("main-repo");
        init_git_repo(&repo);
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let state = Arc::new(DaemonState::new(engine));
        let app = router(state.clone());
        let created = call_json(
            app.clone(),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": repo,
                "model": "mock-provider/model",
                "worktree": {"name": "branch-lane"},
            })),
        )
        .await;
        let parent_id: fcode_protocol::SessionId = created["session"]["id"]
            .as_str()
            .expect("session id")
            .parse()
            .expect("uuid");
        let branched = call_json(
            app.clone(),
            "POST",
            &format!("/api/v1/sessions/{parent_id}/branch"),
            Some(json!({})),
        )
        .await;
        let child_id: fcode_protocol::SessionId = branched["session"]["id"]
            .as_str()
            .expect("child id")
            .parse()
            .expect("uuid");
        state.environments.set_active("ssh:dev");
        assert_eq!(
            state.environments.for_session(child_id),
            "local",
            "branched worktree sessions must inherit the local-only constraint"
        );
        let rejected = call_json(
            app,
            "POST",
            &format!("/api/v1/sessions/{child_id}/environment"),
            Some(json!({ "environment_id": "ssh:dev" })),
        )
        .await;
        assert_eq!(
            rejected["code"],
            json!("worktree_requires_local"),
            "{rejected}"
        );
        assert_eq!(state.environments.for_session(child_id), "local");
    }

    #[tokio::test]
    async fn failed_startup_cleans_up_unmerged_worktree_branch_for_retry() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("main-repo");
        init_git_repo(&repo);
        let default_branch = git_in(&repo, &["symbolic-ref", "--short", "HEAD"])
            .trim()
            .to_string();
        git_in(&repo, &["checkout", "-q", "-b", "topic"]);
        std::fs::write(repo.join("topic.txt"), "topic work\n").expect("write");
        git_in(&repo, &["add", "topic.txt"]);
        git_in(&repo, &["commit", "-q", "-m", "topic"]);
        git_in(&repo, &["checkout", "-q", &default_branch]);

        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let app = router(Arc::new(DaemonState::new(engine)));
        let rejected = call_json(
            app.clone(),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": repo,
                "model": "",
                "worktree": {"name": "retry-lane", "base": "topic"},
            })),
        )
        .await;
        assert!(
            rejected["message"]
                .as_str()
                .unwrap_or("")
                .contains("model must not be empty"),
            "{rejected}"
        );
        let worktree_path = repo
            .parent()
            .expect("parent")
            .join(".fcode-worktrees")
            .join("retry-lane");
        assert!(
            !worktree_path.exists(),
            "failed startup must remove clean worktree"
        );
        assert!(
            git_in(&repo, &["branch", "--list", "fcode/retry-lane"])
                .trim()
                .is_empty(),
            "failed startup must not leave the retained unmerged branch"
        );

        let created = call_json(
            app,
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": repo,
                "model": "mock-provider/model",
                "worktree": {"name": "retry-lane", "base": "topic"},
            })),
        )
        .await;
        assert_eq!(
            created["worktree"]["name"],
            json!("retry-lane"),
            "{created}"
        );
    }

    #[test]
    fn cleanup_created_never_discards_uncommitted_work() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("main-repo");
        init_git_repo(&repo);
        let manager = fcode_tools::WorktreeManager::open(&repo).expect("manager");
        let worktree = manager.create("dirty", "HEAD").expect("worktree");
        std::fs::write(worktree.path.join("README.md"), "unsaved work\n").expect("write");

        let error = crate::worktree_api::cleanup_created(Some(&manager), Some(&worktree), None)
            .expect_err("dirty worktree must be preserved");
        assert!(error.contains("uncommitted changes"), "{error}");
        assert_eq!(
            std::fs::read_to_string(worktree.path.join("README.md")).expect("read"),
            "unsaved work\n"
        );
    }

    #[tokio::test]
    async fn prompt_failure_includes_session_and_worktree_ids() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("main-repo");
        init_git_repo(&repo);
        let engine =
            SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(FailingBackend))
                .expect("open engine");
        let app = router(Arc::new(DaemonState::new(engine)));

        let failed = call_json(
            app,
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": repo,
                "model": "mock-provider/model",
                "runtime_mode": "auto",
                "prompt": "hello",
                "worktree": {"name": "prompt-lane"},
            })),
        )
        .await;
        let session_id = failed["details"]["sessionId"]
            .as_str()
            .expect("sessionId detail");
        assert!(!session_id.is_empty(), "{failed}");
        assert_eq!(
            failed["details"]["worktree"]["name"],
            json!("prompt-lane"),
            "{failed}"
        );
        let message = failed["message"].as_str().unwrap_or("");
        assert!(message.contains(session_id), "{failed}");
        assert!(message.contains("prompt-lane"), "{failed}");
    }

    #[tokio::test]
    async fn worktree_list_reports_unreadable_entry_without_failing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo = dir.path().join("main-repo");
        init_git_repo(&repo);
        let manager = fcode_tools::WorktreeManager::open(&repo).expect("manager");
        let lane = manager.create("broken", "HEAD").expect("worktree");
        std::fs::write(lane.path.join(".git"), "not a gitdir\n").expect("corrupt gitfile");
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let app = router(Arc::new(DaemonState::new(engine)));
        let cwd = repo.display().to_string();
        let encoded: String = url::form_urlencoded::byte_serialize(cwd.as_bytes()).collect();

        let listed = call_json(
            app.clone(),
            "GET",
            &format!("/api/v1/worktrees?cwd={encoded}"),
            None,
        )
        .await;
        assert!(
            listed["worktrees"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|entry| entry["name"] == json!("broken")
                    && entry["state"] == json!("unreadable")),
            "{listed}"
        );

        let removed = call_json(
            app,
            "DELETE",
            &format!("/api/v1/worktrees/broken?cwd={encoded}&force=true"),
            None,
        )
        .await;
        assert_eq!(removed["removed"], json!("broken"), "{removed}");
        assert!(!lane.path.exists());
    }
}
