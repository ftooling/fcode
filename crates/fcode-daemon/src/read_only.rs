// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Session-scoped read-only capability registry for swarm roles.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use fcode_protocol::SessionId;

/// Registry of sessions that may not write files or run commands.
#[derive(Debug, Clone, Default)]
pub struct ReadOnlyRegistry {
    sessions: Arc<Mutex<BTreeSet<SessionId>>>,
}

impl ReadOnlyRegistry {
    /// Empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Mark a session read-only.
    pub fn mark(&self, session: SessionId) {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session);
    }

    /// Whether a session is read-only.
    #[must_use]
    pub fn is_read_only(&self, session: SessionId) -> bool {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&session)
    }

    /// Remove a session's read-only mark after it ends.
    pub fn clear(&self, session: SessionId) {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&session);
    }

    /// Number of read-only sessions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// Whether the registry is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
