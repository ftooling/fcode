// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Memory storage failures.

/// Errors surfaced by the SQLite store.
#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    /// SQLite failure.
    #[error("sqlite: {0}")]
    Sql(#[from] rusqlite::Error),
    /// JSON encoding/decoding failure.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    /// The requested session does not exist.
    #[error("session not found: {0}")]
    SessionNotFound(String),
    /// The event sequence conflicts with an existing event.
    #[error("event conflict: {0}")]
    EventConflict(String),
    /// Stored data does not match the protocol schema.
    #[error("invalid stored data: {0}")]
    InvalidData(String),
    /// Invalid per-session note input.
    #[error("invalid note: {0}")]
    InvalidNote(String),
}
