// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! v1.4.0 parity coverage: grouped tools, markdown, every overlay, i18n, and
//! the calm mascot cadence shared with Desktop.

use fcode_tui::app::mascot::{self, Expression};
use fcode_tui::app::overlays::THEME_CHOICES;
use fcode_tui::app::{ArtifactRow, EnvRow, RepoRow, UpdateBannerInfo};
use fcode_tui::{AppState, Locale, Message, Mode, Role, ToolCard};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

fn screen_text(buffer: &Buffer) -> String {
    let area = *buffer.area();
    let mut text = String::new();
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            if let Some(cell) = buffer.cell((x, y)) {
                text.push_str(cell.symbol());
            }
        }
        text.push('\n');
    }
    text
}

fn render(state: &AppState, width: u16, height: u16) -> String {
    let area = Rect::new(0, 0, width, height);
    let mut buffer = Buffer::empty(area);
    state.render(area, &mut buffer);
    screen_text(&buffer)
}

fn assistant_with_tools(tools: Vec<ToolCard>) -> Message {
    Message {
        role: Role::Assistant,
        text: "workspace scanned".into(),
        reasoning: None,
        reasoning_open: false,
        tools,
        model: None,
        usage: None,
    }
}

fn tool(tool: &str, target: &str) -> ToolCard {
    ToolCard {
        call_id: format!("call-{tool}-{target}"),
        tool: tool.into(),
        target: target.into(),
        ok: Some(true),
        output: String::new(),
    }
}

#[test]
fn grouped_explore_tools_collapse_and_expand() {
    let mut state = AppState {
        session_status: "idle".into(),
        messages: vec![assistant_with_tools(vec![
            tool("read_file", "src/lib.rs"),
            tool("glob_files", "src/**/*.rs"),
        ])],
        ..AppState::default()
    };

    state.expanded_tool_groups = false;
    let collapsed = render(&state, 120, 36);
    assert!(
        collapsed.contains("Explored 2 files"),
        "collapsed groups should summarize the explore calls"
    );
    assert!(
        !collapsed.contains("⚙ read_file"),
        "collapsed groups must not leak every call"
    );

    state.expanded_tool_groups = true;
    let expanded = render(&state, 120, 36);
    assert!(
        expanded.contains("read_file") && expanded.contains("glob_files"),
        "expanded groups should list every tool"
    );
    assert!(
        !expanded.contains("Explored 2 files"),
        "expanded groups replace the summary"
    );
}

#[test]
fn markdown_tables_and_fenced_code_blocks_render_in_the_conversation() {
    let state = AppState {
        session_status: "idle".into(),
        messages: vec![Message {
            role: Role::Assistant,
            text: "| Mode | Key |\n| --- | --- |\n| ask | a |\n\n```rust\nfn main() {}\n```".into(),
            reasoning: None,
            reasoning_open: false,
            tools: Vec::new(),
            model: None,
            usage: None,
        }],
        ..AppState::default()
    };
    let text = render(&state, 120, 36);
    assert!(text.contains("Mode"), "table header missing");
    assert!(text.contains("Key"), "table header missing");
    assert!(text.contains("ask"), "table row missing");
    assert!(text.contains("┌─ rust"), "fenced code language missing");
    assert!(text.contains("fn"), "fenced code body missing");
}

#[test]
fn mode_picker_overlay_renders_every_permission_mode() {
    let mut state = AppState {
        locale: Locale::En,
        ..Default::default()
    };
    state.open_mode(Mode::ModePicker);
    let text = render(&state, 120, 36);
    assert!(text.contains("Session mode"));
    for mode in fcode_tui::app::overlays::MODE_CHOICES {
        assert!(text.contains(*mode), "missing mode {mode}");
    }
}

#[test]
fn repo_picker_overlay_renders_repositories_and_branches() {
    let mut state = AppState {
        discovered_repos: vec![
            RepoRow {
                path: "/workspace/fcode".into(),
                branch: "release/v1.0.2".into(),
                active: true,
            },
            RepoRow {
                path: "/workspace/fcode-web".into(),
                branch: "main".into(),
                active: false,
            },
        ],
        ..AppState::default()
    };
    state.locale = Locale::En;
    state.open_mode(Mode::RepoPicker);
    let text = render(&state, 120, 36);
    assert!(text.contains("Repositories"));
    assert!(text.contains("/workspace/fcode"));
    assert!(text.contains("release/v1.0.2"));
    assert!(text.contains("fcode-web"));
}

#[test]
fn env_picker_overlay_renders_environments_and_the_active_marker() {
    let mut state = AppState {
        environments: vec![
            EnvRow {
                name: "local".into(),
                detail: "local · Local".into(),
                active: true,
            },
            EnvRow {
                name: "ssh:devbox".into(),
                detail: "ssh · Devbox · devbox.local".into(),
                active: false,
            },
        ],
        active_environment: "local".into(),
        ..AppState::default()
    };
    state.locale = Locale::En;
    state.open_mode(Mode::EnvPicker);
    let text = render(&state, 120, 36);
    assert!(text.contains("Environments"));
    assert!(text.contains("local"));
    assert!(text.contains("ssh:devbox"));
    assert!(text.contains("devbox.local"));
}

#[test]
fn session_info_overlay_renders_identity_environment_and_resume_hint() {
    let mut state = AppState {
        session: Some("019b0000-0000-7000-8000-0000000000aa".into()),
        active_environment: "wsl:Ubuntu".into(),
        workspace: "/home/user/fcode".into(),
        branch: "release/v1.0.2".into(),
        model: "mock-alpha/model-fast".into(),
        tokens_in: 128,
        tokens_out: 64,
        ..AppState::default()
    };
    state.locale = Locale::En;
    state.open_mode(Mode::SessionInfo);
    let text = render(&state, 120, 36);
    assert!(text.contains("Session"), "session overlay title missing");
    assert!(text.contains("019b0000-0000-7000-8000-0000000000aa"));
    assert!(text.contains("WSL:Ubuntu"), "environment badge missing");
    assert!(text.contains("/home/user/fcode"));
    assert!(text.contains("fcode --resume"));
    assert!(text.contains("/copy copies"));
}

#[test]
fn theme_picker_renders_all_nine_themes_without_panicking() {
    assert_eq!(THEME_CHOICES.len(), 9);
    for (name, label) in THEME_CHOICES {
        let mut state = AppState {
            locale: Locale::En,
            theme: fcode_tui::app::TuiTheme {
                theme_name: (*name).to_string(),
            },
            ..AppState::default()
        };
        state.open_mode(Mode::ThemePicker);
        let text = render(&state, 120, 36);
        assert!(text.contains("Theme"), "theme picker title missing");
        assert!(text.contains(*label), "missing theme label {label}");
        assert!(text.contains(*name), "missing theme id {name}");
    }
}

#[test]
fn artifacts_overlay_renders_exportable_rows() {
    let mut state = AppState {
        artifacts: vec![ArtifactRow {
            id: "code-1-1".into(),
            kind: "rust".into(),
            title: "code block · rust".into(),
            detail: "fn main() {}".into(),
        }],
        ..AppState::default()
    };
    state.locale = Locale::En;
    state.open_mode(Mode::Artifacts);
    let text = render(&state, 120, 36);
    assert!(text.contains("Artifacts"));
    assert!(text.contains("code block · rust"));
    assert!(text.contains("e export"));
}

#[test]
fn onboarding_overlay_renders_the_setup_checklist() {
    let mut state = AppState {
        locale: Locale::En,
        session_status: "idle".into(),
        ..AppState::default()
    };
    state.open_mode(Mode::Setup);
    let text = render(&state, 120, 36);
    assert!(text.contains("Setup"));
    assert!(text.contains("daemon connection"));
    assert!(text.contains("provider credentials"));
}

#[test]
fn importer_overlay_renders_sources_and_the_secret_mask_hint() {
    let mut state = AppState {
        artifacts: vec![
            ArtifactRow {
                id: "import:claude".into(),
                kind: "claude".into(),
                title: "~/.claude/settings.json".into(),
                detail: "selected for import".into(),
            },
            ArtifactRow {
                id: "import:preview".into(),
                kind: "preview".into(),
                title: "preview · 0 warning(s)".into(),
                detail: String::new(),
            },
        ],
        ..AppState::default()
    };
    state.locale = Locale::En;
    state.open_mode(Mode::Importer);
    let text = render(&state, 120, 36);
    assert!(text.contains("Import"));
    assert!(text.contains("claude"));
    assert!(text.contains("${IMPORT_SECRET_N}"));
}

#[test]
fn telemetry_overlay_renders_local_first_diagnostics() {
    let mut state = AppState {
        usage_rows: vec!["telemetry: off".into(), "egress allowed: off".into()],
        ..AppState::default()
    };
    state.locale = Locale::En;
    state.open_mode(Mode::Telemetry);
    let text = render(&state, 120, 36);
    assert!(text.contains("Telemetry"));
    assert!(text.contains("local-first"));
    assert!(text.contains("egress allowed: off"));
}

#[test]
fn updater_overlay_renders_current_and_latest_versions() {
    let mut state = AppState {
        update_info: Some(UpdateBannerInfo {
            current: "v1.0.2".into(),
            latest: "v1.4.1".into(),
            available: true,
            url: "https://github.com/ftooling/fcode/releases/tag/v1.4.1".into(),
            notes: "## What's Changed\n\n### Highlights\n\n- **Markdown** release notes render cleanly.\n".into(),
        }),
        ..AppState::default()
    };
    state.locale = Locale::En;
    state.open_mode(Mode::Updates);
    let text = render(&state, 120, 36);
    assert!(text.contains("Update"));
    assert!(text.contains("v1.0.2"));
    assert!(text.contains("v1.4.1"));
    assert!(text.contains("update available"));
    assert!(text.contains("What's Changed"));
    assert!(!text.contains("## What's Changed"));
}

#[test]
fn locale_switches_ui_labels_without_touching_prompt_invariants() {
    let prompt = "You are fcode, a native software-engineering agent.\n\
                  Work only inside the provided workspace.\n\
                  Never print, request, or write credentials.";
    let mut state = AppState {
        messages: vec![Message {
            role: Role::System,
            text: prompt.into(),
            reasoning: None,
            reasoning_open: false,
            tools: Vec::new(),
            model: None,
            usage: None,
        }],
        ..AppState::default()
    };
    state.locale = Locale::En;
    let english = render(&state, 120, 36);
    assert!(english.contains("native coding-agent harness"));
    assert!(english.contains("Type your message"));

    let before = state.messages.clone();
    let model = state.model.clone();
    let permission = state.permission_mode.clone();
    state.set_locale(Locale::Tr);
    let turkish = render(&state, 120, 36);
    assert!(turkish.contains("yerel otonom kodlama ajanı"));
    assert!(turkish.contains("Mesajınızı yazın"));
    assert!(
        !turkish.contains("native coding-agent harness"),
        "English chrome must be replaced"
    );

    assert_eq!(
        state.messages, before,
        "locale must not rewrite the transcript"
    );
    assert_eq!(state.model, model);
    assert_eq!(state.permission_mode, permission);
    assert!(
        state.messages[0].text.is_ascii(),
        "the system prompt stays ASCII English"
    );
    assert!(state.messages[0].text.contains("You are fcode"));
    assert!(
        state.messages[0]
            .text
            .contains("Never print, request, or write credentials.")
    );
}

#[test]
fn skill_calls_group_and_show_the_skill_name() {
    let mut state = AppState {
        session_status: "idle".into(),
        messages: vec![assistant_with_tools(vec![
            tool("skill", "review-guide"),
            tool("skill", "release-guide"),
        ])],
        ..AppState::default()
    };

    state.expanded_tool_groups = false;
    let collapsed = render(&state, 120, 36);
    assert!(
        collapsed.contains("Loaded 2 skills"),
        "skill calls should collapse under their own summary"
    );

    state.expanded_tool_groups = true;
    let expanded = render(&state, 120, 36);
    assert!(
        expanded.contains("review-guide") && expanded.contains("release-guide"),
        "expanded skill cards should show the skill names"
    );
}

fn mascot_text(expression: Expression, tick: u64) -> String {
    mascot::lines(expression, tick)
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn calm_mascot_keeps_the_blink_much_shorter_than_the_idle_frame() {
    let idle_open = mascot_text(Expression::Idle, 0);
    let blink_open = mascot_text(Expression::Blink, 0);
    assert_ne!(idle_open, blink_open, "blink must be a distinct frame");

    let mut idle_ticks = 0;
    let mut blink_ticks = 0;
    for tick in 0..30 {
        let frame = mascot_text(Expression::Idle, tick);
        if frame == idle_open {
            idle_ticks += 1;
        } else if frame == blink_open {
            blink_ticks += 1;
        } else {
            panic!("unexpected idle cadence frame at tick {tick}");
        }
    }
    assert_eq!(blink_ticks, 1, "idle should blink once per calm cycle");
    assert_eq!(idle_ticks, 29, "the open-eye frame should dominate");
    assert!(
        idle_ticks > blink_ticks * 10,
        "the blink must stay brief relative to the idle frame"
    );
}
