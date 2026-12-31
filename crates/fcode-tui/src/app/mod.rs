// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! TUI application modules.
//!
//! `state` owns the model and reducers, `render` owns the main frame,
//! `overlays` owns modal surfaces, `commands` owns slash-command metadata,
//! and `mascot`/`animation` own the unified brand experience.

pub mod animation;
pub mod clipboard;
pub mod commands;
pub mod extensions;
pub mod input;
pub mod mascot;
pub mod mentions;
pub mod overlays;
pub mod render;
pub mod state;
pub mod themes;

pub use commands::{COMMANDS, Command, KEYBINDINGS};
pub use render::{border_color, center_alignment, draw, mode_label, panel_color};
pub use state::*;
