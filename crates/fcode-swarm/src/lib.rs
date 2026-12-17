// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Native fcode swarm orchestration.
//!
//! The crate is transport-agnostic: a real session runner, a git worktree
//! provider, and a shared hub are injected by the daemon. Events are serialized
//! to clients over SSE, WebSocket, IPC, or the TUI poller.

pub mod event;
pub mod locks;
pub mod orchestrator;
pub mod router;

pub use event::{AgentId, AgentRole, AgentState, EventSink, SwarmEvent, SwarmEventKind, SwarmId};
pub use locks::{FileLockBus, LockOutcome};
pub use orchestrator::{
    NoWorktrees, PlannedTask, RunStatus, SwarmAgentReply, SwarmAgentRequest, SwarmConfig,
    SwarmEngine, SwarmError, SwarmHub, SwarmReport, SwarmRunSummary, SwarmRunView,
    SwarmSessionRunner, WorkerReport, WorktreeLease, WorktreeProvider,
};
pub use router::{ResolvedRoute, SwarmRoutingPolicy, resolve_role_route, resolve_swarm_config};

/// Package identifier for this crate.
pub const CRATE_NAME: &str = "fcode-swarm";
