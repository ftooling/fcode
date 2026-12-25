// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Core session-loop errors.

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
    /// The model backend failed.
    #[error("model backend failed: {0}")]
    Backend(String),
    /// The model provider rate limited the request.
    #[error("model provider rate limited: {0}")]
    RateLimited(String),
    /// The model provider request timed out.
    #[error("model provider timed out: {0}")]
    TimedOut(String),
    /// Filesystem resolution failed.
    #[error("workspace error: {0}")]
    Workspace(String),
}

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
        let code = match self {
            Self::Store(fcode_memory::MemoryError::SessionNotFound(_)) => ErrorCode::NotFound,
            Self::Store(fcode_memory::MemoryError::EventConflict(_)) => ErrorCode::Conflict,
            Self::Store(_) => ErrorCode::Internal,
            Self::SessionNotFound(_) => ErrorCode::NotFound,
            Self::SessionBusy(_) | Self::SessionClosed(_) | Self::DuplicateTurn(_) => {
                ErrorCode::Conflict
            }
            Self::InvalidRequest(_) | Self::Workspace(_) | Self::EventTooLarge(_) => {
                ErrorCode::InvalidRequest
            }
            Self::Backend(_) => ErrorCode::Backend,
            Self::RateLimited(_) => ErrorCode::RateLimited,
            Self::TimedOut(_) => ErrorCode::Unavailable,
        };
        ProtocolError::new(code, truncate_message(&self.to_string(), 4000))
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
