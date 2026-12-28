// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Session-scoped permission modes.
//!
//! `Ask` requires the engine approval gate for mutations and shell. `Plan` is a
//! strict read-only boundary. `Auto-Edit` grants file mutations and
//! `Swarm-Auto` additionally grants the policy-gated shell.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use fcode_protocol::SessionId;
use serde::{Deserialize, Serialize};

/// Permission mode for one session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionMode {
    /// Read-only until the user explicitly chooses an editing mode.
    Ask,
    /// Read-only planning; mutations are denied.
    Plan,
    /// File edits are allowed; shell still follows the daemon policy.
    AutoEdit,
    /// Swarm workers may edit and run the policy-gated shell.
    SwarmAuto,
}

impl PermissionMode {
    /// Stable label used by the API and UI.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Plan => "plan",
            Self::AutoEdit => "auto-edit",
            Self::SwarmAuto => "swarm-auto",
        }
    }

    /// Whether this mode permits a mutating file tool after approval.
    #[must_use]
    pub const fn allows_write(self) -> bool {
        matches!(self, Self::Ask | Self::AutoEdit | Self::SwarmAuto)
    }

    /// Whether this mode permits the policy-gated shell after approval.
    #[must_use]
    pub const fn allows_shell(self) -> bool {
        matches!(self, Self::Ask | Self::SwarmAuto)
    }

    /// Whether this mode permits shell execution without an approval question.
    #[must_use]
    pub const fn allows_shell_without_approval(self) -> bool {
        matches!(self, Self::SwarmAuto)
    }

    /// Whether this mode is read-only by construction.
    #[must_use]
    pub const fn is_read_only(self) -> bool {
        matches!(self, Self::Plan)
    }
}

impl std::str::FromStr for PermissionMode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "ask" => Ok(Self::Ask),
            "plan" => Ok(Self::Plan),
            "auto-edit" | "auto_edit" | "auto" => Ok(Self::AutoEdit),
            "swarm-auto" | "swarm_auto" | "swarm" => Ok(Self::SwarmAuto),
            other => Err(format!(
                "unknown permission mode `{other}`; use ask, plan, auto-edit, or swarm-auto"
            )),
        }
    }
}

/// Session permission registry shared by the dispatcher and API.
#[derive(Debug, Clone, Default)]
pub struct PermissionRegistry {
    modes: Arc<Mutex<HashMap<SessionId, PermissionMode>>>,
}

impl PermissionRegistry {
    /// Build an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Mode for a session; defaults to `Ask` (fail closed) until the client
    /// explicitly selects a mode.
    #[must_use]
    pub fn mode(&self, session: SessionId) -> PermissionMode {
        self.modes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&session)
            .copied()
            .unwrap_or(PermissionMode::Ask)
    }

    /// Set the mode for a session.
    pub fn set(&self, session: SessionId, mode: PermissionMode) {
        self.modes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session, mode);
    }

    /// Remove a session entry.
    pub fn clear(&self, session: SessionId) {
        self.modes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&session);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_parse_and_enforce_capabilities() {
        assert_eq!("ask".parse::<PermissionMode>(), Ok(PermissionMode::Ask));
        assert!(PermissionMode::Plan.is_read_only());
        assert!(!PermissionMode::Ask.is_read_only());
        assert!(PermissionMode::Ask.allows_write());
        assert!(PermissionMode::Ask.allows_shell());
        assert!(PermissionMode::AutoEdit.allows_write());
        assert!(!PermissionMode::AutoEdit.allows_shell());
        assert!(PermissionMode::SwarmAuto.allows_shell());
        assert!(!PermissionMode::Ask.allows_shell_without_approval());
        assert!(!PermissionMode::Plan.allows_shell_without_approval());
        assert!(!PermissionMode::AutoEdit.allows_shell_without_approval());
        assert!(PermissionMode::SwarmAuto.allows_shell_without_approval());
        assert!("root".parse::<PermissionMode>().is_err());
    }

    #[test]
    fn registry_defaults_to_ask_and_updates() {
        let registry = PermissionRegistry::new();
        let session = SessionId::new();
        assert_eq!(registry.mode(session), PermissionMode::Ask);
        registry.set(session, PermissionMode::Plan);
        assert_eq!(registry.mode(session), PermissionMode::Plan);
        registry.clear(session);
        assert_eq!(registry.mode(session), PermissionMode::Ask);
    }
}
