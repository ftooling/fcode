// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared IPC, journal, and session types for every fcode process.
//!
//! The crate is deliberately dependency-light: `serde` for the wire format,
//! `schemars` for the published JSON schema, `jiff` for RFC 3339 timestamps,
//! and `uuid` for time-ordered identifiers.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub mod error;
pub mod event;
pub mod ids;
pub mod ipc;
pub mod paths;
pub mod profile;
mod schema;
pub mod session;
pub mod verification;

pub use error::{ErrorCode, ProtocolError};
pub use event::{
    ApprovalDecision, ApprovalKind, EndReason, SessionEvent, SessionEventKind, TitleOrigin,
    TokenUsage, TurnPauseReason, event_fits_in_frame, validate_event_batch,
};
pub use ids::{ApprovalId, EventId, SessionId, ToolCallId, TurnId};
pub use ipc::{
    Capabilities, ClientKind, ClientRequest, DEFAULT_EVENT_PAGE, FrameError, HelloRequest,
    HelloResponse, IpcFrame, MAX_EVENT_PAGE, MAX_PROMPT_BYTES, MAX_SESSION_PAGE, MAX_TITLE_BYTES,
    ServerNotification, ServerResponse,
};
pub use paths::{config_dir, data_dir, normalize_display_path};
pub use session::{SessionSnapshot, SessionStatus, SessionSummary};
pub use verification::{
    DEFAULT_VERIFICATION_MAX_RETRIES, DEFAULT_VERIFICATION_OUTPUT_CAP,
    DEFAULT_VERIFICATION_TIMEOUT_MS, MAX_VERIFICATION_CHECKS, MAX_VERIFICATION_MAX_RETRIES,
    MAX_VERIFICATION_OUTPUT_CAP, MAX_VERIFICATION_TIMEOUT_MS, MIN_VERIFICATION_OUTPUT_CAP,
    MIN_VERIFICATION_TIMEOUT_MS, VerificationCheckResult, VerificationCheckSpec,
    VerificationStatus,
};

/// The protocol version advertised by this workspace.
pub const PROTOCOL_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Real short git commit SHA baked at build time by `build.rs`.
pub const BUILD_COMMIT: &str = env!("FCODE_GIT_COMMIT");

/// Product name used in handshakes and schema identifiers.
pub const PRODUCT_NAME: &str = "fcode";

/// Version of the session-journal event schema.
pub const EVENT_SCHEMA_VERSION: u32 = 1;

/// Maximum accepted size of one newline-delimited IPC frame, including the
/// trailing newline. Keeps a hostile peer from exhausting daemon memory.
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Minimal handshake payload exchanged during protocol negotiation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProtocolHello {
    /// Version of the peer's protocol implementation.
    pub protocol_version: String,
}

impl ProtocolHello {
    /// Build a hello payload for the current workspace version.
    #[must_use]
    pub fn current() -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION.to_string(),
        }
    }
}

/// Aggregate schema document published for daemon clients and the desktop
/// bridge. Keeping every public payload here makes schema drift visible in one
/// place.
#[derive(Debug, JsonSchema)]
pub struct ProtocolDocument {
    /// Handshake request.
    pub hello: HelloRequest,
    /// Client request union.
    pub request: ClientRequest,
    /// Server response union.
    pub response: ServerResponse,
    /// Journal event.
    pub event: SessionEvent,
    /// IPC frame envelope.
    pub frame: IpcFrame,
    /// Session summary.
    pub summary: SessionSummary,
    /// Session summary plus a journal window.
    pub snapshot: SessionSnapshot,
    /// Unnumbered push notification.
    pub notification: ServerNotification,
}

/// Render the aggregate protocol schema as JSON.
///
/// # Errors
///
/// Returns a serialization error if `schemars` produces a value that cannot be
/// represented as JSON.
pub fn protocol_schema() -> Result<serde_json::Value, serde_json::Error> {
    serde_json::to_value(schemars::schema_for!(ProtocolDocument))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_event(session_id: SessionId, seq: u64) -> SessionEvent {
        SessionEvent::new(
            session_id,
            seq,
            SessionEventKind::UserMessage {
                turn_id: TurnId::new(),
                text: "hello".to_string(),
            },
        )
    }

    fn ping_frame(request_id: u64, nonce_len: usize) -> IpcFrame {
        IpcFrame::Request {
            request_id,
            request: ClientRequest::Ping {
                nonce: Some("x".repeat(nonce_len)),
            },
        }
    }

    fn delta_event(session_id: SessionId, text_len: usize) -> SessionEvent {
        SessionEvent::new(
            session_id,
            1,
            SessionEventKind::AssistantDelta {
                turn_id: TurnId::new(),
                text: "x".repeat(text_len),
            },
        )
    }

    #[test]
    fn hello_round_trips_and_matches_the_workspace_version() {
        let hello = ProtocolHello::current();
        let encoded = serde_json::to_string(&hello).expect("serialize hello");
        let decoded: ProtocolHello = serde_json::from_str(&encoded).expect("deserialize hello");
        assert_eq!(decoded, hello);
        assert_eq!(decoded.protocol_version, PROTOCOL_VERSION);
    }

    #[test]
    fn timestamps_use_rfc3339_and_round_trip() {
        let session_id = SessionId::new();
        let event = sample_event(session_id, 1);
        let json = serde_json::to_value(&event).expect("serialize event");
        let at = json["at"].as_str().expect("timestamp string");
        assert!(at.ends_with('Z'), "expected UTC RFC 3339, got {at}");
        let decoded: SessionEvent = serde_json::from_value(json).expect("deserialize event");
        assert_eq!(decoded.at, event.at);
    }

    #[test]
    fn event_kinds_are_adjacently_tagged_and_round_trip() {
        let session_id = SessionId::new();
        let event = sample_event(session_id, 7);
        let json = serde_json::to_value(&event).expect("serialize event");
        assert_eq!(json["schema_version"], EVENT_SCHEMA_VERSION);
        assert_eq!(json["kind"]["type"], "user_message");
        assert_eq!(json["kind"]["data"]["text"], "hello");
        let decoded: SessionEvent = serde_json::from_value(json).expect("deserialize event");
        assert_eq!(decoded, event);
    }

    #[test]
    fn event_batch_validation_rejects_bad_order_zero_and_mixed_sessions() {
        let session_id = SessionId::new();
        let ordered = vec![sample_event(session_id, 1), sample_event(session_id, 2)];
        validate_event_batch(session_id, &ordered).expect("ordered batch");

        let reversed = vec![sample_event(session_id, 2), sample_event(session_id, 1)];
        assert!(validate_event_batch(session_id, &reversed).is_err());

        let duplicate = vec![sample_event(session_id, 2), sample_event(session_id, 2)];
        assert!(validate_event_batch(session_id, &duplicate).is_err());

        let zero = vec![sample_event(session_id, 0)];
        assert!(validate_event_batch(session_id, &zero).is_err());

        let mixed = vec![
            sample_event(session_id, 1),
            sample_event(SessionId::new(), 2),
        ];
        assert!(validate_event_batch(session_id, &mixed).is_err());

        assert!(validate_event_batch(session_id, &[]).is_err());
    }

    #[test]
    fn tool_call_event_preserves_provider_id_and_reasoning() {
        let session_id = SessionId::new();
        let event = SessionEvent::new(
            session_id,
            3,
            SessionEventKind::ToolCallRequested {
                turn_id: TurnId::new(),
                call_id: ToolCallId::new(),
                provider_call_id: Some("call_abc".to_string()),
                reasoning: Some("need the file".to_string()),
                thought_signature: Some("sig".to_string()),
                tool: "read_file".to_string(),
                arguments: serde_json::json!({"path": "README.md"}),
            },
        );
        let json = serde_json::to_value(&event).expect("serialize event");
        assert_eq!(json["kind"]["data"]["provider_call_id"], "call_abc");
        assert_eq!(json["kind"]["data"]["reasoning"], "need the file");
        let decoded: SessionEvent = serde_json::from_value(json).expect("deserialize event");
        assert_eq!(decoded, event);
    }

    #[test]
    fn requests_and_responses_round_trip() {
        let request = ClientRequest::SubmitPrompt {
            session_id: SessionId::new(),
            turn_id: TurnId::new(),
            text: "write a test".to_string(),
        };
        let json = serde_json::to_value(&request).expect("serialize request");
        assert_eq!(json["method"], "submit_prompt");
        assert_eq!(
            serde_json::from_value::<ClientRequest>(json).expect("deserialize request"),
            request
        );

        let response =
            ServerResponse::Error(ProtocolError::new(ErrorCode::RateLimited, "retry later"));
        let json = serde_json::to_value(&response).expect("serialize response");
        assert_eq!(json["result"], "error");
        assert_eq!(json["data"]["code"], "rate_limited");
        assert_eq!(
            serde_json::from_value::<ServerResponse>(json).expect("deserialize response"),
            response
        );
    }

    #[test]
    fn prompt_and_page_limits_are_enforced() {
        let at_limit = ClientRequest::SubmitPrompt {
            session_id: SessionId::new(),
            turn_id: TurnId::new(),
            text: "x".repeat(MAX_PROMPT_BYTES),
        };
        at_limit.validate().expect("prompt at the limit");

        let over_limit = ClientRequest::SubmitPrompt {
            session_id: SessionId::new(),
            turn_id: TurnId::new(),
            text: "x".repeat(MAX_PROMPT_BYTES + 1),
        };
        assert!(matches!(
            over_limit.validate(),
            Err(ProtocolError {
                code: ErrorCode::InvalidRequest,
                ..
            })
        ));
        assert!(
            ClientRequest::SubmitPrompt {
                session_id: SessionId::new(),
                turn_id: TurnId::new(),
                text: String::new(),
            }
            .validate()
            .is_err()
        );

        let start = ClientRequest::StartSession {
            cwd: "/repo".to_string(),
            model: "mock-provider/mock-model-fast".to_string(),
            title: None,
            prompt: Some("x".repeat(MAX_PROMPT_BYTES + 1)),
        };
        assert!(start.validate().is_err());

        let max_events = ClientRequest::GetEvents {
            session_id: SessionId::new(),
            after_seq: None,
            limit: Some(MAX_EVENT_PAGE),
        };
        max_events.validate().expect("event page at the limit");
        let too_many_events = ClientRequest::GetEvents {
            session_id: SessionId::new(),
            after_seq: None,
            limit: Some(MAX_EVENT_PAGE + 1),
        };
        assert!(too_many_events.validate().is_err());
        let zero_events = ClientRequest::GetEvents {
            session_id: SessionId::new(),
            after_seq: None,
            limit: Some(0),
        };
        assert!(zero_events.validate().is_err());

        let max_sessions = ClientRequest::ListSessions {
            limit: Some(MAX_SESSION_PAGE),
        };
        max_sessions.validate().expect("session page at the limit");
        assert!(
            ClientRequest::ListSessions {
                limit: Some(MAX_SESSION_PAGE + 1),
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn ipc_frames_round_trip_and_enforce_the_exact_size_boundary() {
        let frame = ping_frame(42, 0);
        let bytes = frame.encode().expect("encode frame");
        assert_eq!(bytes.last(), Some(&b'\n'));
        assert!(frame.fits_in_frame().expect("measure frame"));
        let decoded: IpcFrame =
            serde_json::from_slice(&bytes[..bytes.len() - 1]).expect("decode frame");
        assert_eq!(decoded, frame);

        let base = ping_frame(43, 1);
        let overhead = base.encode().expect("base frame").len() - 1;
        let exact = ping_frame(43, MAX_FRAME_BYTES - overhead);
        assert_eq!(
            exact.encode().expect("exact boundary").len(),
            MAX_FRAME_BYTES
        );
        assert!(exact.fits_in_frame().expect("exact fits"));

        let over = ping_frame(43, MAX_FRAME_BYTES - overhead + 1);
        assert!(matches!(
            over.encode(),
            Err(FrameError::TooLarge {
                size,
                limit: MAX_FRAME_BYTES
            }) if size == MAX_FRAME_BYTES + 1
        ));
        assert!(!over.fits_in_frame().expect("oversized fits check"));

        let oversized_prompt = ClientRequest::SubmitPrompt {
            session_id: SessionId::new(),
            turn_id: TurnId::new(),
            text: "x".repeat(MAX_PROMPT_BYTES + 1),
        };
        assert!(matches!(
            oversized_prompt.validate(),
            Err(ProtocolError {
                code: ErrorCode::InvalidRequest,
                ..
            })
        ));
    }

    #[test]
    fn event_frame_boundary_includes_the_larger_replay_envelope() {
        let session_id = SessionId::new();
        let mut base = delta_event(session_id, 1);
        let response_overhead = IpcFrame::Response {
            request_id: 0,
            response: ServerResponse::Events {
                session_id,
                events: vec![base.clone()],
                next_seq: None,
                has_more: false,
            },
        }
        .encode()
        .expect("base event response")
        .len()
            - 1;

        base.kind = SessionEventKind::AssistantDelta {
            turn_id: TurnId::new(),
            text: "x".repeat(MAX_FRAME_BYTES - response_overhead),
        };
        assert!(event_fits_in_frame(&base).expect("exact replay event fits"));

        let mut over = base.clone();
        over.kind = SessionEventKind::AssistantDelta {
            turn_id: TurnId::new(),
            text: "x".repeat(MAX_FRAME_BYTES - response_overhead + 1),
        };
        let mut push_base = base.clone();
        push_base.kind = SessionEventKind::AssistantDelta {
            turn_id: TurnId::new(),
            text: "x".to_string(),
        };
        let push_overhead = IpcFrame::Event { event: push_base }
            .encode()
            .expect("base push event")
            .len()
            - 1;
        let mut push_exact = over.clone();
        push_exact.kind = SessionEventKind::AssistantDelta {
            turn_id: TurnId::new(),
            text: "x".repeat(MAX_FRAME_BYTES - push_overhead),
        };
        assert!(
            !event_fits_in_frame(&push_exact).expect("push-only event rejected"),
            "an event that only fits the push envelope must not be admitted"
        );
        assert!(!event_fits_in_frame(&over).expect("oversized event check"));
    }

    #[test]
    fn event_response_batches_are_validated_before_encoding() {
        let session_id = SessionId::new();
        let zero = IpcFrame::Response {
            request_id: 1,
            response: ServerResponse::Events {
                session_id,
                events: vec![sample_event(session_id, 0)],
                next_seq: None,
                has_more: false,
            },
        };
        assert!(matches!(zero.encode(), Err(FrameError::Invalid(_))));

        let mixed = IpcFrame::Response {
            request_id: 2,
            response: ServerResponse::Events {
                session_id,
                events: vec![sample_event(SessionId::new(), 1)],
                next_seq: None,
                has_more: false,
            },
        };
        assert!(matches!(mixed.encode(), Err(FrameError::Invalid(_))));

        let empty = IpcFrame::Response {
            request_id: 3,
            response: ServerResponse::Events {
                session_id,
                events: Vec::new(),
                next_seq: None,
                has_more: false,
            },
        };
        assert!(empty.encode().is_ok(), "empty pages are valid");
    }

    #[test]
    fn session_status_helpers_match_terminal_states() {
        assert!(SessionStatus::Idle.accepts_prompts());
        assert!(!SessionStatus::Active.accepts_prompts());
        assert!(!SessionStatus::AwaitingApproval.accepts_prompts());
        assert!(SessionStatus::Ended.is_terminal());
        assert!(SessionStatus::Failed.is_terminal());
        assert!(!SessionStatus::Ended.accepts_prompts());
    }

    #[test]
    fn protocol_schema_covers_every_public_payload() {
        let schema = protocol_schema().expect("render schema");
        let properties = schema["properties"].as_object().expect("schema properties");
        for key in [
            "hello",
            "request",
            "response",
            "event",
            "frame",
            "summary",
            "snapshot",
            "notification",
        ] {
            assert!(properties.contains_key(key), "missing schema key {key}");
        }
        let encoded = serde_json::to_string(&schema).expect("schema text");
        assert!(
            encoded.contains("\"format\":\"uuid\""),
            "UUID format missing"
        );
        assert!(
            encoded.contains("\"format\":\"date-time\""),
            "date-time format missing"
        );
    }

    #[test]
    fn build_commit_is_never_dev_and_is_a_real_sha_when_available() {
        assert_ne!(BUILD_COMMIT, "dev");
        if BUILD_COMMIT == "unknown" {
            // Source-only builds without git metadata fall back to `unknown`;
            // scripts/check-release-fidelity.sh rejects that on shipped binaries.
            return;
        }
        assert_eq!(BUILD_COMMIT, BUILD_COMMIT.to_ascii_lowercase());
        assert!(
            (7..=40).contains(&BUILD_COMMIT.len()),
            "unexpected commit format: {BUILD_COMMIT}"
        );
        assert!(
            BUILD_COMMIT.chars().all(|ch| ch.is_ascii_hexdigit()),
            "commit must be hexadecimal: {BUILD_COMMIT}"
        );
    }
}
