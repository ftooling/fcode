// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Per-session active repository selection for multi-repo workspaces.
//!
//! Desktop repo selection targets one child repository inside an opened parent
//! workspace. The daemon validates and canonicalizes that path before storing
//! it here; dispatcher tools then root path authorization and shell execution
//! at the selected repository while the session keeps its parent workspace
//! identity.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use fcode_protocol::SessionId;

/// Session-keyed map of the active canonical repository path.
#[derive(Debug, Clone, Default)]
pub struct ActiveRepoRegistry {
    paths: Arc<Mutex<HashMap<SessionId, String>>>,
}

impl ActiveRepoRegistry {
    /// Build an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Select one active repository path for a session.
    pub fn set(&self, session_id: SessionId, path: impl Into<String>) {
        self.paths
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id, path.into());
    }

    /// Active repository path for a session, when selected.
    #[must_use]
    pub fn get(&self, session_id: SessionId) -> Option<String> {
        self.paths
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&session_id)
            .cloned()
    }

    /// Drop the selection for a session.
    pub fn clear(&self, session_id: SessionId) {
        self.paths
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&session_id);
    }
}
