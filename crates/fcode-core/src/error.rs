// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Core session-loop errors.

use fcode_protocol::SessionId;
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
    /// Filesystem resolution failed.
    #[error("workspace error: {0}")]
    Workspace(String),
}
