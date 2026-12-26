// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Daemon snapshot reducers and formatting helpers.

use super::*;

impl AppState {
    /// Apply a session summary object.
    pub fn apply_summary(&mut self, summary: &Value) {
        if let Some(id) = summary["id"].as_str() {
            self.session = Some(id.to_string());
        }
        if let Some(model) = summary["model"].as_str() {
            self.model = model.to_string();
        }
        if let Some(title) = summary["title"].as_str() {
            self.title = title.to_string();
        }
        if let Some(cwd) = summary["cwd"].as_str() {
            self.workspace = cwd.to_string();
            self.workspace_confirmed = true;
        }
        if let Some(status) = summary["status"].as_str() {
            self.session_status = status.to_string();
            if status == "active" {
                self.pending = true;
            } else if status == "idle"
                && (!self.local_pending || self.animation.elapsed().as_secs() > 5)
            {
                // If a terminal PromptDone frame was dropped under
                // backpressure, the daemon's idle projection eventually wins.
                self.pending = false;
                self.local_pending = false;
            }
        }
    }

    /// Apply provider readiness.
    pub fn apply_providers(&mut self, value: &Value) {
        let mut rows = Vec::new();
        for provider in value["builtin"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(value["custom"].as_array().into_iter().flatten())
        {
            rows.push(ProviderRow {
                id: provider["id"].as_str().unwrap_or("").to_string(),
                ready: provider["ready"].as_bool().unwrap_or(false),
                builtin: provider["builtin"].as_bool().unwrap_or(false),
            });
        }
        self.providers = rows;
    }

    /// Apply the model catalog.
    pub fn apply_models(&mut self, value: &Value) {
        self.models = value["models"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|model| ModelRow {
                route: model["route"].as_str().unwrap_or("").to_string(),
                capability: model["capability"].as_str().unwrap_or("").to_string(),
                ready: model["ready"].as_bool().unwrap_or(false),
            })
            .collect();
    }

    /// Apply the session list.
    pub fn apply_sessions(&mut self, value: &Value) {
        self.sessions = value["sessions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|session| SessionRow {
                id: session["id"].as_str().unwrap_or("").to_string(),
                parent: session["parent_id"].as_str().map(str::to_string),
                title: session["title"].as_str().unwrap_or("").to_string(),
                status: session["status"].as_str().unwrap_or("").to_string(),
                model: session["model"].as_str().unwrap_or("").to_string(),
                last_seq: session["last_seq"].as_u64().unwrap_or(0),
            })
            .collect();
    }

    /// Append one live assistant delta to the provisional assistant message.
    pub fn apply_assistant_delta(&mut self, text: &str, reasoning: Option<&str>) {
        let has_reasoning = reasoning.is_some_and(|value| !value.is_empty());
        if text.is_empty() && !has_reasoning {
            return;
        }
        let append_to_last = self.streaming_provisional
            && self
                .messages
                .last()
                .is_some_and(|message| message.role == Role::Assistant);
        if !append_to_last {
            self.messages.push(Message::assistant());
            self.streaming_provisional = true;
        }
        if let Some(last) = self.messages.last_mut() {
            last.text.push_str(text);
            if let Some(reasoning) = reasoning.filter(|value| !value.is_empty()) {
                last.reasoning
                    .get_or_insert_with(String::new)
                    .push_str(reasoning);
            }
        }
        self.follow = true;
    }

    /// Apply durable session events in sequence order.
    pub fn apply_session_events(&mut self, events: &[Value]) {
        for event in events {
            let seq = event["seq"].as_u64().unwrap_or(self.last_seq);
            if seq <= self.last_seq {
                continue;
            }
            self.last_seq = seq;
            let kind = &event["kind"];
            let data = &kind["data"];
            match kind["type"].as_str() {
                Some("session_started") => {
                    if let Some(model) = data["model"].as_str() {
                        self.model = model.to_string();
                    }
                    if let Some(title) = data["title"].as_str() {
                        self.title = title.to_string();
                    }
                    if let Some(cwd) = data["cwd"].as_str() {
                        self.workspace = cwd.to_string();
                        self.workspace_confirmed = true;
                        self.branch = detect_branch(cwd);
                    }
                }
                Some("session_renamed") => {
                    if let Some(title) = data["title"].as_str() {
                        self.title = title.to_string();
                        if let Some(session) = self.session.as_deref()
                            && let Some(row) =
                                self.sessions.iter_mut().find(|row| row.id == session)
                        {
                            row.title = title.to_string();
                        }
                    }
                }
                Some("user_message") => {
                    self.streaming_provisional = false;
                    self.messages.push(Message {
                        role: Role::User,
                        text: data["text"].as_str().unwrap_or("").to_string(),
                        reasoning: None,
                        reasoning_open: false,
                        tools: Vec::new(),
                        model: None,
                        usage: None,
                    });
                    self.follow = true;
                }
                Some("assistant_message") => {
                    let usage = data.get("usage").filter(|value| !value.is_null());
                    let usage = usage.map(|usage| {
                        format!(
                            "{} in · {} out",
                            usage["input_tokens"].as_u64().unwrap_or(0),
                            usage["output_tokens"].as_u64().unwrap_or(0)
                        )
                    });
                    if let Some(usage) = data.get("usage").filter(|value| !value.is_null()) {
                        let input = usage["input_tokens"].as_u64().unwrap_or(0);
                        let output = usage["output_tokens"].as_u64().unwrap_or(0);
                        self.tokens_in = self.tokens_in.saturating_add(input);
                        self.tokens_out = self.tokens_out.saturating_add(output);
                        self.animation.tokens = self
                            .animation
                            .tokens
                            .saturating_add(input.saturating_add(output));
                    }
                    let reasoning = data["reasoning"].as_str().map(str::to_string);
                    let text = data["text"].as_str().unwrap_or("").to_string();
                    let provisional = self.streaming_provisional;
                    if let Some(last) = self.messages.last_mut()
                        && last.role == Role::Assistant
                        && (last.text.is_empty() || provisional)
                    {
                        last.text = text;
                        last.reasoning = reasoning;
                        last.model = data["model"].as_str().map(str::to_string);
                        last.usage = usage;
                    } else {
                        self.messages.push(Message {
                            role: Role::Assistant,
                            text,
                            reasoning,
                            reasoning_open: false,
                            tools: Vec::new(),
                            model: data["model"].as_str().map(str::to_string),
                            usage,
                        });
                    }
                    self.streaming_provisional = false;
                    self.follow = true;
                }
                Some("tool_call_requested") => {
                    let call_id = data["call_id"].as_str().unwrap_or("").to_string();
                    let tool = data["tool"].as_str().unwrap_or("tool").to_string();
                    let target = tool_target(&data["arguments"]);
                    let index = match self
                        .messages
                        .iter()
                        .rposition(|message| message.role == Role::Assistant)
                    {
                        Some(index) => index,
                        None => {
                            self.messages.push(Message::assistant());
                            self.messages.len() - 1
                        }
                    };
                    self.messages[index].tools.push(ToolCard {
                        call_id,
                        tool,
                        target,
                        ok: None,
                        output: String::new(),
                    });
                    self.follow = true;
                }
                Some("tool_call_completed") => {
                    let call_id = data["call_id"].as_str().unwrap_or("");
                    let ok = data["ok"].as_bool().unwrap_or(false);
                    let output = data["output"].as_str().unwrap_or("").to_string();
                    for message in self.messages.iter_mut().rev() {
                        if let Some(tool) = message
                            .tools
                            .iter_mut()
                            .rev()
                            .find(|tool| tool.call_id == call_id)
                        {
                            tool.ok = Some(ok);
                            tool.output = output.clone();
                            if matches!(tool.tool.as_str(), "edit_file" | "write_file") {
                                self.diff = parse_diff(&output);
                                self.diff_open = !self.diff.is_empty();
                            }
                            break;
                        }
                    }
                    self.follow = true;
                }
                Some("model_changed") => {
                    if let Some(to) = data["to"].as_str() {
                        let from = data["from"].as_str().unwrap_or("?");
                        self.model = to.to_string();
                        // Only announce a real model ID change; permission-mode
                        // switches must never produce `model switched · X → X`.
                        if from != to {
                            self.messages.push(Message {
                                role: Role::System,
                                text: format!("model switched · {from} → {to}"),
                                reasoning: None,
                                reasoning_open: false,
                                tools: Vec::new(),
                                model: None,
                                usage: None,
                            });
                        }
                    }
                }
                Some("session_branched") => {
                    self.messages.push(Message {
                        role: Role::System,
                        text: format!("branched from {}", data["parent"].as_str().unwrap_or("?")),
                        reasoning: None,
                        reasoning_open: false,
                        tools: Vec::new(),
                        model: None,
                        usage: None,
                    });
                }
                Some("turn_cancelled") => {
                    for message in &mut self.messages {
                        for tool in &mut message.tools {
                            if tool.ok.is_none() {
                                tool.ok = Some(false);
                                tool.output = "cancelled".to_string();
                            }
                        }
                    }
                    self.messages.push(Message {
                        role: Role::System,
                        text: "turn cancelled".to_string(),
                        reasoning: None,
                        reasoning_open: false,
                        tools: Vec::new(),
                        model: None,
                        usage: None,
                    });
                    self.follow = true;
                }
                Some("turn_paused") => {
                    let limit = data["step_limit"].as_u64().unwrap_or(0);
                    for message in &mut self.messages {
                        for tool in &mut message.tools {
                            if tool.ok.is_none() {
                                tool.ok = Some(false);
                                tool.output = "paused at step limit".to_string();
                            }
                        }
                    }
                    self.messages.push(Message {
                        role: Role::System,
                        text: format!(
                            "paused at step limit {limit} · type /continue to resume from the saved context"
                        ),
                        reasoning: None,
                        reasoning_open: false,
                        tools: Vec::new(),
                        model: None,
                        usage: None,
                    });
                    self.session_status = "idle".to_string();
                    self.pending = false;
                    self.local_pending = false;
                    self.follow = true;
                }
                Some("error") => {
                    for message in &mut self.messages {
                        for tool in &mut message.tools {
                            if tool.ok.is_none() {
                                tool.ok = Some(false);
                                tool.output = "failed before completion".to_string();
                            }
                        }
                    }
                    let raw = data["error"]["message"].as_str().unwrap_or("agent error");
                    let text = crate::i18n::localize_spend_cap(self.locale, raw)
                        .unwrap_or_else(|| raw.to_string());
                    self.messages.push(Message {
                        role: Role::Error,
                        text,
                        reasoning: None,
                        reasoning_open: false,
                        tools: Vec::new(),
                        model: None,
                        usage: None,
                    });
                    self.follow = true;
                }
                Some("approval_requested") => {
                    self.approval = Some(ApprovalCard {
                        approval_id: data["approval_id"].as_str().unwrap_or("").to_string(),
                        kind: data["kind"].as_str().unwrap_or("other").to_string(),
                        summary: data["summary"].as_str().unwrap_or("").to_string(),
                        state: "pending".to_string(),
                        arguments: data.get("arguments").cloned().unwrap_or(Value::Null),
                    });
                    self.session_status = "awaiting_approval".to_string();
                    self.status =
                        "approval required · a allow · s allow session · d deny · i inspect"
                            .to_string();
                }
                Some("approval_resolved") => {
                    let id = data["approval_id"].as_str().unwrap_or("");
                    if self
                        .approval
                        .as_ref()
                        .is_some_and(|card| card.approval_id == id)
                    {
                        let decision = data["decision"].as_str().unwrap_or("deny");
                        let note = match decision {
                            "approve_for_session" => "approval: allowed for session",
                            "approve" => "approval: allowed once",
                            _ => "approval: denied",
                        };
                        self.approval = None;
                        self.approval_inspect = false;
                        if self.session_status == "awaiting_approval" {
                            self.session_status =
                                if self.pending { "active" } else { "idle" }.to_string();
                        }
                        self.messages.push(Message {
                            role: Role::System,
                            text: note.to_string(),
                            reasoning: None,
                            reasoning_open: false,
                            tools: Vec::new(),
                            model: None,
                            usage: None,
                        });
                        self.follow = true;
                    }
                }
                Some("session_ended") => {
                    self.session_status = "ended".to_string();
                }
                _ => {}
            }
        }
    }

    /// Reset the transcript when switching sessions.
    pub fn switch_session(&mut self, session: String) {
        if self.session.as_deref() == Some(session.as_str()) {
            return;
        }
        self.selection_generation = self.selection_generation.saturating_add(1);
        self.session = Some(session);
        self.messages.clear();
        self.diff.clear();
        self.session_mcp = None;
        self.last_seq = 0;
        self.pending = false;
        self.local_pending = false;
        self.workspace_confirmed = false;
        self.streaming_provisional = false;
        self.tokens_in = 0;
        self.tokens_out = 0;
        self.session_status = "loading".to_string();
        self.status = "session switched".to_string();
    }

    /// Reset to a clean draft workspace without creating a session.
    pub fn start_draft(&mut self) {
        self.selection_generation = self.selection_generation.saturating_add(1);
        self.session = None;
        self.messages.clear();
        self.diff.clear();
        self.session_mcp = None;
        self.diff_open = true;
        self.approval = None;
        self.approval_inspect = false;
        self.last_seq = 0;
        self.pending = false;
        self.local_pending = false;
        self.workspace_confirmed = false;
        self.streaming_provisional = false;
        self.tokens_in = 0;
        self.tokens_out = 0;
        self.title = "new session".to_string();
        self.session_status = "draft".to_string();
        self.status = "draft workspace · a session is created on the first message".to_string();
    }

    /// Apply a swarm run view.
    pub fn apply_swarm(&mut self, view: &Value) {
        if view.is_null() {
            return;
        }
        let run_id = view["id"].as_str().unwrap_or("").to_string();
        if run_id.is_empty() {
            return;
        }
        let mut swarm = SwarmState {
            run_id: run_id.clone(),
            goal: view["goal"].as_str().unwrap_or("").to_string(),
            status: view["status"].as_str().unwrap_or("running").to_string(),
            ..SwarmState::default()
        };
        let mut agents: BTreeMap<String, AgentRow> = BTreeMap::new();
        if let Some(events) = view["events"].as_array() {
            swarm.events = events.len();
            for event in events {
                let kind = &event["kind"];
                let data = &kind["data"];
                match kind["type"].as_str() {
                    Some("agent_spawned") => {
                        if let Some(id) = data["agent_id"].as_str() {
                            agents.insert(
                                id.to_string(),
                                AgentRow {
                                    id: id.to_string(),
                                    role: data["role"].as_str().unwrap_or("agent").to_string(),
                                    model: data["model"].as_str().unwrap_or("").to_string(),
                                    state: "spawned".to_string(),
                                    detail: String::new(),
                                    worktree: data["worktree"].as_str().map(str::to_string),
                                    ok: None,
                                },
                            );
                        }
                    }
                    Some("agent_state_changed") => {
                        if let Some(agent) =
                            data["agent_id"].as_str().and_then(|id| agents.get_mut(id))
                        {
                            agent.state = data["state"].as_str().unwrap_or("").to_string();
                            agent.detail = data["detail"].as_str().unwrap_or("").to_string();
                        }
                    }
                    Some("agent_message") => {
                        let from_id = data["from"].as_str().unwrap_or("");
                        let to_id = data["to"].as_str();
                        if let Some(agent) = agents.get_mut(from_id) {
                            agent.detail = data["text"].as_str().unwrap_or("").to_string();
                        }
                        let from = agents
                            .get(from_id)
                            .map(|agent| agent.role.clone())
                            .unwrap_or_else(|| from_id.to_string());
                        let to = to_id
                            .and_then(|id| agents.get(id))
                            .map(|agent| agent.role.clone())
                            .unwrap_or_else(|| "all".to_string());
                        swarm.messages.push(SwarmMessage {
                            from,
                            to,
                            text: data["text"].as_str().unwrap_or("").to_string(),
                            seq: event["seq"].as_u64().unwrap_or(0),
                        });
                    }
                    Some("plan_proposed") => {
                        swarm.plan_tasks = data["tasks"].as_u64().unwrap_or(0) as usize;
                    }
                    Some("critic_reviewed") => {
                        swarm.critic = Some(format!(
                            "{} · {}",
                            if data["approved"].as_bool().unwrap_or(false) {
                                "approved"
                            } else {
                                "veto"
                            },
                            data["notes"].as_str().unwrap_or("")
                        ));
                    }
                    Some("file_touched") => {
                        if let Some(path) = data["path"].as_str() {
                            swarm.files.push(path.to_string());
                        }
                    }
                    Some("conflict_detected") => {
                        if let Some(path) = data["path"].as_str() {
                            swarm.conflicts.push(path.to_string());
                        }
                    }
                    Some("agent_completed") => {
                        if let Some(agent) =
                            data["agent_id"].as_str().and_then(|id| agents.get_mut(id))
                        {
                            agent.ok = Some(data["ok"].as_bool().unwrap_or(false));
                            agent.detail = data["summary"].as_str().unwrap_or("").to_string();
                        }
                    }
                    _ => {}
                }
            }
        }
        swarm.agents = agents.into_values().collect();
        swarm.files.sort();
        swarm.files.dedup();
        self.swarm = Some(swarm);
    }

    /// Push a local system note.
    pub fn push_system(&mut self, text: impl Into<String>) {
        self.messages.push(Message {
            role: Role::System,
            text: text.into(),
            reasoning: None,
            reasoning_open: false,
            tools: Vec::new(),
            model: None,
            usage: None,
        });
        self.follow = true;
    }

    /// Push a local error note.
    pub fn push_error(&mut self, text: impl Into<String>) {
        self.messages.push(Message {
            role: Role::Error,
            text: text.into(),
            reasoning: None,
            reasoning_open: false,
            tools: Vec::new(),
            model: None,
            usage: None,
        });
        self.follow = true;
    }

    /// Cycle and toggle individual reasoning blocks.
    ///
    /// Each `Ctrl+R` moves to the next block that has reasoning, closes the
    /// previous one, and toggles the selected block. This makes every reasoning
    /// block reachable instead of only the newest one.
    pub fn toggle_reasoning(&mut self) {
        let indices = self
            .messages
            .iter()
            .enumerate()
            .filter(|(_, message)| message.reasoning.is_some())
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if indices.is_empty() {
            return;
        }
        let current = indices
            .iter()
            .position(|index| self.messages[*index].reasoning_open)
            .unwrap_or(indices.len() - 1);
        let next = (current + 1) % indices.len();
        for index in &indices {
            self.messages[*index].reasoning_open = false;
        }
        self.messages[indices[next]].reasoning_open = true;
        self.status = format!("reasoning block {}/{}", next + 1, indices.len());
    }

    /// Advance the animation clock and keep the turn timer truthful.
    pub fn tick_animation(&mut self) {
        let (label, _, _) = self.companion_state();
        let phase = self
            .messages
            .last()
            .and_then(|message| {
                message
                    .tools
                    .iter()
                    .rev()
                    .find(|tool| tool.ok.is_none())
                    .map(|tool| tool.tool.clone())
            })
            .unwrap_or_else(|| label.to_string());
        self.animation.sync(self.pending, phase);
        self.animation.advance();
    }

    /// Clear the approval card after the daemon accepted a decision.
    pub fn resolve_approval(&mut self, decision: &str) {
        if self.approval.is_none() {
            return;
        }
        let note = match decision {
            "approve_for_session" => "approval: allowed for session",
            "approve" => "approval: allowed once",
            _ => "approval: denied",
        };
        self.approval = None;
        self.approval_inspect = false;
        if self.session_status == "awaiting_approval" {
            self.session_status = if self.pending { "active" } else { "idle" }.to_string();
        }
        self.status = format!("approval sent · {decision}");
        self.push_system(note);
    }

    /// Approve the pending card for this turn.
    pub fn approve(&mut self) {
        if let Some(card) = &mut self.approval {
            card.state = "approved".into();
            self.status = "approved · this request".into();
        }
    }

    /// Deny the pending card.
    pub fn deny(&mut self) {
        if let Some(card) = &mut self.approval {
            card.state = "denied".into();
            self.status = "denied · model will be told".into();
        }
    }

    /// Approve for the session.
    pub fn approve_session(&mut self) {
        if let Some(card) = &mut self.approval {
            card.state = "approved_for_session".into();
            self.status = "approved · rest of session".into();
        }
    }
}

/// Directory entries for the workspace picker.
#[must_use]
pub fn directory_entries(path: &std::path::Path) -> Vec<String> {
    let mut entries = vec!["[ open this workspace ]".to_string(), "..".to_string()];
    let Ok(read_dir) = std::fs::read_dir(path) else {
        return entries;
    };
    let mut dirs = read_dir
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().to_string();
            (!matches!(name.as_str(), ".git" | "target" | "node_modules")).then_some(name)
        })
        .collect::<Vec<_>>();
    dirs.sort_by_key(|name| name.to_ascii_lowercase());
    entries.extend(dirs);
    entries
}

pub(crate) fn detect_branch(cwd: &str) -> String {
    let cwd = std::path::Path::new(cwd);
    let dot_git = cwd.join(".git");
    let git_dir = if dot_git.is_dir() {
        dot_git
    } else if let Ok(text) = std::fs::read_to_string(&dot_git) {
        text.trim()
            .strip_prefix("gitdir:")
            .map(|path| cwd.join(path.trim()))
            .unwrap_or(dot_git)
    } else {
        return "not a git repo".to_string();
    };
    std::fs::read_to_string(git_dir.join("HEAD"))
        .ok()
        .and_then(|head| {
            head.trim()
                .strip_prefix("ref: refs/heads/")
                .map(str::to_string)
        })
        .unwrap_or_else(|| "detached".to_string())
}

pub(crate) fn tool_target(arguments: &Value) -> String {
    arguments["path"]
        .as_str()
        .or_else(|| arguments["query"].as_str())
        .or_else(|| arguments["program"].as_str())
        .unwrap_or("")
        .to_string()
}

pub(crate) fn parse_diff(output: &str) -> Vec<DiffLine> {
    output
        .lines()
        .filter_map(|line| {
            let trimmed = line.trim_start();
            let (marker, text) = if let Some(text) = trimmed.strip_prefix("+ ") {
                ('+', text)
            } else {
                ('-', trimmed.strip_prefix("- ")?)
            };
            let (old_line, new_line, text) =
                text.split_once(" | ")
                    .map_or((None, None, text), |(prefix, rest)| {
                        if prefix.chars().all(|ch| ch.is_ascii_digit()) {
                            let number = prefix.parse::<u32>().ok();
                            match marker {
                                '-' => (number, None, rest),
                                '+' => (None, number, rest),
                                _ => (number, number, rest),
                            }
                        } else {
                            (None, None, text)
                        }
                    });
            Some(DiffLine {
                marker,
                text: text.to_string(),
                old_line,
                new_line,
            })
        })
        .take(50)
        .collect()
}

pub(crate) fn short_model(model: &str) -> String {
    model.split_once('/').map_or_else(
        || model.to_string(),
        |(provider, rest)| format!("{provider}/{}", rest.split('/').next_back().unwrap_or(rest)),
    )
}

pub(crate) fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_string();
    }
    let mut text = value.chars().take(max).collect::<String>();
    text.push('…');
    text
}

pub(crate) fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut lines = Vec::new();
    for raw in text.lines() {
        if raw.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut current_len = 0usize;
        for word in raw.split_inclusive(' ') {
            let word_len = word.chars().count();
            if word_len > width {
                for ch in word.chars() {
                    if current_len >= width {
                        lines.push(current.trim_end().to_string());
                        current.clear();
                        current_len = 0;
                    }
                    current.push(ch);
                    current_len += 1;
                }
                continue;
            }
            if current_len + word_len > width && !current.is_empty() {
                lines.push(current.trim_end().to_string());
                current.clear();
                current_len = 0;
            }
            current.push_str(word);
            current_len += word_len;
        }
        if !current.is_empty() {
            lines.push(current.trim_end().to_string());
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_hard_breaks_an_unbroken_token() {
        let long = "x".repeat(30);
        let lines = wrap(&format!("prefix {long} suffix"), 10);
        assert!(lines.len() >= 4, "lines: {lines:?}");
        for line in &lines {
            assert!(
                line.chars().count() <= 10 || line.trim().is_empty(),
                "line exceeded width: {line:?}"
            );
        }
    }

    #[test]
    fn external_session_rename_updates_active_session_tree_row() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            sessions: vec![SessionRow {
                id: "s1".to_string(),
                parent: None,
                title: "New session".to_string(),
                status: "idle".to_string(),
                model: "mock/model".to_string(),
                last_seq: 0,
            }],
            ..AppState::default()
        };
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "session_renamed",
                "data": { "title": "Renamed elsewhere", "origin": "manual" }
            }
        })]);
        assert_eq!(state.title, "Renamed elsewhere");
        assert_eq!(state.sessions[0].title, "Renamed elsewhere");
    }

    #[test]
    fn streaming_deltas_are_replaced_by_final_assistant_message() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            selection_generation: 7,
            ..AppState::default()
        };
        state.apply_assistant_delta("Hel", None);
        state.apply_assistant_delta("lo", Some("think "));
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].text, "Hello");
        assert_eq!(state.messages[0].reasoning.as_deref(), Some("think "));
        assert!(state.streaming_provisional);
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "assistant_message",
                "data": {
                    "text": "Hello",
                    "reasoning": "think ",
                    "model": "mock/model"
                }
            }
        })]);
        assert_eq!(
            state.messages.len(),
            1,
            "final message replaces provisional"
        );
        assert_eq!(state.messages[0].text, "Hello");
        assert_eq!(state.messages[0].model.as_deref(), Some("mock/model"));
        assert!(!state.streaming_provisional);
    }
}
