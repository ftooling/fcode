// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Static two-tone `fcode` wordmark and moving working activity scanner.
//! Animation is data-only so both the TUI renderer and tests observe the exact
//! same frames.

use std::time::{Duration, Instant};

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

/// Wordmark accent for the leading `f`.
pub const WORDMARK_ACCENT: Color = Color::Rgb(255, 77, 77);
/// Neutral remainder (`code`) so the signature stays two-tone.
pub const WORDMARK_REST: Color = Color::Rgb(152, 160, 174);

/// Scanner block colors.
const SCANNER: [Color; 4] = [
    Color::Rgb(88, 196, 220),
    Color::Rgb(180, 142, 173),
    Color::Rgb(255, 122, 89),
    Color::Rgb(245, 196, 81),
];

/// Live animation clock owned by [`AppState`](super::state::AppState).
#[derive(Debug, Clone)]
pub struct AnimationState {
    /// Monotonic frame counter incremented by the event loop.
    pub tick: u64,
    /// Formal/presentation mode disables the morph and scanner motion.
    pub formal: bool,
    /// Start of the active turn.
    pub turn_started: Option<Instant>,
    /// Last measured turn duration after completion.
    pub last_elapsed: Option<Duration>,
    /// Total tokens reported for the active turn.
    pub tokens: u64,
    /// Active phase label (`thinking`, `running tool`, agent role).
    pub phase: String,
    /// Playful wordmark reveal (`fcode` -> `f*ckcode`), toggled via `/brand`.
    pub playful: bool,
}

impl Default for AnimationState {
    fn default() -> Self {
        Self {
            tick: 0,
            formal: std::env::var_os("FCODE_REDUCED_MOTION").is_some(),
            turn_started: None,
            last_elapsed: None,
            tokens: 0,
            phase: String::new(),
            playful: false,
        }
    }
}

impl AnimationState {
    /// Advance one frame.
    pub fn advance(&mut self) {
        self.tick = self.tick.wrapping_add(1);
    }

    /// Keep the turn clock truthful for the current session state.
    pub fn sync(&mut self, pending: bool, phase: impl Into<String>) {
        if pending {
            let phase = phase.into();
            if !phase.is_empty() {
                self.phase = phase;
            }
            if self.turn_started.is_none() {
                self.turn_started = Some(Instant::now());
                self.tokens = 0;
            }
        } else if let Some(started) = self.turn_started.take() {
            self.last_elapsed = Some(started.elapsed());
        }
    }

    /// Whether a turn is currently animating.
    #[must_use]
    pub fn active(&self) -> bool {
        self.turn_started.is_some()
    }

    /// Elapsed wall-clock time for the active turn.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        self.turn_started.map_or_else(
            || self.last_elapsed.unwrap_or_default(),
            |start| start.elapsed(),
        )
    }

    /// Tokens per second reported for the active turn.
    #[must_use]
    pub fn tokens_per_second(&self) -> Option<f64> {
        let seconds = self.elapsed().as_secs_f64();
        (self.tokens > 0 && seconds >= 0.25).then_some(self.tokens as f64 / seconds)
    }

    /// Compact elapsed timer (`4.2s`, `1m 03s`).
    #[must_use]
    pub fn elapsed_label(&self) -> String {
        let elapsed = self.elapsed();
        if elapsed.as_secs() >= 60 {
            format!("{}m {:02}s", elapsed.as_secs() / 60, elapsed.as_secs() % 60)
        } else {
            format!("{:.1}s", elapsed.as_secs_f64())
        }
    }

    /// Crisp, static two-tone `fcode` wordmark.
    #[must_use]
    pub fn wordmark(&self) -> Vec<Span<'static>> {
        self.wordmark_with(super::mascot::reduced_motion())
    }

    fn wordmark_with(&self, reduced: bool) -> Vec<Span<'static>> {
        let accent = if reduced {
            super::mascot::MONO
        } else {
            WORDMARK_ACCENT
        };
        let rest = if reduced {
            Color::Rgb(124, 143, 165)
        } else {
            WORDMARK_REST
        };
        let words = fcode_brand::copy::wordmark();
        let text = if self.playful && !self.formal {
            words.playful()
        } else {
            words.formal()
        };
        let (first, remainder) = text.split_at(1.min(text.len()));
        vec![
            Span::styled(first.to_string(), Style::default().fg(accent)),
            Span::styled(remainder.to_string(), Style::default().fg(rest)),
        ]
    }

    /// Static accessible wordmark for logs and snapshots.
    #[must_use]
    pub fn wordmark_text(&self) -> String {
        let words = fcode_brand::copy::wordmark();
        if self.playful && !self.formal {
            words.playful().to_string()
        } else {
            words.formal().to_string()
        }
    }

    /// OpenCode-style moving block scanner.
    #[must_use]
    pub fn scanner(&self) -> Vec<Span<'static>> {
        if self.formal || super::mascot::reduced_motion() {
            return vec![Span::styled(
                "▪▪▪▪",
                Style::default().fg(Color::Rgb(152, 160, 174)),
            )];
        }
        let position = (self.tick % 10) as i32;
        let mut spans = Vec::with_capacity(6);
        for index in 0..6 {
            let lit = (index as i32 - position).abs() <= 1;
            let glyph = if lit { "■" } else { "▪" };
            let color = SCANNER[(index + (self.tick / 2) as usize) % SCANNER.len()];
            spans.push(Span::styled(
                glyph,
                Style::default().fg(if lit { color } else { Color::Rgb(74, 77, 82) }),
            ));
        }
        spans
    }

    /// Bottom-left working line: scanner + phase + elapsed + speed + hint.
    #[must_use]
    pub fn working_line(&self) -> Vec<Span<'static>> {
        self.working_line_with_locale(crate::i18n::Locale::En)
    }

    /// Locale-aware bottom-left working line preserving English defaults byte-for-byte.
    #[must_use]
    pub fn working_line_with_locale(&self, locale: crate::i18n::Locale) -> Vec<Span<'static>> {
        let mut spans = self.scanner();
        let strings = crate::i18n::strings(locale);
        let working_label = if matches!(locale, crate::i18n::Locale::En) {
            "  Working".to_string()
        } else {
            format!("  {}", strings.status_working)
        };
        let default_phase = if matches!(locale, crate::i18n::Locale::En) {
            "thinking"
        } else {
            strings.status_thinking
        };
        let esc_hint = if matches!(locale, crate::i18n::Locale::En) {
            "· Esc interrupt".to_string()
        } else {
            format!("· {}", strings.footer_esc)
        };
        spans.push(Span::styled(
            working_label,
            Style::default()
                .fg(Color::Rgb(236, 238, 242))
                .add_modifier(Modifier::BOLD),
        ));
        let phase = if self.phase.trim().is_empty() {
            default_phase.to_string()
        } else {
            self.phase.clone()
        };
        spans.push(Span::styled(
            format!(" · {phase} "),
            Style::default().fg(Color::Rgb(152, 160, 174)),
        ));
        spans.push(Span::styled(
            format!("· {} ", self.elapsed_label()),
            Style::default().fg(Color::Rgb(88, 196, 220)),
        ));
        if let Some(rate) = self.tokens_per_second() {
            spans.push(Span::styled(
                format!("· {rate:.1} tok/s "),
                Style::default().fg(Color::Rgb(245, 196, 81)),
            ));
        }
        spans.push(Span::styled(
            esc_hint,
            Style::default().fg(Color::Rgb(74, 77, 82)),
        ));
        spans
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wordmark_is_always_static_fcode() {
        let mut anim = AnimationState::default();
        for _ in 0..120 {
            let text = anim.wordmark_text();
            assert_eq!(text, "fcode");
            let rendered: String = anim
                .wordmark_with(false)
                .into_iter()
                .map(|span| span.content.to_string())
                .collect();
            assert_eq!(rendered, "fcode");
            assert!(!rendered.contains('*') && !rendered.contains('▏'));
            anim.advance();
        }
    }

    #[test]
    fn playful_wordmark_reveals_f_ckcode_without_double_c_typo() {
        let anim = AnimationState {
            playful: true,
            ..AnimationState::default()
        };
        let text: String = anim
            .wordmark_with(false)
            .into_iter()
            .map(|span| span.content.to_string())
            .collect();
        assert_eq!(text, "f*ckcode");
        assert!(!text.contains("f*ccode"));
        assert_eq!(anim.wordmark_text(), "f*ckcode");

        // Formal mode always stays on the clean resting wordmark.
        let formal = AnimationState {
            playful: true,
            formal: true,
            ..AnimationState::default()
        };
        assert_eq!(formal.wordmark_text(), "fcode");
    }

    #[test]
    fn wordmark_is_two_tone_crimson_and_neutral() {
        let anim = AnimationState::default();
        let spans = anim.wordmark_with(false);
        assert_eq!(spans[0].style.fg, Some(WORDMARK_ACCENT));
        let last_letter = spans
            .iter()
            .rev()
            .find(|span| span.content.as_ref() != "▏")
            .expect("codepoint");
        assert_eq!(last_letter.style.fg, Some(WORDMARK_REST));
    }

    #[test]
    fn formal_mode_is_static() {
        let mut anim = AnimationState {
            formal: true,
            ..AnimationState::default()
        };
        for _ in 0..100 {
            assert_eq!(anim.wordmark_text(), "fcode");
            anim.advance();
        }
        assert_eq!(anim.scanner().len(), 1);
    }

    #[test]
    fn working_line_contains_elapsed_and_interrupt_hint() {
        let anim = AnimationState {
            turn_started: Some(Instant::now()),
            phase: "edit_file".to_string(),
            ..AnimationState::default()
        };
        let text = anim
            .working_line()
            .into_iter()
            .map(|span| span.content.to_string())
            .collect::<String>();
        assert!(text.contains("Working"));
        assert!(text.contains("edit_file"));
        assert!(text.contains("Esc interrupt"));
    }
}
