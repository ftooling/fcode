// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! fcode Ratatui client: live conversation, reasoning, tool cards, diff review,
//! approvals, model picker, session tree, and the swarm hierarchy panel.

pub mod app;
pub mod client;
pub mod i18n;

pub use app::{
    AgentRow, AppState, ApprovalCard, Command, DiffLine, Message, Mode, ModelRow, ProviderRow,
    Role, SessionRow, SwarmState, ToolCard, draw,
};
pub use client::{DaemonClient, PollSnapshot, SelectionScope, UiEvent};
pub use i18n::Locale;

/// The crate name, retained for smoke checks.
pub const CRATE_NAME: &str = "fcode-tui";
