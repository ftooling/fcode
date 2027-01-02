// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Axum JSON API and OpenAPI document for the desktop shell and tests.

use std::str::FromStr;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use fcode_core::{CoreError, PromptImage, PromptOptions, SessionOptions, StartSessionRequest};
use fcode_mcp::McpServerConfig;
use fcode_protocol::{ApprovalId, EndReason, SessionId, TurnId, VerificationCheckSpec};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::{OpenApi, ToSchema};

use crate::config_raw::ConfigRoots;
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
    /// Optional override for repository `AGENTS.md`/`CLAUDE.md` instructions.
    /// Omit (or set true) to load them; set false to disable for this session.
    #[serde(default)]
    #[schema(nullable)]
    pub workspace_instructions: Option<bool>,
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
    /// Optional bounded verification checks run when the model finishes.
    #[serde(default)]
    #[schema(value_type = Vec<serde_json::Value>)]
    pub verification_checks: Vec<VerificationCheckSpec>,
    /// Optional retry budget after failed verification (0..=5).
    #[serde(default)]
    #[schema(nullable)]
    pub verification_max_retries: Option<u32>,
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

/// Compaction lifecycle request body.
#[derive(Debug, Deserialize, Default, ToSchema)]
pub struct CompactBody {
    /// Number of local transcript messages the client will drop.
    #[serde(default)]
    #[schema(nullable)]
    pub dropped_messages: Option<u32>,
    /// Number of local transcript messages the client will keep.
    #[serde(default)]
    #[schema(nullable)]
    pub retained_messages: Option<u32>,
    /// Human-readable trigger reason, usually `manual` or `auto`.
    #[serde(default)]
    #[schema(nullable)]
    pub reason: Option<String>,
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

/// Session verification configuration body.
#[derive(Debug, Deserialize, ToSchema)]
pub struct VerificationBody {
    /// Bounded verification check specifications.
    #[serde(default, alias = "verification_checks")]
    #[schema(value_type = Vec<serde_json::Value>)]
    pub checks: Vec<VerificationCheckSpec>,
    /// Retry budget after a failed verification run (0..=5).
    #[serde(default, alias = "verification_max_retries")]
    #[schema(nullable)]
    pub max_retries: Option<u32>,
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
        CoreError::TimedOut(_) | CoreError::ToolTimedOut(_) => StatusCode::GATEWAY_TIMEOUT,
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

fn api_router() -> Router<Arc<DaemonState>> {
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
        .route("/api/v1/sessions/{id}/compact", post(compact_session))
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
        .route(
            "/api/v1/sessions/{id}/verification",
            get(session_verification).post(set_session_verification),
        )
        .route("/api/v1/daemon/shutdown", post(shutdown_daemon))
        .route("/openapi.json", get(openapi))
        .merge(crate::api_extra::router())
        .merge(crate::remote_api::router())
}

/// Router for the daemon JSON API.
pub fn router(state: Arc<DaemonState>) -> Router {
    let guard_state = Arc::clone(&state);
    let guard = move |request: Request, next: Next| {
        let state = Arc::clone(&guard_state);
        async move {
            let allow_remote =
                std::env::var("FCODE_ALLOW_REMOTE_API").is_ok_and(|value| value == "1");
            let expected_token = std::env::var("FCODE_API_TOKEN").ok();
            loopback_guard_with_settings(
                request,
                next,
                allow_remote,
                expected_token.as_deref(),
                &state,
            )
            .await
        }
    };
    api_router()
        .layer(middleware::from_fn(guard))
        .with_state(state)
}

/// Testable router builder with explicit guard settings instead of process
/// environment variables.
#[cfg(test)]
pub(crate) fn router_with_settings(
    state: Arc<DaemonState>,
    allow_remote: bool,
    expected_token: Option<String>,
) -> Router {
    let guard_state = Arc::clone(&state);
    let expected_token = Arc::new(expected_token);
    let guard = move |request: Request, next: Next| {
        let expected_token = Arc::clone(&expected_token);
        let state = Arc::clone(&guard_state);
        async move {
            loopback_guard_with_settings(
                request,
                next,
                allow_remote,
                expected_token.as_deref(),
                &state,
            )
            .await
        }
    };
    api_router()
        .layer(middleware::from_fn(guard))
        .with_state(state)
}

/// Reject browser/DNS-rebinding requests that do not target an allowed host,
/// and authenticate paired device requests when device headers are present.
fn device_auth_rejection(error: crate::remote_api::DeviceAuthError) -> Response {
    (
        error.status(),
        Json(json!({"code": error.code(), "message": error.message()})),
    )
        .into_response()
}

async fn loopback_guard_with_settings(
    request: Request,
    next: Next,
    allow_remote: bool,
    expected_token: Option<&str>,
    state: &DaemonState,
) -> Response {
    if crate::remote_api::has_device_auth_headers(request.headers()) {
        let expected_token = expected_token
            .map(str::trim)
            .filter(|token| !token.is_empty());
        let settings_enabled = allow_remote && expected_token.is_some();
        if !settings_enabled || !state.remote_enabled() {
            return device_auth_rejection(crate::remote_api::DeviceAuthError::Disabled);
        }
        if let Err(rejection) = evaluate_host_and_browser_guard(request.headers(), true) {
            return rejection.into_response();
        }
        let (parts, body) = request.into_parts();
        let body_bytes =
            match axum::body::to_bytes(body, crate::remote_api::MAX_REMOTE_SIGNED_BODY_BYTES).await
            {
                Ok(bytes) => bytes,
                Err(_) => {
                    return device_auth_rejection(crate::remote_api::DeviceAuthError::BodyTooLarge);
                }
            };
        let body_digest = crate::remote_api::body_sha256_hex(&body_bytes);
        match crate::remote_api::authenticate_device_request(
            state,
            &parts.method,
            &parts.uri,
            &parts.headers,
            &body_digest,
            crate::remote_api::now_unix_ms(),
        )
        .await
        {
            Ok(device) => {
                let mut request = Request::from_parts(parts, axum::body::Body::from(body_bytes));
                request.extensions_mut().insert(device);
                return next.run(request).await;
            }
            Err(error) => return device_auth_rejection(error),
        }
    }
    match evaluate_http_guard(request.headers(), allow_remote, expected_token) {
        Ok(()) => next.run(request).await,
        Err(rejection) => rejection.into_response(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuardRejection {
    InvalidApiToken,
    CrossSite,
    LoopbackOnly,
    InvalidHost,
    OriginDenied,
}

impl GuardRejection {
    fn status(self) -> StatusCode {
        match self {
            Self::InvalidApiToken => StatusCode::UNAUTHORIZED,
            _ => StatusCode::FORBIDDEN,
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::InvalidApiToken => "invalid_api_token",
            Self::CrossSite => "cross_site_denied",
            Self::LoopbackOnly | Self::InvalidHost => "loopback_only",
            Self::OriginDenied => "origin_denied",
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::InvalidApiToken => "daemon API token required",
            Self::CrossSite => "cross-site browser request denied",
            Self::LoopbackOnly => "fcode daemon accepts loopback hosts only",
            Self::InvalidHost => "fcode daemon rejects an invalid Host header",
            Self::OriginDenied => "non-loopback origin",
        }
    }

    fn into_response(self) -> Response {
        (
            self.status(),
            Json(json!({"code": self.code(), "message": self.message()})),
        )
            .into_response()
    }
}

/// Pure request guard. Remote mode is active only when `allow_remote` is set
/// and a non-empty expected token is configured; in that mode the bearer token
/// must match and well-formed remote Host headers are accepted.
fn evaluate_http_guard(
    headers: &HeaderMap,
    allow_remote: bool,
    expected_token: Option<&str>,
) -> Result<(), GuardRejection> {
    let expected_token = expected_token
        .map(str::trim)
        .filter(|token| !token.is_empty());
    if let Some(expected) = expected_token {
        let provided = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .unwrap_or_default();
        if !tokens_match(expected, provided) {
            return Err(GuardRejection::InvalidApiToken);
        }
    }
    evaluate_host_and_browser_guard(headers, allow_remote && expected_token.is_some())
}

fn evaluate_host_and_browser_guard(
    headers: &HeaderMap,
    allow_remote_host: bool,
) -> Result<(), GuardRejection> {
    if let Some(site) = headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        && !matches!(site, "none" | "same-origin" | "same-site")
    {
        return Err(GuardRejection::CrossSite);
    }
    if let Some(host) = headers.get("host") {
        let Ok(host) = host.to_str() else {
            return Err(GuardRejection::InvalidHost);
        };
        // An absent or empty Host is only possible for non-browser clients; it
        // is not a DNS-rebinding vector because browsers always send the name.
        if !host.is_empty() {
            let accepted = if allow_remote_host {
                host_is_loopback(host) || host_is_valid_remote(host)
            } else {
                host_is_loopback(host)
            };
            if !accepted {
                return Err(if allow_remote_host {
                    GuardRejection::InvalidHost
                } else {
                    GuardRejection::LoopbackOnly
                });
            }
        }
    }
    if let Some(origin) = headers.get("origin").and_then(|value| value.to_str().ok())
        && !origin_is_allowed(origin)
    {
        return Err(GuardRejection::OriginDenied);
    }
    Ok(())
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

/// Reject malformed Host headers while allowing the well-formed hostnames and
/// addresses used by remote clients (Tailscale names, LAN IPv4/IPv6, custom
/// hostnames) with an optional numeric port.
fn host_is_valid_remote(host: &str) -> bool {
    if host.is_empty()
        || host.bytes().any(|byte| {
            byte <= b' ' || byte == 0x7f || matches!(byte, b'@' | b'/' | b'?' | b'#' | b'\\')
        })
    {
        return false;
    }
    let port = if let Some(rest) = host.strip_prefix('[') {
        let Some((address, tail)) = rest.split_once(']') else {
            return false;
        };
        if address.is_empty() || address.len() > 253 {
            return false;
        }
        if address.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        if tail.is_empty() {
            None
        } else {
            let Some(port) = tail.strip_prefix(':') else {
                return false;
            };
            Some(port)
        }
    } else {
        if host.contains('[') || host.contains(']') {
            return false;
        }
        let (name, port) = match host.rsplit_once(':') {
            Some((name, port)) => {
                if name.contains(':') {
                    return false;
                }
                (name, Some(port))
            }
            None => (host, None),
        };
        if !host_name_is_valid(name) {
            return false;
        }
        port
    };
    match port {
        None => true,
        Some(port) => {
            !port.is_empty()
                && port.bytes().all(|byte| byte.is_ascii_digit())
                && matches!(port.parse::<u16>(), Ok(p) if p > 0)
        }
    }
}

fn host_name_is_valid(name: &str) -> bool {
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.is_empty() || name.len() > 253 {
        return false;
    }
    name.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    })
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
        compact_session,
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
        set_permission,
        session_verification,
        set_session_verification
    ),
    components(schemas(
        Health,
        CreateSessionBody,
        PromptBody,
        PromptImageBody,
        CompactBody,
        CancelBody,
        ApprovalBody,
        EndBody,
        ModelBody,
        RenameBody,
        BranchBody,
        UndoBody,
        PermissionBody,
        VerificationBody,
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
    let sessions: Vec<_> = sessions
        .into_iter()
        .map(|session| session.compact_for_list())
        .collect();
    Ok(Json(json!({ "sessions": sessions })))
}

#[utoipa::path(post, path = "/api/v1/sessions", request_body = CreateSessionBody, responses((status = 200, description = "Started")))]
async fn create_session(
    State(state): State<Arc<DaemonState>>,
    roots: Option<Extension<ConfigRoots>>,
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
    let config_roots = roots.map_or_else(|| state.config_roots().clone(), |Extension(roots)| roots);
    let workspace_instructions = body
        .workspace_instructions
        .or_else(|| crate::extensions::default_workspace_instructions(&config_roots.plugins_file));
    let session_options = SessionOptions {
        max_steps: body.max_steps.map(|value| value as usize),
        max_tokens: body.max_tokens,
        system_prompt_append: system_prompt_append.clone(),
        max_turn_cost_usd: body.max_turn_cost_usd,
        max_session_cost_usd: body.max_session_cost_usd,
        verification_checks: body.verification_checks,
        verification_max_retries: body.verification_max_retries,
        workspace_instructions,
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
    let session_start_report = crate::hooks::dispatch_session_start_for_session(
        &state,
        session_id,
        surface,
        vertical_activation.clone(),
    )
    .await;
    let mut prompt_hooks: Option<Value> = None;
    let turn_id = if let Some(prompt) = body.prompt {
        let result = match crate::turns::run_or_accept(
            &state,
            session_id,
            crate::turns::RunPrompt {
                text: prompt,
                images: Vec::new(),
                options: PromptOptions {
                    max_steps: body.max_steps.map(|value| value as usize),
                    max_tokens: body.max_tokens,
                    model: None,
                    max_turn_cost_usd: body.max_turn_cost_usd,
                    max_session_cost_usd: body.max_session_cost_usd,
                },
            },
            body.r#async.unwrap_or(false),
            false,
            None,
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
        prompt_hooks = result.get("hooks").cloned();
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
    let mut hooks = serde_json::Map::new();
    hooks.insert(
        "session_start".to_string(),
        serde_json::to_value(&session_start_report).unwrap_or(Value::Null),
    );
    if let Some(Value::Object(prompt_map)) = prompt_hooks
        && let Some(report) = prompt_map.get("prompt_sent")
    {
        hooks.insert("prompt_sent".to_string(), report.clone());
    }
    Ok(Json(json!({
        "session": summary,
        "turnId": turn_id,
        "mcp": state.mcp.session_view(session_id),
        "vertical": vertical_activation,
        "worktree": created_worktree
            .as_ref()
            .map(crate::worktree_api::worktree_json),
        "hooks": Value::Object(hooks),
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
    let instructions_enabled =
        state.engine.session_options(id).workspace_instructions != Some(false);
    let remote = state.session_uses_remote_workspace(id);
    let working_dir = state.session_instruction_working_dir(id);
    let instructions = crate::api_extra::instructions_payload(
        &snapshot.summary.cwd,
        working_dir.as_deref(),
        instructions_enabled,
        remote,
    );
    Ok(Json(json!({
        "summary": snapshot.summary,
        "events": snapshot.events,
        "workspace_baseline": baseline,
        "workspace_instructions": instructions,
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
    device: Option<axum::extract::Extension<crate::remote_api::AuthenticatedDevice>>,
    Json(body): Json<PromptBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let initiator = device.map(|axum::extract::Extension(device)| device.device_id);
    let images = body
        .images
        .into_iter()
        .map(|image| PromptImage::new(image.name, image.mime_type, image.data_base64))
        .collect::<Vec<_>>();
    let value = crate::turns::run_or_accept(
        &state,
        id,
        crate::turns::RunPrompt {
            text: body.text,
            images,
            options: PromptOptions {
                max_steps: body.max_steps.map(|value| value as usize),
                max_tokens: body.max_tokens,
                model: body.model,
                max_turn_cost_usd: body.max_turn_cost_usd,
                max_session_cost_usd: body.max_session_cost_usd,
            },
        },
        body.r#async.unwrap_or(false),
        body.enqueue.unwrap_or(false),
        initiator,
    )
    .await
    .map_err(|error| api_error(&error))?;
    Ok(Json(value))
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/compact", request_body = CompactBody, responses((status = 200, description = "Compaction lifecycle hooks dispatched")))]
async fn compact_session(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<CompactBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let snapshot = state
        .engine
        .snapshot(id)
        .map_err(|error| api_error(&error))?;
    let summary = &snapshot.summary;
    let dropped = body.dropped_messages.unwrap_or(0);
    let retained = body.retained_messages.unwrap_or(0);
    let reason = body
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("manual");
    let workspace = crate::hooks::hook_workspace(&summary.cwd);
    let base_fields = |phase: &str| {
        json!({
            "session_id": id.to_string(),
            "cwd": summary.cwd,
            "model": summary.model,
            "title": summary.title,
            "event_count": snapshot.events.len(),
            "last_seq": snapshot.events.last().map(|event| event.seq),
            "dropped_messages": dropped,
            "retained_messages": retained,
            "reason": reason,
            "phase": phase,
        })
    };
    let before = crate::hooks::dispatch_state_hooks(
        &state,
        "before_compaction",
        crate::hooks::event_payload("before_compaction", base_fields("before")),
        &workspace,
    )
    .await;
    if before.blocked {
        let message = before
            .block_message()
            .unwrap_or_else(|| format!("compaction blocked by plugin hook: {}", before.event));
        return Err((
            StatusCode::CONFLICT,
            Json(ApiError {
                code: "hook_blocked".into(),
                message,
                retryable: false,
                details: Some(Box::new(json!({
                    "hooks": { "before_compaction": before },
                }))),
            }),
        ));
    }
    let after = crate::hooks::dispatch_state_hooks(
        &state,
        "after_compaction",
        crate::hooks::event_payload("after_compaction", base_fields("after")),
        &workspace,
    )
    .await;
    let visible_messages: Vec<String> = before
        .visible_messages()
        .into_iter()
        .chain(after.visible_messages())
        .collect();
    Ok(Json(json!({
        "compacted": true,
        "hooks": {
            "before_compaction": before,
            "after_compaction": after,
        },
        "visible_messages": visible_messages,
    })))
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
        Ok(outcome) => {
            let status = match outcome.stop {
                fcode_core::TurnStop::Completed => "completed",
                fcode_core::TurnStop::Cancelled => "cancelled",
                fcode_core::TurnStop::Paused => "paused",
                fcode_core::TurnStop::Failed => "failed",
            };
            json!({
                "status": status,
                "outcome": crate::turns::outcome_json(&outcome),
            })
        }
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
    device: Option<axum::extract::Extension<crate::remote_api::AuthenticatedDevice>>,
    Json(body): Json<CancelBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let requested_turn = body
        .turn_id
        .map(|turn| {
            TurnId::from_str(&turn).map_err(|error| {
                (
                    StatusCode::BAD_REQUEST,
                    Json(ApiError {
                        code: "invalid_turn_id".into(),
                        message: error.to_string(),
                        retryable: false,
                        details: None,
                    }),
                )
            })
        })
        .transpose()?;
    let mut checked_turn = None;
    if let Some(axum::extract::Extension(device)) = device {
        let active = state.turns.active_turn_initiator(id);
        let (owns_turn, turn) = match (requested_turn, active) {
            (Some(requested), Some((active_turn, Some(initiator)))) => (
                active_turn == requested && initiator == device.device_id,
                Some(requested),
            ),
            (None, Some((active_turn, Some(initiator)))) => {
                (initiator == device.device_id, Some(active_turn))
            }
            _ => (false, None),
        };
        if !owns_turn {
            return Err((
                StatusCode::FORBIDDEN,
                Json(ApiError {
                    code: "turn_cancel_forbidden".into(),
                    message: "remote devices may only cancel turns they initiated".into(),
                    retryable: false,
                    details: None,
                }),
            ));
        }
        checked_turn = turn;
    }
    // Cancellation deliberately leaves any queued prompts paused: the cancelled
    // turn finishes as Cancelled and the finish guard does not auto-drain.
    if let Some(turn) = requested_turn.or(checked_turn) {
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

const HANDOFF_OPEN: &str = "<!-- fcode:handoff len=";
const HANDOFF_CLOSE: &str = "\n<!-- /fcode:handoff -->";

/// The child's system prompt append: the parent's own text plus only the latest
/// handoff summary, which replaces the block left by an earlier handoff.
fn handoff_append(existing: Option<&str>, summary: &str) -> String {
    let kept = without_handoff_block(existing.unwrap_or_default()).trim();
    let length = summary.len();
    let block = format!("{HANDOFF_OPEN}{length} -->\n{summary}{HANDOFF_CLOSE}");
    match kept {
        "" => block,
        kept => format!("{kept}\n\n{block}"),
    }
}

/// Drops a trailing block that `handoff_append` wrote. The recorded length has to
/// match, so operator text that merely shows the markers is never removed.
fn without_handoff_block(text: &str) -> &str {
    let Some(body) = text.strip_suffix(HANDOFF_CLOSE) else {
        return text;
    };
    body.match_indices(HANDOFF_OPEN)
        .find(|(start, _)| {
            body[start + HANDOFF_OPEN.len()..]
                .split_once(" -->\n")
                .is_some_and(|(length, summary)| length.parse() == Ok(summary.len()))
        })
        .map_or(text, |(start, _)| &body[..start])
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
    let append = handoff_append(base_options.system_prompt_append.as_deref(), &summary);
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
    let session_start =
        crate::hooks::dispatch_session_start_for_session(&state, child_id, "tui_handoff", None)
            .await;
    Ok(Json(json!({
        "parent_session_id": parent_id,
        "session": started.summary,
        "handoff_summary": summary,
        "remote_workspace": remote_workspace,
        "hooks": {
            "session_start": session_start,
        },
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
    // Serialize the restore with mutating tools, including a timed-out
    // mutation that still owns the workspace lock on the blocking pool.
    let _workspace_lock = state
        .workspace_locks
        .acquire(id, &validated_cwd)
        .await
        .map_err(|error| crate::worktree_api::lock_error(&error))?;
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

#[utoipa::path(get, path = "/api/v1/sessions/{id}/verification", responses((status = 200, description = "Session verification configuration")))]
async fn session_verification(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let options = state.engine.session_options(id);
    let summary = state
        .engine
        .snapshot(id)
        .map_err(|error| api_error(&error))?
        .summary;
    Ok(Json(json!({
        "checks": options.verification_checks,
        "max_retries": options.verification_max_retries,
        "verification_status": summary.verification_status,
        "verification_checks": summary.verification_checks,
    })))
}

#[utoipa::path(post, path = "/api/v1/sessions/{id}/verification", request_body = VerificationBody, responses((status = 200, description = "Session verification configuration updated")))]
async fn set_session_verification(
    State(state): State<Arc<DaemonState>>,
    Path(id): Path<String>,
    Json(body): Json<VerificationBody>,
) -> ApiResult<Value> {
    let id = parse_session(&id)?;
    let options = state
        .engine
        .update_session_options(id, |options| {
            options.verification_checks = body.checks;
            options.verification_max_retries = body.max_retries;
        })
        .map_err(|error| api_error(&error))?;
    let summary = state
        .engine
        .snapshot(id)
        .map_err(|error| api_error(&error))?
        .summary;
    Ok(Json(json!({
        "session": summary,
        "checks": options.verification_checks,
        "max_retries": options.verification_max_retries,
    })))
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

    fn guard_app(allow_remote: bool, token: Option<&str>) -> (tempfile::TempDir, Router) {
        let dir = tempfile::tempdir().expect("tempdir");
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let app = router_with_settings(
            Arc::new(DaemonState::new(engine)),
            allow_remote,
            token.map(str::to_string),
        );
        (dir, app)
    }

    async fn guard_health(app: Router, headers: &[(&str, &str)]) -> (StatusCode, Value) {
        let mut builder = Request::builder().method("GET").uri("/healthz");
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        let response = app
            .oneshot(builder.body(Body::empty()).expect("request"))
            .await
            .expect("response");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("bytes");
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, body)
    }

    #[tokio::test]
    async fn guard_allows_loopback_host_without_remote_mode_or_token() {
        let (_dir, app) = guard_app(false, None);
        let (status, body) = guard_health(app, &[("host", "127.0.0.1:8899")]).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    #[tokio::test]
    async fn guard_rejects_non_loopback_host_in_loopback_mode_even_with_token() {
        let (_dir, app) = guard_app(false, Some("secret"));
        let (status, body) = guard_health(
            app,
            &[
                ("host", "my-box.tailnet.ts.net:8899"),
                ("authorization", "Bearer secret"),
            ],
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("loopback_only"));
    }

    #[tokio::test]
    async fn guard_rejects_non_loopback_host_when_remote_flag_has_no_token() {
        for token in [None, Some("   ")] {
            let (_dir, app) = guard_app(true, token);
            let (status, body) = guard_health(app, &[("host", "my-box.tailnet.ts.net:8899")]).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{token:?}: {body}");
            assert_eq!(body["code"], json!("loopback_only"));
        }
    }

    #[tokio::test]
    async fn guard_allows_well_formed_remote_hosts_in_authenticated_remote_mode() {
        for host in [
            "my-box.tailnet.ts.net:8899",
            "100.64.0.5:8899",
            "[fd7a:115c:a1e0::1]:8899",
            "custom-host:8899",
            "my-box.tailnet.ts.net",
        ] {
            let (_dir, app) = guard_app(true, Some("secret"));
            let (status, body) =
                guard_health(app, &[("host", host), ("authorization", "Bearer secret")]).await;
            assert_eq!(status, StatusCode::OK, "{host}: {body}");
        }
    }

    #[tokio::test]
    async fn guard_requires_bearer_token_in_remote_mode() {
        for auth in [None, Some("Bearer wrong"), Some("Basic secret")] {
            let (_dir, app) = guard_app(true, Some("secret"));
            let mut headers = vec![("host", "my-box.tailnet.ts.net:8899")];
            if let Some(auth) = auth {
                headers.push(("authorization", auth));
            }
            let (status, body) = guard_health(app, &headers).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{auth:?}: {body}");
            assert_eq!(body["code"], json!("invalid_api_token"));
        }
    }

    #[tokio::test]
    async fn guard_keeps_browser_protections_in_remote_mode() {
        let (_dir, app) = guard_app(true, Some("secret"));
        let (status, body) = guard_health(
            app,
            &[
                ("host", "my-box.tailnet.ts.net:8899"),
                ("authorization", "Bearer secret"),
                ("sec-fetch-site", "cross-site"),
            ],
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("cross_site_denied"));

        let (_dir, app) = guard_app(true, Some("secret"));
        let (status, body) = guard_health(
            app,
            &[
                ("host", "my-box.tailnet.ts.net:8899"),
                ("authorization", "Bearer secret"),
                ("origin", "https://evil.example"),
            ],
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("origin_denied"));

        let (_dir, app) = guard_app(true, Some("secret"));
        let (status, body) = guard_health(
            app,
            &[
                ("host", "my-box.tailnet.ts.net:8899"),
                ("authorization", "Bearer secret"),
                ("origin", "http://127.0.0.1:8899"),
                ("sec-fetch-site", "same-origin"),
            ],
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    #[tokio::test]
    async fn guard_rejects_malformed_hosts_in_remote_mode() {
        for host in [
            "evil.com/path",
            "user@evil.com",
            " evil.com",
            "evil.com ",
            "evil.com\\path",
            "evil.com?x=1",
            "evil.com#frag",
            ":8899",
            "evil.com:notaport",
            "evil.com:0",
            "evil.com:00000",
            "evil.com:99999",
            "[fd7a::1",
            "evil..com",
            ".",
        ] {
            let (_dir, app) = guard_app(true, Some("secret"));
            let (status, body) =
                guard_health(app, &[("host", host), ("authorization", "Bearer secret")]).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{host:?}: {body}");
            assert_eq!(body["code"], json!("loopback_only"), "{host:?}: {body}");
        }
    }

    #[test]
    fn evaluate_http_guard_checks_settings_without_environment() {
        let mut headers = HeaderMap::new();
        headers.insert("host", "my-box.tailnet.ts.net:8899".parse().expect("host"));
        assert_eq!(
            evaluate_http_guard(&headers, false, Some("secret")),
            Err(GuardRejection::InvalidApiToken)
        );
        headers.insert(
            "authorization",
            "Bearer secret".parse().expect("authorization"),
        );
        assert_eq!(
            evaluate_http_guard(&headers, false, Some("secret")),
            Err(GuardRejection::LoopbackOnly)
        );
        assert_eq!(
            evaluate_http_guard(&headers, true, None),
            Err(GuardRejection::LoopbackOnly)
        );
        assert_eq!(
            evaluate_http_guard(&headers, true, Some("  ")),
            Err(GuardRejection::LoopbackOnly)
        );
        assert_eq!(evaluate_http_guard(&headers, true, Some("secret")), Ok(()));
    }

    #[test]
    fn remote_host_validator_rejects_control_characters_and_whitespace() {
        for host in [
            "evil.com\n",
            "evil.com\r",
            "evil.com\0",
            "\tevil.com",
            "evil .com",
            "evil.com\\",
            "@evil.com",
            "evil.com/path",
        ] {
            assert!(!host_is_valid_remote(host), "{host:?}");
        }
        for host in [
            "my-box.tailnet.ts.net:8899",
            "100.64.0.5:8899",
            "[fd7a:115c:a1e0::1]:8899",
            "localhost:8899",
            "[::1]:8899",
        ] {
            assert!(host_is_valid_remote(host), "{host:?}");
        }
    }

    #[test]
    fn remote_host_validator_counts_dns_limit_after_port() {
        let long_name = format!(
            "{}.{}.{}.{}",
            "a".repeat(63),
            "b".repeat(63),
            "c".repeat(63),
            "d".repeat(61)
        );
        assert_eq!(long_name.len(), 253);
        assert!(host_is_valid_remote(&long_name), "{long_name}");
        assert!(host_is_valid_remote(&format!("{long_name}:8899")));
        assert!(!host_is_valid_remote(&format!("{long_name}e:8899")));
    }

    #[test]
    fn remote_host_validator_allows_one_trailing_dns_root_dot() {
        for host in [
            "my-box.tailnet.ts.net.:8899",
            "my-box.tailnet.ts.net.",
            "custom-host.:8899",
        ] {
            assert!(host_is_valid_remote(host), "{host:?}");
        }
        for host in [
            "evil..com",
            "evil..com:8899",
            ".",
            ".:8899",
            "..",
            "..:8899",
        ] {
            assert!(!host_is_valid_remote(host), "{host:?}");
        }
    }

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

    #[test]
    fn handoff_append_keeps_operator_text_that_mentions_the_markers() {
        for operator in [
            "Keep literal <handoff-summary> in examples. Always run tests.",
            "Keep literal <!-- fcode:handoff --> in examples. Always run tests.",
        ] {
            let first = handoff_append(Some(operator), "first");
            let second = handoff_append(Some(&first), "second <!-- /fcode:handoff --> tail");
            let third = handoff_append(Some(&second), "third");
            assert!(third.starts_with(operator), "{third}");
            assert!(third.contains("third"), "{third}");
            assert!(!third.contains("first"), "{third}");
            assert!(!third.contains("second"), "{third}");
            assert!(!third.contains("tail"), "{third}");
        }
    }

    #[test]
    fn handoff_append_keeps_an_operator_written_marker_pair() {
        for operator in [
            "Never emit <!-- fcode:handoff --> or <!-- /fcode:handoff --> yourself. Always run tests.",
            "Never emit this:\n<!-- fcode:handoff len=1 -->\nexample\n<!-- /fcode:handoff -->",
        ] {
            let first = handoff_append(Some(operator), "first");
            assert!(first.starts_with(operator), "{first}");
            let second = handoff_append(Some(&first), "second");
            assert!(second.starts_with(operator), "{second}");
            assert!(!second.contains("first"), "{second}");
        }
    }

    #[test]
    fn handoff_append_leaves_ordinary_marker_names_intact() {
        let append = handoff_append(None, "Read docs/fcode:handoff.md");
        assert!(append.contains("Read docs/fcode:handoff.md"), "{append}");
    }

    #[tokio::test]
    async fn repeated_handoff_does_not_stack_earlier_summaries() {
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
                "system_prompt_append": "workspace rule",
            })),
        )
        .await;
        let mut current = created["session"]["id"].as_str().expect("id").to_string();
        let mut parent = String::new();
        for _ in 0..3 {
            parent.clone_from(&current);
            let handoff = call_json(
                app.clone(),
                "POST",
                &format!("/api/v1/sessions/{current}/handoff"),
                Some(json!({})),
            )
            .await;
            current = handoff["session"]["id"].as_str().expect("id").to_string();
        }
        let append = state
            .engine
            .session_options(current.parse().expect("uuid"))
            .system_prompt_append
            .expect("append");
        assert!(append.contains("workspace rule"), "{append}");
        assert_eq!(
            append.matches("Handoff from session").count(),
            1,
            "{append}"
        );
        assert!(
            append.contains(&format!("Handoff from session `{parent}`")),
            "{append}"
        );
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
                attempts: 1,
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

        let (status, _) = api_error(&CoreError::ToolTimedOut("tool deadline".into()));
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

    fn install_session_start_hook(state: &DaemonState, stdout_prefix: &str) {
        // Windows has no stock `sh`, and a first launch of the AppContainer
        // sandbox helper for a fresh temp workspace can spend longer granting
        // read-only toolchain roots than the 5s hook budget allows. Exercise
        // the same HTTP report wiring there with a declarative hook; Unix
        // keeps the executable-hook path that captures stdout.
        #[cfg(windows)]
        let manifest_text = format!(
            r#"name = "hooks-demo"
version = "1.0.0"
description = "lifecycle hook demo"
capabilities = ["hooks.lifecycle", "process"]

[[hooks]]
name = "session-start"
event = "session_start"
action = "warn"
message = "{stdout_prefix} session_start"
"#
        );
        #[cfg(not(windows))]
        let manifest_text = format!(
            r#"name = "hooks-demo"
version = "1.0.0"
description = "lifecycle hook demo"
capabilities = ["hooks.lifecycle", "process"]

[[hooks]]
name = "session-start"
event = "session_start"
action = "warn"
executable = "sh"
args = ["-c", "printf \"{stdout_prefix} %s\" \"$FCODE_HOOK_EVENT\""]
timeout_ms = 5000
"#
        );
        let manifest = fcode_plugin::parse_manifest(&manifest_text).expect("hook manifest");
        let mut runtime = state.plugins.write().expect("plugins lock");
        runtime.register(
            manifest,
            std::path::PathBuf::from("/plugins/hooks-demo"),
            "test",
            true,
        );
        runtime.start_all().expect("start hook plugin");
    }

    #[tokio::test]
    async fn create_session_returns_session_start_hook_report() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let state = Arc::new(DaemonState::new(engine));
        install_session_start_hook(&state, "session");

        let app = router(state);
        let response = call_json(
            app,
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": workspace.path().to_string_lossy(),
                "model": "mock-provider/model",
                "title": "hooked",
            })),
        )
        .await;

        let session_start = &response["hooks"]["session_start"];
        assert_eq!(session_start["event"], "session_start");
        assert_eq!(session_start["blocked"], false);
        assert_eq!(session_start["results"][0]["ok"], true);
        assert_eq!(session_start["results"][0]["plugin"], "hooks-demo");
        assert!(
            session_start["results"][0]["message"]
                .as_str()
                .is_some_and(|message| message.contains("session session_start")),
            "unexpected hook report: {session_start}"
        );
    }

    #[tokio::test]
    async fn handoff_dispatches_session_start_hook_report() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open engine");
        let state = Arc::new(DaemonState::new(engine));
        install_session_start_hook(&state, "handoff");

        let app = router(state.clone());
        let created = call_json(
            app.clone(),
            "POST",
            "/api/v1/sessions",
            Some(json!({
                "cwd": workspace.path().to_string_lossy(),
                "model": "mock-provider/model",
                "title": "parent",
            })),
        )
        .await;
        let parent = created["session"]["id"].as_str().expect("parent id");

        let handoff = call_json(
            app,
            "POST",
            &format!("/api/v1/sessions/{parent}/handoff"),
            Some(json!({ "title": "child-handoff" })),
        )
        .await;

        let session_start = &handoff["hooks"]["session_start"];
        assert_eq!(session_start["event"], "session_start");
        assert_eq!(session_start["blocked"], false);
        assert_eq!(session_start["results"][0]["plugin"], "hooks-demo");
        assert!(
            session_start["results"][0]["message"]
                .as_str()
                .is_some_and(|message| message.contains("handoff session_start")),
            "unexpected hook report: {session_start}"
        );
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

    /// `GET /api/v1/sessions` omits verbose verification check output while the
    /// per-session snapshot retains it (list projection stays frame-safe).
    #[tokio::test]
    async fn list_sessions_omits_verbose_verification_output_but_snapshot_retains_it() {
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
                "title": "Verification output projection",
                "verification_checks": [
                    {
                        "name": "echo",
                        "program": "sh",
                        "args": ["-lc", "printf 'hello-from-check'"]
                    }
                ]
            })),
        )
        .await;
        let id = created["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string();

        let prompted = call_json(
            app.clone(),
            "POST",
            &format!("/api/v1/sessions/{id}/prompt"),
            Some(json!({ "text": "run checks" })),
        )
        .await;
        assert_eq!(prompted["stop"], json!("failed"), "{prompted}");
        assert_eq!(
            prompted["verificationStatus"],
            json!("failed"),
            "{prompted}"
        );
        let prompted_output = prompted["verificationChecks"][0]["output"]
            .as_str()
            .unwrap_or_default();
        assert!(
            !prompted_output.is_empty(),
            "prompt outcome should include check output: {prompted}"
        );

        let listed = call_json(app.clone(), "GET", "/api/v1/sessions", None).await;
        let sessions = listed["sessions"].as_array().expect("sessions array");
        assert_eq!(sessions.len(), 1);
        let listed_check = &sessions[0]["verification_checks"][0];
        assert_eq!(listed_check["name"], json!("echo"));
        assert!(
            listed_check["output"].is_null() || listed_check["output"] == json!(""),
            "list projection must omit verbose output: {listed}"
        );

        let snapshot = call_json(app, "GET", &format!("/api/v1/sessions/{id}"), None).await;
        let snapshot_check = &snapshot["summary"]["verification_checks"][0];
        assert_eq!(snapshot_check["name"], json!("echo"));
        let snapshot_output = snapshot_check["output"].as_str().unwrap_or_default();
        assert_eq!(
            snapshot_output, prompted_output,
            "per-session snapshot must retain verbose output: {snapshot}"
        );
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
