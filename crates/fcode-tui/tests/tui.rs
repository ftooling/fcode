// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Buffer snapshots and reducer tests for the live TUI.

use fcode_tui::{
    AgentRow, AppState, ApprovalCard, DiffLine, Message, Mode, Role, SwarmState, ToolCard,
};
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

fn rich_state() -> AppState {
    let mut state = AppState::default();
    state.workspace = "/workspace/fcode".to_string();
    state.branch = "release/v1.0-product".to_string();
    state.model = "mock-alpha/model-fast".to_string();
    state.session = Some("019b0000-0000-7000-8000-000000000001".to_string());
    state.session_status = "idle".to_string();
    state.title = "Refactor the session store".to_string();
    state.providers = vec![
        fcode_tui::app::ProviderRow {
            id: "mock-alpha".into(),
            ready: true,
            builtin: true,
        },
        fcode_tui::app::ProviderRow {
            id: "mock-beta".into(),
            ready: true,
            builtin: true,
        },
        fcode_tui::app::ProviderRow {
            id: "mock-gamma".into(),
            ready: false,
            builtin: true,
        },
    ];
    state.messages = vec![
        Message {
            role: Role::User,
            text: "Refactor auth oturum deposunu Redis'e taşı ve testleri çalıştır.".to_string(),
            reasoning: None,
            reasoning_open: false,
            tools: Vec::new(),
            model: None,
            usage: None,
        },
        Message {
            role: Role::Assistant,
            text:
                "Plan:\n1. read the session store\n2. apply a LINE#HASH edit\n3. run cargo nextest"
                    .to_string(),
            reasoning: Some("The journal is the source of truth; preserve WAL.".to_string()),
            reasoning_open: true,
            tools: vec![ToolCard {
                call_id: "call_1".into(),
                tool: "edit_file".into(),
                target: "crates/fcode-core/src/engine.rs".into(),
                ok: Some(true),
                output: "applied 1 edit\n- old_store()\n+ new_store()".into(),
            }],
            model: Some("mock-alpha/model-fast".into()),
            usage: Some("128 in · 64 out".into()),
        },
    ];
    state.diff = vec![
        DiffLine {
            marker: '-',
            text: "old_session_store()".into(),
            old_line: Some(12),
            new_line: None,
        },
        DiffLine {
            marker: '+',
            text: "new_session_store()".into(),
            old_line: None,
            new_line: Some(12),
        },
        DiffLine {
            marker: ' ',
            text: "unchanged line".into(),
            old_line: Some(13),
            new_line: Some(13),
        },
    ];
    state.approval = Some(ApprovalCard {
        approval_id: "019b0000-0000-7000-8000-0000000000aa".into(),
        kind: "file_edit".into(),
        summary: "crates/fcode-core/src/engine.rs".into(),
        state: "pending".into(),
        arguments: json!({"path": "crates/fcode-core/src/engine.rs"}),
    });
    state.swarm = Some(SwarmState {
        run_id: "019b0000-0000-7000-8000-000000000002".into(),
        goal: "Refactor the session store".into(),
        status: "running".into(),
        plan_tasks: 3,
        critic: Some("approved · bounded plan".into()),
        agents: vec![
            AgentRow {
                id: "a1".into(),
                role: "orchestrator".into(),
                model: "fcode/swarm".into(),
                state: "running".into(),
                detail: "coordinating".into(),
                worktree: None,
                ok: None,
            },
            AgentRow {
                id: "a2".into(),
                role: "coder".into(),
                model: "mock-beta/model-review".into(),
                state: "running".into(),
                detail: "edit_file engine.rs".into(),
                worktree: Some("/tmp/wt-1".into()),
                ok: None,
            },
        ],
        files: vec!["crates/fcode-core/src/engine.rs".into()],
        conflicts: vec!["crates/fcode-core/src/engine.rs".into()],
        events: 12,
        messages: vec![fcode_tui::app::state::SwarmMessage {
            from: "orchestrator".into(),
            to: "coder".into(),
            text: "apply the anchored edit".into(),
            seq: 4,
        }],
    });
    state.status = "ready · Ctrl+P palette".to_string();
    state
}

#[test]
fn wide_snapshot_renders_transcript_swarm_diff_and_approval() {
    let area = Rect::new(0, 0, 130, 44);
    let mut buffer = Buffer::empty(area);
    rich_state().render(area, &mut buffer);
    let text = screen_text(&buffer);
    assert!(text.contains("fcode"), "wordmark missing");
    assert!(text.contains("native coding-agent harness"));
    assert!(text.contains("Conversation"));
    assert!(text.contains("Plan:"));
    assert!(text.contains("thinking"));
    assert!(text.contains("edit_file"));
    assert!(text.contains("Diff"));
    assert!(text.contains("- old_session_store()"));
    assert!(text.contains("+ new_session_store()"));
    assert!(text.contains("Approval required"));
    assert!(text.contains("file_edit · pending"));
    assert!(text.contains("Swarm"));
    assert!(text.contains("orchestrator"));
    assert!(text.contains("coder"));
    assert!(text.contains("conflict"));
    assert!(text.contains("Release") || text.contains("v1.0"));
    assert!(!text.contains("Düşünce")); // UI stays English, prompt text is Turkish
    assert!(text.contains("oturum"));
}

#[test]
fn mcp_overlay_shows_live_session_servers_and_tools() {
    let mut state = rich_state();
    state.session_mcp = Some(json!({
        "servers": [{
            "name": "files",
            "transport": "stdio",
            "trusted": true,
            "tools": ["read", "edit"],
            "namespaced_tools": ["mcp__files__read", "mcp__files__edit"]
        }],
        "tool_count": 2
    }));
    state.open_mode(Mode::Mcp);
    let area = Rect::new(0, 0, 110, 34);
    let mut buffer = Buffer::empty(area);
    state.render(area, &mut buffer);
    let text = screen_text(&buffer);
    assert!(text.contains("Live session MCP"));
    assert!(text.contains("files"));
    assert!(text.contains("stdio"));
    assert!(text.contains("trusted"));
    assert!(text.contains("mcp__files__read"));
    assert!(text.contains("mcp__files__edit"));
}

#[test]
fn start_draft_clears_live_session_mcp_state() {
    let mut state = rich_state();
    state.session_mcp = Some(json!({"servers": [{"name": "files"}], "tool_count": 1}));
    state.start_draft();
    assert!(state.session.is_none());
    assert!(state.session_mcp.is_none());
}

#[test]
fn narrow_snapshot_hides_the_swarm_panel_but_keeps_the_input() {
    let area = Rect::new(0, 0, 74, 26);
    let mut buffer = Buffer::empty(area);
    let mut state = rich_state();
    state.diff.clear();
    state.approval = None;
    state.render(area, &mut buffer);
    let text = screen_text(&buffer);
    assert!(text.contains("Conversation"));
    assert!(text.contains("Prompt"));
    assert!(text.contains("Ctrl+P") || text.contains("palette"));
    assert!(!text.contains("└ coder"));
}

#[test]
fn palette_and_model_picker_overlays_render_commands_and_routes() {
    let area = Rect::new(0, 0, 120, 40);
    let mut state = rich_state();
    state.open_mode(Mode::Palette);
    let mut buffer = Buffer::empty(area);
    state.render(area, &mut buffer);
    let text = screen_text(&buffer);
    assert!(text.contains("/swarm"));
    assert!(text.contains("/model"));
    assert!(text.contains("Commands"));

    state.models = vec![
        fcode_tui::app::ModelRow {
            route: "mock-alpha/model-fast".into(),
            capability: "chat".into(),
            ready: true,
        },
        fcode_tui::app::ModelRow {
            route: "mock-gamma/model-plan".into(),
            capability: "chat".into(),
            ready: true,
        },
    ];
    state.open_mode(Mode::ModelPicker);
    let mut buffer = Buffer::empty(area);
    state.render(area, &mut buffer);
    let text = screen_text(&buffer);
    assert!(text.contains("mock-alpha/model-fast"));
    assert!(text.contains("mock-gamma/model-plan"));
}

#[test]
fn event_reducer_builds_tool_cards_diff_and_model_switch() {
    let mut state = AppState::default();
    let events = vec![
        json!({"seq": 1, "kind": {"type": "session_started", "data": {"cwd": "/repo", "model": "mock-alpha/model-fast", "title": "t"}}}),
        json!({"seq": 2, "kind": {"type": "user_message", "data": {"text": "fix it"}}}),
        json!({"seq": 3, "kind": {"type": "tool_call_requested", "data": {"call_id": "c1", "tool": "edit_file", "arguments": {"path": "src/lib.rs"}}}}),
        json!({"seq": 4, "kind": {"type": "tool_call_completed", "data": {"call_id": "c1", "ok": true, "output": "applied\n- old\n+ new", "duration_ms": 3}}}),
        json!({"seq": 5, "kind": {"type": "assistant_message", "data": {"text": "done", "reasoning": "checked", "model": "mock-alpha/model-fast", "usage": {"input_tokens": 3, "output_tokens": 2}}}}),
        json!({"seq": 6, "kind": {"type": "model_changed", "data": {"from": "mock-alpha/model-fast", "to": "mock-gamma/model-plan"}}}),
    ];
    state.apply_session_events(&events);
    assert_eq!(state.messages.len(), 3);
    assert_eq!(state.messages[1].tools.len(), 1);
    assert_eq!(state.messages[1].tools[0].ok, Some(true));
    assert_eq!(state.diff.len(), 2);
    assert_eq!(state.model, "mock-gamma/model-plan");
    assert_eq!(state.last_seq, 6);
    assert!(state.messages[2].text.contains("model switched"));
    // A repeated same-model event (e.g. permission mode sync) must not push a
    // fake `model switched · X → X` note.
    let before = state.messages.len();
    state.apply_session_events(&[json!({
        "seq": 7,
        "kind": {"type": "model_changed", "data": {"from": "mock-gamma/model-plan", "to": "mock-gamma/model-plan"}}
    })]);
    assert_eq!(state.messages.len(), before);
}

#[test]
fn swarm_reducer_builds_agents_conflicts_and_critic_state() {
    let mut state = AppState::default();
    let view = json!({
        "id": "run-1",
        "goal": "ship it",
        "status": "failed",
        "events": [
            {"seq": 1, "kind": {"type": "agent_spawned", "data": {"agent_id": "a", "role": "coder", "model": "mock-beta/model-review"}}},
            {"seq": 2, "kind": {"type": "plan_proposed", "data": {"tasks": 2, "text": "[]"}}},
            {"seq": 3, "kind": {"type": "critic_reviewed", "data": {"approved": true, "notes": "ok"}}},
            {"seq": 4, "kind": {"type": "file_touched", "data": {"agent_id": "a", "path": "src/lib.rs"}}},
            {"seq": 5, "kind": {"type": "conflict_detected", "data": {"path": "src/lib.rs", "holder": "b", "challenger": "a"}}},
            {"seq": 6, "kind": {"type": "agent_completed", "data": {"agent_id": "a", "ok": false, "summary": "conflict"}}},
        ]
    });
    state.apply_swarm(&view);
    let swarm = state.swarm.expect("swarm");
    assert_eq!(swarm.run_id, "run-1");
    assert_eq!(swarm.plan_tasks, 2);
    assert_eq!(swarm.agents.len(), 1);
    assert_eq!(swarm.agents[0].ok, Some(false));
    assert_eq!(swarm.files, vec!["src/lib.rs"]);
    assert_eq!(swarm.conflicts, vec!["src/lib.rs"]);
    assert!(swarm.critic.expect("critic").contains("approved"));
}

#[test]
fn approval_transitions_are_visible() {
    let mut state = rich_state();
    state.approve();
    assert_eq!(state.approval.as_ref().expect("card").state, "approved");
    state.deny();
    assert_eq!(state.approval.as_ref().expect("card").state, "denied");
}

#[test]
fn switching_sessions_resets_pending_and_reselect_is_idempotent() {
    let mut state = rich_state();
    state.pending = true;
    state.local_pending = true;
    state.switch_session("another-session".to_string());
    assert!(!state.pending);
    assert!(!state.local_pending);
    assert!(state.messages.is_empty());
    state.messages.push(Message {
        role: Role::User,
        text: "keep me".to_string(),
        reasoning: None,
        reasoning_open: false,
        tools: Vec::new(),
        model: None,
        usage: None,
    });
    let before = state.messages.len();
    state.switch_session("another-session".to_string());
    assert_eq!(state.messages.len(), before, "reselect must not clear");
}

#[test]
fn idle_snapshot_clears_an_external_pending_state() {
    let mut state = AppState {
        pending: true,
        local_pending: false,
        ..AppState::default()
    };
    state.apply_summary(&serde_json::json!({
        "id": "s", "model": "m", "title": "t", "cwd": "/tmp", "status": "idle"
    }));
    assert!(!state.pending);
}

#[test]
fn workspace_confirmation_is_bound_to_the_selected_session() {
    let mut state = AppState::default();
    assert!(!state.workspace_confirmed);
    state.apply_summary(&serde_json::json!({
        "id": "s1", "model": "m", "title": "t", "cwd": "/repo/one", "status": "idle"
    }));
    assert!(state.workspace_confirmed);
    assert_eq!(state.workspace, "/repo/one");
    state.switch_session("s2".to_string());
    assert!(!state.workspace_confirmed);
    assert_eq!(state.workspace, "/repo/one");
}

#[test]
fn welcome_screen_shows_mascot_and_no_raw_markdown() {
    let area = Rect::new(0, 0, 110, 38);
    let mut buffer = Buffer::empty(area);
    let state = AppState::default();
    state.render(area, &mut buffer);
    let text = screen_text(&buffer);
    assert!(text.contains("fcode"), "wordmark missing");
    assert!(text.contains("human intent"), "tagline missing");
    assert!(
        text.contains("▀") || text.contains("█"),
        "half-block mascot art missing"
    );
    assert!(
        !text.contains("**"),
        "raw markdown leaked into the welcome screen"
    );
}

#[test]
fn assistant_markdown_is_rendered_without_markers() {
    let area = Rect::new(0, 0, 100, 34);
    let mut buffer = Buffer::empty(area);
    let state = AppState {
        messages: vec![Message {
            role: Role::Assistant,
            text: "**Summary:** use `edit_file` and then verify.\n- first item\n- second item"
                .into(),
            reasoning: None,
            reasoning_open: false,
            tools: Vec::new(),
            model: None,
            usage: None,
        }],
        ..AppState::default()
    };
    state.render(area, &mut buffer);
    let text = screen_text(&buffer);
    assert!(text.contains("Summary:"), "bold text missing");
    assert!(text.contains("edit_file"), "inline code missing");
    assert!(!text.contains("**"), "raw bold marker leaked");
    assert!(!text.contains('`'), "raw code marker leaked");
}

#[test]
fn workspace_picker_renders_directories_without_clipping() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir_all(dir.path().join("nested")).expect("nested");
    let mut state = AppState {
        workspace: dir.path().display().to_string(),
        ..AppState::default()
    };
    state.open_workspace_picker();
    let area = Rect::new(0, 0, 100, 30);
    let mut buffer = Buffer::empty(area);
    state.render(area, &mut buffer);
    let text = screen_text(&buffer);
    assert!(text.contains("Open workspace"), "picker title missing");
    assert!(text.contains("nested"), "directory entry missing");
    assert!(text.contains("open this workspace"), "open action missing");
}

#[test]
fn eighty_by_twenty_four_keeps_the_prompt_and_footer_visible() {
    let area = Rect::new(0, 0, 80, 24);
    let mut buffer = Buffer::empty(area);
    rich_state().render(area, &mut buffer);
    let text = screen_text(&buffer);
    assert!(text.contains("Prompt"), "prompt panel missing at 80x24");
    assert!(
        text.contains("Conversation"),
        "conversation panel missing at 80x24"
    );
    assert!(text.contains("chat"), "footer mode missing at 80x24");
}

#[test]
fn eighty_by_twenty_four_keeps_inline_diff_review_visible() {
    let area = Rect::new(0, 0, 80, 24);
    let mut buffer = Buffer::empty(area);
    rich_state().render(area, &mut buffer);
    let text = screen_text(&buffer);
    assert!(text.contains("Diff"), "inline diff review missing at 80x24");
    assert!(text.contains("hello old") || text.contains("old_session_store"));
}

#[test]
fn cursor_editing_is_positional_not_append_only() {
    let mut state = AppState::default();
    state.set_input("helo");
    state.cursor_left();
    state.insert_char('l');
    assert_eq!(state.input, "hello");
    assert_eq!(state.cursor, 4);
    state.cursor_home();
    state.delete_at_cursor();
    assert_eq!(state.input, "ello");
    state.insert_char('h');
    assert_eq!(state.input, "hello");
    state.cursor_end();
    state.backspace();
    assert_eq!(state.input, "hell");
}
