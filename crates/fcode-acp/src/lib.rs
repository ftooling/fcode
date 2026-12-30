// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Agent Client Protocol v1 and v2 server for fcode.
//!
//! The protocol engine comes from `agent-client-protocol` 5.9; prompt work is
//! delegated to a [`PromptExecutor`], so the daemon can plug the real
//! event-sourced session loop in without changing protocol code.

pub mod executor;
pub mod options;
mod sessions;
pub mod v1;
pub mod v2;

use std::sync::Arc;

pub use executor::{
    CancelToken, EchoExecutor, EventSink, ExecutorError, ExecutorEvent, PromptContext,
    PromptExecutor, PromptReply, Stop, UnconfiguredExecutor,
};
pub use options::{PromptContextOptions, PromptOverrides, SessionConfig};

/// Identifier of the terminal setup authentication method.
pub const TERMINAL_AUTH_ID: &str = "fcode-setup";
/// Human-readable name of the terminal setup authentication method.
pub const TERMINAL_AUTH_NAME: &str = "Terminal setup";
/// Description of what the terminal setup flow configures.
pub const TERMINAL_AUTH_DESCRIPTION: &str =
    "Configure an fcode provider and model in a terminal using the existing provider connect flow.";
/// Arguments appended to the agent command for terminal authentication.
pub const TERMINAL_AUTH_ARGS: &[&str] = &["--setup"];
/// Actionable explanation attached to `AUTH_REQUIRED` errors.
pub const AUTH_REQUIRED_MESSAGE: &str =
    "Authentication required: run `fcode acp --setup` in a terminal to configure a provider.";

/// ACP protocol version to serve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcpProtocol {
    /// Stable ACP v1.
    V1,
    /// Preview ACP v2.
    V2,
}

impl std::str::FromStr for AcpProtocol {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "1" | "v1" => Ok(Self::V1),
            "2" | "v2" => Ok(Self::V2),
            other => Err(format!("unknown ACP protocol `{other}`; use 1 or 2")),
        }
    }
}

/// Serve ACP over the process stdin/stdout.
///
/// # Errors
///
/// Returns an ACP transport or protocol error.
pub async fn serve_stdio(
    protocol: AcpProtocol,
    executor: Arc<dyn PromptExecutor>,
) -> agent_client_protocol::Result<()> {
    match protocol {
        AcpProtocol::V1 => {
            v1::serve_with_transport(agent_client_protocol::Stdio::new(), executor).await
        }
        AcpProtocol::V2 => {
            v2::serve_with_transport(agent_client_protocol::Stdio::new(), executor).await
        }
    }
}

/// Package identifier for this crate.
pub const CRATE_NAME: &str = "fcode-acp";
