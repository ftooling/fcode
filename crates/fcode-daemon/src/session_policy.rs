// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Per-session headless runtime mode, telemetry surface, and MCP trust policy.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use fcode_protocol::SessionId;
use serde::{Deserialize, Serialize};

use crate::permission::PermissionMode;

/// Headless orchestrator runtime/approval mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuntimeMode {
    /// Mutating tools require explicit approval.
    ApprovalRequired,
    /// File edits are auto-approved; shell stays restricted.
    AutoAcceptEdits,
    /// File edits, policy-gated shell, and trusted host MCP tools auto-run.
    Auto,
    /// All policy-gated tools including host-injected MCP auto-run.
    FullAccess,
}

impl RuntimeMode {
    /// Stable wire label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApprovalRequired => "approval-required",
            Self::AutoAcceptEdits => "auto-accept-edits",
            Self::Auto => "auto",
            Self::FullAccess => "full-access",
        }
    }

    /// Map onto the daemon permission mode enforced by the dispatcher and
    /// approval gate.
    #[must_use]
    pub const fn permission_mode(self) -> PermissionMode {
        match self {
            Self::ApprovalRequired => PermissionMode::Ask,
            Self::AutoAcceptEdits => PermissionMode::AutoEdit,
            Self::Auto => PermissionMode::SwarmAuto,
            Self::FullAccess => PermissionMode::SwarmAuto,
        }
    }

    /// Whether mutating tool calls run without an interactive approval card.
    #[must_use]
    pub const fn is_non_interactive(self) -> bool {
        !matches!(self, Self::ApprovalRequired)
    }
}

impl std::str::FromStr for RuntimeMode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "approval-required" | "ask" | "read-only" => Ok(Self::ApprovalRequired),
            "auto-accept-edits" | "auto-edit" => Ok(Self::AutoAcceptEdits),
            "auto" | "swarm-auto" => Ok(Self::Auto),
            "full-access" | "full" | "yolo" => Ok(Self::FullAccess),
            other => Err(format!(
                "unknown runtime_mode `{other}`; use approval-required, auto-accept-edits, auto, or full-access"
            )),
        }
    }
}

/// Stored policy for one session.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionPolicy {
    /// Explicit headless runtime mode, when supplied at session creation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_mode: Option<RuntimeMode>,
    /// Calling surface for anonymous telemetry (`cli`, `tui`, `desktop`, `acp`,
    /// or `daemon`).
    pub surface: String,
    /// Whether host-injected MCP servers are trusted for auto-approval.
    pub trust_mcp: bool,
}

impl SessionPolicy {
    /// Effective permission label reported to telemetry.
    #[must_use]
    pub fn permission_mode_label(&self, fallback: PermissionMode) -> String {
        self.runtime_mode.map_or_else(
            || fallback.as_str().to_string(),
            |mode| mode.as_str().to_string(),
        )
    }
}

/// Session policy registry shared by HTTP handlers, ACP, and telemetry.
#[derive(Debug, Clone, Default)]
pub struct SessionPolicyRegistry {
    policies: Arc<Mutex<HashMap<SessionId, SessionPolicy>>>,
}

impl SessionPolicyRegistry {
    /// Create an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Store the policy for one session.
    pub fn set(&self, session_id: SessionId, policy: SessionPolicy) {
        self.policies
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id, policy);
    }

    /// Read one session policy with sensible defaults.
    #[must_use]
    pub fn get(&self, session_id: SessionId) -> SessionPolicy {
        self.policies
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&session_id)
            .cloned()
            .unwrap_or_else(|| SessionPolicy {
                runtime_mode: None,
                surface: "daemon".to_string(),
                trust_mcp: false,
            })
    }

    /// Remove a session policy entry.
    pub fn clear(&self, session_id: SessionId) {
        self.policies
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&session_id);
    }
}

/// Normalize a telemetry surface label to the allowlist, defaulting to `daemon`.
#[must_use]
pub fn normalize_surface(raw: Option<&str>) -> &'static str {
    match raw
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "cli" => "cli",
        "tui" => "tui",
        "desktop" => "desktop",
        "acp" => "acp",
        _ => "daemon",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_modes_parse_and_map_to_permission_modes() {
        assert_eq!(
            "approval-required".parse::<RuntimeMode>().expect("mode"),
            RuntimeMode::ApprovalRequired
        );
        assert_eq!(
            "auto_accept_edits".parse::<RuntimeMode>().expect("mode"),
            RuntimeMode::AutoAcceptEdits
        );
        assert_eq!(
            "auto".parse::<RuntimeMode>().expect("mode"),
            RuntimeMode::Auto
        );
        assert_eq!(
            "full-access".parse::<RuntimeMode>().expect("mode"),
            RuntimeMode::FullAccess
        );
        assert_eq!(
            RuntimeMode::AutoAcceptEdits.permission_mode(),
            PermissionMode::AutoEdit
        );
        assert!(RuntimeMode::Auto.is_non_interactive());
        assert!(!RuntimeMode::ApprovalRequired.is_non_interactive());
        assert!("bogus".parse::<RuntimeMode>().is_err());
    }
}
