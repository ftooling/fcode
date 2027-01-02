// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Interactive slash-command handlers.

use serde_json::json;

use super::keys::enter_workspace;
use super::*;

pub(super) fn dispatch_slash(
    line: &str,
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
    active_session: &Arc<Mutex<Option<String>>>,
) -> Result<Option<Control>, String> {
    let (command, rest) = line.split_once(' ').unwrap_or((line, ""));
    let rest = rest.trim();
    match command {
        "/quit" => return Ok(Some(Control::Quit)),
        "/help" => state.open_mode(Mode::Help),
        "/new" => {
            start_draft_session(state, runtime, client, tx, active_session);
        }
        "/sessions" => state.open_mode(Mode::SessionTree),
        "/attach" => {
            if rest.is_empty() {
                state.set_status(state.t().attach_usage);
            } else {
                let target = rest.to_string();
                let check = runtime.block_on(client.snapshot(&target));
                match check {
                    Ok(_) => {
                        state.switch_session(target.clone());
                        if let Ok(mut active) = active_session.lock() {
                            *active = Some(target.clone());
                        }
                        state.set_status(state.t().attach_done.replace("{session}", &target));
                    }
                    Err(error) => {
                        state.set_status(state.t().attach_failed.replace("{error}", &error));
                    }
                }
            }
        }
        "/handoff" => {
            if let Some(session) = state.session.clone() {
                let title = (!rest.is_empty()).then_some(rest);
                match runtime.block_on(client.handoff_session(&session, title)) {
                    Ok(resp) => {
                        if let Some(child_id) = resp["session"]["id"].as_str() {
                            let child = child_id.to_string();
                            state.switch_session(child.clone());
                            if let Ok(mut active) = active_session.lock() {
                                *active = Some(child.clone());
                            }
                            state.set_status(format!(
                                "handoff created · {child} (parent journal kept)"
                            ));
                        } else {
                            state.set_status("handoff failed: daemon returned no child session id");
                        }
                    }
                    Err(error) => {
                        state.set_status(format!("handoff failed: {error}"));
                    }
                }
            } else {
                state.set_status("handoff requires an active session");
            }
        }
        "/models" => state.open_mode(Mode::ModelPicker),
        "/mode" => {
            if rest.is_empty() {
                state.open_mode(Mode::ModePicker);
            } else {
                apply_permission_mode(state, runtime, client, tx, rest);
            }
        }
        "/provider" => {
            let rows = state
                .providers
                .iter()
                .map(|row| format!("{} {}", if row.ready { "●" } else { "○" }, row.id))
                .collect::<Vec<_>>()
                .join(" · ");
            state.set_status(format!(
                "providers · {}",
                if rows.is_empty() { "none" } else { &rows }
            ));
        }
        "/effort" => {
            let efforts = ["low", "medium", "high", "max", "ultra"];
            let current = efforts
                .iter()
                .position(|effort| *effort == state.reasoning_effort)
                .unwrap_or(2);
            let next = if efforts.contains(&rest) {
                rest.to_string()
            } else {
                efforts[(current + 1) % efforts.len()].to_string()
            };
            state.reasoning_effort = next.clone();
            if let Some(session) = state.session.clone() {
                let route = client::model_with_effort(&state.model, &state.reasoning_effort);
                runtime.spawn(client::switch_model(
                    client.clone(),
                    session,
                    route,
                    tx.clone(),
                ));
            }
            state.set_status(format!("reasoning effort · {next}"));
        }
        "/compact" => {
            let dropped = state.messages.len().saturating_sub(12);
            let retained = state.messages.len().min(12);
            if let Some(session) = state.session.clone() {
                let generation = state.selection_generation;
                let body = json!({
                    "dropped_messages": dropped,
                    "retained_messages": retained,
                    "reason": "manual",
                });
                let client = client.clone();
                let tx = tx.clone();
                runtime.spawn(async move {
                    let result = client.compact_session(&session, body).await.map(|response| {
                        response["visible_messages"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|value| value.as_str().map(str::to_string))
                            .collect::<Vec<_>>()
                    });
                    let _ = client::push_event(
                        &tx,
                        UiEvent::CompactDone {
                            session,
                            generation,
                            dropped,
                            retained,
                            result,
                        },
                    )
                    .await;
                });
                state.set_status("compacting transcript...");
            } else {
                if state.messages.len() > retained {
                    let tail = state.messages.split_off(state.messages.len() - retained);
                    state.messages.clear();
                    state.push_system(format!(
                        "compacted {dropped} local message(s); journal retained"
                    ));
                    state.messages.extend(tail);
                }
                state.set_status("local transcript compacted");
            }
        }
        "/model" => {
            if rest.is_empty() {
                state.open_mode(Mode::ModelPicker);
            } else if let Some(session) = state.session.clone() {
                let route = client::model_with_effort(rest, &state.reasoning_effort);
                runtime.spawn(client::switch_model(
                    client.clone(),
                    session,
                    route,
                    tx.clone(),
                ));
            }
        }
        "/tree" => state.open_mode(Mode::SessionTree),
        "/cd" => {
            if rest.is_empty() {
                state.open_workspace_picker();
            } else if !select_remote_workspace(state, runtime, client, rest)? {
                state.remote_cd = false;
                let path = PathBuf::from(rest);
                enter_workspace(state, runtime, client, tx, active_session, &path)?;
            }
        }
        "/repos" => match runtime.block_on(client.git_repos(&state.workspace)) {
            Ok(value) => {
                let workspace = state.workspace.clone();
                state.discovered_repos = value["repos"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|repo| {
                        let path = repo["path"].as_str().unwrap_or("").to_string();
                        let branch = repo["branch"].as_str().unwrap_or("").to_string();
                        let active =
                            repo["is_root"].as_bool().unwrap_or(false) || path == workspace;
                        fcode_tui::app::RepoRow {
                            path,
                            branch,
                            active,
                        }
                    })
                    .collect();
                if state.selected_repo.is_none() {
                    state.selected_repo = state
                        .discovered_repos
                        .iter()
                        .find(|repo| repo.active)
                        .map(|repo| repo.path.clone());
                }
                state.open_mode(Mode::RepoPicker);
                state.set_status(format!(
                    "repositories · {} discovered · Enter switches · Esc closes",
                    state.discovered_repos.len()
                ));
            }
            Err(error) => state.set_status(format!("repos error: {error}")),
        },
        "/remote" => open_environment_picker(state, runtime, client),
        "/env" => {
            if rest.is_empty() {
                open_environment_picker(state, runtime, client);
            } else {
                switch_environment(state, runtime, client, rest);
            }
        }
        "/undo" => {
            if let Some(session) = state.session.clone() {
                state.diff.clear();
                runtime.spawn(client::undo_session(client.clone(), session, tx.clone()));
            } else {
                state.set_status("no active session");
            }
        }
        "/permissions" => {
            if rest.is_empty() {
                let modes = fcode_tui::app::overlays::MODE_CHOICES;
                let current = modes
                    .iter()
                    .position(|mode| *mode == state.permission_mode)
                    .unwrap_or(2);
                let next = modes[(current + 1) % modes.len()].to_string();
                apply_permission_mode(state, runtime, client, tx, &next);
            } else {
                apply_permission_mode(state, runtime, client, tx, rest);
            }
        }
        "/worktree" => state.set_status("worktrees · run `fcode tree` in a terminal"),
        "/diff" => {
            if state.diff.is_empty() {
                state.set_status("no diff yet · edit a file to populate review");
            } else {
                state.diff_open = !state.diff_open;
                state.set_status(if state.diff_open {
                    "diff review open"
                } else {
                    "diff review closed"
                });
            }
        }
        "/continue" => {
            submit_text(
                state,
                runtime,
                client,
                tx,
                active_session,
                "Continue from where you paused. Re-check the current state and continue the task without repeating completed work.".to_string(),
            );
        }
        "/review" => {
            submit_text(
                state,
                runtime,
                client,
                tx,
                active_session,
                "Review the current diff for correctness, security, and missing tests. Report findings with file references; do not modify files.".to_string(),
            );
        }
        "/agents" => {
            if state.swarm.is_some() {
                state.swarm_open = true;
                state.set_status("swarm drawer open · inter-agent messages live");
            } else {
                state.set_status("no swarm run in this workspace");
            }
        }
        "/note" => {
            if rest.is_empty() {
                state.set_status("usage: /note <title> [:: body]");
            } else if state.session.is_none() {
                state.set_status("no active session · send a prompt first");
            } else {
                let (title, body) = rest
                    .split_once("::")
                    .map(|(title, body)| (title.trim().to_string(), body.trim().to_string()))
                    .unwrap_or_else(|| (rest.to_string(), String::new()));
                if let Some(session) = state.session.clone() {
                    let client = client.clone();
                    let tx = tx.clone();
                    runtime.spawn(async move {
                        match client.add_session_note(&session, &title, &body).await {
                            Ok(saved) => {
                                let note_title = saved["note"]["title"]
                                    .as_str()
                                    .unwrap_or(&title)
                                    .to_string();
                                let _ = tx.send(UiEvent::ActionDone {
                                    message: format!("saved note · {note_title}"),
                                    session: None,
                                });
                                if let Ok(notes) = client.session_notes(&session).await {
                                    let _ = tx.send(UiEvent::Notes(notes));
                                }
                            }
                            Err(error) => {
                                let _ = tx.send(UiEvent::Error(format!("note failed: {error}")));
                            }
                        }
                    });
                }
            }
        }
        "/notes" => {
            if let Some(session) = state.session.clone() {
                state.set_status("loading session notes...");
                let client = client.clone();
                let tx = tx.clone();
                runtime.spawn(async move {
                    match client.session_notes(&session).await {
                        Ok(value) => {
                            let _ = tx.send(UiEvent::Notes(value));
                        }
                        Err(error) => {
                            let _ = tx.send(UiEvent::Error(format!("notes failed: {error}")));
                        }
                    }
                });
            } else {
                state.set_status("no active session · load a session first");
            }
        }
        "/panels" => {
            state.set_status("loading vertical panels...");
            let client = client.clone();
            let tx = tx.clone();
            let session = state.session.clone();
            let cwd = state.workspace.clone();
            let packs = state.vertical_packs.clone();
            let active_vertical = state.active_vertical_id.clone();
            let display_vertical = active_vertical.clone();
            let scope = SelectionScope::new(state.session.clone(), state.selection_generation);
            runtime.spawn(async move {
                let rows = match active_vertical {
                    Some(vertical_id) => {
                        let Some(pack) = packs
                            .iter()
                            .find(|pack| pack["id"].as_str() == Some(vertical_id.as_str()))
                        else {
                            let _ = tx.send(UiEvent::Panels {
                                rows: vec![format!("vertical `{vertical_id}` is not loaded")],
                                scope,
                                vertical: Some(vertical_id),
                            });
                            return;
                        };
                        let mut rows = Vec::new();
                        for panel in pack["panels"].as_array().into_iter().flatten() {
                            let panel_id = panel["id"].as_str().unwrap_or("");
                            let title = panel["title"].as_str().unwrap_or(panel_id);
                            let kind = panel["kind"].as_str().unwrap_or("");
                            match client
                                .panel_data(
                                    &vertical_id,
                                    panel_id,
                                    session.as_deref(),
                                    &cwd,
                                )
                                .await
                            {
                                Ok(value) => {
                                    rows.push(format!("◆ {title} [{kind}]"));
                                    rows.extend(format_panel_rows(
                                        panel_id,
                                        kind,
                                        &value["data"],
                                    ));
                                    rows.push(String::new());
                                }
                                Err(error) => {
                                    rows.push(format!("◆ {title} [{kind}] · error: {error}"));
                                }
                            }
                        }
                        if rows.is_empty() {
                            rows.push("active vertical declares no panels".to_string());
                        }
                        match client.pack_settings(&vertical_id).await {
                            Ok(value) => {
                                let settings_rows = match fcode_tui::app::extensions::parse_pack_settings_payload(&value) {
                                    Ok(settings) => {
                                        let formatted = fcode_tui::app::extensions::format_pack_settings_rows(&settings);
                                        if formatted.is_empty() {
                                            vec!["  no pack settings declared".to_string()]
                                        } else {
                                            formatted
                                        }
                                    }
                                    Err(error) => {
                                        vec![format!("  invalid settings payload: {error}")]
                                    }
                                };
                                let _ = tx.send(UiEvent::PackSettings {
                                    scope: scope.clone(),
                                    vertical: vertical_id.clone(),
                                    value,
                                });
                                rows.push("◆ Settings".to_string());
                                rows.extend(settings_rows);
                            }
                            Err(error) => {
                                rows.push(format!("◆ Settings · error: {error}"));
                            }
                        }
                        rows
                    }
                    None => {
                        let mut rows = Vec::new();
                        for pack in &packs {
                            let display = pack["display_name"].as_str().unwrap_or("");
                            let id = pack["id"].as_str().unwrap_or("");
                            let accent = pack["accent_hex"].as_str().unwrap_or("");
                            rows.push(format!("◆ {display} ({id}) {accent}"));
                            for mode in pack["modes"].as_array().into_iter().flatten() {
                                rows.push(format!(
                                    "  {}  {}  {}",
                                    mode["slash_command"].as_str().unwrap_or(""),
                                    mode["label"].as_str().unwrap_or(""),
                                    mode["description"].as_str().unwrap_or(""),
                                ));
                            }
                            for panel in pack["panels"].as_array().into_iter().flatten() {
                                rows.push(format!(
                                    "  panel  {}  [{} · {}]",
                                    panel["title"].as_str().unwrap_or(""),
                                    panel["slot"].as_str().unwrap_or(""),
                                    panel["kind"].as_str().unwrap_or(""),
                                ));
                            }
                        }
                        if rows.is_empty() {
                            rows.push("no vertical packs installed".to_string());
                        }
                        rows
                    }
                };
                let _ = tx.send(UiEvent::Panels {
                    rows,
                    scope,
                    vertical: display_vertical,
                });
            });
        }
        "/vertical" => {
            let selection = rest.trim();
            if selection.is_empty() {
                state.panels_rows = state
                    .vertical_packs
                    .iter()
                    .map(|pack| {
                        format!(
                            "{}  ({})  modes: {}",
                            pack["display_name"].as_str().unwrap_or(""),
                            pack["id"].as_str().unwrap_or(""),
                            pack["modes"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|mode| mode["slash_command"].as_str())
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                    })
                    .collect();
                if state.panels_rows.is_empty() {
                    state.panels_rows = vec!["no vertical packs installed".to_string()];
                }
                state.open_mode(Mode::Panels);
            } else {
                match ensure_live_session(state, runtime, client, active_session) {
                    Ok(Some(session)) => {
                        let body = if matches!(
                            selection.to_ascii_lowercase().as_str(),
                            "clear" | "off" | "none"
                        ) {
                            json!({"clear": true})
                        } else if selection.starts_with('/') {
                            json!({"slash_command": selection})
                        } else {
                            json!({"vertical": selection})
                        };
                        let client = client.clone();
                        let tx = tx.clone();
                        let scope =
                            SelectionScope::new(state.session.clone(), state.selection_generation);
                        runtime.spawn(async move {
                            match client.set_session_vertical(&session, body).await {
                                Ok(value) => {
                                    let label = value["vertical"]["display_name"]
                                        .as_str()
                                        .unwrap_or("cleared")
                                        .to_string();
                                    let _ = tx.send(UiEvent::SessionVertical { scope, value });
                                    let _ = tx.send(UiEvent::ActionDone {
                                        message: format!("vertical · {label}"),
                                        session: None,
                                    });
                                }
                                Err(error) => {
                                    let _ = tx.send(UiEvent::Error(format!(
                                        "vertical failed: {error}"
                                    )));
                                }
                            }
                        });
                    }
                    Ok(None) => state.set_status("no active session for vertical activation"),
                    Err(error) => state.set_status(format!("vertical failed: {error}")),
                }
            }
        }
        "/setting" => {
            match state.active_vertical_id.clone() {
                None => state.set_status("no active vertical · activate a pack with /vertical <id>"),
                Some(vertical_id) if rest.is_empty() => {
                    let client = client.clone();
                    let tx = tx.clone();
                    let scope =
                        SelectionScope::new(state.session.clone(), state.selection_generation);
                    runtime.spawn(async move {
                        match client.pack_settings(&vertical_id).await {
                            Ok(value) => {
                                let mut rows = vec!["◆ Settings".to_string()];
                                match fcode_tui::app::extensions::parse_pack_settings_payload(&value)
                                {
                                    Ok(settings) => {
                                        let formatted = fcode_tui::app::extensions::format_pack_settings_rows(&settings);
                                        if formatted.is_empty() {
                                            rows.push("  no pack settings declared".to_string());
                                        } else {
                                            rows.extend(formatted);
                                        }
                                    }
                                    Err(error) => {
                                        rows.push(format!("  invalid settings payload: {error}"));
                                    }
                                }
                                let _ = tx.send(UiEvent::PackSettings {
                                    scope: scope.clone(),
                                    vertical: vertical_id.clone(),
                                    value,
                                });
                                let _ = tx.send(UiEvent::Panels {
                                    rows,
                                    scope,
                                    vertical: Some(vertical_id),
                                });
                            }
                            Err(error) => {
                                let _ = tx.send(UiEvent::Error(format!(
                                    "settings failed: {error}"
                                )));
                            }
                        }
                    });
                }
                Some(vertical_id) => {
                    match fcode_tui::app::extensions::parse_setting_arguments(rest) {
                        Ok(values) => {
                            let client = client.clone();
                            let tx = tx.clone();
                            let scope = SelectionScope::new(
                                state.session.clone(),
                                state.selection_generation,
                            );
                            runtime.spawn(async move {
                                match client.patch_pack_settings(&vertical_id, values).await {
                                    Ok(value) => {
                                        let _ = tx.send(UiEvent::PackSettings {
                                            scope,
                                            vertical: vertical_id.clone(),
                                            value,
                                        });
                                        let _ = tx.send(UiEvent::ActionDone {
                                            message: format!("settings saved · {vertical_id}"),
                                            session: None,
                                        });
                                    }
                                    Err(error) => {
                                        let _ = tx.send(UiEvent::Error(format!(
                                            "settings failed: {error}"
                                        )));
                                    }
                                }
                            });
                        }
                        Err(error) => state.set_status(error),
                    }
                }
            }
        }
        "/action" => {
            match state.active_vertical_id.clone() {
                None => state.set_status("no active vertical · activate a pack with /vertical <id>"),
                Some(vertical_id) => {
                    match fcode_tui::app::extensions::parse_guided_action_request(rest) {
                        Err(error) => state.set_status(error),
                        Ok(request) => {
                            if let Some(slash_command) =
                                find_panel_action_mode_command(state, &vertical_id, &request)
                            {
                                match ensure_live_session(
                                    state,
                                    runtime,
                                    client,
                                    active_session,
                                ) {
                                    Ok(Some(session)) => {
                                        let client = client.clone();
                                        let tx = tx.clone();
                                        let scope = SelectionScope::new(
                                            state.session.clone(),
                                            state.selection_generation,
                                        );
                                        let body = json!({"slash_command": slash_command});
                                        runtime.spawn(async move {
                                            match client.set_session_vertical(&session, body).await
                                            {
                                                Ok(value) => {
                                                    let label = value["mode"]["label"]
                                                        .as_str()
                                                        .or_else(|| {
                                                            value["vertical"]["display_name"]
                                                                .as_str()
                                                        })
                                                        .unwrap_or("mode active")
                                                        .to_string();
                                                    let _ = tx.send(UiEvent::SessionVertical {
                                                        scope,
                                                        value,
                                                    });
                                                    let _ = tx.send(UiEvent::ActionDone {
                                                        message: format!(
                                                            "vertical mode · {label}"
                                                        ),
                                                        session: None,
                                                    });
                                                }
                                                Err(error) => {
                                                    let _ = tx.send(UiEvent::Error(format!(
                                                        "mode failed: {error}"
                                                    )));
                                                }
                                            }
                                        });
                                    }
                                    Ok(None) => {
                                        state.set_status("no active session for vertical mode")
                                    }
                                    Err(error) => state.set_status(format!("mode failed: {error}")),
                                }
                                return Ok(None);
                            }
                            let plugin = state
                                .vertical_packs
                                .iter()
                                .find(|pack| pack["id"].as_str() == Some(vertical_id.as_str()))
                                .and_then(|pack| pack["plugin"].as_str())
                                .map(str::to_string);
                            let Some(plugin) = plugin else {
                                state.set_status(format!(
                                    "vertical `{vertical_id}` is not loaded"
                                ));
                                return Ok(None);
                            };
                            let action_id = request.action_id;
                            let panel_hint = request.panel.clone();
                            let mut body = json!({
                                "action": action_id,
                                "fields": request.fields,
                                "vertical": vertical_id,
                                "cwd": state.workspace.clone(),
                            });
                            if let Some(panel) = request.panel {
                                body["panel"] = json!(panel);
                            }
                            let client = client.clone();
                            let tx = tx.clone();
                            runtime.spawn(async move {
                                match client.execute_guided_action(&plugin, body).await {
                                    Ok(value) => {
                                        let output = value["output"]
                                            .as_str()
                                            .unwrap_or("")
                                            .replace('\n', " ");
                                        let preview: String = output.trim().chars().take(80).collect();
                                        let shown = panel_hint
                                            .map(|panel| format!("{panel}/{action_id}"))
                                            .unwrap_or_else(|| action_id.clone());
                                        let message = if preview.is_empty() {
                                            format!("action `{shown}` ok")
                                        } else {
                                            format!("action `{shown}` ok · {preview}")
                                        };
                                        let _ = tx.send(UiEvent::ActionDone {
                                            message,
                                            session: None,
                                        });
                                    }
                                    Err(error) => {
                                        let _ = tx.send(UiEvent::Error(format!(
                                            "action failed: {error}"
                                        )));
                                    }
                                }
                            });
                        }
                    }
                }
            }
        }
        "/plugins" => {
            let client = client.clone();
            let tx = tx.clone();
            runtime.spawn(async move {
                let rows = match client.plugins_overview().await {
                    Ok(value) => value["snapshot"]["plugins"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|p| {
                            let name = p["name"].as_str().unwrap_or("");
                            let ver = p["version"].as_str().unwrap_or("");
                            let scope = p["scope"].as_str().unwrap_or("");
                            let enabled = if p["enabled"].as_bool().unwrap_or(false) {
                                "on"
                            } else {
                                "off"
                            };
                            let state_str = p["lifecycle"]["state"].as_str().unwrap_or("?");
                            format!("{name}  v{ver}  [{scope}]  {enabled}  ({state_str})")
                        })
                        .collect::<Vec<_>>(),
                    Err(error) => vec![format!("plugins error: {error}")],
                };
                let _ = tx.send(UiEvent::Plugins(rows));
            });
        }
        "/disconnect" => {
            let id = rest.split_whitespace().next().unwrap_or("");
            if id.is_empty() {
                state.set_status("usage: /disconnect <provider-id>");
            } else {
                match runtime.block_on(client.delete_provider(id)) {
                    Ok(_) => {
                        state.set_status(format!("disconnected provider `{id}`"));
                        if let Ok(value) = runtime.block_on(client.providers_manage()) {
                            let _ = tx.send(UiEvent::ProvidersManage(
                                value["providers"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .map(|p| {
                                        let id = p["id"].as_str().unwrap_or("");
                                        let ready = if p["ready"].as_bool().unwrap_or(false) {
                                            "●"
                                        } else {
                                            "○"
                                        };
                                        let wire = p["wire"].as_str().unwrap_or("openai_chat");
                                        let keys =
                                            p["keys"].as_array().map(|a| a.len()).unwrap_or(0);
                                        format!("{ready} {id:<14} {wire:<18} keys:{keys}")
                                    })
                                    .collect(),
                            ));
                        }
                    }
                    Err(error) => state.set_status(format!("disconnect failed: {error}")),
                }
            }
        }
        "/providers" => {
            let client = client.clone();
            let tx = tx.clone();
            runtime.spawn(async move {
                let rows = match client.providers_manage().await {
                    Ok(value) => value["providers"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|p| {
                            let id = p["id"].as_str().unwrap_or("");
                            let ready = if p["ready"].as_bool().unwrap_or(false) {
                                "●"
                            } else {
                                "○"
                            };
                            let wire = p["wire"].as_str().unwrap_or("openai_chat");
                            let keys = p["keys"].as_array().map(|a| a.len()).unwrap_or(0);
                            format!("{ready} {id:<14} {wire:<18} keys:{keys}")
                        })
                        .collect::<Vec<_>>(),
                    Err(error) => vec![format!("providers error: {error}")],
                };
                let _ = tx.send(UiEvent::ProvidersManage(rows));
            });
        }
        "/connect" => match parse_connect_args(rest) {
            Err(error) => state.set_status(format!(
                "connect: {error} · usage: /connect <id> [--key <api-key>] [--key-env <ENV>] [--base-url <url>] [--wire <wire>] [--models a,b] | /connect <id> --method device_code|browser (requires explicit OAuth config via API) | /connect <id> --flow <id> --code <code>"
            )),
            Ok(args) => {
                if let Some(id) = args.id.clone() {
                    let method = args.method.as_deref().unwrap_or("api_key").to_ascii_lowercase();
                    if let (Some(flow_id), Some(code)) = (args.flow_id.clone(), args.code.clone()) {
                        let body = json!({
                            "flow_id": flow_id,
                            "code": code,
                            "code_verifier": args.code_verifier.clone(),
                        });
                        match runtime.block_on(client.connect_complete(body)) {
                            Ok(res) => {
                                let ok = res["test"]["ok"].as_bool().unwrap_or(false);
                                state.push_system(format!(
                                    "connect `{id}` · browser sign-in {} · {}",
                                    if ok { "verified" } else { "saved (test failed)" },
                                    res["test"]["error"].as_str().unwrap_or("ok")
                                ));
                                state.set_status(format!("provider `{id}` {}", if ok { "connected" } else { "saved" }));
                            }
                            Err(error) => {
                                state.push_system(format!("connect failed: {error}"));
                                state.set_status("connect failed");
                            }
                        }
                    } else if matches!(
                        fcode_provider::connect::ConnectMethod::parse(&method),
                        Some(fcode_provider::connect::ConnectMethod::DeviceCode)
                    ) {
                        let start = json!({
                            "id": id,
                            "method": "device_code",
                            "base_url": args.base_url.clone(),
                            "wire": args.wire.clone(),
                        });
                        match runtime.block_on(client.connect_start(start)) {
                            Ok(started) => {
                                let flow_id = started["flow_id"].as_str().unwrap_or_default().to_string();
                                let user_code = started["user_code"].as_str().unwrap_or("").to_string();
                                let uri = started["verification_uri_complete"]
                                    .as_str()
                                    .or_else(|| started["verification_uri"].as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let interval = started["interval"].as_u64().unwrap_or(5).max(1);
                                let expires_in = started["expires_in"].as_u64().unwrap_or(600).max(30);
                                state.push_system(format!(
                                    "connect `{id}` · device code sign-in\n  code: {user_code}\n  verify: {uri}\n  flow: {flow_id}\nComplete verification in any browser (works over SSH), then wait; fcode is polling."
                                ));
                                state.set_status(format!("device sign-in pending · code {user_code}"));
                                let poll_client = client.clone();
                                let poll_id = id.clone();
                                let poll_flow = flow_id.clone();
                                let poll_tx = tx.clone();
                                runtime.spawn(async move {
                                    let mut wait = interval;
                                    let deadline = std::time::Instant::now()
                                        + std::time::Duration::from_secs(expires_in);
                                    let outcome = loop {
                                        if std::time::Instant::now() >= deadline {
                                            break Err("device code flow expired before authorization completed".to_string());
                                        }
                                        let sleep_for = std::time::Duration::from_secs(wait)
                                            .min(deadline.saturating_duration_since(std::time::Instant::now()));
                                        if sleep_for.is_zero() {
                                            break Err("device code flow expired before authorization completed".to_string());
                                        }
                                        tokio::time::sleep(sleep_for).await;
                                        let res = poll_client.connect_poll(json!({"flow_id": poll_flow})).await;
                                        match res {
                                            Ok(v) if v["status"].as_str() == Some("authorized") => break Ok(v),
                                            Ok(v) if v["status"].as_str() == Some("pending") || v["status"].as_str() == Some("slow_down") => {
                                                wait = v["interval"].as_u64().unwrap_or(wait).max(1);
                                            }
                                            Ok(v) => break Err(v["error"].as_str().unwrap_or("authorization did not complete").to_string()),
                                            Err(e) => break Err(e),
                                        }
                                    };
                                    match outcome {
                                        Ok(res) => {
                                            let ok = res["test"]["ok"].as_bool().unwrap_or(false);
                                            let detail = if ok {
                                                format!("{} model(s)", res["test"]["models_count"].as_u64().unwrap_or(0))
                                            } else {
                                                res["test"]["error"].as_str().unwrap_or("verification failed").to_string()
                                            };
                                            let _ = poll_tx.send(UiEvent::ActionDone {
                                                message: format!(
                                                    "connect `{poll_id}` · device sign-in {} · {detail}",
                                                    if ok { "verified" } else { "saved (test failed)" }
                                                ),
                                                session: None,
                                            });
                                        }
                                        Err(error) => {
                                            let _ = poll_tx.send(UiEvent::ActionDone {
                                                message: format!("connect failed: {error}"),
                                                session: None,
                                            });
                                        }
                                    }
                                });
                            }
                            Err(error) => {
                                state.push_system(format!("connect failed: {error}"));
                                state.set_status("connect failed");
                            }
                        }
                    } else if method == "browser" || method == "pkce" || method == "oauth_browser" {
                        let start = json!({
                            "id": id,
                            "method": "browser",
                            "base_url": args.base_url.clone(),
                            "wire": args.wire.clone(),
                        });
                        match runtime.block_on(client.connect_start(start)) {
                            Ok(started) => {
                                let flow_id = started["flow_id"].as_str().unwrap_or_default();
                                let auth_url = started["authorization_url"].as_str().unwrap_or("");
                                state.push_system(format!(
                                    "connect `{id}` · browser sign-in\n  open: {auth_url}\n  flow: {flow_id}\nAfter authorizing, paste the code: `/connect {id} --flow {flow_id} --code <CODE>`\nTokens are stored only in the local credential store."
                                ));
                                state.set_status("browser sign-in started · complete in browser then paste code");
                            }
                            Err(error) => {
                                state.push_system(format!("connect failed: {error}"));
                                state.set_status("connect failed");
                            }
                        }
                    } else if method == "api_key" || method == "key" || method == "apikey" {
                        let body = connect_request_body(&args)?;
                        match runtime.block_on(client.connect_provider(body)) {
                            Ok(res) => {
                                let ok = res["test"]["ok"].as_bool().unwrap_or(false);
                                state.push_system(format!(
                                    "connect `{id}` · test {} · {}",
                                    if ok { "passed" } else { "failed" },
                                    if ok {
                                        format!(
                                            "{} model(s)",
                                            res["test"]["models_count"].as_u64().unwrap_or(0)
                                        )
                                    } else {
                                        res["test"]["error"]
                                            .as_str()
                                            .unwrap_or("unknown error")
                                            .to_string()
                                    }
                                ));
                                state.set_status(format!(
                                    "provider `{id}` {}",
                                    if ok {
                                        "connected"
                                    } else {
                                        "saved (test failed)"
                                    }
                                ));
                            }
                            Err(error) => {
                                state.push_system(format!("connect failed: {error}"));
                                state.set_status("connect failed");
                            }
                        }
                    } else {
                        state.push_system(format!(
                            "connect failed: unknown method `{method}`; use api_key, device_code, or browser"
                        ));
                        state.set_status("connect failed");
                    }
                } else {
                    let local = runtime
                        .block_on(client.providers_local_probe())
                        .unwrap_or_else(|_| json!({"servers": []}));
                    let catalog = runtime
                        .block_on(client.providers_catalog(""))
                        .unwrap_or_else(|_| json!({"providers": []}));
                    let has_catalog = catalog["providers"]
                        .as_array()
                        .is_some_and(|providers| !providers.is_empty());
                    let text = if has_catalog {
                        connect_report_daemon(&local, &catalog)
                    } else {
                        connect_report("")
                    };
                    state.push_system(text.text);
                    state.set_status(format!(
                        "connect · {} of {} provider(s) · `/connect <id> --key <api-key>` or `--method device_code|browser`",
                        text.shown, text.total
                    ));
                }
            }
        },
        "/usage" => {
            let client = client.clone();
            let tx = tx.clone();
            runtime.spawn(async move {
                let rows = match client.telemetry_summary().await {
                    Ok(data) => {
                        let s = &data["summary"];
                        vec![
                            format!(
                                "spans: {} · requests: {} · errors: {}",
                                data["span_count"].as_u64().unwrap_or(0),
                                s["total_requests"].as_u64().unwrap_or(0),
                                s["total_errors"].as_u64().unwrap_or(0),
                            ),
                            format!(
                                "tokens: {} in / {} out · est cost: ${:.4}",
                                s["total_input_tokens"].as_u64().unwrap_or(0),
                                s["total_output_tokens"].as_u64().unwrap_or(0),
                                s["total_estimated_cost_usd"].as_f64().unwrap_or(0.0),
                            ),
                            format!(
                                "latency: p50 {}ms · p95 {}ms · tool calls: {} · rotations: {}",
                                s["p50_latency_ms"].as_u64().unwrap_or(0),
                                s["p95_latency_ms"].as_u64().unwrap_or(0),
                                s["total_tool_calls"].as_u64().unwrap_or(0),
                                s["total_key_rotations"].as_u64().unwrap_or(0),
                            ),
                        ]
                    }
                    Err(error) => vec![format!("usage error: {error}")],
                };
                let _ = tx.send(UiEvent::Usage(rows));
            });
        }
        "/language" => {
            let next = if rest.is_empty() {
                match state.locale {
                    fcode_tui::Locale::En => fcode_tui::Locale::Tr,
                    fcode_tui::Locale::Tr => fcode_tui::Locale::En,
                }
            } else if let Some(parsed) = fcode_tui::Locale::parse(rest) {
                parsed
            } else {
                state.set_status("usage: /language en | tr");
                return Ok(None);
            };
            state.set_locale(next);
            if let Ok(mut cfg) = fcode_provider::config_store::load_settings() {
                cfg.locale = next.as_str().to_string();
                let _ = fcode_provider::config_store::save_settings(&cfg);
            }
            let client = client.clone();
            let loc = next.as_str().to_string();
            runtime.spawn(async move {
                let _ = client.patch_locale(&loc).await;
            });
        }
        "/skills" => {
            let client = client.clone();
            let tx = tx.clone();
            let cwd = state.workspace.clone();
            runtime.spawn(async move {
                let rows = match client.skills(&cwd).await {
                    Ok(value) => value["skills"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|s| {
                            let name = s["name"].as_str().unwrap_or("");
                            let builtin = s["builtin"].as_bool().unwrap_or(false);
                            let scope = s["scope"].as_str().unwrap_or("workspace");
                            let source = if builtin { "builtin" } else { scope };
                            let enabled = if s["enabled"].as_bool().unwrap_or(true) {
                                "on"
                            } else {
                                "off"
                            };
                            let command = s["command"].as_str().unwrap_or("");
                            let description = s["description"].as_str().unwrap_or("");
                            if command.is_empty() {
                                format!("{name:<16} {source:<9} {enabled:<3} {description}")
                            } else {
                                format!(
                                    "{name:<16} {source:<9} {enabled:<3} {command:<8} {description}"
                                )
                            }
                        })
                        .collect::<Vec<_>>(),
                    Err(error) => vec![format!("skills error: {error}")],
                };
                let _ = tx.send(UiEvent::Skills(rows));
            });
        }
        "/theme" => {
            if rest.is_empty() {
                state.open_mode(Mode::ThemePicker);
            } else if fcode_tui::app::overlays::THEME_CHOICES
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case(rest))
            {
                apply_theme(state, runtime, client, rest);
            } else {
                state.set_status(
                    "usage: /theme dark|light|tokyo-night|catppuccin-mocha|gruvbox-dark|nord|dracula|solarized-light|system",
                );
            }
        }
        "/mascot" => {
            state.animation.formal = !state.animation.formal;
            state.set_status(if state.animation.formal {
                "formal mode · mascot animation paused"
            } else {
                "mascot animation enabled"
            });
        }
        "/setup" => {
            state.open_mode(Mode::Setup);
        }
        "/import" => match rest {
            "" => load_import(state, runtime, client),
            "apply" | "confirm" => apply_import(state, runtime, client, tx),
            other => state.set_status(format!("usage: /import [apply] (unknown `{other}`)")),
        },
        "/artifacts" => match rest {
            "" => {
                collect_artifacts(state);
                state.open_mode(Mode::Artifacts);
            }
            "export" => export_selected_artifact(state),
            other => state.set_status(format!("usage: /artifacts [export] (unknown `{other}`)")),
        },
        "/update" => match rest {
            "apply" => apply_update(state, runtime, client, tx),
            "" | "check" => refresh_update(state, runtime, client),
            other => state.set_status(format!("usage: /update [apply|check] (unknown `{other}`)")),
        },
        "/telemetry" => {
            if matches!(rest, "on" | "enable" | "true") {
                let _ = runtime.block_on(client.diagnostics_set(true));
            } else if matches!(rest, "off" | "disable" | "false") {
                let _ = runtime.block_on(client.diagnostics_set(false));
            }
            state.usage_rows = diagnostics_rows(runtime, client);
            state.open_mode(Mode::Telemetry);
        }
        "/bug-report" => {
            let notes = rest.to_string();
            let title = if notes.is_empty() {
                "fcode TUI bug report".to_string()
            } else {
                let headline = notes.lines().next().unwrap_or("").trim();
                format!(
                    "fcode TUI · {}",
                    headline.chars().take(60).collect::<String>()
                )
            };
            match runtime.block_on(client.bug_report(&title, &notes)) {
                Ok(value) => {
                    let github = value["github_url"].as_str().unwrap_or("").to_string();
                    let report_title = value["title"].as_str().unwrap_or(&title).to_string();
                    state.artifacts.retain(|row| row.kind != "bug-report");
                    state.artifacts.push(fcode_tui::app::ArtifactRow {
                        id: "bug-report".to_string(),
                        kind: "bug-report".to_string(),
                        title: report_title,
                        detail: github.clone(),
                    });
                    state.set_status(format!("bug report draft · {github}"));
                }
                Err(error) => state.set_status(format!("bug report failed: {error}")),
            }
            if state.usage_rows.is_empty() {
                state.usage_rows = diagnostics_rows(runtime, client);
            }
            state.open_mode(Mode::Telemetry);
        }
        "/cost" => {
            let tokens = state.animation.tokens;
            let elapsed = state.animation.elapsed_label();
            let locale = state.locale;
            match state.session.clone() {
                Some(session_id) => {
                    let client = client.clone();
                    let tx = tx.clone();
                    runtime.spawn(async move {
                        let line = |tokens: u64, usd: &str| {
                            fcode_tui::i18n::strings(locale)
                                .cost_line
                                .replace("{tokens}", &tokens.to_string())
                                .replace("{usd}", usd)
                                .replace("{elapsed}", &elapsed)
                        };
                        let message = match client.session_spend(&session_id).await {
                            Ok(spend) => {
                                let total = spend["input_tokens"].as_u64().unwrap_or(0)
                                    + spend["output_tokens"].as_u64().unwrap_or(0)
                                    + spend["cached_input_tokens"].as_u64().unwrap_or(0);
                                let usd = spend["estimated_cost_usd"].as_f64().unwrap_or(0.0);
                                line(total, &format!("${usd:.4}"))
                            }
                            Err(_) => line(tokens, "-"),
                        };
                        let _ = tx.send(UiEvent::ActionDone {
                            message,
                            session: None,
                        });
                    });
                }
                None => {
                    state.set_status(
                        fcode_tui::i18n::strings(locale)
                            .cost_line
                            .replace("{tokens}", &tokens.to_string())
                            .replace("{usd}", "-")
                            .replace("{elapsed}", &elapsed),
                    );
                }
            }
        }
        "/status" => {
            state.set_status(format!(
                "{} · {} · {} · {} · {} provider(s) · {} session(s)",
                state.session_status,
                state.workspace,
                state.branch,
                state.permission_mode,
                state
                    .providers
                    .iter()
                    .filter(|provider| provider.ready)
                    .count(),
                state.sessions.len()
            ));
        }
        "/doctor" => {
            let ready = state
                .providers
                .iter()
                .filter(|provider| provider.ready)
                .count();
            state.set_status(format!(
                "doctor · daemon online · {ready}/{} provider(s) ready · workspace {} · run `fcode doctor` for full diagnostics",
                state.providers.len(),
                if state.workspace_confirmed { "confirmed" } else { "unconfirmed" }
            ));
        }
        "/export" => {
            let path = PathBuf::from(&state.workspace).join(format!(
                "fcode-transcript-{}.md",
                jiff::Timestamp::now().strftime("%Y%m%d-%H%M%S")
            ));
            let mut text = format!(
                "# fcode transcript\n\nSession: {}\nModel: {}\n\n",
                state.title, state.model
            );
            for message in &state.messages {
                text.push_str(&format!("## {:?}\n\n{}\n\n", message.role, message.text));
            }
            if !state.notes.is_empty() {
                text.push_str("## Session Notes\n\n");
                for note in &state.notes {
                    let title = note["title"].as_str().unwrap_or("");
                    let body = note["body"].as_str().unwrap_or("");
                    let created = note["created_at"].as_str().unwrap_or("");
                    if title.is_empty() {
                        continue;
                    }
                    text.push_str(&format!("### {title}\n\n"));
                    if !created.is_empty() {
                        text.push_str(&format!("- Created: {created}\n\n"));
                    }
                    if !body.trim().is_empty() {
                        text.push_str(body.trim());
                        text.push_str("\n\n");
                    }
                }
            }
            state.set_status(match std::fs::write(&path, text) {
                Ok(()) => format!(
                    "exported · {}",
                    fcode_protocol::normalize_display_path(&path.display().to_string())
                ),
                Err(error) => format!("export failed: {error}"),
            });
        }
        "/branch" => {
            if let Some(session) = state.session.clone() {
                runtime.spawn(client::branch_session(client.clone(), session, tx.clone()));
            }
        }
        "/swarm" => {
            if rest.is_empty() {
                state.set_status("usage: /swarm <goal>");
            } else {
                if state.session_status == "loading" || !state.workspace_confirmed {
                    state.set_status("workspace is not confirmed yet; retry /swarm");
                } else {
                    runtime.spawn(client::start_swarm(
                        client.clone(),
                        rest.to_string(),
                        state.workspace.clone(),
                        tx.clone(),
                    ));
                }
            }
        }
        "/goal" => {
            let prompt = format!(
                "Act as an autonomous goal loop. Goal: {rest}. Inspect the repository, make a \
short plan, implement the smallest correct change, run the relevant verification, and fix \
failures until the checks pass. Do not stop after the first attempt; stop only when the \
verification passes or the remaining blocker is precise and reported."
            );
            submit_text(state, runtime, client, tx, active_session, prompt);
        }
        "/fix" => {
            let failure = state
                .messages
                .iter()
                .rev()
                .find(|message| message.role == fcode_tui::Role::Error)
                .map(|message| message.text.clone())
                .unwrap_or_else(|| rest.to_string());
            let prompt = format!(
                "Diagnose and fix the following failure with the smallest correct change. Run \
the failing check after the fix and report the exact evidence. Failure:\n{failure}"
            );
            submit_text(state, runtime, client, tx, active_session, prompt);
        }
        "/research" => {
            if rest.is_empty() {
                state.set_status("usage: /research <topic>");
            } else {
                let prompt = format!(
                    "Perform a deep research workflow over this repository on: {rest}. Use \
search/read tools, trace the relevant modules and contracts, write a structured report with \
findings, file references, risks, and recommended next steps. Do not modify files."
                );
                submit_text(state, runtime, client, tx, active_session, prompt);
            }
        }
        "/memory" => {
            let (subcommand, argument) = rest.split_once(' ').unwrap_or((rest, ""));
            match subcommand {
                "remember" if !argument.is_empty() => {
                    runtime.spawn(client::remember(
                        client.clone(),
                        "semantic".to_string(),
                        argument.to_string(),
                        tx.clone(),
                    ));
                }
                "list" | "" => {
                    runtime.spawn(client::load_memory(
                        client.clone(),
                        "semantic".to_string(),
                        tx.clone(),
                    ));
                }
                "search" if !argument.is_empty() => {
                    let client = client.clone();
                    let tx = tx.clone();
                    let query = argument.to_string();
                    runtime.spawn(async move {
                        let rows = match client.search(&query).await {
                            Ok(value) => value["hits"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .map(|hit| {
                                    format!(
                                        "{}  {}",
                                        hit["event"]["session_id"].as_str().unwrap_or(""),
                                        hit["event"]["kind"]["data"]["text"].as_str().unwrap_or("")
                                    )
                                })
                                .collect(),
                            Err(error) => vec![format!("search error: {error}")],
                        };
                        let _ = tx.send(UiEvent::Memory(rows));
                    });
                }
                "prune" => state.set_status(
                    "prune is destructive · run `fcode memory prune --layer working --yes`",
                ),
                _ => state.set_status("usage: /memory remember|search|list|prune"),
            }
        }
        "/mcp" => match rest {
            "" => {
                if let Some(session) = state.session.clone()
                    && let Ok(view) = runtime.block_on(client.session_mcp(&session))
                {
                    state.session_mcp = Some(view);
                }
                state.mcp = mcp_rows();
                state.open_mode(Mode::Mcp);
            }
            "config" => {
                // Raw-config parity with Desktop "Open Raw Config": the exact
                // file the daemon `ConfigRoots::production()` exposes, plus
                // its verbatim JSON content.
                let path = data_dir().join("mcp.json");
                let mut text = format!(
                    "mcp.json raw config · {}\n",
                    fcode_protocol::normalize_display_path(&path.display().to_string())
                );
                match std::fs::read_to_string(&path) {
                    Ok(content) => {
                        text.push_str(
                            &serde_json::from_str::<Value>(&content)
                                .ok()
                                .and_then(|value| serde_json::to_string_pretty(&value).ok())
                                .unwrap_or(content),
                        );
                        text.push('\n');
                    }
                    Err(error) => text.push_str(&format!(
                        "(no readable mcp.json yet at this path: {error} · the daemon \
materializes it on first `GET /api/v1/config/raw?kind=mcp`)"
                    )),
                }
                state.push_system(text);
                state.set_status(format!(
                    "mcp raw config · {}",
                    fcode_protocol::normalize_display_path(&path.display().to_string())
                ));
            }
            other => state.set_status(format!("usage: /mcp [config] (unknown `{other}`)")),
        },
        "/automations" | "/schedule" => {
            let client = client.clone();
            let tx = tx.clone();
            let desc = rest.to_string();
            let cwd = state.workspace.clone();
            let model = state.model.clone();
            runtime.spawn(async move {
                if !desc.is_empty() {
                    let rows = match client.plan_automation(&desc, &cwd, &model).await {
                        Ok(res) => {
                            let d = &res["draft"];
                            vec![
                                format!("Draft: {}", d["title"].as_str().unwrap_or("")),
                                format!("Cron : {} · mode: {}", d["cron"].as_str().unwrap_or(""), d["permission_mode"].as_str().unwrap_or("")),
                                format!("Prompt: {}", d["prompt"].as_str().unwrap_or("")),
                                "Review or apply in Desktop Automations or `fcode automations list`".to_string(),
                            ]
                        }
                        Err(error) => vec![format!("planner error: {error}")],
                    };
                    let _ = tx.send(UiEvent::Automations(rows));
                } else {
                    let rows = match client.automations().await {
                        Ok(data) => data["jobs"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|j| {
                                format!(
                                    "{}  {}  {}  {}",
                                    if j["enabled"].as_bool().unwrap_or(false) { "●" } else { "○" },
                                    j["cron"].as_str().unwrap_or(""),
                                    j["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(j["prompt"].as_str().unwrap_or("")),
                                    j["last_status"].as_str().unwrap_or("never"),
                                )
                            })
                            .collect::<Vec<_>>(),
                        Err(error) => vec![format!("automations error: {error}")],
                    };
                    let _ = tx.send(UiEvent::Automations(rows));
                }
            });
        }
        "/queue" => match rest {
            "" => {
                if state.queue.is_empty() {
                    state.set_status("queue empty · prompts entered while busy wait here");
                } else {
                    let preview = state
                        .queue
                        .iter()
                        .take(3)
                        .map(|prompt| {
                            let line = prompt.lines().next().unwrap_or("").trim();
                            let count = line.chars().count();
                            let short = line.chars().take(32).collect::<String>();
                            if count > 32 {
                                format!("{short}…")
                            } else {
                                short
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" · ");
                    state.set_status(format!(
                        "queue · {} follow-up(s) · /steer sends now · /queue clear drops · {preview}",
                        state.queue.len()
                    ));
                }
            }
            "clear" => {
                let dropped = state.queue.len();
                state.queue.clear();
                state.set_status(format!("queue cleared · {dropped} follow-up(s) dropped"));
            }
            other => state.set_status(format!("usage: /queue [clear] (unknown `{other}`)")),
        },
        "/steer" => {
            let prompt = if rest.is_empty() {
                state.take_queued()
            } else {
                Some(rest.to_string())
            };
            let Some(prompt) = prompt else {
                state.set_status("no queued follow-up · /steer <text> sends immediately");
                return Ok(None);
            };
            if state.pending {
                if let Some(session) = state.session.clone() {
                    let _ = runtime.block_on(client.cancel_turn(&session));
                }
                state.pending = false;
                state.local_pending = false;
            }
            submit_text(state, runtime, client, tx, active_session, prompt);
        }
        "/session" => {
            state.open_mode(Mode::SessionInfo);
            state.set_status("session · Esc closes · /copy copies the transcript");
        }
        "/delete" => {
            if rest != "confirm" {
                state.set_status("run /delete confirm to remove the active session journal");
            } else if let Some(session) = state.session.clone() {
                match runtime.block_on(client.delete_session(&session)) {
                    Ok(_) => {
                        state.sessions.retain(|row| row.id != session);
                        state.start_draft();
                        if let Ok(mut active) = active_session.lock() {
                            *active = None;
                        }
                        state.set_status("session deleted · next prompt starts a new session");
                    }
                    Err(error) => state.set_status(format!("delete failed: {error}")),
                }
            } else {
                state.set_status("no active session to delete");
            }
        }
        "/open" => {
            let target = if rest.is_empty() {
                state.workspace.clone()
            } else if rest.starts_with('/') || rest.contains(':') {
                rest.to_string()
            } else {
                format!("{}/{}", state.workspace.trim_end_matches(['/', '\\']), rest)
            };
            match open_folder_in_os(std::path::Path::new(&target)) {
                Ok(()) => state.set_status(format!("opened folder · {target}")),
                Err(error) => state.set_status(format!("open failed: {error}")),
            }
        }
        "/brand" => {
            state.animation.playful = !state.animation.playful;
            let mark = state.animation.wordmark_text();
            state.set_status(format!("wordmark · {mark}"));
        }
        "/rename" => {
            if rest.is_empty() {
                state.set_status("usage: /rename <new title>");
            } else if let Some(session) = state.session.clone() {
                runtime.spawn(client::rename_session(
                    client.clone(),
                    session,
                    rest.to_string(),
                    tx.clone(),
                ));
            } else {
                state.set_status("no active session to rename");
            }
        }
        "/copy" => {
            let selected = state
                .messages
                .iter()
                .rev()
                .find(|message| {
                    message.role == fcode_tui::Role::Assistant && !message.text.trim().is_empty()
                })
                .map(|message| message.text.clone())
                .or_else(|| {
                    let transcript = state
                        .messages
                        .iter()
                        .map(|message| format!("[{:?}] {}\n", message.role, message.text))
                        .collect::<Vec<_>>()
                        .join("\n");
                    (!transcript.trim().is_empty()).then_some(transcript)
                });
            match selected {
                Some(text) => match fcode_tui::app::clipboard::copy_text(&text) {
                    Ok(outcome) => state.set_status(format!(
                        "copied {} char(s) · {}",
                        text.chars().count(),
                        outcome.label()
                    )),
                    Err(error) => state.set_status(format!("copy failed: {error}")),
                },
                None => state.set_status("nothing to copy yet"),
            }
        }
        "/clear" => {
            state.messages.clear();
            state.diff.clear();
            state.set_status("local transcript cleared");
        }
        other => {
            if let Some((vertical_id, mode_id)) = find_vertical_mode_command(state, other) {
                match ensure_live_session(state, runtime, client, active_session) {
                    Ok(Some(session)) => {
                        let client = client.clone();
                        let tx = tx.clone();
                        let scope =
                            SelectionScope::new(state.session.clone(), state.selection_generation);
                        let body = json!({"vertical": vertical_id, "mode": mode_id});
                        runtime.spawn(async move {
                            match client.set_session_vertical(&session, body).await {
                                Ok(value) => {
                                    let label = value["mode"]["label"]
                                        .as_str()
                                        .or_else(|| value["vertical"]["display_name"].as_str())
                                        .unwrap_or("mode active")
                                        .to_string();
                                    let _ = tx.send(UiEvent::SessionVertical { scope, value });
                                    let _ = tx.send(UiEvent::ActionDone {
                                        message: format!("vertical mode · {label}"),
                                        session: None,
                                    });
                                }
                                Err(error) => {
                                    let _ = tx.send(UiEvent::Error(format!(
                                        "mode failed: {error}"
                                    )));
                                }
                            }
                        });
                    }
                    Ok(None) => state.set_status("no active session for vertical mode"),
                    Err(error) => state.set_status(format!("mode failed: {error}")),
                }
                return Ok(None);
            }
            let args = rest
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>();
            match runtime.block_on(client.run_plugin_command(other, &args, &state.workspace)) {
                Ok(res) => {
                    let output = res["output"].as_str().unwrap_or("").trim().to_string();
                    if output.is_empty() {
                        state.set_status(format!(
                            "plugin command {} ok",
                            res["command"].as_str().unwrap_or(other)
                        ));
                    } else {
                        state.push_system(format!(
                            "{} · {}\n{}",
                            res["command"].as_str().unwrap_or(other),
                            res["plugin"].as_str().unwrap_or("plugin"),
                            output
                        ));
                        state.set_status(format!("plugin command {} ok", other));
                    }
                }
                Err(_) => state.set_status(format!("unknown command `{other}`")),
            }
        }
    }
    let _ = active_session;
    Ok(None)
}

/// Discover daemon environments into `state.environments`.
fn refresh_environments(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
) -> Result<(), String> {
    let value = runtime.block_on(client.environments())?;
    let current = state.active_environment.trim().to_string();
    state.environments = value
        .as_array()
        .into_iter()
        .flatten()
        .map(|env| {
            let id = env["id"].as_str().unwrap_or("").to_string();
            let name = env["name"].as_str().unwrap_or(&id);
            let kind = env["kind"].as_str().unwrap_or("local");
            let host = env["host"].as_str().unwrap_or("");
            let detail = if host.is_empty() {
                format!("{kind} · {name}")
            } else {
                format!("{kind} · {name} · {host}")
            };
            fcode_tui::app::EnvRow {
                active: id == "local" || (!current.is_empty() && id == current),
                name: id,
                detail,
            }
        })
        .collect();
    if state.active_environment.trim().is_empty() {
        state.active_environment = state
            .environments
            .iter()
            .find(|env| env.active)
            .map(|env| env.name.clone())
            .unwrap_or_else(|| "local".to_string());
    }
    Ok(())
}

/// Discover environments and open the interactive picker.
fn open_environment_picker(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
) {
    match refresh_environments(state, runtime, client) {
        Ok(()) => {
            state.open_mode(Mode::EnvPicker);
            state.set_status(format!(
                "environments · {} discovered · Enter switches · Esc closes",
                state.environments.len()
            ));
        }
        Err(error) => state.set_status(format!("environments error: {error}")),
    }
}

/// Switch the active environment by id/name/detail (`/env <name>`).
fn switch_environment(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    query: &str,
) {
    if state.environments.is_empty()
        && let Err(error) = refresh_environments(state, runtime, client)
    {
        state.set_status(format!("environments error: {error}"));
        return;
    }
    let needle = query.trim().to_ascii_lowercase();
    let matched = state
        .environments
        .iter()
        .find(|row| {
            row.name.eq_ignore_ascii_case(&needle)
                || row.detail.to_ascii_lowercase().contains(&needle)
        })
        .cloned();
    let Some(environment) = matched else {
        state.set_status(format!("environment not found · {query}"));
        return;
    };
    state.active_environment = environment.name.clone();
    for row in &mut state.environments {
        row.active = row.name == environment.name;
    }
    refresh_active_environment(state, runtime, client);
    state.set_status(format!("environment · {}", state.environment_badge()));
}

/// Resolve the daemon environment id for the currently selected row.
fn active_environment_id(state: &AppState) -> String {
    state
        .environments
        .iter()
        .find(|row| row.active)
        .map(|row| row.name.clone())
        .or_else(|| {
            let current = state.active_environment.trim();
            (!current.is_empty()).then(|| current.to_string())
        })
        .unwrap_or_else(|| "local".to_string())
}

fn is_remote_environment(id: &str) -> bool {
    let lower = id.trim().to_ascii_lowercase();
    lower.starts_with("wsl:")
        || lower.starts_with("wsl://")
        || lower.starts_with("wsl-")
        || lower.starts_with("ssh:")
        || lower.starts_with("ssh://")
}

fn endpoint_unavailable(error: &str) -> bool {
    ["daemon HTTP 404", "daemon HTTP 405", "daemon HTTP 501"]
        .iter()
        .any(|needle| error.contains(needle))
}

/// Mirror the selected environment to the daemon (best-effort).
///
/// Older daemons may return `404` for the active/environment routes; the
/// selection still applies locally and the TUI never fails on sync errors.
pub(super) fn refresh_active_environment(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
) {
    let id = active_environment_id(state);
    if id.is_empty() {
        return;
    }
    let _ = runtime.block_on(client.set_active_environment(&id));
    if let Some(session) = state.session.clone() {
        let _ = runtime.block_on(client.set_session_environment(&session, &id));
    }
    for row in &mut state.environments {
        row.active = row.name == id;
    }
    state.active_environment = id.clone();
    state.remote_cd = is_remote_environment(&id);
}

/// Handle `/cd <path>` when the active environment is remote (`wsl:*` / `ssh:*`).
///
/// Returns `Ok(true)` when the active environment is remote and the path was
/// handled here; `Ok(false)` means the caller should run the local workspace
/// switch. Remote browsing is best-effort: when the daemon lacks
/// `/api/v1/environments/browse` or the request fails, the path is still
/// accepted locally and the status line explains the degraded mode.
pub(super) fn select_remote_workspace(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    path: &str,
) -> Result<bool, String> {
    let env_id = active_environment_id(state);
    if !is_remote_environment(&env_id) {
        return Ok(false);
    }
    let raw = path.trim();
    if raw.is_empty() {
        state.set_status("usage: /cd <remote-path>");
        return Ok(true);
    }
    match runtime.block_on(client.browse_environment(&env_id, raw)) {
        Ok(value) => {
            let resolved = value["cwd"]
                .as_str()
                .filter(|value| !value.trim().is_empty())
                .or_else(|| {
                    value["path"]
                        .as_str()
                        .filter(|value| !value.trim().is_empty())
                })
                .unwrap_or(raw);
            state.workspace = resolved.to_string();
            state.remote_cd = true;
            state.set_status(format!(
                "remote workspace · {} · {}",
                state.environment_badge(),
                state.workspace
            ));
        }
        Err(error) => {
            state.workspace = raw.to_string();
            state.remote_cd = true;
            state.set_status(format!(
                "remote workspace · {} · {} ({})",
                state.environment_badge(),
                raw,
                if endpoint_unavailable(&error) {
                    "browse unavailable on this daemon".to_string()
                } else {
                    format!("browse pending: {error}")
                }
            ));
        }
    }
    Ok(true)
}

/// Apply a permission mode locally and mirror it to the active session.
pub(super) fn apply_permission_mode(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
    mode: &str,
) {
    if !fcode_tui::app::overlays::MODE_CHOICES.contains(&mode) {
        state.set_status("usage: /mode ask|plan|auto-edit|swarm-auto");
        return;
    }
    state.permission_mode = mode.to_string();
    if let Some(session) = state.session.clone() {
        let client = client.clone();
        let tx = tx.clone();
        let mode = mode.to_string();
        runtime.spawn(async move {
            let message = match client.set_permission(&session, &mode).await {
                Ok(_) => format!("permission mode · {mode}"),
                Err(error) => format!("permission update failed: {error}"),
            };
            let _ = tx.send(UiEvent::ActionDone {
                message,
                session: None,
            });
        });
    } else {
        state.set_status(format!("permission mode · {mode}"));
    }
}

/// Apply a theme locally and persist it through the daemon settings API.
pub(super) fn apply_theme(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    name: &str,
) {
    let normalized = fcode_tui::app::themes::ThemeId::from_name(name).as_name();
    state.theme.theme_name = normalized.to_string();
    state.theme_light = fcode_tui::app::themes::ThemePalette::is_light(normalized);
    state.set_status(format!("theme · {normalized}"));
    let client = client.clone();
    let theme = normalized.to_string();
    runtime.spawn(async move {
        let _ = client
            .patch_settings(serde_json::json!({ "theme": theme }))
            .await;
    });
}

/// Scan import sources, preview them, and open the Importer overlay.
pub(super) fn load_import(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
) {
    let mut rows = Vec::new();
    let mut selected = Vec::new();
    match runtime.block_on(client.import_scan()) {
        Ok(value) => {
            for source in value["sources"].as_array().into_iter().flatten() {
                let name = source["source"].as_str().unwrap_or("source").to_string();
                let found = source["found"].as_bool().unwrap_or(false);
                let paths = source["paths"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                if found {
                    selected.push(name.clone());
                }
                rows.push(fcode_tui::app::ArtifactRow {
                    id: format!("import:{name}"),
                    kind: if found {
                        name.clone()
                    } else {
                        "skip".to_string()
                    },
                    title: if paths.is_empty() {
                        format!("{name} · not found")
                    } else {
                        paths
                    },
                    detail: if found {
                        "selected for import".to_string()
                    } else {
                        "not found".to_string()
                    },
                });
            }
            let sources = serde_json::Value::Array(
                selected
                    .iter()
                    .cloned()
                    .map(serde_json::Value::String)
                    .collect(),
            );
            match runtime.block_on(client.import_preview(sources)) {
                Ok(preview) => {
                    let diff = preview["diff"].as_str().unwrap_or("").to_string();
                    let warnings = preview["warnings"].as_array().map_or(0, std::vec::Vec::len);
                    let headline = diff.lines().next().unwrap_or("").to_string();
                    rows.push(fcode_tui::app::ArtifactRow {
                        id: "import:preview".to_string(),
                        kind: "preview".to_string(),
                        title: if headline.is_empty() {
                            format!("preview · {warnings} warning(s)")
                        } else {
                            headline
                        },
                        detail: diff,
                    });
                }
                Err(error) => rows.push(fcode_tui::app::ArtifactRow {
                    id: "import:preview".to_string(),
                    kind: "preview".to_string(),
                    title: format!("preview error: {error}"),
                    detail: String::new(),
                }),
            }
        }
        Err(error) => rows.push(fcode_tui::app::ArtifactRow {
            id: "import:error".to_string(),
            kind: "preview".to_string(),
            title: format!("scan error: {error}"),
            detail: String::new(),
        }),
    }
    state.artifacts = rows;
    state.open_mode(Mode::Importer);
    state.set_status("import · Space toggles sources · Enter confirms · Esc closes");
}

/// Confirm the selected import sources atomically.
pub(super) fn apply_import(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
) {
    let sources = state
        .artifacts
        .iter()
        .filter(|row| !matches!(row.kind.as_str(), "skip" | "preview" | "bug-report"))
        .filter_map(|row| row.id.strip_prefix("import:").map(str::to_string))
        .collect::<Vec<_>>();
    if sources.is_empty() {
        state.set_status("no import sources selected · run /import");
        return;
    }
    let payload =
        serde_json::Value::Array(sources.into_iter().map(serde_json::Value::String).collect());
    let client = client.clone();
    let tx = tx.clone();
    state.set_status("importing selected sources…");
    state.close_mode();
    runtime.spawn(async move {
        let message = match client.import_apply(payload).await {
            Ok(result) => format!(
                "import applied · {} provider(s) added · {} MCP server(s) added",
                result["providers_added"].as_u64().unwrap_or(0),
                result["mcp_servers_added"].as_u64().unwrap_or(0)
            ),
            Err(error) => format!("import failed: {error}"),
        };
        let _ = tx.send(UiEvent::ActionDone {
            message,
            session: None,
        });
    });
}

/// Toggle one import source in the Importer overlay.
pub(super) fn toggle_import_selection(state: &mut AppState) {
    let indices = state
        .artifacts
        .iter()
        .enumerate()
        .filter(|(_, row)| row.kind != "bug-report")
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let Some(&index) = indices.get(state.selection) else {
        return;
    };
    let row = &mut state.artifacts[index];
    if row.kind == "preview" {
        return;
    }
    if row.kind == "skip" {
        if let Some(source) = row.id.strip_prefix("import:") {
            row.kind = source.to_string();
        }
    } else {
        row.kind = "skip".to_string();
    }
}

/// Collect fenced code blocks from assistant answers as exportable artifacts.
pub(super) fn collect_artifacts(state: &mut AppState) {
    if !state.artifacts.is_empty() {
        return;
    }
    let mut artifacts = Vec::new();
    for (message_index, message) in state.messages.iter().enumerate() {
        if message.role != fcode_tui::Role::Assistant {
            continue;
        }
        let mut in_code = false;
        let mut language = String::new();
        let mut body = String::new();
        for line in message.text.lines() {
            let trimmed = line.trim_start();
            if let Some(fence) = trimmed.strip_prefix("```") {
                if in_code {
                    artifacts.push(fcode_tui::app::ArtifactRow {
                        id: format!("code-{}-{}", message_index + 1, artifacts.len() + 1),
                        kind: if language.is_empty() {
                            "text".to_string()
                        } else {
                            language.clone()
                        },
                        title: format!(
                            "code block · {}",
                            if language.is_empty() {
                                "text"
                            } else {
                                &language
                            }
                        ),
                        detail: body.clone(),
                    });
                    in_code = false;
                    language.clear();
                    body.clear();
                } else {
                    in_code = true;
                    language = fence.trim().to_string();
                }
                continue;
            }
            if in_code {
                body.push_str(line);
                body.push('\n');
            }
        }
    }
    state.artifacts = artifacts;
    if state.artifacts.is_empty() {
        state.set_status("no artifacts yet · fenced design blocks from answers appear here");
    }
}

/// Write the selected artifact into the workspace.
pub(super) fn export_selected_artifact(state: &mut AppState) {
    let Some(artifact) = state.artifacts.get(state.selection).cloned() else {
        state.set_status("no artifact selected · run /artifacts");
        return;
    };
    let raw_id = artifact.id.trim();
    let base = if raw_id.is_empty() {
        "artifact".to_string()
    } else {
        raw_id.to_string()
    };
    let safe = base
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '-'
            }
        })
        .collect::<String>();
    let extension = artifact_extension(&artifact.kind);
    let path = PathBuf::from(&state.workspace).join(format!("fcode-artifact-{safe}.{extension}"));
    let body = if artifact.detail.trim().is_empty() {
        artifact.title.as_str()
    } else {
        artifact.detail.as_str()
    };
    state.set_status(match std::fs::write(&path, body) {
        Ok(()) => format!(
            "artifact exported · {}",
            fcode_protocol::normalize_display_path(&path.display().to_string())
        ),
        Err(error) => format!("artifact export failed: {error}"),
    });
}

fn artifact_extension(kind: &str) -> &'static str {
    match kind.to_ascii_lowercase().as_str() {
        "svg" => "svg",
        "html" | "htm" => "html",
        "json" => "json",
        "rust" | "rs" => "rs",
        "python" | "py" => "py",
        "typescript" | "ts" => "ts",
        "javascript" | "js" => "js",
        "css" => "css",
        "diff" | "patch" => "diff",
        "markdown" | "md" => "md",
        _ => "txt",
    }
}

/// Refresh update state and open the Updates overlay.
pub(super) fn refresh_update(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
) {
    match runtime.block_on(client.update_status(true)) {
        Ok(value) => {
            let update = value.get("update").unwrap_or(&value);
            let notes = update
                .get("notes")
                .and_then(|v| v.as_str())
                .or_else(|| update.get("notes_summary").and_then(|v| v.as_str()))
                .unwrap_or("")
                .to_string();
            let info = fcode_tui::app::UpdateBannerInfo {
                current: update["current_version"].as_str().unwrap_or("").to_string(),
                latest: update["latest_version"].as_str().unwrap_or("").to_string(),
                available: update["update_available"].as_bool().unwrap_or(false),
                url: update["release_url"].as_str().unwrap_or("").to_string(),
                notes,
            };
            state.set_status(if info.available {
                format!(
                    "update available · v{}",
                    info.latest.trim_start_matches('v')
                )
            } else {
                format!("up to date · v{}", info.current.trim_start_matches('v'))
            });
            state.update_info = Some(info);
        }
        Err(error) => state.set_status(format!("update check failed: {error}")),
    }
    state.open_mode(Mode::Updates);
}

/// Download and verify the available update in the background.
pub(super) fn apply_update(
    state: &mut AppState,
    runtime: &tokio::runtime::Runtime,
    client: &DaemonClient,
    tx: &mpsc::SyncSender<UiEvent>,
) {
    let client = client.clone();
    let tx = tx.clone();
    state.set_status("applying update · downloading and verifying…");
    runtime.spawn(async move {
        let message = match client.update_apply().await {
            Ok(value) if value["ok"].as_bool().unwrap_or(false) => value["message"]
                .as_str()
                .unwrap_or("update downloaded and verified")
                .to_string(),
            Ok(value) => value["error"]
                .as_str()
                .unwrap_or("update apply failed")
                .to_string(),
            Err(error) => format!("update apply failed: {error}"),
        };
        let _ = tx.send(UiEvent::ActionDone {
            message,
            session: None,
        });
    });
}

fn diagnostics_rows(runtime: &tokio::runtime::Runtime, client: &DaemonClient) -> Vec<String> {
    match runtime.block_on(client.diagnostics_status()) {
        Ok(value) => vec![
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
        ],
        Err(error) => vec![format!("diagnostics error: {error}")],
    }
}

fn on_off(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ConnectArgs {
    id: Option<String>,
    method: Option<String>,
    api_key: Option<String>,
    key_env: Option<String>,
    base_url: Option<String>,
    wire: Option<String>,
    models: Vec<String>,
    flow_id: Option<String>,
    code: Option<String>,
    code_verifier: Option<String>,
}

/// Parse `/connect [id] [--method <api_key|device_code|browser>] ...`.
/// Browser/code completion: `/connect <id> --flow <flow_id> --code <code> [--code-verifier <v>]`.
fn parse_connect_args(rest: &str) -> Result<ConnectArgs, String> {
    let mut args = ConnectArgs::default();
    let mut tokens = rest.split_whitespace();
    while let Some(token) = tokens.next() {
        match token {
            "--method" => {
                args.method = Some(
                    tokens
                        .next()
                        .ok_or("--method requires a value")?
                        .to_string(),
                );
            }
            "--key" | "--api-key" => {
                args.api_key = Some(tokens.next().ok_or("--key requires a value")?.to_string());
            }
            "--key-env" | "--api-key-env" => {
                args.key_env = Some(
                    tokens
                        .next()
                        .ok_or("--key-env requires a value")?
                        .to_string(),
                );
            }
            "--base-url" => {
                args.base_url = Some(
                    tokens
                        .next()
                        .ok_or("--base-url requires a value")?
                        .to_string(),
                );
            }
            "--wire" => {
                args.wire = Some(tokens.next().ok_or("--wire requires a value")?.to_string());
            }
            "--models" => {
                let raw = tokens
                    .next()
                    .ok_or("--models requires a comma-separated list")?;
                args.models = raw
                    .split(',')
                    .map(str::trim)
                    .filter(|model| !model.is_empty())
                    .map(str::to_string)
                    .collect();
                if args.models.is_empty() {
                    return Err("--models requires at least one model".to_string());
                }
            }
            "--flow" | "--flow-id" => {
                args.flow_id = Some(tokens.next().ok_or("--flow requires a value")?.to_string());
            }
            "--code" => {
                args.code = Some(tokens.next().ok_or("--code requires a value")?.to_string());
            }
            "--code-verifier" => {
                args.code_verifier = Some(
                    tokens
                        .next()
                        .ok_or("--code-verifier requires a value")?
                        .to_string(),
                );
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown option `{other}`"));
            }
            other => {
                if args.id.is_none() {
                    args.id = Some(other.to_string());
                } else {
                    return Err(format!(
                        "unexpected positional argument `{other}`; pass credentials with --key <value>"
                    ));
                }
            }
        }
    }
    if args.id.is_none()
        && (args.api_key.is_some()
            || args.key_env.is_some()
            || args.base_url.is_some()
            || args.wire.is_some()
            || args.method.is_some()
            || args.flow_id.is_some()
            || args.code.is_some()
            || !args.models.is_empty())
    {
        return Err("provider id is required before options".to_string());
    }
    if args.code.is_some() && args.flow_id.is_none() {
        return Err("--code requires --flow <flow_id>".to_string());
    }
    if args.flow_id.is_some() && args.code.is_none() {
        return Err("--flow requires --code <code>".to_string());
    }
    if let Some(method) = args.method.as_deref()
        && fcode_provider::connect::ConnectMethod::parse(method).is_none()
    {
        return Err(format!(
            "unknown method `{method}`; use api_key, device_code, or browser"
        ));
    }
    Ok(args)
}

fn connect_request_body(args: &ConnectArgs) -> Result<Value, String> {
    let id = args.id.as_deref().ok_or("missing provider id")?;
    let mut body = json!({"id": id, "test": true});
    if let Some(method) = &args.method {
        body["method"] = json!(method);
    }
    if let Some(key) = &args.api_key {
        body["api_key"] = json!(key);
    }
    if let Some(env) = &args.key_env {
        body["api_key_env"] = json!(env);
    }
    if let Some(base_url) = &args.base_url {
        body["base_url"] = json!(base_url);
    }
    if let Some(wire) = &args.wire {
        body["wire"] = json!(wire);
    }
    if !args.models.is_empty() {
        body["chat_models"] = json!(args.models);
    }
    Ok(body)
}

/// One `/connect` catalog report: popular providers pinned on top for an
/// empty query, the top 15 matches otherwise, each with the exact
/// `fcode providers connect <id>` and API-key env-var instructions.
struct ConnectReport {
    total: usize,
    shown: usize,
    text: String,
}

/// Build the `/connect [query]` report from the embedded models.dev catalog
/// (`fcode_provider::search_catalog`), the same discovery data the Desktop
/// provider catalog browses. Connecting stays explicit: the daemon pool and
/// `providers.toml` policy remain the only way to wire credentials.
fn connect_report(query: &str) -> ConnectReport {
    let mut matches = fcode_provider::search_catalog(query);
    if query.is_empty() {
        // Stable sort: `popular` first, catalog order preserved below it.
        matches.sort_by_key(|provider| usize::from(provider.tier != "popular"));
    }
    let total = matches.len();
    let shown = total.min(15);
    let mut text = if query.is_empty() {
        format!(
            "provider catalog · {total} providers · popular first · search: /connect <name|model>\n"
        )
    } else {
        format!("provider catalog · {total} match(es) for `{query}` · showing {shown}\n")
    };
    if total == 0 {
        text.push_str("no provider matched · try another provider id, name, or model id");
        return ConnectReport { total, shown, text };
    }
    for provider in matches.iter().take(shown) {
        text.push_str("  ");
        text.push_str(&connect_row(provider));
        text.push('\n');
    }
    text.push_str(
        "connect: `/connect <id> --key <api-key>` or `/connect <id> --base-url <url> --wire <wire> --models a,b` (or `fcode providers connect <id>`) · local servers and Vertex ADC need no key",
    );
    ConnectReport { total, shown, text }
}

/// Build the `/connect` report from daemon catalog + local probe payloads.
fn connect_report_daemon(local: &Value, catalog: &Value) -> ConnectReport {
    let local_servers = local["servers"].as_array().cloned().unwrap_or_default();
    let providers = catalog["providers"].as_array().cloned().unwrap_or_default();
    let total = providers.len();
    let mut text = String::new();
    if !local_servers.is_empty() {
        text.push_str("local servers detected (no key required):\n");
        for server in &local_servers {
            text.push_str(&format!(
                "  ● {} · {} · `/connect {}`\n",
                server["id"].as_str().unwrap_or(""),
                server["base_url"].as_str().unwrap_or(""),
                server["id"].as_str().unwrap_or("")
            ));
        }
    }
    text.push_str(&format!(
        "provider catalog · {total} providers · local and popular first · `/connect <query>` search\n"
    ));
    let shown = providers.len().min(15);
    for provider in providers.iter().take(shown) {
        let supported = provider["supported"].as_bool().unwrap_or(false);
        let models = provider["models"].as_array().map_or(0, Vec::len);
        text.push_str(&format!(
            "  {} {} [{}] · wire {} · {} model(s){}\n",
            if supported { "✓" } else { "!" },
            provider["id"].as_str().unwrap_or(""),
            provider["tier"].as_str().unwrap_or(""),
            provider["wire"].as_str().unwrap_or(""),
            models,
            if supported {
                String::new()
            } else {
                format!(
                    " · {}",
                    provider["unsupported_reason"]
                        .as_str()
                        .unwrap_or("unsupported")
                )
            }
        ));
    }
    text.push_str(
        "connect: `/connect <id> --key <api-key>` or `/connect <id> --base-url <url> --wire <wire> --models a,b` (local servers and Vertex ADC need no key)",
    );
    ConnectReport { total, shown, text }
}

/// One catalog row: id, name, tier, auth modes, wire, API-key env, base URL,
/// plus the exact connect instruction for that provider.
fn connect_row(provider: &fcode_provider::FullCatalogProvider) -> String {
    let auth = if provider.auth_modes.is_empty() {
        "none".to_string()
    } else {
        provider.auth_modes.join(",")
    };
    let env = if provider.api_key_env.is_empty() {
        "no key"
    } else {
        provider.api_key_env.as_str()
    };
    let base = if provider.base_url.is_empty() {
        "base URL: user-supplied"
    } else {
        provider.base_url.as_str()
    };
    format!(
        "{} · {} [{}] · auth {auth} · wire {} · env {env} · {base} → `/connect {}`{}",
        provider.id,
        provider.name,
        provider.tier,
        provider.wire,
        provider.id,
        provider
            .unsupported_reason()
            .map(|reason| format!(" · unsupported: {reason}"))
            .unwrap_or_default()
    )
}

fn open_folder_in_os(path: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("explorer.exe")
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| error.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|error| error.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn find_panel_action_mode_command(
    state: &AppState,
    vertical_id: &str,
    request: &fcode_tui::app::extensions::GuidedActionRequest,
) -> Option<String> {
    let pack = state
        .vertical_packs
        .iter()
        .find(|pack| pack["id"].as_str() == Some(vertical_id))?;
    let panels = pack["panels"].as_array()?;
    let mut action = None;
    for panel in panels {
        if request
            .panel
            .as_deref()
            .is_some_and(|wanted| panel["id"].as_str() != Some(wanted))
        {
            continue;
        }
        for candidate in panel["actions"].as_array().into_iter().flatten() {
            let id = candidate["id"].as_str().unwrap_or("");
            if id.eq_ignore_ascii_case(&request.action_id) {
                if action.is_some() {
                    return None;
                }
                action = Some(candidate);
            }
        }
    }
    let command = action?["command"].as_str()?.trim().trim_start_matches('/');
    let modes = pack["modes"].as_array()?;
    modes.iter().find_map(|mode| {
        let slash = mode["slash_command"].as_str()?;
        let normalized = slash.trim().trim_start_matches('/');
        if !normalized.is_empty() && normalized.eq_ignore_ascii_case(command) {
            Some(slash.to_string())
        } else {
            None
        }
    })
}

fn find_vertical_mode_command(state: &AppState, command: &str) -> Option<(String, String)> {
    for pack in &state.vertical_packs {
        let Some(vertical_id) = pack["id"].as_str() else {
            continue;
        };
        for mode in pack["modes"].as_array().into_iter().flatten() {
            let slash = mode["slash_command"].as_str().unwrap_or("");
            if slash.eq_ignore_ascii_case(command) {
                return Some((
                    vertical_id.to_string(),
                    mode["id"].as_str().unwrap_or("").to_string(),
                ));
            }
        }
    }
    None
}

fn format_panel_rows(panel_id: &str, kind: &str, data: &Value) -> Vec<String> {
    let mut rows = Vec::new();
    match kind {
        "status_ledger" => {
            if let Some(badge) = data.get("badge").filter(|badge| !badge.is_null()) {
                rows.push(format!(
                    "  badge: {} [{}]",
                    badge["label"].as_str().unwrap_or(""),
                    badge["tone"].as_str().unwrap_or("neutral")
                ));
            }
            for item in data["items"].as_array().into_iter().flatten() {
                rows.push(format!(
                    "  {}: {} [{}]",
                    item["label"].as_str().unwrap_or(""),
                    item["value"].as_str().unwrap_or(""),
                    item["tone"].as_str().unwrap_or("neutral")
                ));
            }
        }
        "key_value" => {
            for entry in data["entries"].as_array().into_iter().flatten() {
                rows.push(format!(
                    "  {}: {}",
                    entry["key"].as_str().unwrap_or(""),
                    entry["value"].as_str().unwrap_or("")
                ));
            }
        }
        "table" => {
            let columns = data["columns"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|value| value.as_str())
                .collect::<Vec<_>>();
            if !columns.is_empty() {
                rows.push(format!("  | {} |", columns.join(" | ")));
            }
            for row in data["rows"].as_array().into_iter().flatten() {
                let cells = row
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|value| value.as_str())
                    .collect::<Vec<_>>();
                if cells.is_empty() {
                    rows.push(format!(
                        "  {}",
                        data["empty_text"].as_str().unwrap_or("(empty)")
                    ));
                } else {
                    rows.push(format!("  | {} |", cells.join(" | ")));
                }
            }
        }
        "log_stream" => {
            for line in data["lines"].as_array().into_iter().flatten() {
                rows.push(format!(
                    "  [{}] {:<5} {}",
                    line["ts"].as_str().unwrap_or(""),
                    line["level"].as_str().unwrap_or("info"),
                    line["text"].as_str().unwrap_or("")
                ));
            }
        }
        "action_bar" => {
            for action in data["actions"].as_array().into_iter().flatten() {
                let id = action["id"].as_str().unwrap_or("");
                let action_ref = if panel_id.is_empty() {
                    id.to_string()
                } else {
                    format!("{panel_id}/{id}")
                };
                let fields = match fcode_tui::app::extensions::parse_guided_action_fields(
                    action.get("fields"),
                ) {
                    Ok(fields) => fcode_tui::app::extensions::format_guided_fields_summary(&fields),
                    Err(error) => format!("invalid fields: {error}"),
                };
                let hint = if fields.is_empty() {
                    format!("run from Desktop or plugin command · /action {action_ref}")
                } else {
                    format!("fields: {fields} · /action {action_ref} key=value")
                };
                rows.push(format!(
                    "  {} -> {} {} · {}",
                    action["label"].as_str().unwrap_or(""),
                    action["command"].as_str().unwrap_or(""),
                    action["args"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|value| value.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                    hint
                ));
            }
        }
        _ => rows.push("  (unknown panel kind)".to_string()),
    }
    rows
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn daemon_connect_report_puts_local_first_and_marks_unsupported() {
        let local = json!({"servers": [{
            "id": "ollama",
            "name": "Ollama",
            "base_url": "http://127.0.0.1:11434/v1"
        }]});
        let catalog = json!({"providers": [
            {"id": "ollama", "tier": "local", "wire": "ollama", "supported": true, "models": []},
            {"id": "openai", "tier": "popular", "wire": "openai_responses", "supported": true, "models": ["gpt-5.5"]},
            {"id": "amazon-bedrock", "tier": "popular", "wire": "bedrock", "supported": false, "unsupported_reason": "Bedrock wire dialect is not implemented in native Rust", "models": []}
        ]});
        let report = connect_report_daemon(&local, &catalog);
        assert_eq!(report.total, 3);
        assert!(report.text.contains("local servers detected"));
        assert!(report.text.contains("● ollama"));
        assert!(report.text.contains("! amazon-bedrock"));
        assert!(report.text.contains("Bedrock wire dialect"));
        assert!(report.text.contains("/connect <id> --key <api-key>"));
        let local_pos = report.text.find("● ollama").expect("local");
        let openai_pos = report.text.find("✓ openai").expect("openai");
        assert!(local_pos < openai_pos);
    }

    #[test]
    fn connect_args_support_manual_flags_matching_cli() {
        let args = parse_connect_args(
            "openai --key sk-live --base-url https://api.example.invalid/v1 --wire openai_responses --models gpt-a,gpt-b",
        )
        .expect("args");
        assert_eq!(args.id.as_deref(), Some("openai"));
        assert_eq!(args.api_key.as_deref(), Some("sk-live"));
        assert_eq!(
            args.base_url.as_deref(),
            Some("https://api.example.invalid/v1")
        );
        assert_eq!(args.wire.as_deref(), Some("openai_responses"));
        assert_eq!(args.models, vec!["gpt-a".to_string(), "gpt-b".to_string()]);
        let body = connect_request_body(&args).expect("body");
        assert_eq!(body["id"], json!("openai"));
        assert_eq!(body["test"], json!(true));
        assert_eq!(body["api_key"], json!("sk-live"));
        assert_eq!(body["base_url"], json!("https://api.example.invalid/v1"));
        assert_eq!(body["wire"], json!("openai_responses"));
        assert_eq!(body["chat_models"], json!(["gpt-a", "gpt-b"]));
    }

    #[test]
    fn connect_args_support_method_flow_and_code() {
        let device = parse_connect_args("openai --method device_code").expect("device");
        assert_eq!(device.id.as_deref(), Some("openai"));
        assert_eq!(device.method.as_deref(), Some("device_code"));

        let device_alias = parse_connect_args("openai --method oauth_device").expect("alias");
        assert_eq!(device_alias.method.as_deref(), Some("oauth_device"));
        let device_dash = parse_connect_args("openai --method device-code").expect("dash alias");
        assert_eq!(device_dash.method.as_deref(), Some("device-code"));

        let browser = parse_connect_args("openai --method browser").expect("browser");
        assert_eq!(browser.method.as_deref(), Some("browser"));

        let complete = parse_connect_args(
            "openai --flow flow-123 --code auth-code --code-verifier verifier-1",
        )
        .expect("complete");
        assert_eq!(complete.flow_id.as_deref(), Some("flow-123"));
        assert_eq!(complete.code.as_deref(), Some("auth-code"));
        assert_eq!(complete.code_verifier.as_deref(), Some("verifier-1"));
    }

    #[test]
    fn connect_args_reject_incomplete_manual_flags() {
        assert!(parse_connect_args("--base-url").is_err());
        assert!(parse_connect_args("openai --models ,").is_err());
        assert!(parse_connect_args("openai --bogus").is_err());
        assert!(parse_connect_args("openai --models gpt-4o draft").is_err());
        assert!(parse_connect_args("openai sk-positional").is_err());
        assert!(parse_connect_args("--key-env OPENAI_API_KEY").is_err());
        assert!(parse_connect_args("--base-url https://api.example.invalid/v1").is_err());
        assert!(parse_connect_args("openai --flow flow-only").is_err());
        assert!(parse_connect_args("openai --code code-only").is_err());
        assert!(parse_connect_args("openai --method websocket").is_err());
        let keyenv = parse_connect_args("openai --key-env OPENAI_API_KEY").expect("args");
        assert_eq!(keyenv.key_env.as_deref(), Some("OPENAI_API_KEY"));
        let local = parse_connect_args("ollama --wire ollama").expect("args");
        assert_eq!(local.id.as_deref(), Some("ollama"));
        assert!(parse_connect_args("").expect("catalog").id.is_none());
        assert!(connect_request_body(&ConnectArgs::default()).is_err());
    }

    #[test]
    fn connect_device_flow_polls_in_background_without_blocking_dispatch() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();
        std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut stream, _) = match listener.accept() {
                    Ok(v) => v,
                    Err(_) => return,
                };
                let mut buf = [0_u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let (body, delay_ms) = if req.starts_with("POST /api/v1/providers/connect/start") {
                    (r#"{"ok":true,"provider_id":"openai","method":"device_code","flow_id":"flow-1","user_code":"ABCD-EFGH","verification_uri":"https://issuer.test/verify","interval":1,"expires_in":600}"#.to_string(), 0)
                } else if req.starts_with("POST /api/v1/providers/connect/poll") {
                    let count = hits_srv.fetch_add(1, Ordering::SeqCst);
                    if count == 0 {
                        (
                            r#"{"ok":true,"status":"pending","interval":1}"#.to_string(),
                            0,
                        )
                    } else {
                        (r#"{"ok":true,"status":"authorized","provider":{"id":"openai"},"test":{"ok":true,"models_count":2},"models":["gpt-4o"]}"#.to_string(), 300)
                    }
                } else {
                    (r#"{"error":"unexpected"}"#.to_string(), 0)
                };
                if delay_ms > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let client = DaemonClient::new(format!("http://{addr}")).expect("client");
        let (tx, rx) = mpsc::sync_channel::<UiEvent>(16);
        let active = Arc::new(Mutex::new(None));
        let mut state = AppState::default();

        let started = std::time::Instant::now();
        let result = dispatch_slash(
            "/connect openai --method device_code",
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        );
        assert!(result.is_ok());
        assert!(
            started.elapsed() < std::time::Duration::from_millis(250),
            "dispatch should return before device-code polling completes"
        );
        assert!(
            state
                .messages
                .iter()
                .any(|m| m.text.contains("device code sign-in") && m.text.contains("ABCD-EFGH")),
            "start instructions should be visible immediately"
        );

        let event = rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .expect("background poll result");
        match event {
            UiEvent::ActionDone { message, .. } => {
                assert!(message.contains("device sign-in verified"));
                assert!(message.contains("2 model(s)"));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn connect_report_pins_popular_tier_first_when_query_is_empty() {
        let report = connect_report("");
        assert!(
            report.total >= 100,
            "the full embedded catalog backs /connect"
        );
        assert!(report.shown <= 15, "at most 15 providers are shown");
        let popular = report
            .text
            .find("[popular]")
            .expect("popular providers listed");
        let other = ["[local]", "[cloud]", "[gateway]", "[custom]"]
            .iter()
            .filter_map(|tier| report.text.find(tier))
            .min()
            .expect("non-popular providers follow");
        assert!(popular < other, "the popular tier must be pinned on top");
        assert!(report.text.contains("/connect"));
    }

    #[test]
    fn connect_report_search_and_connect_instructions() {
        let report = connect_report("ollama");
        assert!(report.total >= 1, "ollama must be findable in the catalog");
        assert!(report.text.contains("ollama"));
        assert!(report.text.contains("`/connect ollama`"));
        let missing = connect_report("definitely-not-a-provider-xyz");
        assert_eq!(missing.total, 0);
        assert!(missing.text.contains("no provider matched"));
    }

    fn fixture() -> (
        tokio::runtime::Runtime,
        DaemonClient,
        mpsc::SyncSender<UiEvent>,
        Arc<Mutex<Option<String>>>,
    ) {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let client = DaemonClient::new("http://127.0.0.1:1").expect("client");
        let (tx, _rx) = mpsc::sync_channel(16);
        let active = Arc::new(Mutex::new(None));
        (runtime, client, tx, active)
    }

    fn message(role: fcode_tui::Role, text: &str) -> fcode_tui::Message {
        fcode_tui::Message {
            role,
            text: text.to_string(),
            reasoning: None,
            reasoning_open: false,
            tools: Vec::new(),
            model: None,
            usage: None,
        }
    }

    #[test]
    fn queue_reports_and_clear_drops_followups() {
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState::default();
        state.queue_followup("first follow-up");
        state.queue_followup("second follow-up");

        dispatch_slash("/queue", &mut state, &runtime, &client, &tx, &active).expect("queue");
        assert!(state.status.contains("queue · 2 follow-up(s)"));

        dispatch_slash("/queue clear", &mut state, &runtime, &client, &tx, &active)
            .expect("queue clear");
        assert!(state.queue.is_empty(), "clear drops every follow-up");
        assert!(state.status.contains("queue cleared"));
        assert!(state.status.contains("2 follow-up(s) dropped"));
    }

    #[test]
    fn steer_promotes_queued_followup_and_submits_immediately() {
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState {
            session: Some("sess-1".into()),
            model: "mock/model".into(),
            ..Default::default()
        };
        state.queue_followup("queued task");

        dispatch_slash("/steer", &mut state, &runtime, &client, &tx, &active).expect("steer");
        assert!(state.queue.is_empty(), "promoted prompt leaves the queue");
        assert!(state.pending, "promoted prompt is submitted immediately");
        assert_eq!(state.status, "agent is working");
    }

    #[test]
    fn steer_without_queue_or_text_reports_usage() {
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState::default();
        dispatch_slash("/steer", &mut state, &runtime, &client, &tx, &active).expect("steer");
        assert!(state.status.contains("no queued follow-up"));
        assert!(!state.pending);
    }

    #[test]
    fn session_opens_the_identity_overlay() {
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState::default();
        dispatch_slash("/session", &mut state, &runtime, &client, &tx, &active).expect("session");
        assert_eq!(state.mode, Mode::SessionInfo);
    }

    #[test]
    fn rename_reports_usage_and_requires_active_session() {
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState::default();
        dispatch_slash("/rename", &mut state, &runtime, &client, &tx, &active).expect("usage");
        assert!(state.status.contains("usage: /rename"));
        dispatch_slash(
            "/rename New title",
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("no session");
        assert!(state.status.contains("no active session"));
    }

    #[test]
    fn skills_overlay_renders_sources_and_empty_hint() {
        let mut state = AppState {
            skills_rows: vec!["swarm  builtin  on  /swarm".to_string()],
            ..AppState::default()
        };
        state.open_mode(Mode::Skills);
        assert_eq!(Mode::Skills.label(), "skills");
        let area = ratatui::layout::Rect::new(0, 0, 80, 24);
        let mut buffer = ratatui::buffer::Buffer::empty(area);
        state.render(area, &mut buffer);
        let mut rendered = String::new();
        for y in 0..24 {
            for x in 0..80 {
                if let Some(cell) = buffer.cell((x, y)) {
                    rendered.push_str(cell.symbol());
                }
            }
        }
        assert!(rendered.contains("Skills") || rendered.contains("Yetenekler"));
        assert!(rendered.contains("swarm"));
    }

    #[test]
    fn copy_copies_latest_assistant_reply_then_transcript() {
        fcode_tui::app::clipboard::clear();
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState {
            messages: vec![
                message(fcode_tui::Role::User, "question"),
                message(fcode_tui::Role::Assistant, "first answer"),
                message(fcode_tui::Role::Assistant, "latest answer"),
            ],
            ..Default::default()
        };
        dispatch_slash("/copy", &mut state, &runtime, &client, &tx, &active).expect("copy");
        assert_eq!(
            fcode_tui::app::clipboard::last_copied().as_deref(),
            Some("latest answer")
        );
        assert!(state.status.contains("copied"));

        fcode_tui::app::clipboard::clear();
        let mut transcript_only = AppState {
            messages: vec![message(fcode_tui::Role::User, "question")],
            ..Default::default()
        };
        dispatch_slash(
            "/copy",
            &mut transcript_only,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("copy transcript");
        let copied = fcode_tui::app::clipboard::last_copied().expect("transcript copied");
        assert!(copied.contains("question"));
        fcode_tui::app::clipboard::clear();
    }

    #[test]
    fn vertical_mode_commands_and_panel_rows_render_without_html() {
        let state = AppState {
            vertical_packs: vec![json!({
                "id": "example",
                "display_name": "Example Workbench",
                "modes": [{"id": "focus", "slash_command": "/example", "label": "Focus"}],
                "panels": [{"id": "status", "title": "Status", "kind": "status_ledger"}]
            })],
            ..AppState::default()
        };
        assert_eq!(
            find_vertical_mode_command(&state, "/example"),
            Some(("example".to_string(), "focus".to_string()))
        );
        assert_eq!(find_vertical_mode_command(&state, "/missing"), None);
        let rows = format_panel_rows(
            "status",
            "status_ledger",
            &json!({
                "schema_version": 1,
                "kind": "status_ledger",
                "badge": {"label": "<b>ready</b>", "tone": "ok"},
                "items": [{"label": "Pipeline", "value": "3/3", "tone": "accent"}]
            }),
        );
        let rendered = rows.join("\n");
        assert!(rendered.contains("Pipeline: 3/3"));
        assert!(rendered.contains("<b>ready</b>"));
        let table = format_panel_rows(
            "status",
            "table",
            &json!({"columns": ["A", "B"], "rows": [["1", "2"]]}),
        );
        assert_eq!(table.join("\n"), "  | A | B |\n  | 1 | 2 |");
        let actions = format_panel_rows(
            "status",
            "action_bar",
            &json!({
                "schema_version": 1,
                "kind": "action_bar",
                "actions": [{
                    "id": "run",
                    "label": "Run",
                    "command": "run",
                    "args": [],
                    "fields": [
                        {"key": "target", "label": "Target", "kind": "string", "required": true}
                    ]
                }]
            }),
        );
        let rendered_actions = actions.join("\n");
        assert!(
            rendered_actions.contains("fields: target:string*"),
            "{rendered_actions}"
        );
        assert!(
            rendered_actions.contains("/action status/run"),
            "{rendered_actions}"
        );
    }

    #[test]
    fn action_selector_sends_panel_and_keeps_short_form() {
        use std::io::{BufRead, BufReader, Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock daemon");
        let address = listener.local_addr().expect("mock address");
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&bodies);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                let mut content_length = 0usize;
                let mut request_line = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    if request_line.is_empty() {
                        request_line = line.trim().to_string();
                    }
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_length];
                reader
                    .read_exact(&mut body)
                    .expect("read full request body");
                log.lock()
                    .expect("body log")
                    .push((request_line, String::from_utf8_lossy(&body).to_string()));
                let response = json!({"ok": true, "output": "ran"}).to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                    response.len()
                );
            }
        });
        let client = DaemonClient::new(format!("http://{address}")).expect("client");
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let (tx, _rx) = mpsc::sync_channel(16);
        let active = Arc::new(Mutex::new(Some("session-1".to_string())));
        let mut state = AppState {
            session: Some("session-1".to_string()),
            active_vertical_id: Some("pack-a".to_string()),
            vertical_packs: vec![json!({
                "id": "pack-a",
                "plugin": "demo",
                "panels": [
                    {"id": "status", "title": "Status", "kind": "status_ledger"},
                    {"id": "ops", "title": "Ops", "kind": "action_bar"}
                ]
            })],
            ..AppState::default()
        };
        dispatch_slash(
            "/action ops/run target=abc",
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("panel slash action");
        dispatch_slash(
            "/action run target=abc panel=left",
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("panel field action");
        dispatch_slash(
            "/action run target=abc",
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("short action");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if bodies.lock().expect("body log").len() >= 3 {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "action requests stalled: {:?}",
                *bodies.lock().expect("body log")
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let recorded = bodies.lock().expect("body log").clone();
        let parsed: Vec<Value> = recorded
            .iter()
            .map(|(_, body)| serde_json::from_str(body).expect("json body"))
            .collect();
        let by_panel = |panel: &str| {
            parsed
                .iter()
                .find(|body| body["panel"] == json!(panel))
                .unwrap_or_else(|| panic!("missing panel {panel}: {parsed:?}"))
        };
        assert_eq!(by_panel("ops")["action"], json!("run"));
        assert_eq!(by_panel("ops")["fields"]["target"], json!("abc"));
        assert!(by_panel("ops")["fields"].get("panel").is_none());
        let panel_field = parsed
            .iter()
            .find(|body| body["fields"]["panel"] == json!("left"))
            .expect("panel= stays a declared field");
        assert!(panel_field.get("panel").is_none());
        assert_eq!(panel_field["action"], json!("run"));
        assert_eq!(panel_field["fields"]["target"], json!("abc"));
        let short = parsed
            .iter()
            .find(|body| {
                body.get("panel").is_none()
                    && body["fields"].get("panel").is_none()
                    && body["action"] == json!("run")
                    && body["fields"]["target"] == json!("abc")
            })
            .expect("short form omits panel instead of hardcoding one");
        assert_eq!(short["action"], json!("run"));
        for (line, _) in &recorded {
            assert!(
                line.starts_with("POST /api/v1/plugins/demo/execute "),
                "{line}"
            );
        }
    }

    #[test]
    fn mode_backed_panel_action_activates_session_vertical() {
        use std::io::{BufRead, BufReader, Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock daemon");
        let address = listener.local_addr().expect("mock address");
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&bodies);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                let mut content_length = 0usize;
                let mut request_line = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    if request_line.is_empty() {
                        request_line = line.trim().to_string();
                    }
                    if line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.trim().eq_ignore_ascii_case("content-length")
                    {
                        content_length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_length];
                reader
                    .read_exact(&mut body)
                    .expect("read full request body");
                log.lock()
                    .expect("body log")
                    .push((request_line, String::from_utf8_lossy(&body).to_string()));
                let response = json!({
                    "ok": true,
                    "vertical": {"id": "pack-a", "display_name": "Pack A"},
                    "mode": {"id": "prove", "label": "Prove"},
                    "permission_mode": "plan"
                })
                .to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                    response.len()
                );
            }
        });
        let client = DaemonClient::new(format!("http://{address}")).expect("client");
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let (tx, _rx) = mpsc::sync_channel(16);
        let active = Arc::new(Mutex::new(Some("session-1".to_string())));
        let mut state = AppState {
            session: Some("session-1".to_string()),
            active_vertical_id: Some("pack-a".to_string()),
            vertical_packs: vec![json!({
                "id": "pack-a",
                "plugin": "demo",
                "modes": [{"id": "prove", "slash_command": "/prove", "label": "Prove"}],
                "panels": [{
                    "id": "actions",
                    "title": "Actions",
                    "kind": "action_bar",
                    "actions": [{"id": "prove", "label": "Prove", "command": "/prove"}]
                }]
            })],
            ..AppState::default()
        };
        dispatch_slash(
            "/action actions/prove",
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("mode action");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if !bodies.lock().expect("body log").is_empty() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "mode activation stalled"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let recorded = bodies.lock().expect("body log").clone();
        assert_eq!(recorded.len(), 1);
        assert_eq!(
            recorded[0].0,
            "POST /api/v1/sessions/session-1/vertical HTTP/1.1"
        );
        let body: Value = serde_json::from_str(&recorded[0].1).expect("json body");
        assert_eq!(body, json!({"slash_command": "/prove"}));
    }

    #[test]
    fn note_slash_requires_an_active_session() {
        let (runtime, client, tx, active) = fixture();
        let mut state = AppState::default();
        dispatch_slash("/note title", &mut state, &runtime, &client, &tx, &active)
            .expect("note usage");
        assert!(state.status.contains("no active session"));
        dispatch_slash("/note", &mut state, &runtime, &client, &tx, &active).expect("note usage");
        assert!(state.status.contains("usage: /note"));
    }

    fn env_fixture() -> AppState {
        AppState {
            environments: vec![
                fcode_tui::app::EnvRow {
                    name: "local".into(),
                    detail: "local · Local".into(),
                    active: true,
                },
                fcode_tui::app::EnvRow {
                    name: "ssh:dev".into(),
                    detail: "ssh · Devbox · devbox.local".into(),
                    active: false,
                },
            ],
            active_environment: "local".into(),
            ..AppState::default()
        }
    }

    #[test]
    fn env_switches_active_environment_and_refreshes_best_effort() {
        let (runtime, client, tx, active) = fixture();
        let mut state = env_fixture();
        dispatch_slash("/env ssh:dev", &mut state, &runtime, &client, &tx, &active)
            .expect("env switch");
        assert_eq!(state.active_environment, "ssh:dev");
        assert!(state.environments[1].active);
        assert!(!state.environments[0].active);
        assert!(state.remote_cd, "remote environment enables remote /cd");
        assert!(state.status.contains("environment"));
    }

    #[test]
    fn cd_remote_environment_falls_back_when_daemon_cannot_browse() {
        let (runtime, client, tx, active) = fixture();
        let mut state = env_fixture();
        state.active_environment = "ssh:dev".into();
        state.environments[0].active = false;
        state.environments[1].active = true;
        dispatch_slash("/cd /srv/app", &mut state, &runtime, &client, &tx, &active)
            .expect("remote cd");
        assert_eq!(state.workspace, "/srv/app");
        assert!(state.remote_cd);
        assert!(state.status.contains("remote workspace"));
    }

    #[test]
    fn select_remote_workspace_defers_local_environment() {
        let (runtime, client, _tx, _active) = fixture();
        let mut state = env_fixture();
        let handled =
            select_remote_workspace(&mut state, &runtime, &client, "/tmp").expect("local cd");
        assert!(!handled, "local environments keep the normal /cd path");
        assert_eq!(state.active_environment, "local");
    }

    const CURRENT_SESSION: &str = "019b0000-0000-7000-8000-0000000000a1";
    const OTHER_SESSION: &str = "019b0000-0000-7000-8000-0000000000b2";
    const UNKNOWN_SESSION: &str = "019b0000-0000-7000-8000-0000000000c3";

    /// Loopback daemon that knows only `OTHER_SESSION`, including its `/events`
    /// sub-route, and answers 404 for every other path like the real one.
    pub(in crate::runner) fn attach_daemon() -> (DaemonClient, Arc<Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock daemon");
        let address = listener.local_addr().expect("mock address");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let head = BufReader::new(&stream)
                    .lines()
                    .map_while(Result::ok)
                    .take_while(|line| !line.is_empty())
                    .collect::<Vec<_>>();
                let request = head.first().cloned().unwrap_or_default();
                let path = request.split(' ').nth(1).unwrap_or("").to_string();
                log.lock().expect("request log").push(request);
                let session = format!("/api/v1/sessions/{OTHER_SESSION}");
                let (status, body) = if path == session {
                    (
                        "200 OK",
                        json!({"summary": {"id": OTHER_SESSION, "title": "other", "status": "idle"}}),
                    )
                } else if path == format!("{session}/events") {
                    ("200 OK", json!({"events": []}))
                } else {
                    (
                        "404 Not Found",
                        json!({"code": "not_found", "message": "session does not exist"}),
                    )
                };
                let body = body.to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        let client = DaemonClient::new(format!("http://{address}")).expect("client");
        (client, requests)
    }

    /// Run one slash command line from a session that already has a transcript.
    fn attach_from_current_session(
        line: &str,
        locale: fcode_tui::Locale,
    ) -> (AppState, Option<String>, Vec<String>) {
        let (runtime, _, tx, active) = fixture();
        let (client, requests) = attach_daemon();
        *active.lock().expect("active session") = Some(CURRENT_SESSION.to_string());
        let mut state = AppState {
            session: Some(CURRENT_SESSION.to_string()),
            messages: vec![message(fcode_tui::Role::User, "keep me")],
            // `Default` reads the locale from the user's own settings file.
            locale,
            ..AppState::default()
        };
        dispatch_slash(line, &mut state, &runtime, &client, &tx, &active).expect("attach");
        let active = active.lock().expect("active session").clone();
        let requests = requests.lock().expect("request log").clone();
        (state, active, requests)
    }

    fn assert_current_session_kept(state: &AppState, active: Option<&str>) {
        assert_eq!(state.session.as_deref(), Some(CURRENT_SESSION));
        assert_eq!(active, Some(CURRENT_SESSION), "the poller must not move");
        assert_eq!(state.messages.len(), 1, "the transcript must survive");
        assert_eq!(state.messages[0].text, "keep me");
    }

    #[test]
    fn attach_without_id_shows_usage_and_asks_nothing() {
        for line in ["/attach", "/attach   "] {
            let (state, active, requests) =
                attach_from_current_session(line, fcode_tui::Locale::En);
            assert_eq!(state.status, "usage: /attach <session_id>");
            assert_current_session_kept(&state, active.as_deref());
            assert!(requests.is_empty(), "no id means no daemon request");
        }
    }

    #[test]
    fn attach_unknown_id_keeps_the_current_session() {
        let (state, active, _) = attach_from_current_session(
            &format!("/attach {UNKNOWN_SESSION}"),
            fcode_tui::Locale::En,
        );
        assert_current_session_kept(&state, active.as_deref());
        assert_eq!(
            state.status,
            "attach failed: daemon HTTP 404: session does not exist"
        );
    }

    #[test]
    fn attach_valid_id_switches_the_session() {
        let (state, active, requests) =
            attach_from_current_session(&format!("/attach {OTHER_SESSION}"), fcode_tui::Locale::En);
        assert_eq!(state.session.as_deref(), Some(OTHER_SESSION));
        assert_eq!(
            active.as_deref(),
            Some(OTHER_SESSION),
            "the poller must follow the new session"
        );
        assert!(state.messages.is_empty(), "the old transcript is cleared");
        assert_eq!(state.status, format!("attached · {OTHER_SESSION}"));
        assert_eq!(
            requests,
            [format!("GET /api/v1/sessions/{OTHER_SESSION} HTTP/1.1")]
        );
    }

    #[test]
    fn attach_clears_previous_vertical_before_setting_or_action() {
        let (runtime, _, tx, active) = fixture();
        let (client, requests) = attach_daemon();
        *active.lock().expect("active session") = Some(CURRENT_SESSION.to_string());
        let mut state = AppState {
            session: Some(CURRENT_SESSION.to_string()),
            active_vertical: Some("Pack A".to_string()),
            active_vertical_id: Some("pack-a".to_string()),
            active_vertical_accent: Some("#E5484D".to_string()),
            active_mode: Some("focus".to_string()),
            ..AppState::default()
        };
        dispatch_slash(
            &format!("/attach {OTHER_SESSION}"),
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("attach");
        assert_eq!(state.active_vertical_id, None);
        assert_eq!(state.active_vertical, None);
        assert_eq!(state.active_mode, None);
        dispatch_slash(
            "/setting endpoint=https://new.test",
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("setting");
        assert!(
            state.status.contains("no active vertical"),
            "{}",
            state.status
        );
        dispatch_slash(
            "/action run target=abc",
            &mut state,
            &runtime,
            &client,
            &tx,
            &active,
        )
        .expect("action");
        assert!(
            state.status.contains("no active vertical"),
            "{}",
            state.status
        );
        assert_eq!(
            *requests.lock().expect("request log"),
            [format!("GET /api/v1/sessions/{OTHER_SESSION} HTTP/1.1")]
        );
    }

    #[test]
    fn attach_id_cannot_reach_another_daemon_route() {
        // Each of these resolves to a path the daemon answers with 200 when the
        // id is pasted into the URL as is, so a wrong id would look attached.
        for id in [
            format!("{OTHER_SESSION}/events"),
            format!("{OTHER_SESSION}#note"),
            format!("{UNKNOWN_SESSION}/../{OTHER_SESSION}"),
        ] {
            let (state, active, _) =
                attach_from_current_session(&format!("/attach {id}"), fcode_tui::Locale::En);
            assert_current_session_kept(&state, active.as_deref());
            assert!(
                state.status.starts_with("attach failed: "),
                "{id}: {}",
                state.status
            );
        }
    }

    #[test]
    fn attach_messages_follow_the_selected_language() {
        let status = |line: &str| {
            attach_from_current_session(line, fcode_tui::Locale::Tr)
                .0
                .status
        };
        let tr = fcode_tui::i18n::strings(fcode_tui::Locale::Tr);
        assert_eq!(status("/attach"), tr.attach_usage);
        assert_eq!(
            status(&format!("/attach {OTHER_SESSION}")),
            tr.attach_done.replace("{session}", OTHER_SESSION)
        );
        assert_eq!(
            status(&format!("/attach {UNKNOWN_SESSION}")),
            tr.attach_failed
                .replace("{error}", "daemon HTTP 404: session does not exist")
        );
    }

    #[test]
    fn disconnect_id_cannot_reach_another_daemon_route() {
        // Pasted as is, this id turns "remove a provider" into "delete a session".
        let (_, _, requests) = attach_from_current_session(
            &format!("/disconnect ../sessions/{OTHER_SESSION}"),
            fcode_tui::Locale::En,
        );
        assert_eq!(
            requests,
            [format!(
                "DELETE /api/v1/providers/..%2Fsessions%2F{OTHER_SESSION} HTTP/1.1"
            )]
        );
    }

    #[test]
    fn handoff_keeps_the_session_id_in_its_own_path_segment() {
        let (runtime, _, tx, active) = fixture();
        let (client, requests) = attach_daemon();
        let mut state = AppState {
            session: Some("a/b?c#d".to_string()),
            ..AppState::default()
        };
        dispatch_slash("/handoff next", &mut state, &runtime, &client, &tx, &active)
            .expect("handoff");
        assert_eq!(
            *requests.lock().expect("request log"),
            ["POST /api/v1/sessions/a%2Fb%3Fc%23d/handoff HTTP/1.1"]
        );
    }

    #[test]
    fn disconnect_refuses_dot_ids() {
        for id in [".", ".."] {
            let (state, _, requests) =
                attach_from_current_session(&format!("/disconnect {id}"), fcode_tui::Locale::En);
            assert_eq!(
                state.status,
                format!("disconnect failed: invalid id `{id}`")
            );
            assert!(requests.is_empty(), "id `{id}` sent {requests:?}");
        }
    }
}
