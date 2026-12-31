// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Host-only remote pairing endpoints and signed device request authentication.
//!
//! Pairing, device listing, and revocation are strictly local-owner operations.
//! Paired devices authenticate with short-lived Ed25519 signatures over a
//! canonical HTTP request transcript and can reach only the session routes
//! enumerated in `action_required_scope`.

use std::sync::{Arc, Mutex};

use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::Json;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use fcode_remote::{
    DEFAULT_PAIRING_TTL, DeviceEnrollment, DeviceKeyPair, DeviceRegistry, PairingStore,
    RemoteAuditEvent, RemoteError, RemoteScope, action_required_scope, sign_reconnect_challenge,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::http::ApiError;
use crate::state::{DaemonState, ReplayCache};

/// Device identity header.
pub const DEVICE_ID_HEADER: &str = "x-fcode-device-id";
/// Unix millisecond timestamp header for a signed device request.
pub const DEVICE_TIMESTAMP_HEADER: &str = "x-fcode-device-timestamp";
/// Random per-request nonce header.
pub const DEVICE_NONCE_HEADER: &str = "x-fcode-device-nonce";
/// Hex-encoded Ed25519 signature header.
pub const DEVICE_SIGNATURE_HEADER: &str = "x-fcode-device-signature";

const REQUEST_DOMAIN: &[u8] = b"fcode-remote-http-request-v2";
/// Maximum accepted clock skew in either direction, in milliseconds.
pub const MAX_REQUEST_SKEW_MS: u64 = 60_000;
/// Maximum request body size buffered for signed device authentication,
/// matching the daemon JSON body limit.
pub const MAX_REMOTE_SIGNED_BODY_BYTES: usize = 2 * 1024 * 1024;
const MIN_NONCE_LEN: usize = 7;
const MAX_NONCE_LEN: usize = 128;
const MAX_REPLAY_ENTRIES_PER_DEVICE: usize = 4096;

/// Current Unix time in milliseconds via `jiff`.
#[must_use]
pub fn now_unix_ms() -> u64 {
    u64::try_from(jiff::Timestamp::now().as_millisecond()).unwrap_or(0)
}

/// Whether a request carries any device authentication header.
#[must_use]
pub fn has_device_auth_headers(headers: &HeaderMap) -> bool {
    [
        DEVICE_ID_HEADER,
        DEVICE_TIMESTAMP_HEADER,
        DEVICE_NONCE_HEADER,
        DEVICE_SIGNATURE_HEADER,
    ]
    .iter()
    .any(|name| headers.contains_key(*name))
}

/// Whether a path belongs to the local-owner pairing and device management API.
#[must_use]
pub fn is_host_only_remote_path(path: &str) -> bool {
    path == "/api/v1/remote" || path.starts_with("/api/v1/remote/")
}

/// Classification of an HTTP route for a paired remote device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteRoute {
    /// Allowed for any active paired device without an extra scope action.
    Open,
    /// Allowed only when the device scope permits this action id.
    Action(&'static str),
    /// Never reachable by a paired device, even with the static bearer token.
    HostOnly,
}

/// Resolve the remote action required for a method and path. Unknown routes
/// fail closed as `HostOnly`.
#[must_use]
pub fn remote_route_action(method: &Method, path: &str) -> RemoteRoute {
    match (method.as_str(), path) {
        ("GET", "/healthz") => RemoteRoute::Open,
        ("GET", "/api/v1/sessions") => RemoteRoute::Action("sessions.list"),
        ("GET", "/api/v1/sessions/{id}") => RemoteRoute::Action("sessions.read"),
        ("GET", "/api/v1/sessions/{id}/events") => RemoteRoute::Action("events.follow"),
        ("GET", "/api/v1/sessions/{id}/stream") => RemoteRoute::Action("events.stream"),
        ("GET", "/api/v1/sessions/{id}/spend") => RemoteRoute::Action("sessions.read"),
        ("GET", "/api/v1/sessions/{id}/turn") => RemoteRoute::Action("sessions.read"),
        ("GET", "/api/v1/sessions/{id}/mcp") => RemoteRoute::Action("sessions.read"),
        ("GET", "/api/v1/sessions/{id}/checkpoints") => RemoteRoute::Action("sessions.read"),
        ("GET", "/api/v1/sessions/{id}/workspace-baseline") => RemoteRoute::Action("sessions.read"),
        ("GET", "/api/v1/sessions/{id}/permission") => RemoteRoute::Action("sessions.read"),
        ("POST", "/api/v1/sessions/{id}/prompt") => RemoteRoute::Action("prompt.submit"),
        ("POST", "/api/v1/sessions/{id}/cancel") => RemoteRoute::Action("turn.cancel"),
        ("POST", "/api/v1/sessions/{id}/approvals") => RemoteRoute::Action("approval.resolve"),
        _ => RemoteRoute::HostOnly,
    }
}

fn session_detail_path(path: &str, suffix: &str) -> bool {
    let Some(stem) = path.strip_suffix(suffix) else {
        return false;
    };
    let Some(id) = stem.strip_prefix("/api/v1/sessions/") else {
        return false;
    };
    !id.is_empty() && !id.contains('/')
}

fn resolved_remote_route(method: &Method, path: &str) -> RemoteRoute {
    let route = remote_route_action(method, path);
    if route != RemoteRoute::HostOnly {
        return route;
    }
    if path.starts_with("/api/v1/sessions/") {
        for suffix in [
            "/events",
            "/stream",
            "/spend",
            "/turn",
            "/mcp",
            "/checkpoints",
            "/workspace-baseline",
            "/permission",
            "/prompt",
            "/cancel",
            "/approvals",
        ] {
            if session_detail_path(path, suffix) {
                let method_ok = match suffix {
                    "/prompt" | "/cancel" | "/approvals" => method == Method::POST,
                    _ => method == Method::GET,
                };
                if !method_ok {
                    return RemoteRoute::HostOnly;
                }
                let placeholder = format!("/api/v1/sessions/{{id}}{suffix}");
                return remote_route_action(method, &placeholder);
            }
        }
        if method == Method::GET && session_detail_path(path, "") {
            return RemoteRoute::Action("sessions.read");
        }
    }
    RemoteRoute::HostOnly
}

/// Lowercase hex SHA-256 digest of a request body.
#[must_use]
pub fn body_sha256_hex(body: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    hex_encode(&Sha256::digest(body))
}

/// Build the canonical, length-prefixed transcript signed by a paired device.
#[must_use]
pub fn device_request_transcript(
    method: &str,
    path_and_query: &str,
    body_sha256_hex: &str,
    timestamp_ms: u64,
    nonce: &str,
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(
        REQUEST_DOMAIN.len()
            + 5 * 8
            + method.len()
            + path_and_query.len()
            + body_sha256_hex.len()
            + 24
            + nonce.len(),
    );
    transcript.extend_from_slice(REQUEST_DOMAIN);
    append_length_prefixed(&mut transcript, method.to_ascii_uppercase().as_bytes());
    append_length_prefixed(&mut transcript, path_and_query.as_bytes());
    append_length_prefixed(&mut transcript, body_sha256_hex.as_bytes());
    append_length_prefixed(&mut transcript, timestamp_ms.to_string().as_bytes());
    append_length_prefixed(&mut transcript, nonce.as_bytes());
    transcript
}

fn append_length_prefixed(transcript: &mut Vec<u8>, value: &[u8]) {
    transcript.extend_from_slice(&(value.len() as u64).to_be_bytes());
    transcript.extend_from_slice(value);
}

/// Sign one canonical HTTP request with a device's Ed25519 key. Returns a
/// lowercase hex signature suitable for `x-fcode-device-signature`.
#[must_use]
pub fn sign_device_request(
    keypair: &DeviceKeyPair,
    method: &str,
    path_and_query: &str,
    body_sha256_hex: &str,
    timestamp_ms: u64,
    nonce: &str,
) -> String {
    let transcript =
        device_request_transcript(method, path_and_query, body_sha256_hex, timestamp_ms, nonce);
    let signature = sign_reconnect_challenge(keypair, &transcript);
    hex_encode(&signature)
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

fn hex_decode(input: &str) -> Option<Vec<u8>> {
    if !input.len().is_multiple_of(2) {
        return None;
    }
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let high = hex_nibble(pair[0])?;
        let low = hex_nibble(pair[1])?;
        out.push((high << 4) | low);
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Failure reason for a signed device request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceAuthError {
    Disabled,
    InvalidHeaders,
    BodyTooLarge,
    ExpiredTimestamp,
    Replay,
    InvalidSignature,
    DeviceRevoked,
    UnknownDevice,
    TransientIo,
    HostOnlyRoute,
    ScopeDenied,
}

impl DeviceAuthError {
    /// HTTP status for this failure.
    #[must_use]
    pub fn status(self) -> StatusCode {
        match self {
            Self::Disabled | Self::HostOnlyRoute | Self::ScopeDenied => StatusCode::FORBIDDEN,
            Self::BodyTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::TransientIo => StatusCode::SERVICE_UNAVAILABLE,
            Self::InvalidHeaders
            | Self::ExpiredTimestamp
            | Self::Replay
            | Self::InvalidSignature
            | Self::DeviceRevoked
            | Self::UnknownDevice => StatusCode::UNAUTHORIZED,
        }
    }

    /// Stable machine-readable error code.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Disabled => "remote_disabled",
            Self::InvalidHeaders | Self::InvalidSignature => "invalid_device_auth",
            Self::BodyTooLarge => "device_auth_body_too_large",
            Self::ExpiredTimestamp => "device_auth_expired",
            Self::Replay => "device_auth_replay",
            Self::DeviceRevoked => "device_revoked",
            Self::UnknownDevice => "unknown_device",
            Self::TransientIo => "device_registry_unavailable",
            Self::HostOnlyRoute => "host_only_route",
            Self::ScopeDenied => "remote_scope_denied",
        }
    }

    /// Human-readable message.
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::Disabled => "remote device access is not initialized on this daemon",
            Self::InvalidHeaders => "malformed device authentication headers",
            Self::BodyTooLarge => "device request body exceeds the signed request body limit",
            Self::ExpiredTimestamp => "device request timestamp outside the accepted window",
            Self::Replay => "device request nonce was already used",
            Self::InvalidSignature => "device request signature verification failed",
            Self::DeviceRevoked => "paired device has been revoked",
            Self::UnknownDevice => "device is not present in the registry",
            Self::TransientIo => "device registry is temporarily unavailable",
            Self::HostOnlyRoute => "paired devices cannot call local-owner routes",
            Self::ScopeDenied => "device scope does not permit this action",
        }
    }
}

/// Authenticated remote device identity attached to the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedDevice {
    pub device_id: String,
    pub scope: RemoteScope,
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn record_replay(
    cache: &Mutex<ReplayCache>,
    device_id: &str,
    nonce: &str,
    now_ms: u64,
) -> Result<(), DeviceAuthError> {
    let mut guard = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entries = guard.entry(device_id.to_string()).or_default();
    // Retain the entry through its last accepted millisecond; at the boundary
    // `expires_at_ms == now_ms` the original signed request is still within
    // MAX_REQUEST_SKEW_MS and must remain blocked as a replay.
    entries.retain(|_, expires_at_ms| *expires_at_ms >= now_ms);
    if entries.contains_key(nonce) {
        return Err(DeviceAuthError::Replay);
    }
    if entries.len() >= MAX_REPLAY_ENTRIES_PER_DEVICE {
        return Err(DeviceAuthError::InvalidHeaders);
    }
    entries.insert(
        nonce.to_string(),
        now_ms.saturating_add(MAX_REQUEST_SKEW_MS.saturating_mul(2)),
    );
    Ok(())
}

pub(crate) fn append_audit_event(
    remote_audit: &Mutex<Option<fcode_remote::RemoteAuditLog>>,
    event: &RemoteAuditEvent,
) -> Result<(), RemoteError> {
    let audit = remote_audit
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match audit.as_ref() {
        Some(log) => log.append(event),
        None => Ok(()),
    }
}

/// Append an audit event on the blocking pool so disk `sync_all` work never
/// stalls an async worker thread.
pub(crate) async fn audit_event(
    state: &DaemonState,
    event: &RemoteAuditEvent,
) -> Result<(), RemoteError> {
    let remote_audit = Arc::clone(&state.remote_audit);
    let event = event.clone();
    tokio::task::spawn_blocking(move || append_audit_event(&remote_audit, &event))
        .await
        .map_err(|error| {
            RemoteError::Io(std::io::Error::other(format!(
                "audit append task failed: {error}"
            )))
        })?
}

/// Synchronous audit append for non-async background callers.
pub(crate) fn audit_event_blocking(
    state: &DaemonState,
    event: &RemoteAuditEvent,
) -> Result<(), RemoteError> {
    append_audit_event(&state.remote_audit, event)
}

/// Authenticate and authorize a signed device request. Revocation is checked
/// against the latest on-disk registry before and after signature verification,
/// so a revoked device fails on the very next request.
pub async fn authenticate_device_request(
    state: &DaemonState,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    body_sha256_hex: &str,
    now_ms: u64,
) -> Result<AuthenticatedDevice, DeviceAuthError> {
    let devices_enabled = {
        let registry_slot = state
            .remote_devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry_slot.is_some()
    };
    if !devices_enabled {
        return Err(DeviceAuthError::Disabled);
    }

    let device_id = header_str(headers, DEVICE_ID_HEADER)
        .ok_or(DeviceAuthError::InvalidHeaders)?
        .trim();
    let timestamp_raw = header_str(headers, DEVICE_TIMESTAMP_HEADER)
        .ok_or(DeviceAuthError::InvalidHeaders)?
        .trim();
    let nonce = header_str(headers, DEVICE_NONCE_HEADER)
        .ok_or(DeviceAuthError::InvalidHeaders)?
        .trim();
    let signature_hex = header_str(headers, DEVICE_SIGNATURE_HEADER)
        .ok_or(DeviceAuthError::InvalidHeaders)?
        .trim();
    if device_id.is_empty()
        || device_id.len() > 128
        || !(MIN_NONCE_LEN..=MAX_NONCE_LEN).contains(&nonce.len())
        || !nonce
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        || signature_hex.len() != 128
    {
        return Err(DeviceAuthError::InvalidHeaders);
    }
    let timestamp_ms = timestamp_raw
        .parse::<u64>()
        .map_err(|_| DeviceAuthError::InvalidHeaders)?;
    let skew = (now_ms as i128) - (timestamp_ms as i128);
    if skew.unsigned_abs() > u128::from(MAX_REQUEST_SKEW_MS) {
        return Err(DeviceAuthError::ExpiredTimestamp);
    }
    let signature = hex_decode(signature_hex).ok_or(DeviceAuthError::InvalidHeaders)?;
    let path_and_query = uri
        .path_and_query()
        .map(|value| value.as_str())
        .unwrap_or("/");
    let transcript = device_request_transcript(
        method.as_str(),
        path_and_query,
        body_sha256_hex,
        timestamp_ms,
        nonce,
    );

    let mut registry = {
        let registry_slot = state
            .remote_devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(registry) = registry_slot.as_ref() else {
            return Err(DeviceAuthError::Disabled);
        };
        registry.clone()
    };
    let record = match registry.verify_reconnect(device_id, &transcript, &signature, now_ms) {
        Ok(record) => record,
        Err(RemoteError::DeviceRevoked(_)) => return Err(DeviceAuthError::DeviceRevoked),
        Err(error @ (RemoteError::Io(_) | RemoteError::Json(_))) => {
            tracing::warn!(
                %error,
                device_id,
                "device registry unavailable during request signature verification"
            );
            return Err(DeviceAuthError::TransientIo);
        }
        Err(_) => return Err(DeviceAuthError::InvalidSignature),
    };
    let route = resolved_remote_route(method, uri.path());
    let required = match route {
        RemoteRoute::Open => None,
        RemoteRoute::Action(action) => action_required_scope(action),
        RemoteRoute::HostOnly => return Err(DeviceAuthError::HostOnlyRoute),
    };
    if let Some(required) = required {
        match registry.authorize_scope(device_id, required) {
            Ok(_) => {}
            Err(RemoteError::DeviceRevoked(_)) => return Err(DeviceAuthError::DeviceRevoked),
            Err(RemoteError::ScopeDenied { .. }) => {
                let _ = audit_event(
                    state,
                    &RemoteAuditEvent::ScopeDenied {
                        device_id: device_id.to_string(),
                        action: required_action_name(uri.path()).to_string(),
                        required,
                        granted: record.scope,
                        at_ms: now_ms,
                    },
                )
                .await;
                return Err(DeviceAuthError::ScopeDenied);
            }
            Err(error @ (RemoteError::Io(_) | RemoteError::Json(_))) => {
                tracing::warn!(
                    %error,
                    device_id,
                    "device registry unavailable during scope authorization"
                );
                return Err(DeviceAuthError::TransientIo);
            }
            Err(_) => return Err(DeviceAuthError::InvalidSignature),
        }
    }
    // Reserve the nonce only after full authentication and authorization so
    // unknown devices, invalid signatures, and denied scopes cannot pollute
    // the replay cache. The key is device and nonce only, never the raw
    // signature hex representation, and capacity is isolated per device.
    record_replay(&state.remote_device_nonces, device_id, nonce, now_ms)?;
    // Read-only GET polling is high-frequency; avoid writing an audit record
    // for every poll and reserve Authenticated events for mutating requests.
    if method != Method::GET {
        let _ = audit_event(
            state,
            &RemoteAuditEvent::Authenticated {
                device_id: device_id.to_string(),
                at_ms: now_ms,
            },
        )
        .await;
    }
    Ok(AuthenticatedDevice {
        device_id: device_id.to_string(),
        scope: record.scope,
    })
}

/// Re-check that a paired device is still present and active on disk.
pub fn recheck_active_device(state: &DaemonState, device_id: &str) -> Result<(), DeviceAuthError> {
    let registry = {
        let slot = state
            .remote_devices
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match slot.as_ref() {
            Some(registry) => registry.clone(),
            None => return Err(DeviceAuthError::Disabled),
        }
    };
    match registry.authorize_scope(device_id, RemoteScope::Read) {
        Ok(_) => Ok(()),
        Err(RemoteError::DeviceRevoked(_)) => Err(DeviceAuthError::DeviceRevoked),
        Err(RemoteError::DeviceNotFound(_)) => Err(DeviceAuthError::UnknownDevice),
        Err(RemoteError::Io(_) | RemoteError::Json(_)) => Err(DeviceAuthError::TransientIo),
        Err(_) => Err(DeviceAuthError::InvalidSignature),
    }
}

fn required_action_name(path: &str) -> &str {
    if path.ends_with("/approvals") {
        "approval.resolve"
    } else if path.ends_with("/prompt") {
        "prompt.submit"
    } else if path.ends_with("/cancel") {
        "turn.cancel"
    } else if path == "/api/v1/sessions" {
        "sessions.list"
    } else {
        "sessions.read"
    }
}

// ---------------------------------------------------------------------------
// Local-owner pairing and device management HTTP handlers
// ---------------------------------------------------------------------------

fn remote_error_response(error: &RemoteError) -> (StatusCode, Json<ApiError>) {
    let status = match error {
        RemoteError::PairingNotFound
        | RemoteError::DeviceNotFound(_)
        | RemoteError::UnknownAction(_) => StatusCode::NOT_FOUND,
        RemoteError::PairingConfirmationFailed
        | RemoteError::PairingRejected
        | RemoteError::InvalidSignature => StatusCode::FORBIDDEN,
        RemoteError::PairingThrottled { .. } => StatusCode::TOO_MANY_REQUESTS,
        RemoteError::PairingLockedOut | RemoteError::ScopeDenied { .. } => StatusCode::FORBIDDEN,
        RemoteError::DeviceRevoked(_) => StatusCode::FORBIDDEN,
        RemoteError::Io(_) | RemoteError::Json(_) => StatusCode::SERVICE_UNAVAILABLE,
        _ => StatusCode::BAD_REQUEST,
    };
    let code = match error {
        RemoteError::PairingNotFound => "pairing_not_found",
        RemoteError::PairingExpired => "pairing_expired",
        RemoteError::PairingThrottled { .. } => "pairing_throttled",
        RemoteError::PairingLockedOut => "pairing_locked_out",
        RemoteError::PairingInvalidState => "pairing_invalid_state",
        RemoteError::PairingConfirmationFailed => "pairing_confirmation_failed",
        RemoteError::PairingNotVerified => "pairing_not_verified",
        RemoteError::PairingRejected => "pairing_rejected",
        RemoteError::DeviceAlreadyRegistered(_) => "device_already_registered",
        RemoteError::PublicKeyAlreadyRegistered(_) => "public_key_already_registered",
        RemoteError::DeviceNotFound(_) => "device_not_found",
        RemoteError::DeviceRevoked(_) => "device_revoked",
        RemoteError::Io(_) | RemoteError::Json(_) => "remote_storage_unavailable",
        _ => "remote_error",
    };
    (
        status,
        Json(ApiError {
            code: code.into(),
            message: error.to_string(),
            retryable: matches!(error, RemoteError::PairingThrottled { .. }),
            details: None,
        }),
    )
}

#[derive(Debug, Deserialize)]
pub struct CreatePairingBody {
    pub endpoint: String,
    pub scope: RemoteScope,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub ttl_secs: Option<u64>,
}

fn pairing_store(
    state: &DaemonState,
) -> Result<std::sync::MutexGuard<'_, Option<PairingStore>>, (StatusCode, Json<ApiError>)> {
    let guard = state
        .remote_pairing
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(ApiError {
                code: "remote_disabled".into(),
                message: "remote pairing is not initialized".into(),
                retryable: false,
                details: None,
            }),
        ));
    }
    Ok(guard)
}

fn device_registry(
    state: &DaemonState,
) -> Result<std::sync::MutexGuard<'_, Option<DeviceRegistry>>, (StatusCode, Json<ApiError>)> {
    let guard = state
        .remote_devices
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        return Err((
            StatusCode::FORBIDDEN,
            Json(ApiError {
                code: "remote_disabled".into(),
                message: "remote device registry is not initialized".into(),
                retryable: false,
                details: None,
            }),
        ));
    }
    Ok(guard)
}

/// Create a one-time pairing offer. Local owner only.
pub async fn create_pairing(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<CreatePairingBody>,
) -> Result<Json<Value>, (StatusCode, Json<ApiError>)> {
    let ttl =
        std::time::Duration::from_secs(body.ttl_secs.unwrap_or(DEFAULT_PAIRING_TTL.as_secs()));
    PairingStore::validate_offer_inputs(&body.endpoint, body.label.as_deref(), ttl)
        .map_err(|error| remote_error_response(&error))?;
    state
        .ensure_remote_enabled()
        .map_err(|error| remote_error_response(&error))?;
    let mut store = pairing_store(&state)?;
    let store = store.as_mut().expect("checked above");
    let offer = store
        .create_pairing(
            &body.endpoint,
            body.scope,
            body.label.as_deref(),
            ttl,
            now_unix_ms(),
        )
        .map_err(|error| remote_error_response(&error))?;
    Ok(Json(json!({
        "pairing_id": offer.pairing_id,
        "endpoint": offer.endpoint,
        "link": offer.link,
        "code": offer.code,
        "scope": offer.scope,
        "label": offer.label,
        "created_at_ms": offer.created_at_ms,
        "expires_at_ms": offer.expires_at_ms,
        "confirmation_required": true,
    })))
}

/// Inspect a pending pairing without consuming it. Local owner only.
pub async fn pairing_status(
    State(state): State<Arc<DaemonState>>,
    Path(pairing_id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<ApiError>)> {
    let now_ms = now_unix_ms();
    let store = pairing_store(&state)?;
    let store = store.as_ref().expect("checked above");
    let Some(challenge) = store.challenge(&pairing_id) else {
        return Err(remote_error_response(&RemoteError::PairingNotFound));
    };
    let sas = state
        .remote_pairing_sas
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&pairing_id)
        .cloned();
    let status = if challenge.is_locked_out() {
        "locked_out"
    } else if sas.is_some() {
        "verified"
    } else {
        "awaiting_remote"
    };
    Ok(Json(json!({
        "pairing_id": challenge.pairing_id(),
        "scope": challenge.scope(),
        "label": challenge.label(),
        "attempts": challenge.attempts(),
        "max_attempts": challenge.max_attempts(),
        "locked_out": challenge.is_locked_out(),
        "created_at_ms": challenge.created_at_ms(),
        "expires_at_ms": challenge.expires_at_ms(),
        "expired": now_ms >= challenge.expires_at_ms(),
        "status": status,
        "sas": sas,
        "pending": true,
    })))
}

/// Start the host SPAKE2 exchange. Local owner only.
pub async fn start_host(
    State(state): State<Arc<DaemonState>>,
    Path(pairing_id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<ApiError>)> {
    let mut store = pairing_store(&state)?;
    let store = store.as_mut().expect("checked above");
    let host_message = store
        .start_host(&pairing_id, now_unix_ms())
        .map_err(|error| remote_error_response(&error))?;
    Ok(Json(json!({
        "pairing_id": pairing_id,
        "host_message": STANDARD.encode(host_message),
    })))
}

#[derive(Debug, Deserialize)]
pub struct FinishHostBody {
    pub remote_message: String,
    pub confirm_tag: String,
}

/// Verify the remote SPAKE2 message and confirmation tag. Local owner only.
pub async fn finish_host(
    State(state): State<Arc<DaemonState>>,
    Path(pairing_id): Path<String>,
    Json(body): Json<FinishHostBody>,
) -> Result<Json<Value>, (StatusCode, Json<ApiError>)> {
    let remote_message = STANDARD
        .decode(body.remote_message.trim())
        .map_err(|_| invalid_body("invalid base64 remote_message"))?;
    let confirm_tag = STANDARD
        .decode(body.confirm_tag.trim())
        .map_err(|_| invalid_body("invalid base64 confirm_tag"))?;
    let result = {
        let mut store = pairing_store(&state)?;
        let store = store.as_mut().expect("checked above");
        store.finish_host(&pairing_id, &remote_message, &confirm_tag, now_unix_ms())
    };
    let result = match result {
        Ok(verification) => verification,
        Err(error) => {
            let _ = audit_event(
                &state,
                &RemoteAuditEvent::PairingFailed {
                    pairing_id: pairing_id.clone(),
                    reason: error.to_string(),
                    at_ms: now_unix_ms(),
                },
            )
            .await;
            return Err(remote_error_response(&error));
        }
    };
    state
        .remote_pairing_sas
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(pairing_id.clone(), result.sas.clone());
    Ok(Json(json!({
        "pairing_id": result.pairing_id,
        "sas": result.sas,
        "scope": result.scope,
        "label": result.label,
        "confirmation_required": true,
    })))
}

#[derive(Debug, Deserialize)]
pub struct ConfirmPairingBody {
    pub accept: bool,
    pub enrollment: DeviceEnrollment,
}

/// Host confirmation gate requiring an explicit `accept` decision and an
/// enrollment authenticated with the live SPAKE2 pairing key. Local owner only.
pub async fn confirm_pairing(
    State(state): State<Arc<DaemonState>>,
    Path(pairing_id): Path<String>,
    Json(body): Json<ConfirmPairingBody>,
) -> Result<Json<Value>, (StatusCode, Json<ApiError>)> {
    let now_ms = now_unix_ms();
    let result = {
        let mut store = pairing_store(&state)?;
        let mut registry = device_registry(&state)?;
        let store = store.as_mut().expect("checked above");
        let registry = registry.as_mut().expect("checked above");
        store.confirm_pairing(&pairing_id, body.accept, body.enrollment, registry, now_ms)
    };
    let record = match result {
        Ok(record) => record,
        Err(error) => {
            let _ = audit_event(
                &state,
                &RemoteAuditEvent::PairingFailed {
                    pairing_id: pairing_id.clone(),
                    reason: error.to_string(),
                    at_ms: now_ms,
                },
            )
            .await;
            return Err(remote_error_response(&error));
        }
    };
    state
        .remote_pairing_sas
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&pairing_id);
    if let Err(error) = audit_event(
        &state,
        &RemoteAuditEvent::Paired {
            device_id: record.device_id.clone(),
            scope: record.scope,
            at_ms: now_ms,
        },
    )
    .await
    {
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiError {
                code: "remote_audit_failed".into(),
                message: format!(
                    "device {} was paired, but the audit event could not be appended: {error}",
                    record.device_id
                ),
                retryable: false,
                details: None,
            }),
        ));
    }
    Ok(Json(json!(record)))
}

/// List paired devices. Local owner only.
pub async fn list_devices(
    State(state): State<Arc<DaemonState>>,
) -> Result<Json<Value>, (StatusCode, Json<ApiError>)> {
    let mut registry = device_registry(&state)?;
    let registry = registry.as_mut().expect("checked above");
    registry
        .refresh_from_disk()
        .map_err(|error| remote_error_response(&error))?;
    Ok(Json(json!({ "devices": registry.devices() })))
}

/// Revoke a paired device immediately. Local owner only.
pub async fn revoke_device(
    State(state): State<Arc<DaemonState>>,
    Path(device_id): Path<String>,
) -> Result<Json<Value>, (StatusCode, Json<ApiError>)> {
    let now_ms = now_unix_ms();
    let revocation = {
        let mut registry = device_registry(&state)?;
        registry
            .as_mut()
            .expect("checked above")
            .revoke_device_classified(&device_id)
    };
    let record = match revocation {
        Ok(record) => record,
        Err(error) => {
            if error.replaced_file() {
                // The registry file was already replaced, so revocation is
                // persisted even though the directory sync failed afterward.
                state.terminate_remote_device_streams(&device_id);
            }
            return Err(remote_error_response(&error.into_error()));
        }
    };
    state.terminate_remote_device_streams(&device_id);
    if let Err(error) = audit_event(
        &state,
        &RemoteAuditEvent::Revoked {
            device_id: record.device_id.clone(),
            at_ms: now_ms,
        },
    )
    .await
    {
        return Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiError {
                code: "remote_audit_failed".into(),
                message: format!(
                    "device {} was revoked, but the audit event could not be appended: {error}",
                    record.device_id
                ),
                retryable: false,
                details: None,
            }),
        ));
    }
    Ok(Json(json!(record)))
}

fn invalid_body(message: &str) -> (StatusCode, Json<ApiError>) {
    (
        StatusCode::BAD_REQUEST,
        Json(ApiError {
            code: "invalid_request".into(),
            message: message.into(),
            retryable: false,
            details: None,
        }),
    )
}

/// Attach the remote pairing and device management routes.
pub fn router() -> axum::Router<Arc<DaemonState>> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route("/api/v1/remote/pairings", post(create_pairing))
        .route("/api/v1/remote/pairings/{id}", get(pairing_status))
        .route("/api/v1/remote/pairings/{id}/start_host", post(start_host))
        .route(
            "/api/v1/remote/pairings/{id}/finish_host",
            post(finish_host),
        )
        .route(
            "/api/v1/remote/pairings/{id}/confirm_pairing",
            post(confirm_pairing),
        )
        .route("/api/v1/remote/devices", get(list_devices))
        .route("/api/v1/remote/devices/{id}/revoke", post(revoke_device))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::router_with_settings;
    use async_trait::async_trait;
    use axum::body::Body;
    use axum::http::Request;
    use fcode_core::{ModelBackend, ModelReply, ModelRequest, ModelStep, SessionEngine};
    use fcode_remote::{
        DEFAULT_PAIRING_TTL, RemoteAuditLog, generate_device_keypair, start_remote,
    };
    use tower::ServiceExt;

    struct DummyBackend;

    #[async_trait]
    impl ModelBackend for DummyBackend {
        async fn complete(
            &self,
            _request: ModelRequest,
        ) -> Result<ModelReply, fcode_core::CoreError> {
            Ok(ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                attempts: 1,
            })
        }

        async fn step(&self, _request: ModelRequest) -> Result<ModelStep, fcode_core::CoreError> {
            Ok(ModelStep {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                calls: Vec::new(),
                attempts: 1,
            })
        }
    }

    struct BlockingBackend;

    #[async_trait]
    impl ModelBackend for BlockingBackend {
        async fn complete(
            &self,
            _request: ModelRequest,
        ) -> Result<ModelReply, fcode_core::CoreError> {
            std::future::pending().await
        }

        async fn step(&self, _request: ModelRequest) -> Result<ModelStep, fcode_core::CoreError> {
            std::future::pending().await
        }
    }

    fn test_app() -> (tempfile::TempDir, Arc<DaemonState>, axum::Router) {
        test_app_with_backend(Arc::new(DummyBackend))
    }

    fn test_app_with_backend(
        backend: Arc<dyn ModelBackend>,
    ) -> (tempfile::TempDir, Arc<DaemonState>, axum::Router) {
        let dir = tempfile::tempdir().expect("tempdir");
        let engine =
            SessionEngine::open(dir.path().join("engine.sqlite3"), backend).expect("engine");
        let state =
            Arc::new(DaemonState::new(engine).with_remote_config_dir(dir.path().to_path_buf()));
        let app = router_with_settings(Arc::clone(&state), true, Some("host-token".to_string()));
        (dir, state, app)
    }

    async fn create_session(app: &axum::Router, cwd: &std::path::Path) -> String {
        let created = call(
            app,
            "POST",
            "/api/v1/sessions",
            "127.0.0.1:8899",
            Some(json!({
                "cwd": cwd.to_string_lossy(),
                "model": "mock-provider/model",
            })),
            &bearer(),
        )
        .await;
        assert_eq!(created.0, StatusCode::OK, "{:?}", created.1);
        created.1["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string()
    }

    async fn wait_for_no_active_turn(state: &DaemonState, session: fcode_protocol::SessionId) {
        for _ in 0..500 {
            if state.turns.active_turn_initiator(session).is_none() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        panic!("turn did not finish");
    }

    async fn call(
        app: &axum::Router,
        method: &str,
        uri: &str,
        host: &str,
        body: Option<Value>,
        extra_headers: &[(&str, String)],
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", host);
        if body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        for (name, value) in extra_headers {
            builder = builder.header(*name, value.as_str());
        }
        let payload = body
            .map(|value| Body::from(serde_json::to_vec(&value).expect("serialize body")))
            .unwrap_or_else(Body::empty);
        let response = app
            .clone()
            .oneshot(builder.body(payload).expect("request"))
            .await
            .expect("response");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body bytes");
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    fn bearer() -> Vec<(&'static str, String)> {
        vec![("authorization", "Bearer host-token".to_string())]
    }

    fn request_body_bytes(body: Option<&Value>) -> Vec<u8> {
        body.map(|value| serde_json::to_vec(value).expect("serialize body"))
            .unwrap_or_default()
    }

    fn device_headers(
        keypair: &DeviceKeyPair,
        device_id: &str,
        method: &str,
        uri: &str,
        body: Option<&Value>,
        nonce: &str,
    ) -> Vec<(&'static str, String)> {
        let timestamp = now_unix_ms();
        let digest = body_sha256_hex(&request_body_bytes(body));
        let signature = sign_device_request(keypair, method, uri, &digest, timestamp, nonce);
        vec![
            (DEVICE_ID_HEADER, device_id.to_string()),
            (DEVICE_TIMESTAMP_HEADER, timestamp.to_string()),
            (DEVICE_NONCE_HEADER, nonce.to_string()),
            (DEVICE_SIGNATURE_HEADER, signature),
        ]
    }

    struct Paired {
        device_id: String,
        keypair: DeviceKeyPair,
    }

    async fn pair_device(
        app: &axum::Router,
        dir: &std::path::Path,
        device_id: &str,
        scope: RemoteScope,
        nonce_seed: &str,
    ) -> Paired {
        let created = call(
            app,
            "POST",
            "/api/v1/remote/pairings",
            "127.0.0.1:8899",
            Some(json!({
                "endpoint": "127.0.0.1:8899",
                "scope": scope,
                "label": "test device",
                "ttl_secs": DEFAULT_PAIRING_TTL.as_secs(),
            })),
            &bearer(),
        )
        .await;
        assert_eq!(created.0, StatusCode::OK, "{:?}", created.1);
        let pairing_id = created.1["pairing_id"]
            .as_str()
            .expect("pairing id")
            .to_string();
        let code = created.1["code"]
            .as_str()
            .expect("pairing code")
            .to_string();
        assert_eq!(created.1["confirmation_required"], json!(true));
        assert!(!created.1["link"].as_str().unwrap_or("").contains(&code));

        let status = call(
            app,
            "GET",
            &format!("/api/v1/remote/pairings/{pairing_id}"),
            "127.0.0.1:8899",
            None,
            &bearer(),
        )
        .await;
        assert_eq!(status.0, StatusCode::OK, "{:?}", status.1);
        assert_eq!(status.1["status"], json!("awaiting_remote"));
        assert_eq!(status.1["scope"], json!(scope.as_str()));
        assert_eq!(status.1["pending"], json!(true));

        let (remote, remote_message) = start_remote(&pairing_id, &code).expect("start remote");
        let started = call(
            app,
            "POST",
            &format!("/api/v1/remote/pairings/{pairing_id}/start_host"),
            "127.0.0.1:8899",
            None,
            &bearer(),
        )
        .await;
        assert_eq!(started.0, StatusCode::OK, "{:?}", started.1);
        let host_message = STANDARD
            .decode(started.1["host_message"].as_str().expect("host message"))
            .expect("decode host message");
        let remote_done = remote.finish(&host_message).expect("remote finish");
        let finished = call(
            app,
            "POST",
            &format!("/api/v1/remote/pairings/{pairing_id}/finish_host"),
            "127.0.0.1:8899",
            Some(json!({
                "remote_message": STANDARD.encode(&remote_message),
                "confirm_tag": STANDARD.encode(&remote_done.confirm_tag),
            })),
            &bearer(),
        )
        .await;
        assert_eq!(finished.0, StatusCode::OK, "{:?}", finished.1);
        assert_eq!(finished.1["sas"], json!(remote_done.sas));
        assert_eq!(finished.1["confirmation_required"], json!(true));

        let keypair = generate_device_keypair().expect("keypair");
        let enrollment = DeviceEnrollment::signed(
            &remote_done.pairing_key,
            &pairing_id,
            device_id,
            format!("{nonce_seed}-label"),
            keypair.public_key_hex(),
        )
        .expect("sign enrollment");
        let confirmed = call(
            app,
            "POST",
            &format!("/api/v1/remote/pairings/{pairing_id}/confirm_pairing"),
            "127.0.0.1:8899",
            Some(json!({ "accept": true, "enrollment": enrollment })),
            &bearer(),
        )
        .await;
        assert_eq!(confirmed.0, StatusCode::OK, "{:?}", confirmed.1);
        assert_eq!(confirmed.1["device_id"], json!(device_id));
        assert_eq!(confirmed.1["scope"], json!(scope.as_str()));
        assert_eq!(confirmed.1["revoked"], json!(false));
        // The SPAKE2 pairing key is never written to disk; only the device
        // registry stores the public key.
        assert!(!dir.join("remote-pairings.json").exists());
        assert!(dir.join("remote-devices.json").exists());
        let registry_text =
            std::fs::read_to_string(dir.join("remote-devices.json")).expect("registry file");
        assert!(!registry_text.contains("pairing_key"));
        assert!(registry_text.contains(&keypair.public_key_hex()));

        Paired {
            device_id: device_id.to_string(),
            keypair,
        }
    }

    #[tokio::test]
    async fn off_by_default_and_unauthenticated_device_requests_fail_closed() {
        let (_dir, state, app) = test_app();
        assert!(!state.remote_enabled());

        let keypair = generate_device_keypair().expect("keypair");
        let headers = device_headers(
            &keypair,
            "dev-unknown",
            "GET",
            "/api/v1/sessions",
            None,
            "nonce-01",
        );
        let (status, body) = call(
            &app,
            "GET",
            "/api/v1/sessions",
            "127.0.0.1:8899",
            None,
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("remote_disabled"));

        // Remote-disabled mode rejects device headers before the host guard,
        // so a remote Host header also reports remote_disabled.
        let (status, body) = call(
            &app,
            "GET",
            "/api/v1/sessions",
            "my-box.tailnet.ts.net:8899",
            None,
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("remote_disabled"));

        let (status, body) = call(
            &app,
            "GET",
            "/api/v1/sessions",
            "my-box.tailnet.ts.net:8899",
            None,
            &[],
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["code"], json!("invalid_api_token"));

        let (status, body) = call(
            &app,
            "GET",
            "/api/v1/remote/devices",
            "127.0.0.1:8899",
            None,
            &[],
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["code"], json!("invalid_api_token"));
    }

    #[tokio::test]
    async fn full_pairing_flow_lists_sessions_and_resolves_approval() {
        let (dir, state, app) = test_app();
        let workspace = tempfile::tempdir().expect("workspace");
        let created = call(
            &app,
            "POST",
            "/api/v1/sessions",
            "127.0.0.1:8899",
            Some(json!({
                "cwd": workspace.path().to_string_lossy(),
                "model": "mock-provider/model",
                "title": "remote flow",
            })),
            &bearer(),
        )
        .await;
        assert_eq!(created.0, StatusCode::OK, "{:?}", created.1);
        let session_id = created.1["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string();

        let paired = pair_device(
            &app,
            dir.path(),
            "dev-approval",
            RemoteScope::Approval,
            "tablet",
        )
        .await;

        let uri = "/api/v1/sessions";
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            uri,
            None,
            "list-01",
        );
        let (status, body) = call(
            &app,
            "GET",
            uri,
            "my-box.tailnet.ts.net:8899",
            None,
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["sessions"][0]["id"], json!(session_id));

        // Replaying the identical signed request fails closed.
        let (status, body) = call(
            &app,
            "GET",
            uri,
            "my-box.tailnet.ts.net:8899",
            None,
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["code"], json!("device_auth_replay"));

        let snapshot_uri = format!("/api/v1/sessions/{session_id}");
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            &snapshot_uri,
            None,
            "snap-01",
        );
        let (status, body) =
            call(&app, "GET", &snapshot_uri, "127.0.0.1:8899", None, &headers).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["summary"]["id"], json!(session_id));

        let session = session_id
            .parse::<fcode_protocol::SessionId>()
            .expect("session uuid");
        let approval_id = fcode_protocol::ApprovalId::new();
        let decision_task = tokio::spawn({
            let broker = Arc::clone(&state.approvals);
            async move { broker.wait(session, approval_id).await }
        });
        for _ in 0..100 {
            if state.approvals.pending_count() == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        let approval_uri = format!("/api/v1/sessions/{session_id}/approvals");
        let approval_body = json!({
            "approval_id": approval_id.to_string(),
            "decision": "deny",
        });
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "POST",
            &approval_uri,
            Some(&approval_body),
            "approve-01",
        );
        let (status, body) = call(
            &app,
            "POST",
            &approval_uri,
            "my-box.tailnet.ts.net:8899",
            Some(approval_body),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["resolved"], json!(true));
        assert_eq!(
            decision_task.await.expect("decision task"),
            fcode_protocol::ApprovalDecision::Deny
        );

        let devices = call(
            &app,
            "GET",
            "/api/v1/remote/devices",
            "127.0.0.1:8899",
            None,
            &bearer(),
        )
        .await;
        assert_eq!(devices.0, StatusCode::OK, "{:?}", devices.1);
        assert_eq!(devices.1["devices"][0]["device_id"], json!("dev-approval"));

        let audit = RemoteAuditLog::new(dir.path().join("remote-audit.jsonl"))
            .events()
            .expect("audit events");
        assert!(
            audit.iter().any(|event| matches!(
                event,
                RemoteAuditEvent::Paired { device_id, scope: RemoteScope::Approval, .. }
                    if device_id == "dev-approval"
            )),
            "paired audit event missing: {audit:?}"
        );
        let authenticated_count = audit
            .iter()
            .filter(|event| {
                matches!(event, RemoteAuditEvent::Authenticated { device_id, .. } if device_id == "dev-approval")
            })
            .count();
        assert_eq!(
            authenticated_count, 1,
            "only the mutating POST should emit an authenticated audit event: {audit:?}"
        );
    }

    #[test]
    fn remote_storage_errors_map_to_503() {
        let json_error =
            serde_json::from_str::<Value>("{").expect_err("truncated json must fail to parse");
        for error in [
            RemoteError::Io(std::io::Error::other("disk unavailable")),
            RemoteError::Json(json_error),
        ] {
            let (status, Json(body)) = remote_error_response(&error);
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(body.code, "remote_storage_unavailable");
            assert!(!body.retryable);
        }
    }

    #[tokio::test]
    async fn scope_ceiling_and_host_only_routes_are_enforced() {
        let (dir, _state, app) = test_app();
        let workspace = tempfile::tempdir().expect("workspace");
        let created = call(
            &app,
            "POST",
            "/api/v1/sessions",
            "127.0.0.1:8899",
            Some(json!({
                "cwd": workspace.path().to_string_lossy(),
                "model": "mock-provider/model",
            })),
            &bearer(),
        )
        .await;
        assert_eq!(created.0, StatusCode::OK, "{:?}", created.1);
        let session_id = created.1["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string();

        let read = pair_device(&app, dir.path(), "dev-read", RemoteScope::Read, "phone").await;
        let prompt = pair_device(
            &app,
            dir.path(),
            "dev-prompt",
            RemoteScope::Prompt,
            "laptop",
        )
        .await;

        let uri = "/api/v1/sessions";
        let headers = device_headers(
            &read.keypair,
            &read.device_id,
            "GET",
            uri,
            None,
            "read-list",
        );
        let (status, _) = call(&app, "GET", uri, "127.0.0.1:8899", None, &headers).await;
        assert_eq!(status, StatusCode::OK);

        let prompt_uri = format!("/api/v1/sessions/{session_id}/prompt");
        let prompt_body = json!({ "text": "hello" });
        let headers = device_headers(
            &read.keypair,
            &read.device_id,
            "POST",
            &prompt_uri,
            Some(&prompt_body),
            "read-prompt",
        );
        let (status, body) = call(
            &app,
            "POST",
            &prompt_uri,
            "127.0.0.1:8899",
            Some(json!({ "text": "hello" })),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("remote_scope_denied"));

        let approval_uri = format!("/api/v1/sessions/{session_id}/approvals");
        let approval_body = json!({ "approval_id": "appr-1", "decision": "deny" });
        let headers = device_headers(
            &read.keypair,
            &read.device_id,
            "POST",
            &approval_uri,
            Some(&approval_body),
            "read-approval",
        );
        let (status, body) = call(
            &app,
            "POST",
            &approval_uri,
            "127.0.0.1:8899",
            Some(approval_body.clone()),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("remote_scope_denied"));

        let headers = device_headers(
            &prompt.keypair,
            &prompt.device_id,
            "POST",
            &prompt_uri,
            Some(&prompt_body),
            "prompt-submit",
        );
        let (status, body) = call(
            &app,
            "POST",
            &prompt_uri,
            "127.0.0.1:8899",
            Some(prompt_body.clone()),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["stop"], json!("completed"));

        let headers = device_headers(
            &prompt.keypair,
            &prompt.device_id,
            "POST",
            &approval_uri,
            Some(&approval_body),
            "prompt-approval",
        );
        let (status, body) = call(
            &app,
            "POST",
            &approval_uri,
            "127.0.0.1:8899",
            Some(approval_body),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("remote_scope_denied"));

        // Paired devices cannot reach host-only pairing, device management,
        // admin, or shutdown routes, even on loopback with a static bearer.
        let host_only = [
            ("GET", "/api/v1/remote/devices", None),
            (
                "POST",
                "/api/v1/remote/devices/dev-read/revoke",
                Some(json!({})),
            ),
            ("GET", "/api/v1/remote/pairings/abc", None),
            (
                "POST",
                "/api/v1/remote/pairings",
                Some(json!({
                    "endpoint": "127.0.0.1:8899",
                    "scope": "approval",
                })),
            ),
            ("POST", "/api/v1/daemon/shutdown", Some(json!({}))),
            ("POST", "/api/v1/mcp", Some(json!({}))),
            ("GET", "/api/v1/providers", None),
        ];
        let combined = bearer();
        for (index, (method, uri, body)) in host_only.iter().enumerate() {
            let nonce = format!("host-only-{index:02}");
            let mut headers = device_headers(
                &prompt.keypair,
                &prompt.device_id,
                method,
                uri,
                body.as_ref(),
                &nonce,
            );
            headers.append(&mut combined.clone());
            let (status, response) =
                call(&app, method, uri, "127.0.0.1:8899", body.clone(), &headers).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {response}");
            assert_eq!(response["code"], json!("host_only_route"), "{method} {uri}");
        }

        let audit = RemoteAuditLog::new(dir.path().join("remote-audit.jsonl"))
            .events()
            .expect("audit events");
        assert!(
            audit
                .iter()
                .any(|event| matches!(event, RemoteAuditEvent::ScopeDenied { .. })),
            "scope denied audit events missing: {audit:?}"
        );
    }

    #[tokio::test]
    async fn revoking_a_device_blocks_its_very_next_request() {
        let (dir, _state, app) = test_app();
        let paired = pair_device(
            &app,
            dir.path(),
            "dev-revoke",
            RemoteScope::Approval,
            "phone",
        )
        .await;

        let uri = "/api/v1/sessions";
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            uri,
            None,
            "before-revoke",
        );
        let (status, body) = call(
            &app,
            "GET",
            uri,
            "my-box.tailnet.ts.net:8899",
            None,
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let revoke_uri = format!("/api/v1/remote/devices/{}/revoke", paired.device_id);
        let (status, body) =
            call(&app, "POST", &revoke_uri, "127.0.0.1:8899", None, &bearer()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["revoked"], json!(true));

        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            uri,
            None,
            "after-revoke",
        );
        let (status, body) = call(
            &app,
            "GET",
            uri,
            "my-box.tailnet.ts.net:8899",
            None,
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["code"], json!("device_revoked"));

        let audit = RemoteAuditLog::new(dir.path().join("remote-audit.jsonl"))
            .events()
            .expect("audit events");
        assert!(
            audit.iter().any(|event| matches!(
                event,
                RemoteAuditEvent::Revoked { device_id, .. } if device_id == "dev-revoke"
            )),
            "revoked audit event missing: {audit:?}"
        );
    }

    #[tokio::test]
    async fn host_rejection_consumes_pairing_without_registering_a_device() {
        let (dir, _state, app) = test_app();
        let offered = call(
            &app,
            "POST",
            "/api/v1/remote/pairings",
            "127.0.0.1:8899",
            Some(json!({
                "endpoint": "127.0.0.1:8899",
                "scope": "read",
            })),
            &bearer(),
        )
        .await;
        assert_eq!(offered.0, StatusCode::OK, "{:?}", offered.1);
        let pairing_id = offered.1["pairing_id"]
            .as_str()
            .expect("pairing id")
            .to_string();
        let code = offered.1["code"].as_str().expect("code").to_string();
        let (remote, remote_message) = start_remote(&pairing_id, &code).expect("start remote");
        let host = call(
            &app,
            "POST",
            &format!("/api/v1/remote/pairings/{pairing_id}/start_host"),
            "127.0.0.1:8899",
            None,
            &bearer(),
        )
        .await;
        let host_message = STANDARD
            .decode(host.1["host_message"].as_str().expect("host message"))
            .expect("decode");
        let done = remote.finish(&host_message).expect("remote finish");
        let finish = call(
            &app,
            "POST",
            &format!("/api/v1/remote/pairings/{pairing_id}/finish_host"),
            "127.0.0.1:8899",
            Some(json!({
                "remote_message": STANDARD.encode(&remote_message),
                "confirm_tag": STANDARD.encode(&done.confirm_tag),
            })),
            &bearer(),
        )
        .await;
        assert_eq!(finish.0, StatusCode::OK, "{:?}", finish.1);

        let keypair = generate_device_keypair().expect("keypair");
        let untagged = DeviceEnrollment::new("dev-reject", "phone", keypair.public_key_hex());
        let rejected = call(
            &app,
            "POST",
            &format!("/api/v1/remote/pairings/{pairing_id}/confirm_pairing"),
            "127.0.0.1:8899",
            Some(json!({ "accept": false, "enrollment": untagged })),
            &bearer(),
        )
        .await;
        assert_eq!(rejected.0, StatusCode::FORBIDDEN, "{:?}", rejected.1);

        let devices = call(
            &app,
            "GET",
            "/api/v1/remote/devices",
            "127.0.0.1:8899",
            None,
            &bearer(),
        )
        .await;
        assert_eq!(devices.1["devices"], json!([]));
        let status = call(
            &app,
            "GET",
            &format!("/api/v1/remote/pairings/{pairing_id}"),
            "127.0.0.1:8899",
            None,
            &bearer(),
        )
        .await;
        assert_eq!(status.0, StatusCode::NOT_FOUND, "{:?}", status.1);
        assert!(!dir.path().join("remote-devices.json").exists());
    }

    #[test]
    fn transcript_is_domain_separated_and_length_prefixed() {
        let empty = body_sha256_hex(b"");
        let body = body_sha256_hex(b"{}");
        let a = device_request_transcript("GET", "/api/v1/sessions?x=1", &empty, 42, "ab");
        let b = device_request_transcript("GET", "/api/v1/sessions", &empty, 42, "?x=1ab");
        assert_ne!(a, b);
        let c = device_request_transcript("POST", "/api/v1/sessions?x=1", &empty, 42, "ab");
        assert_ne!(a, c);
        let d = device_request_transcript("GET", "/api/v1/sessions?x=1", &body, 42, "ab");
        assert_ne!(a, d);
        assert_eq!(empty.len(), 64);
        assert_eq!(body.len(), 64);
        assert!(
            empty
                .chars()
                .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
        );
        assert_eq!(
            resolved_remote_route(&Method::GET, "/api/v1/sessions/abc"),
            RemoteRoute::Action("sessions.read")
        );
        assert_eq!(
            resolved_remote_route(&Method::POST, "/api/v1/sessions/abc/approvals"),
            RemoteRoute::Action("approval.resolve")
        );
        assert_eq!(
            resolved_remote_route(&Method::DELETE, "/api/v1/sessions/abc"),
            RemoteRoute::HostOnly
        );
        assert_eq!(
            resolved_remote_route(&Method::GET, "/api/v1/remote/devices"),
            RemoteRoute::HostOnly
        );
    }

    #[tokio::test]
    async fn signed_device_requests_require_remote_mode_even_with_initialized_state() {
        let (dir, state, app) = test_app();
        let paired = pair_device(&app, dir.path(), "dev-mode", RemoteScope::Read, "phone").await;
        assert!(state.remote_enabled());

        let uri = "/api/v1/sessions";
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            uri,
            None,
            "mode-off",
        );

        let remote_off =
            router_with_settings(Arc::clone(&state), false, Some("host-token".to_string()));
        let (status, body) = call(&remote_off, "GET", uri, "127.0.0.1:8899", None, &headers).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("remote_disabled"));

        let missing_token = router_with_settings(Arc::clone(&state), true, None);
        let (status, body) =
            call(&missing_token, "GET", uri, "127.0.0.1:8899", None, &headers).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("remote_disabled"));
    }

    #[tokio::test]
    async fn prompt_devices_can_only_cancel_their_own_active_turn() {
        let (dir, state, app) = test_app_with_backend(Arc::new(BlockingBackend));
        let workspace = tempfile::tempdir().expect("workspace");
        let session_id = create_session(&app, workspace.path()).await;
        let session = session_id
            .parse::<fcode_protocol::SessionId>()
            .expect("session uuid");
        let device_a =
            pair_device(&app, dir.path(), "dev-cancel-a", RemoteScope::Prompt, "a").await;
        let device_b =
            pair_device(&app, dir.path(), "dev-cancel-b", RemoteScope::Prompt, "b").await;
        let prompt_uri = format!("/api/v1/sessions/{session_id}/prompt");
        let cancel_uri = format!("/api/v1/sessions/{session_id}/cancel");

        let (status, body) = call(
            &app,
            "POST",
            &prompt_uri,
            "127.0.0.1:8899",
            Some(json!({ "text": "owner turn", "async": true })),
            &bearer(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let owner_turn = body["turnId"].as_str().expect("owner turn id").to_string();
        assert!(state.turns.active_turn_initiator(session).is_some());

        let cancel_owner = json!({});
        let headers = device_headers(
            &device_a.keypair,
            &device_a.device_id,
            "POST",
            &cancel_uri,
            Some(&cancel_owner),
            "cancel-owner",
        );
        let (status, body) = call(
            &app,
            "POST",
            &cancel_uri,
            "127.0.0.1:8899",
            Some(cancel_owner),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("turn_cancel_forbidden"));

        let (status, body) = call(
            &app,
            "POST",
            &cancel_uri,
            "127.0.0.1:8899",
            Some(json!({ "turn_id": owner_turn })),
            &bearer(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["cancelled"], json!(true));
        wait_for_no_active_turn(&state, session).await;

        let device_prompt = json!({ "text": "device turn", "async": true });
        let headers = device_headers(
            &device_b.keypair,
            &device_b.device_id,
            "POST",
            &prompt_uri,
            Some(&device_prompt),
            "prompt-b",
        );
        let (status, body) = call(
            &app,
            "POST",
            &prompt_uri,
            "127.0.0.1:8899",
            Some(device_prompt),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let device_turn = body["turnId"].as_str().expect("device turn id").to_string();

        let cancel_other = json!({ "turn_id": device_turn });
        let headers = device_headers(
            &device_a.keypair,
            &device_a.device_id,
            "POST",
            &cancel_uri,
            Some(&cancel_other),
            "cancel-b",
        );
        let (status, body) = call(
            &app,
            "POST",
            &cancel_uri,
            "127.0.0.1:8899",
            Some(cancel_other),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("turn_cancel_forbidden"));

        let cancel_own = json!({ "turn_id": device_turn });
        let headers = device_headers(
            &device_b.keypair,
            &device_b.device_id,
            "POST",
            &cancel_uri,
            Some(&cancel_own),
            "cancel-own",
        );
        let (status, body) = call(
            &app,
            "POST",
            &cancel_uri,
            "127.0.0.1:8899",
            Some(cancel_own),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["cancelled"], json!(true));
        wait_for_no_active_turn(&state, session).await;
    }

    #[tokio::test]
    async fn tampered_signed_request_body_is_rejected() {
        let (dir, _state, app) = test_app();
        let workspace = tempfile::tempdir().expect("workspace");
        let session_id = create_session(&app, workspace.path()).await;
        let paired =
            pair_device(&app, dir.path(), "dev-tamper", RemoteScope::Prompt, "phone").await;
        let prompt_uri = format!("/api/v1/sessions/{session_id}/prompt");
        let signed_body = json!({ "text": "original" });
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "POST",
            &prompt_uri,
            Some(&signed_body),
            "tamper-body",
        );
        let (status, body) = call(
            &app,
            "POST",
            &prompt_uri,
            "127.0.0.1:8899",
            Some(json!({ "text": "tampered" })),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["code"], json!("invalid_device_auth"));
    }

    #[test]
    fn replay_cache_retains_nonce_through_last_accepted_millisecond() {
        let cache = Mutex::new(ReplayCache::new());
        let accepted_at = 1_000_000;
        let boundary = accepted_at + MAX_REQUEST_SKEW_MS.saturating_mul(2);
        record_replay(&cache, "dev-1", "nonce-1", accepted_at).expect("first use must be accepted");
        assert_eq!(
            record_replay(&cache, "dev-1", "nonce-1", boundary),
            Err(DeviceAuthError::Replay),
            "replay at the last accepted millisecond must still be rejected"
        );
        record_replay(&cache, "dev-1", "nonce-1", boundary + 1)
            .expect("nonce expires after its last accepted millisecond");
    }

    #[tokio::test]
    async fn replay_cache_cap_is_isolated_per_device() {
        let (dir, state, app) = test_app();
        let device_a = pair_device(&app, dir.path(), "dev-flood", RemoteScope::Read, "phone").await;
        let device_b =
            pair_device(&app, dir.path(), "dev-healthy", RemoteScope::Read, "tablet").await;
        let now_ms = now_unix_ms();
        for index in 0..MAX_REPLAY_ENTRIES_PER_DEVICE {
            record_replay(
                &state.remote_device_nonces,
                &device_a.device_id,
                &format!("flood-{index:05}"),
                now_ms,
            )
            .expect("device A within its own cap");
        }
        assert_eq!(
            record_replay(
                &state.remote_device_nonces,
                &device_a.device_id,
                "flood-overflow",
                now_ms
            ),
            Err(DeviceAuthError::InvalidHeaders)
        );
        let uri = "/api/v1/sessions";
        let headers_a = device_headers(
            &device_a.keypair,
            &device_a.device_id,
            "GET",
            uri,
            None,
            "flood-after-cap",
        );
        let (status, body) = call(&app, "GET", uri, "127.0.0.1:8899", None, &headers_a).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["code"], json!("invalid_device_auth"));

        let headers_b = device_headers(
            &device_b.keypair,
            &device_b.device_id,
            "GET",
            uri,
            None,
            "healthy-list",
        );
        let (status, body) = call(&app, "GET", uri, "127.0.0.1:8899", None, &headers_b).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "device A at capacity must not block device B: {body}"
        );
    }

    #[tokio::test]
    async fn list_devices_refreshes_latest_registry_from_disk() {
        let (dir, _state, app) = test_app();
        let paired = pair_device(
            &app,
            dir.path(),
            "dev-list-refresh",
            RemoteScope::Read,
            "phone",
        )
        .await;
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            "/api/v1/sessions",
            None,
            "refresh-list",
        );
        let (status, body) = call(
            &app,
            "GET",
            "/api/v1/sessions",
            "127.0.0.1:8899",
            None,
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");

        let (status, devices) = call(
            &app,
            "GET",
            "/api/v1/remote/devices",
            "127.0.0.1:8899",
            None,
            &bearer(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{devices}");
        assert!(
            devices["devices"][0]["last_seen_at_ms"]
                .as_u64()
                .is_some_and(|value| value > 0),
            "authentication timestamp must be reflected: {devices}"
        );
        assert_eq!(devices["devices"][0]["revoked"], json!(false));

        let registry_path = dir.path().join("remote-devices.json");
        let mut cli_registry = DeviceRegistry::load(&registry_path).expect("cli registry");
        cli_registry
            .revoke_device(&paired.device_id)
            .expect("cli revoke");
        let (status, devices) = call(
            &app,
            "GET",
            "/api/v1/remote/devices",
            "127.0.0.1:8899",
            None,
            &bearer(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{devices}");
        assert_eq!(
            devices["devices"][0]["revoked"],
            json!(true),
            "external CLI revocation must be reflected: {devices}"
        );
    }

    #[tokio::test]
    async fn recheck_active_device_preserves_registry_error_classification() {
        let (dir, state, app) = test_app();
        let paired =
            pair_device(&app, dir.path(), "dev-classify", RemoteScope::Read, "phone").await;
        assert_eq!(recheck_active_device(&state, &paired.device_id), Ok(()));
        assert_eq!(
            recheck_active_device(&state, "missing-device"),
            Err(DeviceAuthError::UnknownDevice)
        );

        let registry_path = dir.path().join("remote-devices.json");
        let mut cli_registry = DeviceRegistry::load(&registry_path).expect("cli registry");
        cli_registry
            .revoke_device(&paired.device_id)
            .expect("cli revoke");
        assert_eq!(
            recheck_active_device(&state, &paired.device_id),
            Err(DeviceAuthError::DeviceRevoked)
        );

        let lock_dir = dir.path().join("remote-devices.json.lock");
        let _ = std::fs::remove_file(&lock_dir);
        std::fs::create_dir(&lock_dir).expect("lock dir");
        assert_eq!(
            recheck_active_device(&state, "missing-device"),
            Err(DeviceAuthError::TransientIo)
        );
        std::fs::remove_dir(&lock_dir).expect("remove lock dir");
    }

    #[tokio::test]
    async fn registry_unavailable_during_request_auth_returns_503() {
        let (dir, _state, app) = test_app();
        let paired = pair_device(
            &app,
            dir.path(),
            "dev-registry-outage",
            RemoteScope::Read,
            "phone",
        )
        .await;
        let uri = "/api/v1/sessions";
        let registry_path = dir.path().join("remote-devices.json");
        let original_registry = std::fs::read_to_string(&registry_path).expect("registry contents");

        let lock_path = dir.path().join("remote-devices.json.lock");
        let _ = std::fs::remove_file(&lock_path);
        std::fs::create_dir(&lock_path).expect("lock dir");
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            uri,
            None,
            "registry-io-outage",
        );
        let (status, body) = call(&app, "GET", uri, "127.0.0.1:8899", None, &headers).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(body["code"], json!("device_registry_unavailable"));
        std::fs::remove_dir(&lock_path).expect("remove lock dir");

        std::fs::write(&registry_path, b"{invalid json").expect("corrupt registry");
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            uri,
            None,
            "registry-json-outage",
        );
        let (status, body) = call(&app, "GET", uri, "127.0.0.1:8899", None, &headers).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(body["code"], json!("device_registry_unavailable"));
        std::fs::write(&registry_path, original_registry).expect("restore registry");
    }

    #[tokio::test]
    async fn replay_nonce_is_reserved_only_after_full_device_auth() {
        let (dir, state, app) = test_app();
        let workspace = tempfile::tempdir().expect("workspace");
        let session_id = create_session(&app, workspace.path()).await;
        let paired = pair_device(&app, dir.path(), "dev-replay", RemoteScope::Read, "phone").await;
        let uri = "/api/v1/sessions";

        let ghost_key = generate_device_keypair().expect("ghost keypair");
        let ghost_nonce = "ghost-nonce";
        let headers = device_headers(&ghost_key, "dev-ghost", "GET", uri, None, ghost_nonce);
        let (status, body) = call(&app, "GET", uri, "127.0.0.1:8899", None, &headers).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["code"], json!("invalid_device_auth"));
        {
            let nonces = state
                .remote_device_nonces
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            assert!(
                nonces.is_empty(),
                "unknown device must not reserve a nonce: {nonces:?}"
            );
        }

        let prompt_uri = format!("/api/v1/sessions/{session_id}/prompt");
        let prompt_body = json!({ "text": "denied" });
        let scope_nonce = "scope-nonce";
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "POST",
            &prompt_uri,
            Some(&prompt_body),
            scope_nonce,
        );
        let (status, body) = call(
            &app,
            "POST",
            &prompt_uri,
            "127.0.0.1:8899",
            Some(prompt_body),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], json!("remote_scope_denied"));
        {
            let nonces = state
                .remote_device_nonces
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            assert!(
                !nonces
                    .get(&paired.device_id)
                    .is_some_and(|entries| entries.contains_key(scope_nonce)),
                "scope-denied request must not reserve a nonce: {nonces:?}"
            );
        }

        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            uri,
            None,
            scope_nonce,
        );
        let (status, body) = call(&app, "GET", uri, "127.0.0.1:8899", None, &headers).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        {
            let nonces = state
                .remote_device_nonces
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            assert!(
                nonces
                    .get(&paired.device_id)
                    .is_some_and(|entries| entries.contains_key(scope_nonce))
            );
        }

        let mut uppercase_headers = headers.clone();
        for (name, value) in &mut uppercase_headers {
            if *name == DEVICE_SIGNATURE_HEADER {
                *value = value.to_ascii_uppercase();
            }
        }
        let (status, body) =
            call(&app, "GET", uri, "127.0.0.1:8899", None, &uppercase_headers).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(body["code"], json!("device_auth_replay"));
    }

    #[tokio::test]
    async fn revoking_a_device_terminates_open_sse_stream() {
        use http_body_util::BodyExt;

        let (dir, _state, app) = test_app();
        let workspace = tempfile::tempdir().expect("workspace");
        let session_id = create_session(&app, workspace.path()).await;
        let paired = pair_device(&app, dir.path(), "dev-stream", RemoteScope::Read, "phone").await;
        let stream_uri = format!("/api/v1/sessions/{session_id}/stream");
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            &stream_uri,
            None,
            "open-stream",
        );
        let mut builder = Request::builder()
            .method("GET")
            .uri(&stream_uri)
            .header("host", "my-box.tailnet.ts.net:8899");
        for (name, value) in &headers {
            builder = builder.header(*name, value.as_str());
        }
        let response = app
            .clone()
            .oneshot(builder.body(Body::empty()).expect("stream request"))
            .await
            .expect("stream response");
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body();
        let mut started = false;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(frame) = body.frame().await {
                let frame = frame.expect("frame");
                if frame
                    .data_ref()
                    .is_some_and(|data| String::from_utf8_lossy(data).contains("session_started"))
                {
                    started = true;
                    break;
                }
            }
        })
        .await
        .expect("initial stream frame");
        assert!(started, "stream ended before session_started was received");
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), body.frame())
                .await
                .is_err(),
            "stream must stay open before revocation"
        );

        let revoke_uri = format!("/api/v1/remote/devices/{}/revoke", paired.device_id);
        let (status, response) =
            call(&app, "POST", &revoke_uri, "127.0.0.1:8899", None, &bearer()).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["revoked"], json!(true));

        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(frame) = body.frame().await {
                frame.expect("frame");
            }
        })
        .await
        .expect("revocation must terminate an open SSE stream");
    }

    #[tokio::test]
    async fn cli_revocation_during_journal_replay_stops_before_next_page() {
        use http_body_util::BodyExt;

        let (dir, state, app) = test_app();
        let workspace = tempfile::tempdir().expect("workspace");
        let session_id = create_session(&app, workspace.path()).await;
        let parsed_session: fcode_protocol::SessionId =
            session_id.parse().expect("session id parse");
        let events_before_renames = state
            .engine
            .snapshot(parsed_session)
            .expect("snapshot")
            .summary
            .last_seq;
        for index in 0..600 {
            state
                .engine
                .rename_session(parsed_session, format!("replay title {index}"))
                .expect("rename session");
        }
        let paired = pair_device(
            &app,
            dir.path(),
            "dev-replay-revoke",
            RemoteScope::Read,
            "phone",
        )
        .await;
        let stream_uri = format!("/api/v1/sessions/{session_id}/stream");
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            &stream_uri,
            None,
            "replay-revoke-stream",
        );
        let mut builder = Request::builder()
            .method("GET")
            .uri(&stream_uri)
            .header("host", "my-box.tailnet.ts.net:8899");
        for (name, value) in &headers {
            builder = builder.header(*name, value.as_str());
        }
        let response = app
            .clone()
            .oneshot(builder.body(Body::empty()).expect("stream request"))
            .await
            .expect("stream response");
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body();
        let mut text = String::new();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(frame) = body.frame().await {
                let frame = frame.expect("frame");
                if let Some(data) = frame.data_ref() {
                    text.push_str(&String::from_utf8_lossy(data));
                    if text.contains("session_started") {
                        break;
                    }
                }
            }
        })
        .await
        .expect("first replay event");
        assert!(
            text.contains("session_started"),
            "stream did not start replaying the journal"
        );

        let registry_path = dir.path().join("remote-devices.json");
        let mut cli_registry = DeviceRegistry::load(&registry_path).expect("cli registry");
        cli_registry
            .revoke_device(&paired.device_id)
            .expect("cli revoke");

        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(frame) = body.frame().await {
                let frame = frame.expect("frame");
                if let Some(data) = frame.data_ref() {
                    text.push_str(&String::from_utf8_lossy(data));
                }
            }
        })
        .await
        .expect("stream must terminate after replay revalidation failure");

        let expected_first_page_renames =
            500usize.saturating_sub(usize::try_from(events_before_renames).unwrap_or(usize::MAX));
        let received_renames = text.matches("\"type\":\"session_renamed\"").count();
        assert_eq!(
            received_renames, expected_first_page_renames,
            "stream must stop after the first replay page instead of draining later pages"
        );
        assert!(received_renames < 600);
    }

    #[tokio::test]
    async fn registry_outage_during_lag_catch_up_stops_before_replaying_pages() {
        use http_body_util::BodyExt;

        let (dir, state, app) = test_app();
        let workspace = tempfile::tempdir().expect("workspace");
        let session_id = create_session(&app, workspace.path()).await;
        let parsed_session: fcode_protocol::SessionId =
            session_id.parse().expect("session id parse");
        let paired = pair_device(
            &app,
            dir.path(),
            "dev-lag-outage",
            RemoteScope::Read,
            "phone",
        )
        .await;
        let stream_uri = format!("/api/v1/sessions/{session_id}/stream");
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            &stream_uri,
            None,
            "lag-outage-stream",
        );
        let mut builder = Request::builder()
            .method("GET")
            .uri(&stream_uri)
            .header("host", "my-box.tailnet.ts.net:8899");
        for (name, value) in &headers {
            builder = builder.header(*name, value.as_str());
        }
        let response = app
            .clone()
            .oneshot(builder.body(Body::empty()).expect("stream request"))
            .await
            .expect("stream response");
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body();
        let mut text = String::new();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(frame) = body.frame().await {
                let frame = frame.expect("frame");
                if let Some(data) = frame.data_ref() {
                    text.push_str(&String::from_utf8_lossy(data));
                    if text.contains("session_started") {
                        break;
                    }
                }
            }
        })
        .await
        .expect("initial replay event");

        for index in 0..700 {
            state
                .engine
                .rename_session(parsed_session, format!("lag title {index}"))
                .expect("rename session");
        }
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(frame) = body.frame().await {
                let frame = frame.expect("frame");
                if let Some(data) = frame.data_ref() {
                    text.push_str(&String::from_utf8_lossy(data));
                    if text.contains("event: lag") {
                        break;
                    }
                }
            }
        })
        .await
        .expect("lag notification");
        assert!(text.contains("event: lag"), "stream did not report lag");

        let lock_path = dir.path().join("remote-devices.json.lock");
        let _ = std::fs::remove_file(&lock_path);
        std::fs::create_dir(&lock_path).expect("lock dir");
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while let Some(frame) = body.frame().await {
                let frame = frame.expect("frame");
                if let Some(data) = frame.data_ref() {
                    text.push_str(&String::from_utf8_lossy(data));
                }
            }
        })
        .await
        .expect("stream must terminate after lag catch-up revalidation failure");
        assert_eq!(
            text.matches("\"type\":\"session_renamed\"").count(),
            0,
            "lag catch-up must revalidate before replaying journal pages"
        );
        std::fs::remove_dir(&lock_path).expect("remove lock dir");
    }

    #[tokio::test]
    async fn startup_load_restores_persisted_devices_without_new_pairing() {
        let (dir, state, app) = test_app();
        let paired =
            pair_device(&app, dir.path(), "dev-restart", RemoteScope::Read, "laptop").await;
        drop(app);
        drop(state);

        let engine =
            SessionEngine::open(dir.path().join("reopened.sqlite3"), Arc::new(DummyBackend))
                .expect("reopened engine");
        let reopened =
            Arc::new(DaemonState::new(engine).with_remote_config_dir(dir.path().to_path_buf()));
        assert!(!reopened.remote_enabled());
        reopened
            .load_remote_persistent_state()
            .expect("load persisted remote state");
        assert!(reopened.remote_enabled());
        assert!(
            reopened
                .remote_pairing
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_none(),
            "startup loading must not initialize the in-memory pairing store"
        );

        let app = router_with_settings(Arc::clone(&reopened), true, Some("host-token".to_string()));
        let uri = "/api/v1/sessions";
        let headers = device_headers(
            &paired.keypair,
            &paired.device_id,
            "GET",
            uri,
            None,
            "after-restart",
        );
        let (status, body) = call(
            &app,
            "GET",
            uri,
            "my-box.tailnet.ts.net:8899",
            None,
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let devices = call(
            &app,
            "GET",
            "/api/v1/remote/devices",
            "127.0.0.1:8899",
            None,
            &bearer(),
        )
        .await;
        assert_eq!(devices.0, StatusCode::OK, "{:?}", devices.1);
        assert_eq!(devices.1["devices"][0]["device_id"], json!("dev-restart"));
    }
}
