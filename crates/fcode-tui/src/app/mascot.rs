// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Ratatui adapter over the canonical `fcode-brand` Clawd sprite.
//!
//! All geometry and palette data lives in `fcode_brand::mascot`; this module
//! only folds the resulting half-block cells into styled `Line`s and applies
//! the terminal's colour capabilities (truecolor / ANSI 16 / monochrome).

use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

use fcode_brand::mascot::{
    HalfBlockCell, PixelToken, frames, mini_frames, render_halfblock_rows,
    render_mini_halfblock_rows, rgb,
};

pub use fcode_brand::mascot::{ColorMode, Expression, ThemeMode};

/// Silhouette fallback used when the terminal cannot render colour.
pub const MONO: Color = Color::Rgb(215, 224, 234);

/// Whether the environment requests reduced motion or no color.
#[must_use]
pub fn reduced_motion() -> bool {
    std::env::var("FCODE_REDUCED_MOTION").is_ok_and(|v| !v.is_empty())
        || std::env::var("NO_COLOR").is_ok_and(|v| !v.is_empty())
        || std::env::var("TERM").is_ok_and(|term| term == "dumb")
}

/// Terminal colour capability tier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TermColorTier {
    Mono,
    Ansi16,
    Indexed256,
    TrueColor,
}

fn detect_color_tier() -> TermColorTier {
    if reduced_motion() {
        return TermColorTier::Mono;
    }
    if std::env::var("TERM").is_ok_and(|term| term == "dumb") {
        return TermColorTier::Ansi16;
    }
    if cfg!(windows) || std::env::var_os("WT_SESSION").is_some() {
        return TermColorTier::TrueColor;
    }
    let truecolor = std::env::var("COLORTERM")
        .is_ok_and(|value| value.contains("truecolor") || value.contains("24bit"));
    if truecolor {
        return TermColorTier::TrueColor;
    }
    let term = std::env::var("TERM").unwrap_or_default();
    if term.contains("256color") {
        TermColorTier::Indexed256
    } else {
        TermColorTier::Ansi16
    }
}

/// Convert an sRGB triple to the nearest xterm 256-colour palette index.
fn rgb_to_xterm256(r: u8, g: u8, b: u8) -> u8 {
    // Prefer the grayscale ramp (indices 232..=255) for near-neutral colours.
    let spread = r.max(g).max(b) - r.min(g).min(b);
    if spread <= 10 {
        let gray = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
        if gray < 8 {
            return 16;
        }
        if gray > 248 {
            return 231;
        }
        let step = ((gray - 8) * 24) / 247;
        return 232 + step.min(23) as u8;
    }
    let r6 = (u16::from(r) * 5 + 127) / 255;
    let g6 = (u16::from(g) * 5 + 127) / 255;
    let b6 = (u16::from(b) * 5 + 127) / 255;
    (16 + 36 * r6 + 6 * g6 + b6) as u8
}

/// Whether the terminal only advertises 16 colors.
#[must_use]
pub fn ansi16() -> bool {
    detect_color_tier() == TermColorTier::Ansi16
}

/// Resolve a brand palette token to a Ratatui colour for the terminal.
fn token_color(token: PixelToken, theme: ThemeMode) -> Color {
    match detect_color_tier() {
        TermColorTier::Mono => MONO,
        TermColorTier::Ansi16 => match token {
            PixelToken::EyeInk => Color::Black,
            PixelToken::AccentRed => Color::Red,
            PixelToken::BodyShadow => Color::DarkGray,
            PixelToken::SignalViolet => Color::Magenta,
            PixelToken::SignalTeal => Color::Cyan,
            PixelToken::SignalAmber => Color::Yellow,
            _ => Color::White,
        },
        TermColorTier::Indexed256 => match rgb(token, theme) {
            Some((r, g, b)) => Color::Indexed(rgb_to_xterm256(r, g, b)),
            None => Color::Reset,
        },
        TermColorTier::TrueColor => match rgb(token, theme) {
            Some((r, g, b)) => Color::Rgb(r, g, b),
            None => Color::Reset,
        },
    }
}

/// Fold one half-block cell into a styled span.
fn styled_cell(cell: HalfBlockCell, theme: ThemeMode) -> Span<'static> {
    let mut style = Style::default();
    if let Some(token) = cell.fg {
        style = style.fg(token_color(token, theme));
    }
    if let Some(token) = cell.bg {
        style = style.bg(token_color(token, theme));
    }
    Span::styled(cell.ch.to_string(), style)
}

/// Render the mascot lines for the dark theme at full resolution.
#[must_use]
pub fn lines(expression: Expression, tick: u64) -> Vec<Line<'static>> {
    lines_themed(expression, tick, ThemeMode::Dark, false)
}

/// Render the mascot at an integer pixel scale.
///
/// `scale >= 2` selects the compact three-row mini sprite; otherwise the
/// crisp five-row full sprite is used.
#[must_use]
pub fn lines_scaled(expression: Expression, tick: u64, scale: usize) -> Vec<Line<'static>> {
    lines_themed(expression, tick, ThemeMode::Dark, scale >= 2)
}

/// Render the mascot lines for one expression, tick, and theme.
///
/// `compact` selects the compact three-row mini sprite instead of the full
/// five-row sprite. Each half-block cell is painted from the brand palette,
/// automatically degrading to monochrome or ANSI 16 when the terminal requires.
#[must_use]
pub fn lines_themed(
    expression: Expression,
    tick: u64,
    theme: ThemeMode,
    compact: bool,
) -> Vec<Line<'static>> {
    if expression == Expression::Idle {
        // Calm idle rhythm (~4s open frame, ~180ms blink) instead of rapid eye flicking.
        let cycle = tick % 30;
        let (effective_expr, calm_tick) = if cycle == 28 {
            (Expression::Blink, 0)
        } else {
            (Expression::Idle, 0)
        };
        let rows = if compact {
            render_mini_halfblock_rows(effective_expr, calm_tick)
        } else {
            render_halfblock_rows(effective_expr, calm_tick)
        };
        return rows
            .into_iter()
            .map(|row| {
                Line::from(
                    row.into_iter()
                        .map(|cell| styled_cell(cell, theme))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
    }
    let calm_tick = tick / 4;
    let rows = if compact {
        render_mini_halfblock_rows(expression, calm_tick)
    } else {
        render_halfblock_rows(expression, calm_tick)
    };
    rows.into_iter()
        .map(|row| {
            Line::from(
                row.into_iter()
                    .map(|cell| styled_cell(cell, theme))
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}

/// Plain-text silhouette derived directly from the canonical `fcode-brand` grid.
#[must_use]
pub fn ascii(expression: Expression, compact: bool) -> Vec<String> {
    if compact {
        let frame = &mini_frames(expression)[0];
        frame
            .iter()
            .map(|row| {
                row.iter()
                    .map(|px| match PixelToken::from_u8(*px) {
                        PixelToken::Transparent => ' ',
                        PixelToken::AccentRed
                        | PixelToken::SignalTeal
                        | PixelToken::SignalAmber
                        | PixelToken::SignalViolet => '◆',
                        _ => '█',
                    })
                    .collect()
            })
            .collect()
    } else {
        let frame = &frames(expression)[0];
        frame
            .iter()
            .map(|row| {
                row.iter()
                    .map(|px| match PixelToken::from_u8(*px) {
                        PixelToken::Transparent => ' ',
                        PixelToken::AccentRed
                        | PixelToken::SignalTeal
                        | PixelToken::SignalAmber
                        | PixelToken::SignalViolet => '◆',
                        _ => '█',
                    })
                    .collect()
            })
            .collect()
    }
}

/// A short animated companion glyph for the footer badge.
#[must_use]
pub fn status_badge(expression: Expression, tick: u64) -> Span<'static> {
    let even = tick.is_multiple_of(2);
    let glyph: &'static str = match expression {
        Expression::Idle => {
            if even {
                "▀▄ "
            } else {
                "▄▀ "
            }
        }
        Expression::Blink => "-‿- ",
        Expression::Thinking => {
            if even {
                "▀· "
            } else {
                "▀• "
            }
        }
        Expression::Working => {
            if even {
                "▀▙ "
            } else {
                "▄▟ "
            }
        }
        Expression::Swarm => {
            if even {
                "~▀ "
            } else {
                "▀~ "
            }
        }
        Expression::Success => "^-^ ",
        Expression::Error => "x_x ",
    };
    let token = match expression {
        Expression::Idle | Expression::Blink => PixelToken::BodyPrimary,
        Expression::Thinking => PixelToken::SignalViolet,
        Expression::Working => PixelToken::SignalAmber,
        Expression::Swarm => PixelToken::SignalTeal,
        Expression::Success => PixelToken::SignalTeal,
        Expression::Error => PixelToken::AccentRed,
    };
    Span::styled(
        glyph,
        Style::default().fg(token_color(token, ThemeMode::Dark)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_sprite_has_five_rows() {
        let rows = lines_scaled(Expression::Idle, 0, 1);
        assert_eq!(rows.len(), 5);
        for row in &rows {
            assert_eq!(row.spans.len(), 16);
        }
    }

    #[test]
    fn compact_sprite_has_three_rows() {
        for scale in [2, 3] {
            let rows = lines_scaled(Expression::Idle, 0, scale);
            assert_eq!(rows.len(), 3);
            for row in &rows {
                assert_eq!(row.spans.len(), 10);
            }
        }
    }

    #[test]
    fn thinking_state_maps_to_expression() {
        assert_eq!(Expression::from_state("thinking"), Expression::Thinking);
    }

    #[test]
    fn sprite_lines_contain_styled_spans() {
        let rows = lines(Expression::Thinking, 0);
        assert_eq!(rows.len(), 5);
        let styled = rows
            .iter()
            .flat_map(|line| line.spans.iter())
            .any(|span| span.style.fg.is_some() || span.style.bg.is_some());
        assert!(styled, "expected at least one styled glyph");
    }

    #[test]
    fn status_badge_is_non_empty_and_styled() {
        let badge = status_badge(Expression::Working, 0);
        assert!(!badge.content.is_empty());
        assert!(badge.style.fg.is_some());
    }
}
