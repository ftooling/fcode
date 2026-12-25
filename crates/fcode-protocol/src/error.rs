// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Machine-readable protocol failures.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Stable error codes understood by the TUI, desktop shell, and ACP bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The request did not match the protocol schema.
    InvalidRequest,
    /// The peer speaks an unsupported protocol version.
    UnsupportedVersion,
    /// The referenced session, turn, or approval does not exist.
    NotFound,
    /// The request conflicts with current state (for example a cancelled turn).
    Conflict,
    /// The caller is not allowed to perform the request.
    Unauthorized,
    /// The provider or daemon is rate limited; retry after a delay.
    RateLimited,
    /// A transient upstream failure; the operation may be retried.
    Unavailable,
    /// A tool invocation was denied by the daemon policy boundary.
    ToolPolicyDenied,
    /// The session already has an active turn; the client may retry or queue.
    SessionBusy,
    /// The model backend failed in a way that needs user action or inspection.
    Backend,
    /// An unexpected internal failure.
    Internal,
}

/// Error payload carried by an IPC response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProtocolError {
    /// Stable machine-readable code.
    pub code: ErrorCode,
    /// Human-readable explanation safe to show in a terminal.
    pub message: String,
    /// Whether the client may retry the same request unchanged.
    pub retryable: bool,
    /// Optional structured details (never contains credentials).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl ProtocolError {
    /// Build an error without structured details.
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: matches!(
                code,
                ErrorCode::RateLimited | ErrorCode::Unavailable | ErrorCode::SessionBusy
            ),
            details: None,
        }
    }

    /// Attach structured details.
    #[must_use]
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}

impl std::error::Error for ProtocolError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_codes_are_retryable_and_client_errors_are_not() {
        assert!(ProtocolError::new(ErrorCode::RateLimited, "slow down").retryable);
        assert!(ProtocolError::new(ErrorCode::Unavailable, "upstream").retryable);
        assert!(ProtocolError::new(ErrorCode::SessionBusy, "active turn").retryable);
        assert!(!ProtocolError::new(ErrorCode::InvalidRequest, "bad").retryable);
        assert!(!ProtocolError::new(ErrorCode::Conflict, "stale").retryable);
        assert!(!ProtocolError::new(ErrorCode::ToolPolicyDenied, "blocked").retryable);
    }

    #[test]
    fn error_round_trips_with_and_without_details() {
        let plain = ProtocolError::new(ErrorCode::NotFound, "missing session");
        let json = serde_json::to_value(&plain).expect("serialize error");
        assert!(json.get("details").is_none());
        assert_eq!(
            serde_json::from_value::<ProtocolError>(json).expect("deserialize error"),
            plain
        );

        let detailed = plain.with_details(serde_json::json!({ "session_id": "abc" }));
        let json = serde_json::to_value(&detailed).expect("serialize detailed error");
        assert_eq!(json["details"]["session_id"], "abc");
    }
}
