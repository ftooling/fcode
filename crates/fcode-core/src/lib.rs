// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Event-sourced fcode session engine.
//!
//! The engine is the only writer of the session journal. It owns foreground
//! turn exclusivity, cancellation, crash recovery, and the broadcast stream
//! consumed by the daemon, TUI, and desktop shell.

pub mod backend;
mod engine;
pub mod error;
pub mod telemetry;
pub mod tool;

pub use backend::{
    ModelBackend, ModelReply, ModelRequest, ModelRole, ModelStep, ModelToolCall, ModelTurn,
    SharedBackend,
};
pub use engine::{
    EVENT_BUS_CAPACITY, EngineNotification, JournalUpdate, MAX_AGENT_STEPS, SessionEngine,
    StartSessionRequest, StartedSession, TurnOutcome, TurnStop,
};
pub use error::CoreError;
pub use tool::{ApprovalGate, ApprovalPrompt, ToolClaim, ToolDispatcher, ToolInvocation};

/// Package identifier for this crate.
pub const CRATE_NAME: &str = "fcode-core";
