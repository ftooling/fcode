// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! HTTP surface for the daemon telemetry ledger.
//!
//! Three ledger routes (`summary`, `export`, `record`) plus an explicit,
//! opt-in `push` route. Shipping spans to a remote OTLP collector is never
//! implicit: the push route fails closed unless `telemetry_export_traces` is
//! enabled *and* the configured endpoint is either `https://` or loopback
//! `http://` (`127.0.0.1`, `localhost`, `::1`).

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use fcode_memory::{TelemetrySpanRecord, TelemetryStore, estimate_cost_usd};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::state::DaemonState;

/// Operations accepted by [`TelemetrySpanRecord::operation`].
const OPERATIONS: [&str; 4] = ["chat", "tool", "swarm", "key_rotation"];

fn normalize_operation(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "chat" | "chat_step" | "automation" | "automation_run" => Some("chat"),
        "tool" | "tool_call" => Some("tool"),
        "swarm" | "swarm_run" => Some("swarm"),
        "key_rotation" | "rotation" => Some("key_rotation"),
        _ => None,
    }
}

/// Default number of spans returned by `GET /api/v1/telemetry/export`.
const DEFAULT_EXPORT_LIMIT: usize = 200;

/// Hard upper bound so a single request cannot serialize the whole ledger.
const MAX_EXPORT_LIMIT: usize = 2_000;

/// Spans considered by an opt-in push.
const PUSH_EXPORT_LIMIT: usize = 500;

/// Network budget for the opt-in OTLP push.
const PUSH_TIMEOUT: Duration = Duration::from_secs(10);

/// JSON error envelope used by every telemetry route.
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

    fn internal(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: message.into(),
        }
    }

    fn bad_gateway(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({ "ok": false, "error": self.message })),
        )
            .into_response()
    }
}

/// Locks the shared store, recovering from a poisoned mutex instead of
/// poisoning every later telemetry request.
fn lock_telemetry(telemetry: &Mutex<TelemetryStore>) -> MutexGuard<'_, TelemetryStore> {
    telemetry
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Best-effort span recorder.
///
/// Never propagates failures to the caller: telemetry must not take down the
/// agent loop, so a storage error is logged and dropped.
pub fn record_telemetry(telemetry: &Mutex<TelemetryStore>, span: TelemetrySpanRecord) {
    let store = lock_telemetry(telemetry);
    match store.record_span(&span) {
        Ok(()) => {
            tracing::trace!(
                span_id = %span.id,
                operation = %span.operation,
                "telemetry span recorded"
            );
        }
        Err(error) => {
            tracing::warn!(
                span_id = %span.id,
                operation = %span.operation,
                %error,
                "telemetry span was not persisted"
            );
        }
    }
}

/// Telemetry access required by the HTTP handlers.
///
/// Implemented for [`DaemonState`] (and anything behind an [`Arc`]) so the
/// routes can be exercised in tests without materializing a full daemon.
pub trait TelemetryAccess {
    /// Shared telemetry ledger.
    fn telemetry(&self) -> &Mutex<TelemetryStore>;

    /// Opt-in telemetry configuration as `(export_enabled, endpoint)`.
    ///
    /// A missing or unreadable settings file degrades to "export disabled".
    fn telemetry_config(&self) -> (bool, Option<String>) {
        match fcode_provider::config_store::load_settings() {
            Ok(settings) => (settings.telemetry_enabled, settings.otlp_endpoint),
            Err(error) => {
                tracing::warn!(
                    %error,
                    "could not read telemetry settings; treating export as disabled"
                );
                (false, None)
            }
        }
    }
}

impl TelemetryAccess for DaemonState {
    fn telemetry(&self) -> &Mutex<TelemetryStore> {
        &self.telemetry
    }
}

impl<T> TelemetryAccess for Arc<T>
where
    T: TelemetryAccess + ?Sized,
{
    fn telemetry(&self) -> &Mutex<TelemetryStore> {
        (**self).telemetry()
    }

    fn telemetry_config(&self) -> (bool, Option<String>) {
        (**self).telemetry_config()
    }
}

/// Builds the telemetry router for the daemon state.
pub fn router() -> Router<Arc<DaemonState>> {
    routes()
}

fn routes<S>() -> Router<S>
where
    S: TelemetryAccess + Clone + Send + Sync + 'static,
{
    Router::new()
        .route("/api/v1/telemetry/summary", get(summary::<S>))
        .route("/api/v1/telemetry/export", get(export::<S>))
        .route("/api/v1/telemetry/record", post(record::<S>))
        .route("/api/v1/telemetry/push", post(push::<S>))
}

#[derive(Debug, Deserialize)]
struct SummaryQuery {
    #[serde(default)]
    session_id: Option<String>,
}

async fn summary<S>(
    State(state): State<S>,
    Query(query): Query<SummaryQuery>,
) -> Result<Json<Value>, ApiError>
where
    S: TelemetryAccess + Clone + Send + Sync + 'static,
{
    let (summary, span_count) = {
        let store = lock_telemetry(state.telemetry());
        let summary = store
            .summary(query.session_id.as_deref())
            .map_err(|error| ApiError::internal(format!("telemetry summary failed: {error}")))?;
        let span_count = store
            .span_count()
            .map_err(|error| ApiError::internal(format!("telemetry span count failed: {error}")))?;
        (summary, span_count)
    };

    let (otlp_enabled, otlp_endpoint) = state.telemetry_config();

    Ok(Json(json!({
        "summary": summary,
        "span_count": span_count,
        "otlp_enabled": otlp_enabled,
        "otlp_endpoint": otlp_endpoint,
    })))
}

#[derive(Debug, Deserialize)]
struct ExportQuery {
    #[serde(default)]
    limit: Option<usize>,
}

async fn export<S>(
    State(state): State<S>,
    Query(query): Query<ExportQuery>,
) -> Result<Json<Value>, ApiError>
where
    S: TelemetryAccess + Clone + Send + Sync + 'static,
{
    let limit = query
        .limit
        .unwrap_or(DEFAULT_EXPORT_LIMIT)
        .clamp(1, MAX_EXPORT_LIMIT);

    let payload = {
        let store = lock_telemetry(state.telemetry());
        store
            .export_otlp_json(limit)
            .map_err(|error| ApiError::internal(format!("OTLP export failed: {error}")))?
    };

    Ok(Json(payload))
}

fn default_ok() -> bool {
    true
}

#[derive(Debug, Deserialize)]
struct RecordPayload {
    #[serde(default)]
    session_id: Option<String>,
    provider: String,
    model: String,
    #[serde(default)]
    operation: Option<String>,
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    estimated_cost_usd: f64,
    #[serde(default)]
    latency_ms: u64,
    #[serde(default)]
    tool_calls: u64,
    #[serde(default)]
    tool_errors: u64,
    #[serde(default)]
    key_rotations: u64,
    #[serde(default = "default_ok")]
    ok: bool,
}

async fn record<S>(
    State(state): State<S>,
    Json(payload): Json<RecordPayload>,
) -> Result<Json<Value>, ApiError>
where
    S: TelemetryAccess + Clone + Send + Sync + 'static,
{
    let raw_op = payload.operation.unwrap_or_else(|| "chat".to_string());

    let Some(normalized) = normalize_operation(&raw_op) else {
        return Err(ApiError::bad_request(format!(
            "unsupported telemetry operation `{raw_op}`; expected one of: {}",
            OPERATIONS.join(", ")
        )));
    };
    let operation = normalized.to_string();

    let estimated_cost_usd = if payload.estimated_cost_usd > 0.0 {
        payload.estimated_cost_usd
    } else {
        estimate_cost_usd(&payload.model, payload.input_tokens, payload.output_tokens)
    };

    let span = TelemetrySpanRecord {
        id: uuid::Uuid::now_v7().to_string(),
        session_id: payload
            .session_id
            .filter(|session| !session.trim().is_empty())
            .unwrap_or_else(|| "unscoped".to_string()),
        provider: payload.provider,
        model: payload.model,
        operation,
        input_tokens: payload.input_tokens,
        output_tokens: payload.output_tokens,
        estimated_cost_usd,
        latency_ms: payload.latency_ms,
        tool_calls: payload.tool_calls,
        tool_errors: payload.tool_errors,
        key_rotations: payload.key_rotations,
        ok: payload.ok,
        created_at: jiff::Timestamp::now().to_string(),
    };

    record_telemetry(state.telemetry(), span);

    Ok(Json(json!({ "ok": true })))
}

async fn push<S>(State(state): State<S>) -> Result<Json<Value>, ApiError>
where
    S: TelemetryAccess + Clone + Send + Sync + 'static,
{
    let (enabled, endpoint) = state.telemetry_config();

    if !enabled {
        return Err(ApiError::bad_request(
            "telemetry export is disabled; enable `telemetry_export_traces` to push spans",
        ));
    }

    let endpoint = endpoint
        .filter(|endpoint| !endpoint.trim().is_empty())
        .ok_or_else(|| ApiError::bad_request("no telemetry OTLP endpoint is configured"))?;

    let url = validate_endpoint(&endpoint)?;

    let payload = {
        let store = lock_telemetry(state.telemetry());
        store
            .export_otlp_json(PUSH_EXPORT_LIMIT)
            .map_err(|error| ApiError::internal(format!("OTLP export failed: {error}")))?
    };

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(PUSH_TIMEOUT)
        .build()
        .map_err(|error| {
            ApiError::internal(format!("could not build telemetry HTTP client: {error}"))
        })?;

    let response = client
        .post(url)
        .json(&payload)
        .send()
        .await
        .map_err(|error| ApiError::bad_gateway(format!("OTLP push failed: {error}")))?;

    let status = response.status();

    if !status.is_success() {
        return Err(ApiError::bad_gateway(format!(
            "OTLP endpoint rejected the export with status {}",
            status.as_u16()
        )));
    }

    Ok(Json(json!({ "ok": true, "status": status.as_u16() })))
}

/// Accepts `https://` anywhere and `http://` only for loopback hosts.
fn validate_endpoint(endpoint: &str) -> Result<reqwest::Url, ApiError> {
    let url = reqwest::Url::parse(endpoint.trim())
        .map_err(|_| ApiError::bad_request("telemetry endpoint is not a valid URL"))?;

    let host = url
        .host_str()
        .ok_or_else(|| ApiError::bad_request("telemetry endpoint has no host"))?;

    // `Url::host_str` renders IPv6 hosts between brackets.
    let host = host.trim_start_matches('[').trim_end_matches(']');

    let is_loopback = host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .map(|address| address.is_loopback())
            .unwrap_or(false);

    let allowed = match url.scheme() {
        "https" => true,
        "http" => is_loopback,
        _ => false,
    };

    if !allowed {
        return Err(ApiError::bad_request(
            "telemetry endpoint must use https:// or loopback http://",
        ));
    }

    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use tower::ServiceExt;

    const BODY_LIMIT: usize = 1 << 20;

    struct TestState {
        telemetry: Mutex<TelemetryStore>,
        config: (bool, Option<String>),
    }

    impl TelemetryAccess for TestState {
        fn telemetry(&self) -> &Mutex<TelemetryStore> {
            &self.telemetry
        }

        fn telemetry_config(&self) -> (bool, Option<String>) {
            self.config.clone()
        }
    }

    fn test_app(config: (bool, Option<String>)) -> Router {
        let state = Arc::new(TestState {
            telemetry: Mutex::new(
                TelemetryStore::open_in_memory().expect("open in-memory telemetry"),
            ),
            config,
        });

        routes::<Arc<TestState>>().with_state(state)
    }

    async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
        let response = app.clone().oneshot(request).await.expect("router call");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), BODY_LIMIT)
            .await
            .expect("response body");
        let value = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).expect("json response body")
        };
        (status, value)
    }

    fn post_json(uri: &str, body: &Value) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .expect("request")
    }

    fn post_empty(uri: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .body(Body::empty())
            .expect("request")
    }

    fn get_request(uri: &str) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .body(Body::empty())
            .expect("request")
    }

    #[tokio::test]
    async fn record_summary_export_round_trip() {
        let app = test_app((false, None));

        let span = json!({
            "session_id": "ses-telemetry-roundtrip",
            "provider": "mock-provider",
            "model": "mock-model-fast",
            "operation": "chat_step",
            "input_tokens": 1_200,
            "output_tokens": 300,
            "latency_ms": 480,
            "tool_calls": 2,
            "tool_errors": 0,
            "ok": true,
        });

        let (status, body) = send(&app, post_json("/api/v1/telemetry/record", &span)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["ok"], json!(true));

        let (status, body) = send(
            &app,
            get_request("/api/v1/telemetry/summary?session_id=ses-telemetry-roundtrip"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["span_count"], json!(1));
        assert_eq!(body["otlp_enabled"], json!(false));
        assert_eq!(body["otlp_endpoint"], Value::Null);
        assert!(
            body["summary"].is_object(),
            "summary must be a serialized TelemetrySummary"
        );

        let (status, body) = send(&app, get_request("/api/v1/telemetry/export?limit=10")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.is_object(), "export must return an OTLP JSON document");
        assert!(
            body.get("resourceSpans").is_some(),
            "export must expose OTLP resourceSpans"
        );
    }

    #[tokio::test]
    async fn record_rejects_unknown_operation() {
        let app = test_app((false, None));

        let span = json!({
            "session_id": "ses-telemetry-roundtrip",
            "provider": "mock-provider",
            "model": "mock-model-fast",
            "operation": "definitely_not_an_operation",
        });

        let (status, body) = send(&app, post_json("/api/v1/telemetry/record", &span)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["ok"], json!(false));
    }

    #[tokio::test]
    async fn push_fails_closed_when_export_is_disabled() {
        let app = test_app((
            false,
            Some("https://otel.example.com/v1/traces".to_string()),
        ));

        let (status, body) = send(&app, post_empty("/api/v1/telemetry/push")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["ok"], json!(false));
    }

    #[tokio::test]
    async fn push_fails_closed_without_endpoint() {
        let app = test_app((true, None));

        let (status, body) = send(&app, post_empty("/api/v1/telemetry/push")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["ok"], json!(false));
    }

    #[tokio::test]
    async fn push_rejects_unsafe_endpoints() {
        for endpoint in [
            "http://10.1.2.3:4318/v1/traces",
            "http://example.com/v1/traces",
            "http://192.168.0.10:4318/v1/traces",
            "ftp://127.0.0.1/v1/traces",
            "not-a-url",
        ] {
            let app = test_app((true, Some(endpoint.to_string())));

            let (status, body) = send(&app, post_empty("/api/v1/telemetry/push")).await;
            assert_eq!(
                status,
                StatusCode::BAD_REQUEST,
                "endpoint `{endpoint}` must be rejected"
            );
            assert_eq!(body["ok"], json!(false));
        }
    }

    #[test]
    fn endpoint_validation_allows_https_and_loopback_http() {
        for endpoint in [
            "https://otel.example.com/v1/traces",
            "http://127.0.0.1:4318/v1/traces",
            "http://localhost:4318/v1/traces",
            "http://[::1]:4318/v1/traces",
        ] {
            assert!(
                validate_endpoint(endpoint).is_ok(),
                "endpoint `{endpoint}` should be allowed"
            );
        }
    }
}
