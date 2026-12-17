// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Single-source-of-truth brand geometry, Clawd-grade animated sprite sheet,
//! terminal half-block renderer, SVG/JSON/BMP generators, and statusline helper.

#![warn(missing_docs)]

pub mod copy;
pub mod export;
pub mod mascot;

pub use export::{export_sprite_sheet_json, render_bmp_rgb24, render_mascot_svg};
pub use mascot::{
    ColorMode, Expression, GRID_H, GRID_W, HalfBlockCell, MINI_H, MINI_W, MiniFrame, PixelToken,
    SpriteFrame, ThemeMode, frames, mini_frames, render_ansi_lines, render_halfblock_rows,
    render_mini_halfblock_rows, render_statusline, rgb, spec_sha256,
};
