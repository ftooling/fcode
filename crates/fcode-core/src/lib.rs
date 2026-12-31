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
pub mod instructions;
pub mod telemetry;
pub mod tool;
pub mod workspace;

pub use backend::{
    ALLOWED_IMAGE_MIME_TYPES, DeltaSink, IMAGE_ONLY_PROMPT, MAX_IMAGE_BYTES, MAX_IMAGES_PER_TURN,
    ModelBackend, ModelDelta, ModelReply, ModelRequest, ModelRole, ModelStep, ModelToolCall,
    ModelTurn, PromptImage, RetryEvent, RetryNotice, RetrySink, SharedBackend, validate_images,
};
pub use engine::{
    DEFAULT_MAX_AGENT_STEPS, EVENT_BUS_CAPACITY, EngineNotification, JournalUpdate,
    MAX_AGENT_STEPS, MAX_AGENT_STEPS_CAP, MAX_AGENT_STEPS_ENV, MIN_AGENT_STEPS, PromptOptions,
    PromptTicket, SessionEngine, SessionOptions, SessionSpend, StartSessionRequest, StartedSession,
    TurnOutcome, TurnStop, check_spend_cap, clamp_agent_steps, normalize_verification_options,
};
pub use error::{CoreError, ToolPolicyDenied};
pub use instructions::{
    INSTRUCTION_FILE_NAMES, INSTRUCTION_TRUNCATION_MARKER, InstructionFile,
    MAX_INSTRUCTION_FILE_BYTES, MAX_INSTRUCTION_TOTAL_BYTES, WorkspaceInstructions,
    discover_workspace_instructions, discover_workspace_instructions_from_root,
    load_workspace_instructions,
};
pub use tool::{
    ApprovalGate, ApprovalPrompt, DEFAULT_TOOL_TIMEOUT, ToolClaim, ToolDispatcher, ToolInvocation,
};
pub use workspace::{
    MAX_BASELINE_DIRTY_FILES, WorkspaceBaseline, capture_baseline, capture_git_baseline,
    check_workspace,
};

/// Package identifier for this crate.
pub const CRATE_NAME: &str = "fcode-core";
