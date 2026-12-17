// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Full-viewport E2E rendering checks for the v1.3.0 TUI surfaces.

use fcode_tui::{AppState, Locale, Mode, draw};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

const VIEWPORTS: [(u16, u16); 3] = [(80, 24), (120, 36), (160, 48)];

const MASCOT_GLYPHS: [char; 3] = ['█', '▀', '▄'];

fn render(state: &AppState, width: u16, height: u16) -> Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    terminal
        .draw(|frame| draw(frame, state))
        .expect("frame draw");
    let mut buffer = terminal.backend().buffer().clone();
    assert_eq!(buffer.area, Rect::new(0, 0, width, height));
    for y in 0..height {
        for x in 0..width {
            assert!(
                buffer.cell_mut((x, y)).is_some(),
                "cell ({x}, {y}) out of bounds"
            );
        }
    }
    buffer
}

fn text_of(buffer: &mut Buffer) -> String {
    let area = buffer.area;
    let mut text = String::new();
    for y in area.y..area.y.saturating_add(area.height) {
        for x in area.x..area.x.saturating_add(area.width) {
            if let Some(cell) = buffer.cell_mut((x, y)) {
                text.push_str(cell.symbol());
            }
        }
        text.push('\n');
    }
    text
}

#[test]
fn welcome_renders_mascot_at_every_viewport() {
    for (width, height) in VIEWPORTS {
        let mut state = AppState::default();
        state.set_locale(Locale::En);
        let mut buffer = render(&state, width, height);
        let text = text_of(&mut buffer);
        assert!(
            text.contains("Conversation"),
            "{width}x{height}: welcome panel missing"
        );
        assert!(
            text.contains("human intent in"),
            "{width}x{height}: EN tagline missing"
        );
        assert!(text.contains("code"), "{width}x{height}: wordmark missing");
        assert!(
            MASCOT_GLYPHS.iter().any(|glyph| text.contains(*glyph)),
            "{width}x{height}: mascot half-block sprite missing"
        );
        assert!(
            text.chars().any(|ch| !ch.is_whitespace()),
            "{width}x{height}: buffer is blank"
        );
    }
}

#[test]
fn locale_toggle_updates_header_and_strings_across_viewports() {
    for (width, height) in VIEWPORTS {
        let mut state = AppState::default();
        state.set_locale(Locale::En);
        let mut en_buffer = render(&state, width, height);
        let en_text = text_of(&mut en_buffer);
        assert!(en_text.contains("native coding-agent harness"));
        assert!(en_text.contains("human intent in"));
        assert!(!en_text.contains("yerel otonom kodlama ajanı"));

        state.set_locale(Locale::Tr);
        assert_eq!(state.locale, Locale::Tr);
        let mut tr_buffer = render(&state, width, height);
        let tr_text = text_of(&mut tr_buffer);
        assert!(tr_text.contains("yerel otonom kodlama ajanı"));
        assert!(!tr_text.contains("native coding-agent harness"));
        assert_ne!(en_text.replace('\n', ""), tr_text.replace('\n', ""));
    }
}

#[test]
fn overlays_render_populated_rows_across_viewports() {
    let cases: [(Mode, &str, &str, &str); 4] = [
        (
            Mode::Automations,
            "Automations",
            "automations_rows",
            "cron 0 9 * * * · daily digest",
        ),
        (
            Mode::Providers,
            "Providers",
            "providers_rows",
            "● openrouter  healthy · 2 keys",
        ),
        (
            Mode::Plugins,
            "Plugins",
            "plugins_rows",
            "cordis-git  v0.3.1  enabled",
        ),
        (
            Mode::Usage,
            "Usage",
            "usage_rows",
            "tokens: 12,480 · cost $0.0042",
        ),
    ];

    for (width, height) in VIEWPORTS {
        for (mode, title, field, row) in cases {
            let mut state = AppState::default();
            state.set_locale(Locale::En);
            match mode {
                Mode::Automations => state.automations_rows = vec![row.to_string()],
                Mode::Providers => state.providers_rows = vec![row.to_string()],
                Mode::Plugins => state.plugins_rows = vec![row.to_string()],
                Mode::Usage => state.usage_rows = vec![row.to_string()],
                other => panic!("unexpected mode {other:?}"),
            }
            state.open_mode(mode);
            assert_eq!(state.mode, mode);
            let mut buffer = render(&state, width, height);
            let text = text_of(&mut buffer);
            assert!(
                text.contains(title),
                "{width}x{height} {field}: overlay title {title} missing"
            );
            assert!(
                text.contains(row),
                "{width}x{height} {field}: populated row missing"
            );
            assert!(
                text.contains(mode.label()),
                "{width}x{height} {field}: footer mode label missing"
            );
            assert!(
                MASCOT_GLYPHS.iter().any(|glyph| text.contains(*glyph)),
                "{width}x{height} {field}: mascot status badge missing"
            );
        }
    }
}
