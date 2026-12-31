// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Core session-loop errors.

use std::fmt;

use fcode_protocol::{ErrorCode, ProtocolError, SessionId};
use thiserror::Error;

/// Failure surfaced by the event-sourced session engine.
#[derive(Debug, Error)]
pub enum CoreError {
    /// SQLite journal or projection failure.
    #[error(transparent)]
    Store(#[from] fcode_memory::MemoryError),
    /// Unknown session.
    #[error("session `{0}` does not exist")]
    SessionNotFound(SessionId),
    /// The session already has a foreground turn.
    #[error("session `{0}` already has an active turn")]
    SessionBusy(SessionId),
    /// This turn id was already journaled for the session.
    #[error("turn `{0}` was already submitted")]
    DuplicateTurn(fcode_protocol::TurnId),
    /// Terminal sessions cannot accept prompts.
    #[error("session `{0}` is closed")]
    SessionClosed(SessionId),
    /// Request validation failed.
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// The encoded event would exceed the IPC frame limit.
    #[error("journal event is too large: {0}")]
    EventTooLarge(String),
    /// A tool call was denied by the daemon policy boundary.
    #[error(transparent)]
    ToolPolicyDenied(#[from] ToolPolicyDenied),
    /// The model backend failed.
    #[error("model backend failed: {0}")]
    Backend(String),
    /// The model provider rate limited the request.
    #[error("model provider rate limited: {0}")]
    RateLimited(String),
    /// The model provider request timed out.
    #[error("model provider timed out: {0}")]
    TimedOut(String),
    /// A tool call exceeded the dispatcher's configured time limit.
    #[error("{0}")]
    ToolTimedOut(String),
    /// Filesystem resolution failed.
    #[error("workspace error: {0}")]
    Workspace(String),
    /// A restored remote session has no explicit environment binding.
    #[error("session `{0}` requires environment rebind before prompts can run")]
    EnvironmentRebindRequired(SessionId),
}

/// Structured, actionable policy denial metadata.
///
/// Policy denials are intentionally distinct from backend failures: they never
/// use the `model backend failed:` prefix and do not increment backend error
/// telemetry. Clients can render the command, mode, reason, and remediation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolPolicyDenied {
    /// Tool name that was blocked.
    pub tool: String,
    /// Command name for shell-backed denials, when applicable.
    pub command: Option<String>,
    /// Session permission mode active at denial time, when known.
    pub mode: Option<String>,
    /// Human-readable policy reason.
    pub reason: String,
    /// Actionable remediation hint.
    pub hint: String,
}

impl ToolPolicyDenied {
    /// Build a policy denial for one tool and reason.
    #[must_use]
    pub fn new(tool: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            tool: tool.into(),
            command: None,
            mode: None,
            reason: reason.into(),
            hint: "Review docs/SECURITY_MODEL.md for the shell allowlist and permission modes."
                .to_string(),
        }
    }

    /// Attach the blocked command name.
    #[must_use]
    pub fn with_command(mut self, command: impl Into<String>) -> Self {
        self.command = Some(command.into());
        self
    }

    /// Attach the active permission mode.
    #[must_use]
    pub fn with_mode(mut self, mode: impl Into<String>) -> Self {
        self.mode = Some(mode.into());
        self
    }

    /// Replace the remediation hint.
    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    /// Structured JSON metadata safe to attach to protocol errors.
    #[must_use]
    pub fn details(&self) -> serde_json::Value {
        let mut value = serde_json::json!({
            "tool": self.tool,
            "reason": self.reason,
            "hint": self.hint,
        });
        if let Some(command) = &self.command {
            value["command"] = serde_json::Value::String(command.clone());
        }
        if let Some(mode) = &self.mode {
            value["mode"] = serde_json::Value::String(mode.clone());
        }
        value
    }
}

impl fmt::Display for ToolPolicyDenied {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.hint.trim().is_empty() {
            write!(formatter, "tool policy denied: {}", self.reason)
        } else {
            write!(
                formatter,
                "tool policy denied: {}; {}",
                self.reason, self.hint
            )
        }
    }
}

impl std::error::Error for ToolPolicyDenied {}

impl CoreError {
    /// Build a backend failure with at most one `model backend failed:` prefix.
    ///
    /// Callers sometimes receive an already formatted backend message from a
    /// detached task or HTTP boundary. Collapsing repeated prefixes keeps the
    /// user-facing error single-wrapped.
    #[must_use]
    pub fn backend(message: impl Into<String>) -> Self {
        const PREFIX: &str = "model backend failed: ";
        let mut text = message.into();
        loop {
            let trimmed = text.trim();
            if let Some(rest) = trimmed.strip_prefix(PREFIX) {
                text = rest.to_string();
            } else {
                text = trimmed.to_string();
                break;
            }
        }
        Self::Backend(text)
    }

    /// Map a core failure to a stable protocol error code and message.
    ///
    /// Controlled conditions (rate limits, timeouts, busy sessions) never map
    /// to `Internal`, so clients can render and retry them truthfully.
    #[must_use]
    pub fn protocol_error(&self) -> ProtocolError {
        let mut details = None;
        let code = match self {
            Self::Store(fcode_memory::MemoryError::SessionNotFound(_)) => ErrorCode::NotFound,
            Self::Store(fcode_memory::MemoryError::EventConflict(_)) => ErrorCode::Conflict,
            Self::Store(_) => ErrorCode::Internal,
            Self::SessionNotFound(_) => ErrorCode::NotFound,
            Self::SessionBusy(session) => {
                details = Some(serde_json::json!({ "session_id": session.to_string() }));
                ErrorCode::SessionBusy
            }
            Self::EnvironmentRebindRequired(session) => {
                details = Some(serde_json::json!({
                    "session_id": session.to_string(),
                    "code": "environment_rebind_required",
                }));
                ErrorCode::Conflict
            }
            Self::SessionClosed(_) | Self::DuplicateTurn(_) => ErrorCode::Conflict,
            Self::ToolPolicyDenied(denial) => {
                details = Some(denial.details());
                ErrorCode::ToolPolicyDenied
            }
            Self::InvalidRequest(_) | Self::Workspace(_) | Self::EventTooLarge(_) => {
                ErrorCode::InvalidRequest
            }
            Self::Backend(_) => ErrorCode::Backend,
            Self::RateLimited(_) => ErrorCode::RateLimited,
            Self::TimedOut(_) | Self::ToolTimedOut(_) => ErrorCode::Unavailable,
        };
        let error = ProtocolError::new(code, truncate_message(&self.to_string(), 4000));
        if let Some(details) = details {
            error.with_details(details)
        } else {
            error
        }
    }
}

fn truncate_message(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let mut text: String = value.chars().take(max_chars).collect();
    text.push_str("… [truncated]");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controlled_failures_map_to_typed_protocol_codes() {
        assert_eq!(
            CoreError::RateLimited("slow down".into())
                .protocol_error()
                .code,
            ErrorCode::RateLimited
        );
        assert_eq!(
            CoreError::TimedOut("deadline".into()).protocol_error().code,
            ErrorCode::Unavailable
        );
        assert_eq!(
            CoreError::Backend("upstream".into()).protocol_error().code,
            ErrorCode::Backend
        );
        assert_eq!(
            CoreError::SessionNotFound(SessionId::new())
                .protocol_error()
                .code,
            ErrorCode::NotFound
        );
        assert_eq!(
            CoreError::InvalidRequest("bad".into())
                .protocol_error()
                .code,
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            CoreError::SessionBusy(SessionId::new())
                .protocol_error()
                .code,
            ErrorCode::SessionBusy
        );
        let busy = CoreError::SessionBusy(SessionId::new()).protocol_error();
        assert!(busy.retryable);
        assert!(busy.details.is_some());
        let denied = CoreError::ToolPolicyDenied(ToolPolicyDenied::new(
            "run_command",
            "command `python` is not on the shell allowlist",
        ))
        .protocol_error();
        assert_eq!(denied.code, ErrorCode::ToolPolicyDenied);
        assert!(!denied.retryable);
        assert!(!denied.message.contains("model backend failed:"));
        assert_eq!(denied.details.as_ref().unwrap()["tool"], "run_command");
        assert_eq!(
            CoreError::Store(fcode_memory::MemoryError::SessionNotFound("missing".into()))
                .protocol_error()
                .code,
            ErrorCode::NotFound
        );
        assert_eq!(
            CoreError::Store(fcode_memory::MemoryError::EventConflict("seq".into()))
                .protocol_error()
                .code,
            ErrorCode::Conflict
        );
    }

    #[test]
    fn backend_display_has_one_prefix_only() {
        let message = CoreError::Backend("provider unavailable".into()).to_string();
        assert_eq!(message, "model backend failed: provider unavailable");
        assert_eq!(message.matches("model backend failed:").count(), 1);
        let collapsed = CoreError::backend(
            "model backend failed: model backend failed: provider returned HTTP 404",
        )
        .to_string();
        assert_eq!(
            collapsed,
            "model backend failed: provider returned HTTP 404"
        );
        assert_eq!(collapsed.matches("model backend failed:").count(), 1);
    }
}
