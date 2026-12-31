// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Session summaries and snapshots exposed over IPC.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::event::SessionEvent;
use crate::ids::SessionId;
use crate::verification::{VerificationCheckResult, VerificationStatus};

/// Lifecycle state of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SessionStatus {
    /// A turn is running.
    Active,
    /// A tool call is blocked on a human approval.
    AwaitingApproval,
    /// The session is open but no turn is running.
    Idle,
    /// The session ended cleanly.
    Ended,
    /// The session ended after an unrecoverable error.
    Failed,
}

impl SessionStatus {
    /// Whether the session can accept a new prompt. Only an idle session can;
    /// queued prompts during an active turn are not modelled yet.
    #[must_use]
    pub const fn accepts_prompts(self) -> bool {
        matches!(self, Self::Idle)
    }

    /// Whether the session is closed.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Ended | Self::Failed)
    }
}

/// Lightweight session metadata returned by `ListSessions`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSummary {
    /// Session identifier.
    pub id: SessionId,
    /// Parent session when this session was branched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<SessionId>,
    /// Human-readable title.
    pub title: String,
    /// Working directory the session may edit.
    pub cwd: String,
    /// Provider/model pair selected at creation time.
    pub model: String,
    /// Current lifecycle state.
    pub status: SessionStatus,
    /// Creation time in RFC 3339 form.
    #[schemars(schema_with = "crate::schema::timestamp_schema")]
    pub created_at: jiff::Timestamp,
    /// Last mutation time in RFC 3339 form.
    #[schemars(schema_with = "crate::schema::timestamp_schema")]
    pub updated_at: jiff::Timestamp,
    /// Sequence number of the newest event.
    pub last_seq: u64,
    /// Total number of persisted events.
    pub event_count: u64,
    /// Verification state of the latest turn; defaults to not checked.
    #[serde(default)]
    pub verification_status: VerificationStatus,
    /// Bounded check outcomes from the latest verification attempt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verification_checks: Vec<VerificationCheckResult>,
}

impl SessionSummary {
    /// Return a list-safe copy with per-check output text omitted.
    ///
    /// `ListSessions` returns up to [`crate::MAX_SESSION_PAGE`] summaries. Full
    /// bounded check outputs can exceed [`crate::MAX_FRAME_BYTES`], so list
    /// projections keep check metadata but strip output; per-session reads
    /// still return the complete summary.
    #[must_use]
    pub fn compact_for_list(&self) -> Self {
        let mut summary = self.clone();
        for check in &mut summary.verification_checks {
            check.output.clear();
        }
        summary
    }
}

/// A summary plus a contiguous window of its journal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSnapshot {
    /// Session metadata.
    pub summary: SessionSummary,
    /// Events ordered by `seq`.
    pub events: Vec<SessionEvent>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IpcFrame, MAX_FRAME_BYTES, ServerResponse, VerificationCheckResult};

    fn summary_with_checks(index: usize) -> SessionSummary {
        let now = jiff::Timestamp::now();
        SessionSummary {
            id: SessionId::new(),
            parent_id: None,
            title: format!("session {index}"),
            cwd: "/workspace".to_string(),
            model: "mock/model".to_string(),
            status: SessionStatus::Idle,
            created_at: now,
            updated_at: now,
            last_seq: 1,
            event_count: 1,
            verification_status: VerificationStatus::Failed,
            verification_checks: (0..8)
                .map(|check| VerificationCheckResult {
                    name: format!("check {check}"),
                    program: "cargo".to_string(),
                    args: vec!["test".to_string()],
                    passed: false,
                    exit_code: Some(101),
                    duration_ms: 1_250,
                    timed_out: false,
                    output: "x".repeat(32 * 1024),
                })
                .collect(),
        }
    }

    #[test]
    fn compact_list_projection_fits_the_ipc_frame_limit() {
        let summaries: Vec<SessionSummary> = (0..16).map(summary_with_checks).collect();
        let full = IpcFrame::Response {
            request_id: 1,
            response: ServerResponse::Sessions {
                sessions: summaries.clone(),
            },
        };
        assert!(!full.fits_in_frame().expect("measure full list"));

        let compact = IpcFrame::Response {
            request_id: 1,
            response: ServerResponse::Sessions {
                sessions: summaries
                    .iter()
                    .map(SessionSummary::compact_for_list)
                    .collect(),
            },
        };
        let encoded = compact.encode().expect("compact list fits");
        assert!(encoded.len() <= MAX_FRAME_BYTES);
        let decoded: IpcFrame =
            serde_json::from_slice(&encoded[..encoded.len() - 1]).expect("decoded compact list");
        let IpcFrame::Response {
            response: ServerResponse::Sessions { sessions },
            ..
        } = decoded
        else {
            panic!("expected sessions response");
        };
        assert_eq!(sessions.len(), 16);
        assert_eq!(sessions[0].verification_checks.len(), 8);
        assert!(sessions[0].verification_checks[0].output.is_empty());
        assert_eq!(summaries[0].verification_checks[0].output.len(), 32 * 1024);
    }
}
