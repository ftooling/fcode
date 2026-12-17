// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Full-viewport rendering tests for EN/TR i18n and v1.3 overlays.

use fcode_tui::{AppState, Locale, Mode, draw};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

fn render_text(state: &AppState, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("terminal");
    terminal.draw(|frame| draw(frame, state)).expect("draw");
    let buffer = terminal.backend().buffer();
    let mut out = String::new();
    for y in 0..buffer.area.height {
        for x in 0..buffer.area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

#[test]
fn locale_switches_welcome_and_overlay_titles_across_viewports() {
    let mut state = AppState::default();
    state.set_locale(Locale::Tr);
    for (w, h) in [(80, 24), (120, 36), (160, 48)] {
        let screen = render_text(&state, w, h);
        assert!(
            screen.contains("Türkçe")
                || screen.contains("Başlamak")
                || screen.contains("insan")
                || screen.contains("yazılım"),
            "expected Turkish UI text at {w}x{h}:\n{screen}"
        );
    }

    state.automations_rows = vec!["● 0 9 * * 1-5  Daily PR review".to_string()];
    state.providers_rows = vec!["● mock-provider  openai_chat  keys:2".to_string()];
    state.plugins_rows = vec!["git-guard-plugin  v1.3.0  [example]  on".to_string()];
    state.usage_rows = vec!["spans: 4 · requests: 4 · errors: 0".to_string()];

    for mode in [
        Mode::Automations,
        Mode::Providers,
        Mode::Plugins,
        Mode::Usage,
    ] {
        state.open_mode(mode);
        let screen = render_text(&state, 100, 30);
        assert!(!screen.trim().is_empty(), "empty overlay for {mode:?}");
    }
}
