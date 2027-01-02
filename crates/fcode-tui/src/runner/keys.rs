// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Terminal key handling and workspace navigation.

use super::slash::{
    apply_import, apply_permission_mode, apply_theme, apply_update, dispatch_slash,
    export_selected_artifact, refresh_active_environment, refresh_update, toggle_import_selection,
};
use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_key(
    key: KeyEvent,
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
    active_session: &Arc<Mutex<Option<String>>>,
) -> Result<Option<Control>, String> {
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    if key.modifiers.contains(KeyModifiers::SHIFT) && key.code == KeyCode::BackTab {
        cycle_permission(state, runtime, client, tx);
        return Ok(None);
    }
    // Ctrl+Alt+, is the dedicated mode-picker chord. AltGr also arrives as
    // Ctrl+Alt on many international layouts, so only this exact chord is
    // claimed; every other Ctrl+Alt character falls through to normal input.
    if key.modifiers.contains(KeyModifiers::CONTROL) && alt && key.code == KeyCode::Char(',') {
        state.open_mode(Mode::ModePicker);
        return Ok(None);
    }
    // A printable AltGr character must never be mistaken for a Ctrl-only
    // shortcut, so Ctrl+Alt falls through to the mode-specific handlers.
    if key.modifiers.contains(KeyModifiers::CONTROL) && !alt {
        return Ok(match key.code {
            KeyCode::Char('p') | KeyCode::Char('k') | KeyCode::Char('/') => {
                state.set_input("");
                state.open_mode(Mode::Palette);
                None
            }
            KeyCode::Char('n') => {
                start_draft_session(state, runtime, client, tx, active_session);
                None
            }
            KeyCode::Char('b') => {
                state.swarm_open = !state.swarm_open;
                None
            }
            KeyCode::Char('g') => {
                state.expanded_tool_groups = !state.expanded_tool_groups;
                state.set_status(if state.expanded_tool_groups {
                    "tool groups expanded · Ctrl+G collapses"
                } else {
                    "tool groups collapsed · Ctrl+G expands"
                });
                None
            }
            KeyCode::Char('f') => Some(Control::ToggleViewport),
            KeyCode::Char('o') => {
                if state.diff.is_empty() {
                    state.set_status("no diff yet · edit a file to populate review");
                } else {
                    state.set_status("diff review · Ctrl+O closes");
                    state.diff_open = !state.diff_open;
                }
                None
            }
            KeyCode::Char('t') => {
                state.open_mode(Mode::SessionTree);
                None
            }
            KeyCode::Char('l') => {
                state.messages.clear();
                state.diff.clear();
                state.set_status("screen redrawn · local transcript cleared");
                None
            }
            KeyCode::Char('r') => {
                state.toggle_reasoning();
                None
            }
            KeyCode::Char('a') => {
                state.cursor_home();
                None
            }
            KeyCode::Char('e') => {
                state.cursor_end();
                None
            }
            KeyCode::Char('w') => {
                state.delete_word();
                None
            }
            KeyCode::Char('u') => {
                state.set_input("");
                None
            }
            KeyCode::Char('c') | KeyCode::Char('q') => Some(Control::Quit),
            _ => None,
        });
    }
    match state.mode {
        Mode::Chat => handle_chat_key(key, state, runtime, client, tx, active_session),
        Mode::Palette | Mode::Slash => {
            let matches = state.slash_matches();
            match key.code {
                KeyCode::Esc => {
                    state.set_input("");
                    state.close_mode();
                }
                KeyCode::Up => {
                    state.selection = state.selection.saturating_sub(1);
                }
                KeyCode::Down => {
                    state.selection = (state.selection + 1).min(matches.len().saturating_sub(1));
                }
                KeyCode::PageDown => {
                    state.selection = (state.selection + 10).min(matches.len().saturating_sub(1));
                }
                KeyCode::PageUp => {
                    state.selection = state.selection.saturating_sub(10);
                }
                KeyCode::Backspace => {
                    state.backspace();
                    state.selection = 0;
                }
                KeyCode::Left => state.cursor_left(),
                KeyCode::Right => state.cursor_right(),
                KeyCode::Home => state.cursor_home(),
                KeyCode::End => state.cursor_end(),
                KeyCode::Delete => state.delete_at_cursor(),
                KeyCode::Char(ch) => {
                    state.insert_char(ch);
                    state.selection = 0;
                }
                KeyCode::Enter => {
                    let command = matches.get(state.selection).copied();
                    if state.input.contains(' ') {
                        let line = state.input.clone();
                        state.set_input("");
                        state.close_mode();
                        return dispatch_slash(&line, state, runtime, client, tx, active_session);
                    }
                    if let Some(command) = command {
                        state.set_input(format!("{} ", command.name));
                        state.close_mode();
                        if command_takes_no_args(command.name) {
                            let line = command.name.to_string();
                            state.set_input("");
                            return dispatch_slash(
                                &line,
                                state,
                                runtime,
                                client,
                                tx,
                                active_session,
                            );
                        }
                    }
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::ModelPicker => {
            let models = state
                .models
                .iter()
                .filter(|model| model.capability == "chat")
                .collect::<Vec<_>>();
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Up => state.selection = state.selection.saturating_sub(1),
                KeyCode::Down => {
                    state.selection = (state.selection + 1).min(models.len().saturating_sub(1));
                }
                KeyCode::Enter => {
                    if let Some(model) = models.get(state.selection) {
                        let route = model.route.clone();
                        state.model = route.clone();
                        if let Some(session) = state.session.clone() {
                            let route = client::model_with_effort(&route, &state.reasoning_effort);
                            runtime.spawn(client::switch_model(
                                client.clone(),
                                session,
                                route,
                                tx.clone(),
                            ));
                        }
                    }
                    state.close_mode();
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::SessionTree => {
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Up => state.selection = state.selection.saturating_sub(1),
                KeyCode::Down => {
                    state.selection =
                        (state.selection + 1).min(state.sessions.len().saturating_sub(1));
                }
                KeyCode::Char('b') => {
                    if let Some(session) = state.session.clone() {
                        runtime.spawn(client::branch_session(client.clone(), session, tx.clone()));
                    }
                }
                KeyCode::Enter => {
                    if let Some(session) = state.sessions.get(state.selection) {
                        let id = session.id.clone();
                        state.switch_session(id.clone());
                        if let Ok(mut active) = active_session.lock() {
                            *active = Some(id);
                        }
                        state.close_mode();
                    }
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::WorkspacePicker => {
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Up => state.dir_selection = state.dir_selection.saturating_sub(1),
                KeyCode::Down => {
                    state.dir_selection =
                        (state.dir_selection + 1).min(state.dir_entries.len().saturating_sub(1));
                }
                KeyCode::Backspace => {
                    let parent = std::path::Path::new(&state.dir_path)
                        .parent()
                        .map(std::path::Path::to_path_buf);
                    if let Some(parent) = parent {
                        state.enter_directory(&parent);
                    }
                }
                KeyCode::Enter => {
                    if state.dir_selection == 0 {
                        let path = PathBuf::from(&state.dir_path);
                        enter_workspace(state, runtime, client, tx, active_session, &path)?;
                    } else if let Some(entry) = state.dir_entries.get(state.dir_selection) {
                        let path = if entry == ".." {
                            std::path::Path::new(&state.dir_path)
                                .parent()
                                .map(std::path::Path::to_path_buf)
                        } else {
                            Some(std::path::Path::new(&state.dir_path).join(entry))
                        };
                        if let Some(path) = path {
                            state.enter_directory(&path);
                        }
                    }
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::ModePicker => {
            let choices = fcode_tui::app::overlays::MODE_CHOICES;
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Up => state.selection = state.selection.saturating_sub(1),
                KeyCode::Down => {
                    state.selection = (state.selection + 1).min(choices.len().saturating_sub(1));
                }
                KeyCode::Enter => {
                    if let Some(mode) = choices.get(state.selection) {
                        apply_permission_mode(state, runtime, client, tx, mode);
                    }
                    state.close_mode();
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::RepoPicker => {
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Up => state.selection = state.selection.saturating_sub(1),
                KeyCode::Down => {
                    state.selection =
                        (state.selection + 1).min(state.discovered_repos.len().saturating_sub(1));
                }
                KeyCode::Enter => {
                    let Some(repo) = state.discovered_repos.get(state.selection).cloned() else {
                        state.close_mode();
                        return Ok(None);
                    };
                    state.selected_repo = Some(repo.path.clone());
                    for row in &mut state.discovered_repos {
                        row.active = row.path == repo.path;
                    }
                    let path = PathBuf::from(&repo.path);
                    let branch = repo.branch.clone();
                    match enter_workspace(state, runtime, client, tx, active_session, &path) {
                        Ok(()) => {}
                        Err(error) => {
                            if path.is_dir() {
                                state.workspace = repo.path.clone();
                                if !branch.is_empty() {
                                    state.branch = branch;
                                }
                                state.close_mode();
                                state.set_status(format!(
                                    "workspace selected · session pending: {error}"
                                ));
                            } else {
                                state.set_status(format!("repo switch failed: {error}"));
                            }
                        }
                    }
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::EnvPicker => {
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Up => state.selection = state.selection.saturating_sub(1),
                KeyCode::Down => {
                    state.selection =
                        (state.selection + 1).min(state.environments.len().saturating_sub(1));
                }
                KeyCode::Enter => {
                    if let Some(environment) = state.environments.get(state.selection).cloned() {
                        state.active_environment = environment.name.clone();
                        for row in &mut state.environments {
                            row.active = row.name == environment.name;
                        }
                        // Best-effort: older daemons may not expose /active.
                        refresh_active_environment(state, runtime, client);
                        state.set_status(format!("environment · {}", state.environment_badge()));
                    }
                    state.close_mode();
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::ThemePicker => {
            let choices = fcode_tui::app::overlays::THEME_CHOICES;
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Up => state.selection = state.selection.saturating_sub(1),
                KeyCode::Down => {
                    state.selection = (state.selection + 1).min(choices.len().saturating_sub(1));
                }
                KeyCode::Enter => {
                    if let Some((name, _)) = choices.get(state.selection) {
                        apply_theme(state, runtime, client, name);
                    }
                    state.close_mode();
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::Artifacts => {
            let count = state.artifacts.len();
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Up | KeyCode::Left => {
                    state.selection = state.selection.saturating_sub(1);
                }
                KeyCode::Down | KeyCode::Right => {
                    state.selection = (state.selection + 1).min(count.saturating_sub(1));
                }
                KeyCode::Char('v') => {
                    if let Some(artifact) = state.artifacts.get(state.selection) {
                        let preview = artifact
                            .detail
                            .lines()
                            .find(|line| !line.trim().is_empty())
                            .map_or_else(|| artifact.title.clone(), str::to_string);
                        let message = format!("artifact {} · {}", artifact.kind, preview);
                        state.set_status(message);
                    }
                }
                KeyCode::Char('e') | KeyCode::Enter => export_selected_artifact(state),
                _ => {}
            }
            Ok(None)
        }
        Mode::Setup => {
            const ONBOARDING_STEPS: usize = 6;
            match key.code {
                KeyCode::Esc => {
                    state.close_mode();
                    state.set_status("onboarding dismissed · /setup reopens");
                }
                KeyCode::Left => state.selection = state.selection.saturating_sub(1),
                KeyCode::Right => {
                    state.selection = (state.selection + 1).min(ONBOARDING_STEPS - 1);
                }
                KeyCode::Char('1') => state.selection = 0,
                KeyCode::Char('2') => state.selection = 1,
                KeyCode::Char('3') => state.selection = 2,
                KeyCode::Tab => {
                    let next = match state.locale {
                        fcode_tui::Locale::En => fcode_tui::Locale::Tr,
                        fcode_tui::Locale::Tr => fcode_tui::Locale::En,
                    };
                    state.set_locale(next);
                }
                KeyCode::Enter => {
                    if state.selection + 1 >= ONBOARDING_STEPS {
                        state.close_mode();
                        state.set_status("onboarding complete");
                    } else {
                        state.selection += 1;
                    }
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::Importer => {
            let count = state
                .artifacts
                .iter()
                .filter(|row| row.kind != "bug-report")
                .count();
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Up => state.selection = state.selection.saturating_sub(1),
                KeyCode::Down => {
                    state.selection = (state.selection + 1).min(count.saturating_sub(1));
                }
                KeyCode::Char(' ') => toggle_import_selection(state),
                KeyCode::Enter => apply_import(state, runtime, client, tx),
                _ => {}
            }
            Ok(None)
        }
        Mode::Telemetry => {
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Char('t') => match runtime.block_on(client.diagnostics_status()) {
                    Ok(status) => {
                        let enabled = status["telemetry_enabled"].as_bool().unwrap_or(false);
                        match runtime.block_on(client.diagnostics_set(!enabled)) {
                            Ok(_) => state.set_status(format!(
                                "telemetry · {}",
                                if enabled { "off" } else { "on" }
                            )),
                            Err(error) => {
                                state.set_status(format!("telemetry update failed: {error}"));
                            }
                        }
                        if let Ok(refreshed) = runtime.block_on(client.diagnostics_status()) {
                            state.usage_rows = telemetry_rows(&refreshed);
                        }
                    }
                    Err(error) => {
                        state.set_status(format!("telemetry status failed: {error}"));
                    }
                },
                KeyCode::Char('r') => match runtime.block_on(client.diagnostics_status()) {
                    Ok(status) => {
                        state.usage_rows = telemetry_rows(&status);
                        state.set_status("telemetry refreshed");
                    }
                    Err(error) => state.set_status(format!("telemetry refresh failed: {error}")),
                },
                KeyCode::Enter => {
                    let draft = state
                        .artifacts
                        .iter()
                        .rev()
                        .find(|row| row.kind == "bug-report")
                        .map(|row| row.detail.clone())
                        .filter(|url| !url.trim().is_empty());
                    if let Some(url) = draft {
                        state.set_status(format!("bug report draft · {url}"));
                    } else {
                        return dispatch_slash(
                            "/bug-report",
                            state,
                            runtime,
                            client,
                            tx,
                            active_session,
                        );
                    }
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::Updates => {
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Char('c') => refresh_update(state, runtime, client),
                KeyCode::Enter | KeyCode::Char('u') => {
                    apply_update(state, runtime, client, tx);
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::Mention => {
            let query = fcode_tui::app::mentions::mention_query(&state.input, state.cursor)
                .unwrap_or_default();
            let matches =
                fcode_tui::app::mentions::fuzzy_match_files(&state.mention_files, &query, 200);
            match key.code {
                KeyCode::Esc => {
                    state.mode = Mode::Chat;
                    state.selection = 0;
                }
                KeyCode::Up => state.selection = state.selection.saturating_sub(1),
                KeyCode::Down => {
                    state.selection = (state.selection + 1).min(matches.len().saturating_sub(1));
                }
                KeyCode::Backspace => {
                    state.backspace();
                    if fcode_tui::app::mentions::mention_query(&state.input, state.cursor).is_none()
                    {
                        state.mode = Mode::Chat;
                    }
                    state.selection = 0;
                }
                KeyCode::Char(ch) => {
                    state.insert_char(ch);
                    if fcode_tui::app::mentions::mention_query(&state.input, state.cursor).is_none()
                    {
                        state.mode = Mode::Chat;
                    }
                    state.selection = 0;
                }
                KeyCode::Left => state.cursor_left(),
                KeyCode::Right => state.cursor_right(),
                KeyCode::Home => state.cursor_home(),
                KeyCode::End => state.cursor_end(),
                KeyCode::Tab => {
                    if let Some(file) = matches.get(state.selection) {
                        let (input, cursor) = fcode_tui::app::mentions::apply_mention(
                            &state.input,
                            state.cursor,
                            file,
                        );
                        state.set_input(input);
                        state.cursor = cursor;
                        state.mode = Mode::Chat;
                        state.selection = 0;
                        state.set_status(format!("attached @{file}"));
                    } else {
                        state.set_status("no matching file · Esc closes");
                    }
                }
                KeyCode::Enter => {
                    if let Some(file) = matches.get(state.selection) {
                        let (input, cursor) = fcode_tui::app::mentions::apply_mention(
                            &state.input,
                            state.cursor,
                            file,
                        );
                        state.set_input(input);
                        state.cursor = cursor;
                        state.mode = Mode::Chat;
                        state.selection = 0;
                        state.set_status(format!("attached @{file}"));
                    } else {
                        state.mode = Mode::Chat;
                        state.selection = 0;
                        return handle_chat_key(key, state, runtime, client, tx, active_session);
                    }
                }
                _ => {}
            }
            Ok(None)
        }
        Mode::Panels | Mode::Notes => {
            match key.code {
                KeyCode::Esc => state.close_mode(),
                KeyCode::Up => state.scroll = state.scroll.saturating_sub(1),
                KeyCode::Down => state.scroll = state.scroll.saturating_add(1),
                KeyCode::PageUp => state.scroll = state.scroll.saturating_sub(10),
                KeyCode::PageDown => state.scroll = state.scroll.saturating_add(10),
                KeyCode::Home => state.scroll = 0,
                _ => {}
            }
            Ok(None)
        }
        Mode::Memory
        | Mode::Mcp
        | Mode::Automations
        | Mode::Providers
        | Mode::Plugins
        | Mode::Skills
        | Mode::Usage
        | Mode::SessionInfo => {
            if key.code == KeyCode::Esc {
                state.close_mode();
            }
            Ok(None)
        }
        Mode::Help => {
            match key.code {
                KeyCode::Esc => {
                    state.help_query.clear();
                    state.close_mode();
                }
                KeyCode::Backspace => {
                    state.help_query.pop();
                }
                KeyCode::Char(ch) => state.help_query.push(ch),
                KeyCode::Up => state.scroll = state.scroll.saturating_sub(1),
                KeyCode::Down => state.scroll = state.scroll.saturating_add(1),
                _ => {}
            }
            Ok(None)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_chat_key(
    key: KeyEvent,
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
    active_session: &Arc<Mutex<Option<String>>>,
) -> Result<Option<Control>, String> {
    if state.approval.is_some() {
        let decision = match key.code {
            KeyCode::Char('a') => Some("approve"),
            KeyCode::Char('s') => Some("approve_for_session"),
            KeyCode::Char('d') | KeyCode::Esc => Some("deny"),
            KeyCode::Char('i') => {
                state.approval_inspect = !state.approval_inspect;
                None
            }
            _ => None,
        };
        if let Some(decision) = decision {
            resolve_pending_approval(state, runtime, client, tx, decision);
        }
        return Ok(None);
    }
    match key.code {
        KeyCode::Esc => {
            if state.pending {
                if let Some(session) = state.session.clone() {
                    runtime.spawn(client::cancel_turn(client.clone(), session, tx.clone()));
                }
                state.pending = false;
                state.local_pending = false;
                state.set_status("cancel requested");
            } else {
                state.set_input("");
            }
        }
        KeyCode::Tab => {
            state.swarm_open = !state.swarm_open;
            if state.swarm.is_none() {
                state.set_status("swarm drawer hidden until a run starts");
            }
        }
        KeyCode::Up => {
            if state.history_index.is_some()
                || (state.input.is_empty() && !state.history.is_empty())
            {
                state.history_previous();
            } else {
                state.follow = false;
                state.scroll = state.scroll.saturating_sub(1);
            }
        }
        KeyCode::Down => {
            if state.history_index.is_some() {
                state.history_next();
            } else {
                state.scroll = state.scroll.saturating_add(1);
                state.follow = false;
            }
        }
        KeyCode::PageUp => {
            state.follow = false;
            state.scroll = state.scroll.saturating_sub(12);
        }
        KeyCode::PageDown => {
            state.scroll = state.scroll.saturating_add(12);
            state.follow = false;
        }
        KeyCode::End => state.follow = true,
        KeyCode::Backspace => {
            state.backspace();
            if !state.input.starts_with('/') {
                state.mode = Mode::Chat;
            }
        }
        KeyCode::Left => state.cursor_left(),
        KeyCode::Right => state.cursor_right(),
        KeyCode::Home => state.cursor_home(),
        KeyCode::Delete => state.delete_at_cursor(),
        KeyCode::Char(ch) => {
            state.insert_char(ch);
            if state.input == "/" {
                state.mode = Mode::Slash;
                state.selection = 0;
            } else if ch == '@' {
                let chars: Vec<char> = state.input.chars().collect();
                let cursor = state.cursor.min(chars.len());
                let boundary =
                    cursor <= 1 || chars.get(cursor - 2).is_some_and(|c| c.is_whitespace());
                if boundary {
                    open_mention_picker(state, runtime, client, tx);
                }
            }
        }
        KeyCode::Enter => {
            let line = state.input.trim().to_string();
            if line.is_empty() {
                return Ok(None);
            }
            state.set_input("");
            if line.starts_with('/') {
                return dispatch_slash(&line, state, runtime, client, tx, active_session);
            }
            state.remember_prompt(&line);
            let mention_paths =
                fcode_tui::app::mentions::parse_mention_paths(&line, &state.mention_files);
            if !mention_paths.is_empty() {
                let environment = if state.active_environment.trim().is_empty() {
                    "local".to_string()
                } else {
                    state.active_environment.clone()
                };
                let client = client.clone();
                let tx = tx.clone();
                let workspace = state.workspace.clone();
                state.set_status("resolving mentions…");
                runtime.spawn(async move {
                    let enriched = enrich_prompt_with_mentions_async(
                        &client,
                        &workspace,
                        &environment,
                        &line,
                        &mention_paths,
                    )
                    .await;
                    client::push_event(&tx, UiEvent::PromptReady { text: enriched }).await;
                });
                return Ok(None);
            }
            if state.pending {
                let position = state.queue_followup(line);
                state.set_status(format!(
                    "queued follow-up #{position} · /steer to send now · /queue clear to drop"
                ));
                return Ok(None);
            }
            let session = match ensure_live_session(state, runtime, client, active_session)? {
                Some(session) => session,
                None => return Ok(None),
            };
            state.pending = true;
            state.local_pending = true;
            state.set_status("agent is working");
            runtime.spawn(client::submit_prompt(
                client.clone(),
                session,
                line,
                tx.clone(),
            ));
        }
        _ => {}
    }
    Ok(None)
}

#[allow(clippy::too_many_arguments)]
fn resolve_pending_approval(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
    decision: &str,
) {
    let Some(card) = state.approval.clone() else {
        return;
    };
    if card.state != "pending" {
        return;
    }
    let Some(session) = state.session.clone() else {
        state.set_status("no active session for approval");
        return;
    };
    runtime.spawn(client::submit_approval(
        client.clone(),
        session,
        card.approval_id,
        decision.to_string(),
        tx.clone(),
    ));
}

fn cycle_permission(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
) {
    let modes = ["ask", "plan", "auto-edit", "swarm-auto"];
    let current = modes
        .iter()
        .position(|mode| *mode == state.permission_mode)
        .unwrap_or(2);
    let next = modes[(current + 1) % modes.len()].to_string();
    state.permission_mode = next.clone();
    if let Some(session) = state.session.clone() {
        let client = client.clone();
        let tx = tx.clone();
        runtime.spawn(async move {
            let message = match client.set_permission(&session, &next).await {
                Ok(_) => format!("permission mode · {next}"),
                Err(error) => format!("permission update failed: {error}"),
            };
            client::push_event(
                &tx,
                UiEvent::ActionDone {
                    message,
                    session: None,
                },
            )
            .await;
        });
    }
}

pub(super) fn enter_workspace(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
    active_session: &Arc<Mutex<Option<String>>>,
    path: &std::path::Path,
) -> Result<(), String> {
    let cwd = dunce::canonicalize(path).map_err(|error| format!("workspace: {error}"))?;
    if !cwd.is_dir() {
        state.set_status("workspace must be a directory");
        return Ok(());
    }
    let environment = if state.active_environment.trim().is_empty() {
        "local"
    } else {
        state.active_environment.trim()
    };
    let route = client::model_with_effort(&state.model, &state.reasoning_effort);
    let created = runtime.block_on(client.create_session_with_environment(
        &cwd.display().to_string(),
        &route,
        "",
        &state.permission_mode,
        Some(environment),
    ))?;
    let session = created["session"]["id"]
        .as_str()
        .ok_or("daemon did not return a session id")?
        .to_string();
    let notices = client::hook_notices(
        created
            .get("hooks")
            .and_then(|hooks| hooks.get("session_start")),
    );
    state.workspace = cwd.display().to_string();
    state.branch = detect_branch(&cwd);
    state.title = "new session".to_string();
    state.session_status = "loading".to_string();
    state.workspace_confirmed = true;
    state.switch_session(session.clone());
    if let Ok(mut active) = active_session.lock() {
        *active = Some(session);
    }
    for notice in &notices {
        state.push_system(notice.clone());
    }
    state.close_mode();
    let status = if notices.is_empty() {
        format!(
            "workspace opened · {}",
            fcode_protocol::normalize_display_path(&cwd.display().to_string())
        )
    } else {
        format!(
            "workspace opened · {} · {} hook notice(s)",
            fcode_protocol::normalize_display_path(&cwd.display().to_string()),
            notices.len()
        )
    };
    state.set_status(status);
    let _ = tx;
    Ok(())
}

pub(super) fn command_takes_no_args(name: &str) -> bool {
    matches!(
        name,
        "/new"
            | "/sessions"
            | "/models"
            | "/mode"
            | "/provider"
            | "/effort"
            | "/compact"
            | "/tree"
            | "/cd"
            | "/repos"
            | "/env"
            | "/remote"
            | "/undo"
            | "/permissions"
            | "/branch"
            | "/fix"
            | "/mcp"
            | "/worktree"
            | "/diff"
            | "/review"
            | "/agents"
            | "/plugins"
            | "/skills"
            | "/theme"
            | "/mascot"
            | "/cost"
            | "/status"
            | "/doctor"
            | "/export"
            | "/schedule"
            | "/automations"
            | "/usage"
            | "/setup"
            | "/import"
            | "/artifacts"
            | "/telemetry"
            | "/update"
            | "/clear"
            | "/queue"
            | "/steer"
            | "/session"
            | "/copy"
            | "/open"
            | "/brand"
            | "/help"
            | "/quit"
    )
}

fn open_mention_picker(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
) {
    state.mode = Mode::Mention;
    state.selection = 0;
    if state.mention_files.is_empty() && !state.mention_loading {
        state.mention_loading = true;
        let client = client.clone();
        let tx = tx.clone();
        let cwd = state.workspace.clone();
        let environment = if state.active_environment.trim().is_empty() {
            "local".to_string()
        } else {
            state.active_environment.clone()
        };
        runtime.spawn(async move {
            let _ = client.authorize_workspace(&cwd, &environment).await;
            let files = match client.files(&cwd, &environment).await {
                Ok(value) => value["files"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry.as_str().map(str::to_string))
                    .collect::<Vec<_>>(),
                Err(_) => Vec::new(),
            };
            // The bounded channel can be transiently full during heavy
            // streaming; retry for a few seconds so a dropped Files event can
            // never latch the picker on "loading files…".
            let mut pending = UiEvent::Files(files);
            for _ in 0..750 {
                match tx.try_send(pending) {
                    Ok(()) => break,
                    Err(std::sync::mpsc::TrySendError::Full(returned)) => {
                        pending = returned;
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                    Err(std::sync::mpsc::TrySendError::Disconnected(_)) => break,
                }
            }
        });
    }
}

async fn enrich_prompt_with_mentions_async(
    client: &DaemonClient,
    workspace: &str,
    environment: &str,
    line: &str,
    paths: &[String],
) -> String {
    let mut blocks = Vec::new();
    let mut budget = 48 * 1024usize;
    for path in paths.iter().take(8) {
        if budget == 0 {
            break;
        }
        match client.file_content(workspace, environment, path).await {
            Ok(value) => {
                let content = value["content"].as_str().unwrap_or("");
                let limit = budget.min(16_000);
                let slice: String = content.chars().take(limit).collect();
                budget = budget.saturating_sub(slice.chars().count());
                blocks.push(format!("<file path=\"{path}\">\n{slice}\n</file>"));
            }
            Err(_) => blocks.push(format!("- {path}")),
        }
    }
    format!(
        "{line}\n\nReferenced files (attached context):\n{}",
        blocks.join("\n")
    )
}

fn telemetry_rows(value: &Value) -> Vec<String> {
    fn on_off(enabled: bool) -> &'static str {
        if enabled { "on" } else { "off" }
    }
    vec![
        format!(
            "diagnostics: {}",
            on_off(value["diagnostics_enabled"].as_bool().unwrap_or(false))
        ),
        format!(
            "telemetry: {}",
            on_off(value["telemetry_enabled"].as_bool().unwrap_or(false))
        ),
        format!(
            "egress allowed: {}",
            on_off(value["egress_allowed"].as_bool().unwrap_or(false))
        ),
        format!(
            "posthog configured: {}",
            on_off(value["posthog_configured"].as_bool().unwrap_or(false))
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (
        tokio::runtime::Runtime,
        DaemonClient,
        mpsc::SyncSender<UiEvent>,
        Arc<Mutex<Option<String>>>,
    ) {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let client = DaemonClient::new("http://127.0.0.1:1").expect("client");
        let (tx, _rx) = mpsc::sync_channel(8);
        let active = Arc::new(Mutex::new(None));
        (runtime, client, tx, active)
    }

    #[test]
    fn ctrl_alt_comma_opens_mode_picker_without_swallowing_altgr_text() {
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState::default();
        handle_key(
            KeyEvent::new(
                KeyCode::Char(','),
                KeyModifiers::CONTROL | KeyModifiers::ALT,
            ),
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("key");
        assert_eq!(state.mode, Mode::ModePicker);
        state.close_mode();
        handle_key(
            KeyEvent::new(
                KeyCode::Char('@'),
                KeyModifiers::CONTROL | KeyModifiers::ALT,
            ),
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("key");
        assert_eq!(state.mode, Mode::Mention);
        assert_eq!(state.input, "@");
        handle_key(
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("esc");
        assert_eq!(state.mode, Mode::Chat);
        assert_eq!(state.input, "@");
    }

    #[test]
    fn mode_picker_enter_applies_the_selected_permission_mode() {
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState::default();
        state.open_mode(Mode::ModePicker);
        for _ in 0..2 {
            handle_key(
                KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
                &mut state,
                &runtime,
                &client,
                &tx,
                &active,
            )
            .expect("down");
        }
        assert_eq!(state.selection, 2);
        handle_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("enter");
        assert_eq!(state.permission_mode, "auto-edit");
        assert_eq!(state.mode, Mode::Chat);
    }

    #[test]
    fn theme_picker_enter_applies_the_selected_theme_and_closes() {
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState::default();
        state.open_mode(Mode::ThemePicker);
        for _ in 0..2 {
            handle_key(
                KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
                &mut state,
                &runtime,
                &client,
                &tx,
                &active,
            )
            .expect("down");
        }
        handle_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("enter");
        assert_eq!(state.theme.theme_name, "tokyo-night");
        assert_eq!(state.mode, Mode::Chat);
    }

    #[test]
    fn importer_space_toggles_the_selected_source() {
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState {
            artifacts: vec![fcode_tui::app::ArtifactRow {
                id: "import:claude".into(),
                kind: "skip".into(),
                title: "claude".into(),
                detail: String::new(),
            }],
            ..Default::default()
        };
        state.open_mode(Mode::Importer);
        handle_key(
            KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("space");
        assert_eq!(state.artifacts[0].kind, "claude");
        handle_key(
            KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("space");
        assert_eq!(state.artifacts[0].kind, "skip");
    }

    #[test]
    fn artifacts_enter_exports_the_selected_artifact() {
        let (runtime, client, tx, active) = fixture();
        let dir = tempfile::tempdir().expect("tempdir");
        let mut state = AppState {
            workspace: dir.path().display().to_string(),
            ..AppState::default()
        };
        state.artifacts = vec![fcode_tui::app::ArtifactRow {
            id: "code-1-1".into(),
            kind: "rust".into(),
            title: "code block · rust".into(),
            detail: "fn main() {}\n".into(),
        }];
        state.open_mode(Mode::Artifacts);
        handle_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("enter");
        let exported = dir.path().join("fcode-artifact-code-1-1.rs");
        assert!(exported.is_file(), "artifact should be exported");
        assert!(state.status.contains("artifact exported"));
    }

    #[test]
    fn setup_tab_toggles_locale_and_escape_dismisses() {
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState::default();
        state.open_mode(Mode::Setup);
        handle_key(
            KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("tab");
        assert_eq!(state.locale, fcode_tui::Locale::Tr);
        handle_key(
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("esc");
        assert_eq!(state.mode, Mode::Chat);
        assert!(state.status.contains("onboarding dismissed"));
    }

    #[test]
    fn command_takes_no_args_covers_v14_overlays() {
        for command in [
            "/mode",
            "/repos",
            "/env",
            "/remote",
            "/artifacts",
            "/setup",
            "/import",
            "/telemetry",
            "/update",
            "/automations",
            "/usage",
        ] {
            assert!(
                command_takes_no_args(command),
                "{command} should execute without arguments"
            );
        }
    }
}
