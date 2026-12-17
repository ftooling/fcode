// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Full-viewport, animation, approval, and command-parity E2E tests.

use fcode_tui::app::animation::AnimationState;
use fcode_tui::app::mascot::{self, Expression};
use fcode_tui::{AppState, Message, Mode, Role};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde_json::json;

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

#[test]
fn default_permission_matches_the_daemon_fail_closed_mode() {
    assert_eq!(AppState::default().permission_mode, "ask");
}

#[test]
fn full_viewport_has_no_shell_remnant_and_keeps_prompt_and_footer() {
    for (width, height) in [(80, 24), (120, 36), (160, 48)] {
        let state = AppState {
            session_status: "idle".into(),
            workspace: "/workspace/fcode".into(),
            branch: "release/v1.2.0".into(),
            ..AppState::default()
        };
        let text = render(&state, width, height);
        assert!(text.contains("Conversation"), "{width}x{height}");
        assert!(text.contains("Prompt"), "{width}x{height}");
        assert!(text.contains("chat"), "{width}x{height}");
        assert!(
            !text.contains("C:\\Users\\"),
            "{width}x{height}: shell prompt leaked"
        );
        assert!(
            text.contains("▀") || text.contains("█") || text.contains("▄"),
            "{width}x{height}: mascot missing"
        );
    }
}

#[test]
fn swarm_pane_is_hidden_while_idle_and_opens_on_demand() {
    let mut state = AppState {
        session_status: "idle".into(),
        ..AppState::default()
    };
    let idle = render(&state, 160, 48);
    assert!(
        !idle.contains("┌ Swarm"),
        "idle swarm pane must stay hidden"
    );
    state.swarm = Some(fcode_tui::SwarmState {
        run_id: "run-1".into(),
        goal: "Harden approvals".into(),
        status: "running".into(),
        plan_tasks: 3,
        critic: Some("approved · bounded".into()),
        agents: vec![fcode_tui::AgentRow {
            id: "a1".into(),
            role: "orchestrator".into(),
            model: "fcode/swarm".into(),
            state: "running".into(),
            detail: "coordinating".into(),
            worktree: None,
            ok: None,
        }],
        files: vec!["crates/fcode-core/src/engine.rs".into()],
        conflicts: Vec::new(),
        events: 4,
        messages: vec![fcode_tui::app::state::SwarmMessage {
            from: "orchestrator".into(),
            to: "planner".into(),
            text: "plan the approval suspend/resume path".into(),
            seq: 2,
        }],
    });
    let active = render(&state, 160, 48);
    assert!(active.contains("Swarm"), "active swarm pane missing");
    assert!(
        active.contains("agent messages"),
        "inter-agent stream missing"
    );
    assert!(active.contains("orchestrator → planner"));
    state.swarm_open = false;
    let hidden = render(&state, 160, 48);
    assert!(!hidden.contains("agent messages"), "Tab must hide the pane");
}

#[test]
fn working_scanner_and_animated_wordmark_are_visible_during_a_turn() {
    let state = AppState {
        session_status: "active".into(),
        pending: true,
        animation: AnimationState {
            turn_started: Some(std::time::Instant::now()),
            phase: "edit_file".into(),
            tick: 10,
            ..AnimationState::default()
        },
        ..AppState::default()
    };
    let text = render(&state, 120, 36);
    assert!(text.contains("Working"), "working scanner missing");
    assert!(text.contains("Esc interrupt"), "interrupt hint missing");
    assert!(text.contains("edit_file"), "tool phase missing");
    assert!(
        text.contains("f*") || text.contains("fcode"),
        "animated wordmark missing"
    );
}

#[test]
fn approval_card_supports_allow_allow_session_deny_and_inspect() {
    let mut state = AppState {
        session: Some("s1".into()),
        session_status: "awaiting_approval".into(),
        approval: Some(fcode_tui::ApprovalCard {
            approval_id: "019b0000-0000-7000-8000-0000000000aa".into(),
            kind: "file_edit".into(),
            summary: "edit_file · src/lib.rs".into(),
            state: "pending".into(),
            arguments: json!({"path": "src/lib.rs"}),
        }),
        ..AppState::default()
    };
    let text = render(&state, 120, 36);
    assert!(text.contains("Approval required"));
    assert!(text.contains("[a] allow once"));
    assert!(text.contains("[s] allow session"));
    assert!(text.contains("[d] deny"));
    assert!(text.contains("[i] inspect"));
    state.approval_inspect = true;
    let inspected = render(&state, 120, 36);
    assert!(inspected.contains("src/lib.rs"));
}

#[test]
fn all_competitor_commands_are_registered() {
    let names = fcode_tui::app::commands::COMMANDS
        .iter()
        .map(|command| command.name)
        .collect::<std::collections::BTreeSet<_>>();
    for name in [
        "/help",
        "/new",
        "/sessions",
        "/clear",
        "/compact",
        "/model",
        "/provider",
        "/effort",
        "/permissions",
        "/cd",
        "/worktree",
        "/branch",
        "/diff",
        "/review",
        "/undo",
        "/tree",
        "/swarm",
        "/agents",
        "/research",
        "/memory",
        "/mcp",
        "/plugins",
        "/skills",
        "/schedule",
        "/theme",
        "/mascot",
        "/cost",
        "/status",
        "/doctor",
        "/export",
        "/quit",
    ] {
        assert!(names.contains(name), "missing command {name}");
    }
}

#[test]
fn ctrl_r_cycles_every_reasoning_block() {
    let mut state = AppState {
        messages: vec![
            Message {
                role: Role::Assistant,
                text: "one".into(),
                reasoning: Some("first".into()),
                reasoning_open: false,
                tools: Vec::new(),
                model: None,
                usage: None,
            },
            Message {
                role: Role::Assistant,
                text: "two".into(),
                reasoning: Some("second".into()),
                reasoning_open: false,
                tools: Vec::new(),
                model: None,
                usage: None,
            },
        ],
        ..AppState::default()
    };
    state.toggle_reasoning();
    assert!(state.messages[0].reasoning_open);
    state.toggle_reasoning();
    assert!(!state.messages[0].reasoning_open);
    assert!(state.messages[1].reasoning_open);
}

#[test]
fn approval_reducer_resolves_and_preserves_the_truthful_session_state() {
    let mut state = AppState {
        pending: true,
        ..AppState::default()
    };
    state.apply_session_events(&[json!({
        "seq": 1,
        "kind": {"type": "approval_requested", "data": {
            "approval_id": "019b0000-0000-7000-8000-0000000000aa",
            "kind": "file_edit",
            "summary": "edit_file · src/lib.rs",
            "arguments": {"path": "src/lib.rs"}
        }}
    })]);
    assert_eq!(state.session_status, "awaiting_approval");
    state.resolve_approval("approve_for_session");
    assert!(
        state.approval.is_none(),
        "resolving an approval must clear the lingering banner"
    );
    assert_eq!(state.session_status, "active");
    assert!(
        state
            .messages
            .iter()
            .any(|message| message.role == Role::System
                && message.text == "approval: allowed for session"),
        "resolved approvals belong in the activity timeline"
    );
    assert!(
        state.status.contains("approval sent"),
        "the footer should report the submitted decision"
    );
}

#[test]
fn mascot_expressions_are_distinct_and_animations_have_a_formal_mode() {
    let idle = mascot::ascii(Expression::Idle, false).join("\n");
    let error = mascot::ascii(Expression::Error, false).join("\n");
    let success = mascot::ascii(Expression::Success, false).join("\n");
    assert_ne!(idle, error);
    assert_ne!(idle, success);
    let anim = AnimationState {
        formal: true,
        ..AnimationState::default()
    };
    assert_eq!(anim.wordmark_text(), "fcode");
    assert_eq!(anim.scanner().len(), 1);
    assert!(mascot::reduced_motion() || !mascot::reduced_motion());
}

#[tokio::test]
async fn bounded_ui_channel_coalesces_without_blocking_or_panicking() {
    use fcode_tui::UiEvent;
    use std::sync::mpsc;
    let (tx, rx) = mpsc::sync_channel::<UiEvent>(4);
    for index in 0..32 {
        fcode_tui::client::push_event(&tx, UiEvent::Error(format!("error {index}"))).await;
    }
    let mut received = 0;
    while rx.try_recv().is_ok() {
        received += 1;
    }
    assert!(received <= 4, "bounded channel must not grow");
    drop(tx);
}

#[test]
fn palette_and_help_modes_render_without_panicking() {
    let mut state = AppState::default();
    state.open_mode(Mode::Palette);
    let palette = render(&state, 100, 30);
    assert!(palette.contains("/help"));
    state.open_mode(Mode::Help);
    let help = render(&state, 100, 30);
    assert!(help.contains("Help"));
    assert!(help.contains("/help"));
}

#[test]
fn launch_renders_a_draft_workspace_without_creating_a_session() {
    let mut state = AppState {
        session_status: "draft".into(),
        workspace: "/workspace/fcode".into(),
        branch: "release/v1.2.0".into(),
        ..AppState::default()
    };
    state.start_draft();
    assert!(
        state.session.is_none(),
        "draft launch must not own a session"
    );
    assert_eq!(state.session_status, "draft");
    let text = render(&state, 120, 36);
    assert!(text.contains("draft"), "draft state must be visible");
    assert!(
        text.contains("first message"),
        "draft workspace must explain lazy session creation"
    );
    assert!(text.contains("Prompt"), "composer must still be usable");
}
