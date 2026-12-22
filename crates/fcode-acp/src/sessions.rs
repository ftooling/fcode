// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared ACP session registry, turn ownership, and workspace validation.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agent_client_protocol::v1::schema;
use uuid::Uuid;

use crate::executor::CancelToken;
use crate::options::SessionConfig;

#[derive(Debug)]
struct ActiveTurn {
    cancel: Arc<CancelToken>,
}

#[derive(Debug)]
struct Session {
    cwd: PathBuf,
    config: SessionConfig,
    active: Option<ActiveTurn>,
}

/// Result of asking a session to start a prompt.
#[derive(Debug)]
pub enum PromptStart {
    /// The turn owns the session until [`SessionRegistry::finish_prompt`].
    Ready {
        /// Canonical workspace.
        cwd: PathBuf,
        /// Per-turn cancellation token.
        cancel: Arc<CancelToken>,
        /// Session extension configuration.
        config: SessionConfig,
    },
    /// A foreground turn is already running.
    Busy,
    /// No such session.
    NotFound,
}

/// Active ACP sessions keyed by protocol session id.
#[derive(Debug, Default)]
pub struct SessionRegistry {
    inner: Mutex<HashMap<String, Session>>,
}

impl SessionRegistry {
    /// Register a canonical workspace and return a fresh v1 protocol id.
    #[allow(dead_code)]
    pub fn create(&self, cwd: PathBuf) -> schema::SessionId {
        self.create_with_config(cwd, SessionConfig::default())
    }

    /// Register a canonical workspace with session extension options.
    pub fn create_with_config(&self, cwd: PathBuf, config: SessionConfig) -> schema::SessionId {
        schema::SessionId::new(self.create_id_with_config(cwd, config))
    }

    /// Register a canonical workspace and return the raw identifier.
    #[allow(dead_code)]
    pub fn create_id(&self, cwd: PathBuf) -> String {
        self.create_id_with_config(cwd, SessionConfig::default())
    }

    /// Register a canonical workspace with options and return the raw id.
    pub fn create_id_with_config(&self, cwd: PathBuf, config: SessionConfig) -> String {
        let id = Uuid::new_v4().to_string();
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                id.clone(),
                Session {
                    cwd,
                    config,
                    active: None,
                },
            );
        id
    }

    /// Claim the single foreground turn for a session.
    pub fn begin_prompt(&self, session_id: &str) -> PromptStart {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(session) = inner.get_mut(session_id) else {
            return PromptStart::NotFound;
        };
        if session.active.is_some() {
            return PromptStart::Busy;
        }
        let cancel = CancelToken::new();
        session.active = Some(ActiveTurn {
            cancel: Arc::clone(&cancel),
        });
        PromptStart::Ready {
            cwd: session.cwd.clone(),
            cancel,
            config: session.config.clone(),
        }
    }

    /// Release a turn. Only the owning token can clear the slot.
    pub fn finish_prompt(&self, session_id: &str, cancel: &Arc<CancelToken>) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(session) = inner.get_mut(session_id)
            && session
                .active
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(&active.cancel, cancel))
        {
            session.active = None;
        }
    }

    /// Mark the session's active turn as cancelled.
    pub fn cancel(&self, session_id: &str) {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(active) = inner
            .get(session_id)
            .and_then(|session| session.active.as_ref())
        {
            active.cancel.cancel();
        }
    }

    /// Cancel outstanding work and remove a v1 session.
    pub fn close(&self, session_id: &schema::SessionId) {
        self.close_str(&session_id.to_string());
    }

    /// Cancel outstanding work and remove a session by raw identifier.
    pub fn close_str(&self, session_id: &str) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(session) = inner.remove(session_id)
            && let Some(active) = session.active
        {
            active.cancel.cancel();
        }
    }
}

/// Session-not-found error for v1.
pub fn session_error(session_id: schema::SessionId) -> schema::Error {
    schema::Error::session_not_found(session_id)
}

/// Busy-session error shared by both protocol versions.
pub fn busy_error() -> agent_client_protocol::Error {
    agent_client_protocol::Error::invalid_params().data("session already has an active prompt")
}

/// Resolve an ACP `cwd` and require an existing directory.
///
/// # Errors
///
/// Returns `-32602` for relative, missing, or non-directory paths.
pub fn canonical_workspace(cwd: PathBuf) -> agent_client_protocol::Result<PathBuf> {
    if !cwd.is_absolute() {
        return Err(agent_client_protocol::Error::invalid_params().data("cwd must be absolute"));
    }
    let resolved = std::fs::canonicalize(&cwd)
        .or_else(|_| std::path::absolute(&cwd))
        .map_err(|error| agent_client_protocol::Error::invalid_params().data(error.to_string()))?;
    if !resolved.is_dir() {
        return Err(agent_client_protocol::Error::invalid_params().data("cwd must be a directory"));
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_turn_runs_and_cancellation_is_per_turn() {
        let registry = SessionRegistry::default();
        let id = registry.create_id(std::env::temp_dir());
        let PromptStart::Ready { cancel, .. } = registry.begin_prompt(&id) else {
            panic!("first prompt must start");
        };
        assert!(!cancel.is_cancelled());
        assert!(matches!(registry.begin_prompt(&id), PromptStart::Busy));

        registry.cancel(&id);
        assert!(cancel.is_cancelled());
        registry.finish_prompt(&id, &cancel);

        let PromptStart::Ready { cancel, .. } = registry.begin_prompt(&id) else {
            panic!("second prompt must start after the first finishes");
        };
        assert!(!cancel.is_cancelled(), "cancellation is per turn");

        registry.close_str(&id);
        assert!(cancel.is_cancelled(), "close cancels outstanding work");
        assert!(matches!(registry.begin_prompt(&id), PromptStart::NotFound));
    }
}
