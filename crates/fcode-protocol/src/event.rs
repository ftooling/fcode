// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Append-only session journal events.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::EVENT_SCHEMA_VERSION;
use crate::error::ProtocolError;
use crate::ids::{ApprovalId, EventId, SessionId, ToolCallId, TurnId};
use crate::verification::{VerificationCheckResult, VerificationStatus};

/// Why a session stopped accepting turns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    /// The user closed the session cleanly.
    Completed,
    /// The user cancelled the session.
    Cancelled,
    /// The daemon stopped the session after an unrecoverable failure.
    Failed,
    /// The daemon restarted and ended the stale session.
    DaemonShutdown,
}

/// What kind of action is waiting for human approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    /// A file edit that would change the working tree.
    FileEdit,
    /// A shell command or process spawn.
    ShellCommand,
    /// An outbound network request.
    NetworkAccess,
    /// Any other privileged capability.
    Other,
}

/// The user's decision on an approval request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    /// Allow this single request.
    Approve,
    /// Allow this and future equivalent requests in the session.
    ApproveForSession,
    /// Reject the request and tell the model.
    Deny,
}

/// Token accounting reported by a provider for one assistant message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TokenUsage {
    /// Prompt/input tokens.
    pub input_tokens: u64,
    /// Completion/output tokens.
    pub output_tokens: u64,
    /// Reasoning tokens when the provider reports them separately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    /// Prompt tokens served from the provider cache when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
}

/// Why a foreground turn paused cleanly without failing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TurnPauseReason {
    /// The configured agent step budget was reached after a wrap-up turn.
    MaxStepsReached,
}

/// Where a `SessionRenamed` title came from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TitleOrigin {
    /// Deterministic placeholder derived from the first prompt.
    Provisional,
    /// Bounded background model refinement.
    Generated,
    /// Explicit user rename; always wins over automatic titles.
    #[default]
    Manual,
}

/// One immutable event in a session journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionEvent {
    /// Event schema version; readers reject unknown major versions.
    pub schema_version: u32,
    /// Unique event identifier.
    pub id: EventId,
    /// Session this event belongs to.
    pub session_id: SessionId,
    /// Strictly increasing per-session sequence number, starting at 1.
    pub seq: u64,
    /// Wall-clock creation time in RFC 3339 form.
    #[schemars(schema_with = "crate::schema::timestamp_schema")]
    pub at: jiff::Timestamp,
    /// Event payload.
    pub kind: SessionEventKind,
}

impl SessionEvent {
    /// Build an event stamped with the current protocol schema version.
    #[must_use]
    pub fn new(session_id: SessionId, seq: u64, kind: SessionEventKind) -> Self {
        Self {
            schema_version: EVENT_SCHEMA_VERSION,
            id: EventId::new(),
            session_id,
            seq,
            at: jiff::Timestamp::now(),
            kind,
        }
    }
}

/// Payloads of the append-only session journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "type", content = "data")]
pub enum SessionEventKind {
    /// A new session was created.
    SessionStarted {
        /// Working directory the agent is allowed to edit.
        cwd: String,
        /// Provider/model pair selected for the session.
        model: String,
        /// Human-readable title.
        title: String,
    },
    /// A persisted session was reopened after a daemon restart.
    SessionResumed {
        /// Last sequence number known to the client.
        from_seq: u64,
    },
    /// The session title was assigned (provisional, generated, or manual).
    SessionRenamed {
        /// New human-readable title.
        title: String,
        /// Provenance of the title; manual renames lock the title.
        #[serde(default)]
        origin: TitleOrigin,
    },
    /// A new session was branched from this session's journal.
    SessionBranched {
        /// Source session.
        parent: SessionId,
    },
    /// The provider/model was switched without losing context.
    ModelChanged {
        /// Previous route.
        from: String,
        /// New route.
        to: String,
    },
    /// The user submitted a prompt.
    UserMessage {
        /// Turn that this prompt starts.
        turn_id: TurnId,
        /// Prompt text.
        text: String,
    },
    /// The final assistant message for a turn.
    AssistantMessage {
        /// Turn this message answers.
        turn_id: TurnId,
        /// Answer text.
        text: String,
        /// Provider reasoning text, preserved for strict upstreams.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reasoning: Option<String>,
        /// Provider/model pair that produced the answer.
        model: String,
        /// Token usage when reported.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<TokenUsage>,
    },
    /// Streaming assistant text for a turn. Emitted as an IPC notification and
    /// not persisted token by token; the final `AssistantMessage` is the
    /// journal source of truth.
    AssistantDelta {
        /// Turn that produced the delta.
        turn_id: TurnId,
        /// Incremental text.
        text: String,
    },
    /// The model asked to run a tool.
    ToolCallRequested {
        /// Turn that requested the call.
        turn_id: TurnId,
        /// Stable fcode identifier used to correlate the result.
        call_id: ToolCallId,
        /// Upstream provider call identifier, preserved so a later turn can
        /// replay the exact assistant tool-call message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider_call_id: Option<String>,
        /// Reasoning text attached to the assistant tool-call message. Strict
        /// DeepSeek-compatible upstreams require it on later turns.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reasoning: Option<String>,
        /// Gemini thought signature attached to the provider tool call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thought_signature: Option<String>,
        /// Registered tool name.
        tool: String,
        /// Validated JSON arguments.
        arguments: serde_json::Value,
    },
    /// One model inference step completed with structured token usage.
    StepCompleted {
        /// Turn that produced the step.
        turn_id: TurnId,
        /// One-based inference step index within the turn.
        step: u32,
        /// Provider/model pair that produced this step.
        model: String,
        /// Token accounting for this step.
        usage: TokenUsage,
        /// Number of tool calls requested by this step.
        tool_calls: u32,
        /// Wall-clock duration of the provider step in milliseconds.
        duration_ms: u64,
        /// Total provider attempts used by this step, including retries.
        #[serde(default)]
        attempts: u32,
    },
    /// A tool call finished successfully or with a captured error.
    ToolCallCompleted {
        /// Turn that requested the call.
        turn_id: TurnId,
        /// Tool-call identifier from the request.
        call_id: ToolCallId,
        /// Whether the tool succeeded.
        ok: bool,
        /// Output or error text, already truncated by the producer.
        output: String,
        /// Wall-clock duration in milliseconds.
        duration_ms: u64,
        /// Structured failure reason when the engine ended the call itself,
        /// such as an enforced tool timeout.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        /// Configured timeout in milliseconds when the engine limit ended the
        /// call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
    },
    /// A privileged action is waiting for a human decision.
    ApprovalRequested {
        /// Turn that triggered the request.
        turn_id: TurnId,
        /// Approval identifier used by `ResolveApproval`.
        approval_id: ApprovalId,
        /// Capability class being requested.
        kind: ApprovalKind,
        /// Short summary safe to render in a card.
        summary: String,
        /// Exact tool arguments for the Inspect action.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        arguments: Option<serde_json::Value>,
    },
    /// A human resolved an approval request.
    ApprovalResolved {
        /// Approval identifier from the request.
        approval_id: ApprovalId,
        /// Decision that was applied.
        decision: ApprovalDecision,
    },
    /// The user cancelled the active turn.
    TurnCancelled {
        /// Turn that was cancelled.
        turn_id: TurnId,
        /// Why the turn was cancelled.
        reason: String,
    },
    /// The turn reached a configured budget and paused cleanly so the user can
    /// continue from the saved conversation context.
    TurnPaused {
        /// Turn that paused.
        turn_id: TurnId,
        /// Structured pause reason.
        reason: TurnPauseReason,
        /// Step budget that was reached.
        step_limit: u32,
    },
    /// One verification attempt finished for a turn.
    VerificationCompleted {
        /// Turn whose checks ran.
        turn_id: TurnId,
        /// One-based attempt number within the turn.
        attempt: u32,
        /// Maximum number of attempts allowed within the turn.
        max_attempts: u32,
        /// Explicit verification state after the attempt.
        status: VerificationStatus,
        /// Per-check bounded outcomes (empty when no checks were configured).
        #[serde(default)]
        checks: Vec<VerificationCheckResult>,
    },
    /// A user-facing informational notice, such as a repository instruction
    /// warning.
    Notice {
        /// Human-readable notice text.
        text: String,
    },
    /// A failed provider attempt will be retried after a visible wait.
    ProviderRetry {
        /// Turn waiting for the next provider attempt.
        turn_id: TurnId,
        /// Upcoming attempt number, starting at 2 after the first failure.
        #[serde(default)]
        attempt: u32,
        /// Maximum attempts allowed for this request.
        #[serde(default)]
        max_attempts: u32,
        /// Wait before the upcoming attempt in milliseconds.
        #[serde(default)]
        delay_ms: u64,
        /// Safe, credential-free reason for the retry.
        #[serde(default)]
        reason: String,
    },
    /// A recoverable or fatal error was surfaced to the client.
    Error {
        /// Structured protocol error.
        error: ProtocolError,
    },
    /// The session is closed.
    SessionEnded {
        /// Why the session ended.
        reason: EndReason,
    },
}

/// Validate a batch of events before appending or replaying it.
///
/// # Errors
///
/// Returns a human-readable reason when the batch is empty, mixes sessions,
/// uses an unknown schema version, or is not strictly ordered.
pub fn validate_event_batch(session_id: SessionId, events: &[SessionEvent]) -> Result<(), String> {
    if events.is_empty() {
        return Err("event batch is empty".to_string());
    }
    let mut previous = None;
    for event in events {
        if event.seq == 0 {
            return Err("event sequence numbers start at 1".to_string());
        }
        if event.session_id != session_id {
            return Err(format!(
                "event {} belongs to session {} instead of {}",
                event.seq, event.session_id, session_id
            ));
        }
        if event.schema_version != EVENT_SCHEMA_VERSION {
            return Err(format!(
                "event {} uses schema version {} instead of {}",
                event.seq, event.schema_version, EVENT_SCHEMA_VERSION
            ));
        }
        if let Some(previous) = previous
            && event.seq <= previous
        {
            return Err(format!(
                "event sequence {} does not follow {}",
                event.seq, previous
            ));
        }
        previous = Some(event.seq);
    }
    Ok(())
}

/// Whether the event fits both the push envelope and a single-event
/// `ServerResponse::Events` replay envelope, including trailing newlines.
/// Replay is the larger envelope, so journal admission must satisfy both.
///
/// # Errors
///
/// Returns a frame error when the event cannot be encoded.
pub fn event_fits_in_frame(event: &SessionEvent) -> Result<bool, crate::ipc::FrameError> {
    use crate::ipc::{IpcFrame, ServerResponse};

    let push_fits = IpcFrame::Event {
        event: event.clone(),
    }
    .fits_in_frame()?;
    if !push_fits {
        return Ok(false);
    }
    IpcFrame::Response {
        request_id: 0,
        response: ServerResponse::Events {
            session_id: event.session_id,
            events: vec![event.clone()],
            next_seq: None,
            has_more: false,
        },
    }
    .fits_in_frame()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_completed_accepts_status_and_checks() {
        let kind = SessionEventKind::VerificationCompleted {
            turn_id: TurnId::new(),
            attempt: 1,
            max_attempts: 2,
            status: VerificationStatus::Failed,
            checks: vec![VerificationCheckResult {
                name: "tests".to_string(),
                program: "cargo".to_string(),
                args: vec!["test".to_string()],
                passed: false,
                exit_code: Some(101),
                duration_ms: 12,
                timed_out: false,
                output: "failed".to_string(),
            }],
        };
        let value = serde_json::to_value(&kind).expect("serialize");
        assert_eq!(value["type"], "verification_completed");
        assert_eq!(value["data"]["status"], "failed");
        let decoded: SessionEventKind = serde_json::from_value(value).expect("decode");
        assert_eq!(decoded, kind);
    }

    #[test]
    fn tool_call_completed_accepts_legacy_payload_without_timeout_fields() {
        let mut value = serde_json::to_value(SessionEventKind::ToolCallCompleted {
            turn_id: TurnId::new(),
            call_id: ToolCallId::new(),
            ok: false,
            output: "legacy failure".to_string(),
            duration_ms: 42,
            reason: Some("timed out after 300s".to_string()),
            timeout_ms: Some(300_000),
        })
        .expect("serialize");
        let data = value
            .get_mut("data")
            .and_then(serde_json::Value::as_object_mut)
            .expect("event data");
        data.remove("reason");
        data.remove("timeout_ms");

        let legacy: SessionEventKind = serde_json::from_value(value).expect("legacy payload");
        match legacy {
            SessionEventKind::ToolCallCompleted {
                duration_ms,
                reason,
                timeout_ms,
                ..
            } => {
                assert_eq!(duration_ms, 42);
                assert_eq!(reason, None);
                assert_eq!(timeout_ms, None);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn step_completed_accepts_legacy_payload_without_attempts() {
        let mut value = serde_json::to_value(SessionEventKind::StepCompleted {
            turn_id: TurnId::new(),
            step: 2,
            model: "vultr/test".to_string(),
            usage: TokenUsage::default(),
            tool_calls: 1,
            duration_ms: 99,
            attempts: 3,
        })
        .expect("serialize");
        let data = value
            .get_mut("data")
            .and_then(serde_json::Value::as_object_mut)
            .expect("event data");
        data.remove("attempts");

        let legacy: SessionEventKind = serde_json::from_value(value).expect("legacy payload");
        match legacy {
            SessionEventKind::StepCompleted {
                step,
                duration_ms,
                attempts,
                ..
            } => {
                assert_eq!(step, 2);
                assert_eq!(duration_ms, 99);
                assert_eq!(attempts, 0);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn provider_retry_round_trips_and_defaults_missing_fields() {
        let event = SessionEventKind::ProviderRetry {
            turn_id: TurnId::new(),
            attempt: 2,
            max_attempts: 3,
            delay_ms: 1_500,
            reason: "rate limited (HTTP 429)".to_string(),
        };
        let encoded = serde_json::to_value(&event).expect("serialize");
        let decoded: SessionEventKind =
            serde_json::from_value(encoded.clone()).expect("round trip");
        assert_eq!(decoded, event);

        let mut data = encoded;
        let object = data
            .get_mut("data")
            .and_then(serde_json::Value::as_object_mut)
            .expect("event data");
        object.remove("attempt");
        object.remove("max_attempts");
        object.remove("delay_ms");
        object.remove("reason");
        let defaults: SessionEventKind = serde_json::from_value(data).expect("defaulted payload");
        match defaults {
            SessionEventKind::ProviderRetry {
                attempt,
                max_attempts,
                delay_ms,
                reason,
                ..
            } => {
                assert_eq!(attempt, 0);
                assert_eq!(max_attempts, 0);
                assert_eq!(delay_ms, 0);
                assert!(reason.is_empty());
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
}
