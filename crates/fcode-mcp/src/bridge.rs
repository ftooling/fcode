// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! External harness bridge MCP contract.
//!
//! A harness bridge is an installable MCP server that delegates work to another
//! coding-agent harness (for example Antigravity, Codex, or Claude Code) while
//! preserving fcode's workspace scope, approval boundary, and progress stream.
//! This module defines and validates the contract only. The companion bridge
//! repositories are **planned**; fcode never pretends they are already installed.

use std::collections::BTreeSet;
use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Stable wire protocol name for harness bridges.
pub const BRIDGE_PROTOCOL: &str = "fcode-harness-bridge/1";

/// A capability a bridge can advertise.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum BridgeCapability {
    /// Accept a task and return a bounded result.
    TaskDelegation,
    /// Emit streaming progress notifications.
    StreamingProgress,
    /// Respect the fcode workspace scope.
    WorkspaceScope,
    /// Forward mutating actions to the fcode approval gate.
    ApprovalForwarding,
}

/// Transport for a bridge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum BridgeTransport {
    /// A local stdio MCP server launched without a shell.
    Stdio {
        /// Executable name or absolute path.
        command: String,
        /// Fixed argv.
        #[serde(default)]
        args: Vec<String>,
    },
}

/// Install state of one companion bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BridgeStatus {
    /// A companion repository is planned and not shipped inside fcode.
    Planned,
    /// A manifest was validated and installed by the operator.
    Installed,
}

/// One bridge manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BridgeManifest {
    /// Manifest schema version.
    pub schema_version: u32,
    /// Stable bridge name.
    pub name: String,
    /// Bridge version.
    pub version: String,
    /// Wire protocol; must equal [`BRIDGE_PROTOCOL`].
    pub protocol: String,
    /// Install state.
    pub status: BridgeStatus,
    /// Transport.
    pub transport: BridgeTransport,
    /// Advertised capabilities.
    pub capabilities: Vec<BridgeCapability>,
}

impl BridgeManifest {
    /// Validate the contract before writing any MCP entry.
    ///
    /// # Errors
    ///
    /// Returns a human-readable reason for an unsafe or incomplete manifest.
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1 {
            return Err(format!(
                "unsupported bridge manifest version {}",
                self.schema_version
            ));
        }
        if self.name.is_empty()
            || self.name.len() > 64
            || !self
                .name
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        {
            return Err("bridge name must be lowercase kebab-case (1..=64)".to_string());
        }
        if self.version.is_empty() || self.version.len() > 64 {
            return Err("bridge version must be 1..=64 bytes".to_string());
        }
        if self.protocol != BRIDGE_PROTOCOL {
            return Err(format!(
                "bridge protocol must be `{BRIDGE_PROTOCOL}`, got `{}`",
                self.protocol
            ));
        }
        let BridgeTransport::Stdio { command, args } = &self.transport;
        if command.trim().is_empty()
            || command.contains(['\0', '\n', '\r', ';', '|', '&', '`', '$'])
        {
            return Err(
                "bridge command must be a single executable without shell syntax".to_string(),
            );
        }
        if args
            .iter()
            .any(|arg| arg.contains('\0') || arg.len() > 4096)
        {
            return Err("bridge arguments must be NUL-free and <=4096 bytes".to_string());
        }
        let capabilities = self.capabilities.iter().copied().collect::<BTreeSet<_>>();
        if capabilities.len() != self.capabilities.len() {
            return Err("bridge capabilities must not contain duplicates".to_string());
        }
        if !capabilities.contains(&BridgeCapability::WorkspaceScope) {
            return Err("bridge must advertise workspace_scope".to_string());
        }
        Ok(())
    }

    /// Safe command line rendered for the mcp.json entry.
    ///
    /// # Errors
    ///
    /// Returns the validation error for an unsafe manifest.
    pub fn command_line(&self) -> Result<String, String> {
        self.validate()?;
        let BridgeTransport::Stdio { command, args } = &self.transport;
        Ok(std::iter::once(command)
            .chain(args.iter())
            .map(|value| shell_quote(value))
            .collect::<Vec<_>>()
            .join(" "))
    }
}

fn shell_quote(value: &str) -> String {
    if !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '.' | '_' | '-' | ':' | '@'))
    {
        return value.to_string();
    }
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Load one manifest from disk.
///
/// # Errors
///
/// Returns an I/O, JSON, or validation error.
pub fn load_manifest(path: &Path) -> Result<BridgeManifest, String> {
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let manifest: BridgeManifest =
        serde_json::from_str(&text).map_err(|error| format!("bridge manifest JSON: {error}"))?;
    manifest.validate()?;
    Ok(manifest)
}

/// Companion bridge repositories that are planned, not bundled.
#[must_use]
pub fn planned_bridges() -> Vec<BridgeManifest> {
    [
        ("agy-bridge", "Antigravity bridge"),
        ("codex-bridge", "Codex bridge"),
        ("claude-bridge", "Claude Code bridge"),
    ]
    .into_iter()
    .map(|(name, _)| BridgeManifest {
        schema_version: 1,
        name: name.to_string(),
        version: "0.1.0".to_string(),
        protocol: BRIDGE_PROTOCOL.to_string(),
        status: BridgeStatus::Planned,
        transport: BridgeTransport::Stdio {
            command: name.to_string(),
            args: vec!["mcp".to_string()],
        },
        capabilities: vec![
            BridgeCapability::TaskDelegation,
            BridgeCapability::StreamingProgress,
            BridgeCapability::WorkspaceScope,
            BridgeCapability::ApprovalForwarding,
        ],
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planned_bridges_are_valid_but_never_presented_as_installed() {
        for bridge in planned_bridges() {
            bridge.validate().expect("planned manifest");
            assert_eq!(bridge.status, BridgeStatus::Planned);
            assert!(bridge.command_line().expect("command").contains("mcp"));
        }
    }

    #[test]
    fn shell_metacharacters_and_missing_workspace_scope_are_rejected() {
        let mut bridge = planned_bridges()[0].clone();
        bridge.transport = BridgeTransport::Stdio {
            command: "bridge; rm -rf /".to_string(),
            args: Vec::new(),
        };
        assert!(bridge.validate().is_err());

        let mut bridge = planned_bridges()[0].clone();
        bridge
            .capabilities
            .retain(|capability| *capability != BridgeCapability::WorkspaceScope);
        assert!(bridge.validate().is_err());
    }

    #[test]
    fn command_line_quotes_only_when_needed() {
        let mut bridge = planned_bridges()[0].clone();
        bridge.transport = BridgeTransport::Stdio {
            command: "/usr/local/bin/bridge".to_string(),
            args: vec!["--name".to_string(), "two words".to_string()],
        };
        assert_eq!(
            bridge.command_line().expect("command"),
            "/usr/local/bin/bridge --name 'two words'"
        );
    }
}
