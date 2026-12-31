// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Remote device scopes and action mapping.
//!
//! Scopes only cover session access. Device management, provider settings,
//! updater operations, plugin installation, configuration changes, and daemon
//! shutdown remain local owner actions and have no remote action mapping.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::RemoteError;

/// Capability granted to a paired remote device.
///
/// The ordering is the scope ceiling: `Read < Prompt < Approval`. A scope
/// permits itself and every scope below it.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "lowercase")]
pub enum RemoteScope {
    /// List sessions, read snapshots, and follow event streams.
    #[default]
    Read,
    /// `Read` plus submitting prompts and canceling the device's own turn.
    Prompt,
    /// `Prompt` plus resolving eligible approval requests.
    Approval,
}

impl RemoteScope {
    /// Parse a scope name from CLI text.
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "read" => Some(Self::Read),
            "prompt" => Some(Self::Prompt),
            "approval" => Some(Self::Approval),
            _ => None,
        }
    }

    /// Whether this scope permits an action that requires `required`.
    #[must_use]
    pub fn permits(self, required: Self) -> bool {
        self >= required
    }

    /// Whether this scope permits the named remote action.
    ///
    /// Unknown actions, including local-only actions such as provider setup or
    /// daemon shutdown, return `None`.
    #[must_use]
    pub fn permits_action(self, action: &str) -> Option<bool> {
        action_required_scope(action).map(|required| self.permits(required))
    }

    /// Authorize the named action under this scope.
    pub fn authorize_action(self, action: &str) -> Result<RemoteScope, RemoteError> {
        let required = action_required_scope(action)
            .ok_or_else(|| RemoteError::UnknownAction(action.to_string()))?;
        if self.permits(required) {
            Ok(required)
        } else {
            Err(RemoteError::ScopeDenied {
                required,
                granted: self,
            })
        }
    }

    /// Stable lowercase name used by storage, CLI, and JSON.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Prompt => "prompt",
            Self::Approval => "approval",
        }
    }
}

impl fmt::Display for RemoteScope {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Minimum scope required for a remote action identifier.
///
/// This table is the complete remote action ceiling. Actions not listed here
/// cannot be performed by a remote device at any scope.
#[must_use]
pub fn action_required_scope(action: &str) -> Option<RemoteScope> {
    match action {
        "sessions.list" | "sessions.read" | "snapshot.read" | "events.follow" | "events.stream" => {
            Some(RemoteScope::Read)
        }
        "prompt.submit" | "session.prompt" | "turn.cancel" | "session.cancel" => {
            Some(RemoteScope::Prompt)
        }
        "approval.resolve" => Some(RemoteScope::Approval),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_ceiling_is_strict() {
        assert!(RemoteScope::Read.permits(RemoteScope::Read));
        assert!(!RemoteScope::Read.permits(RemoteScope::Prompt));
        assert!(!RemoteScope::Read.permits(RemoteScope::Approval));

        assert!(RemoteScope::Prompt.permits(RemoteScope::Read));
        assert!(RemoteScope::Prompt.permits(RemoteScope::Prompt));
        assert!(!RemoteScope::Prompt.permits(RemoteScope::Approval));

        assert!(RemoteScope::Approval.permits(RemoteScope::Read));
        assert!(RemoteScope::Approval.permits(RemoteScope::Prompt));
        assert!(RemoteScope::Approval.permits(RemoteScope::Approval));
    }

    #[test]
    fn read_cannot_prompt_or_approve() {
        assert_eq!(
            RemoteScope::Read.permits_action("sessions.list"),
            Some(true)
        );
        assert_eq!(
            RemoteScope::Read.permits_action("snapshot.read"),
            Some(true)
        );
        assert_eq!(
            RemoteScope::Read.permits_action("events.follow"),
            Some(true)
        );
        assert_eq!(
            RemoteScope::Read.permits_action("prompt.submit"),
            Some(false)
        );
        assert_eq!(RemoteScope::Read.permits_action("turn.cancel"), Some(false));
        assert_eq!(
            RemoteScope::Read.permits_action("approval.resolve"),
            Some(false)
        );
        assert!(matches!(
            RemoteScope::Read.authorize_action("prompt.submit"),
            Err(RemoteError::ScopeDenied {
                required: RemoteScope::Prompt,
                granted: RemoteScope::Read
            })
        ));
    }

    #[test]
    fn prompt_cannot_approve() {
        assert_eq!(
            RemoteScope::Prompt.permits_action("prompt.submit"),
            Some(true)
        );
        assert_eq!(
            RemoteScope::Prompt.permits_action("turn.cancel"),
            Some(true)
        );
        assert_eq!(
            RemoteScope::Prompt.permits_action("approval.resolve"),
            Some(false)
        );
        assert!(matches!(
            RemoteScope::Prompt.authorize_action("approval.resolve"),
            Err(RemoteError::ScopeDenied {
                required: RemoteScope::Approval,
                granted: RemoteScope::Prompt
            })
        ));
    }

    #[test]
    fn approval_permits_all_three_levels() {
        assert_eq!(
            RemoteScope::Approval.permits_action("sessions.list"),
            Some(true)
        );
        assert_eq!(
            RemoteScope::Approval.permits_action("prompt.submit"),
            Some(true)
        );
        assert_eq!(
            RemoteScope::Approval.permits_action("approval.resolve"),
            Some(true)
        );
    }

    #[test]
    fn local_only_actions_never_map_to_a_remote_scope() {
        for action in [
            "daemon.shutdown",
            "provider.configure",
            "provider.keys",
            "plugin.install",
            "plugin.enable",
            "config.update",
            "updater.run",
            "device.revoke",
            "device.list",
            "worktree.mutate",
        ] {
            assert_eq!(action_required_scope(action), None, "{action}");
            assert_eq!(
                RemoteScope::Approval.permits_action(action),
                None,
                "{action}"
            );
            assert!(matches!(
                RemoteScope::Approval.authorize_action(action),
                Err(RemoteError::UnknownAction(_))
            ));
        }
    }

    #[test]
    fn scope_serde_uses_lowercase_names() {
        let read = serde_json::to_string(&RemoteScope::Read).expect("json");
        let prompt = serde_json::to_string(&RemoteScope::Prompt).expect("json");
        let approval = serde_json::to_string(&RemoteScope::Approval).expect("json");
        assert_eq!(read, "\"read\"");
        assert_eq!(prompt, "\"prompt\"");
        assert_eq!(approval, "\"approval\"");
        assert_eq!(RemoteScope::parse("PROMPT"), Some(RemoteScope::Prompt));
        assert_eq!(RemoteScope::parse("admin"), None);
    }
}
