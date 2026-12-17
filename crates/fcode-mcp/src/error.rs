// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Errors produced while serving MCP tool calls.

use thiserror::Error;

/// Any failure between an MCP request and the repository tool implementation.
#[derive(Debug, Error)]
pub enum McpServerError {
    /// A repository tool rejected the call.
    #[error(transparent)]
    Tool(#[from] fcode_tools::ToolsError),
    /// A tool argument was not valid JSON or had an unexpected shape.
    #[error("invalid arguments for `{tool}`: {message}")]
    InvalidArguments {
        /// Tool that received the arguments.
        tool: &'static str,
        /// Human-readable reason.
        message: String,
    },
    /// The tool name is unknown to this server.
    #[error("unknown tool `{0}`")]
    UnknownTool(String),
    /// A tool with this name is present but not currently exposed.
    #[error("tool `{0}` is deferred; search for it before calling it")]
    DeferredTool(String),
    /// A tool handler failed while performing bounded work.
    #[error("tool handler failed: {0}")]
    Handler(String),
    /// Registry integrity failed, for example a schema hash mismatch.
    #[error("tool registry integrity failure: {0}")]
    Registry(String),
    /// The MCP transport failed to initialize or shut down cleanly.
    #[error("MCP transport failure: {0}")]
    Transport(String),
}
