// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! fcode daemon: real provider agent runtime, IPC listener, and HTTP API.

pub mod acp_executor;
pub mod active_repo;
pub mod api_extra;
pub mod approval;
pub mod automations_api;
pub mod checkpoints;
pub mod cli;
pub mod config_raw;
pub mod dispatcher;
pub mod environments;
pub mod extensions;
pub mod hooks;
pub mod http;
pub mod importer;
pub mod ipc;
pub mod lsp;
pub mod mcp_session;
pub mod net_tools;
pub mod notes_api;
pub mod packs;
pub mod permission;
pub mod plugins_api;
pub mod posthog;
pub mod provider_backend;
pub mod provider_connect;
pub mod provider_pool;
pub mod providers_api;
pub mod read_only;
pub mod remote_api;
pub mod schedule;
pub mod session_policy;
pub mod state;
pub mod swarm_runtime;
pub mod telemetry_api;
pub mod turns;
pub mod updater;
pub mod verticals;
pub mod workspace_lock;
pub mod worktree_api;

pub use acp_executor::EngineAcpExecutor;
pub use dispatcher::WorkspaceDispatcher;
pub use lsp::{LspLanguage, LspManager};
pub use mcp_session::McpSessionRegistry;
pub use provider_backend::{
    AGENT_SYSTEM_PROMPT, ProviderBackend, ReqwestTransport, tool_definitions,
};
pub use state::DaemonState;

/// The crate name, retained for smoke checks.
pub const CRATE_NAME: &str = "fcode-daemon";
