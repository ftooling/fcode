// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Daemon snapshot reducers and formatting helpers.

use super::*;

fn normalize_verification_status(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "passed" | "pass" => "passed".to_string(),
        "failed" | "fail" | "failure" => "failed".to_string(),
        _ => "not_checked".to_string(),
    }
}

fn parse_verification_checks(checks: &[Value]) -> Vec<VerificationCheckView> {
    checks
        .iter()
        .map(|check| VerificationCheckView {
            name: check["name"].as_str().unwrap_or("check").to_string(),
            program: check["program"].as_str().unwrap_or("").to_string(),
            args: check["args"]
                .as_array()
                .map(|args| {
                    args.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            passed: check["passed"].as_bool().unwrap_or(false),
            duration_ms: check["duration_ms"].as_u64().unwrap_or(0),
            output: check["output"].as_str().unwrap_or("").to_string(),
        })
        .collect()
}

fn verification_note(
    strings: &Strings,
    status: &str,
    checks: &[VerificationCheckView],
    attempt: u64,
    max_attempts: u64,
) -> String {
    let mut note = match status {
        "passed" => format!("{} ({attempt}/{max_attempts})", strings.verification_passed),
        "failed" => format!("{} ({attempt}/{max_attempts})", strings.verification_failed),
        _ => strings.verification_not_checked.to_string(),
    };
    for check in checks {
        let command = if check.args.is_empty() {
            check.program.clone()
        } else {
            format!("{} {}", check.program, check.args.join(" "))
        };
        note.push_str(&format!(
            "\n  {} {} · {} ({} ms)",
            if check.passed { "✓" } else { "✗" },
            check.name,
            command,
            check.duration_ms
        ));
        if !check.passed {
            for line in check.output.lines().take(3) {
                note.push_str(&format!("\n    {}", line.trim()));
            }
        }
    }
    note
}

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
                if let Some(text) = self.deferred_retry_status.take() {
                    self.status = text.clone();
                    self.live_retry_status = Some(text);
                }
            } else {
                // A summary that says idle while this client's own turn just
                // started can be older than the local turn; retain both
                // pending flags and the live retry footer until it settles.
                let stale_idle = status == "idle"
                    && self.local_pending
                    && self.animation.elapsed().as_secs() <= 5;
                if !stale_idle {
                    self.clear_live_retry_status();
                    if status == "idle" {
                        // If a terminal PromptDone frame was dropped under
                        // backpressure, the daemon's idle projection eventually wins.
                        self.pending = false;
                        self.local_pending = false;
                    }
                }
            }
        }
        // A summary fetched before newer journal events may describe an older
        // verification state; never let it overwrite events already applied.
        let summary_is_current = summary["last_seq"]
            .as_u64()
            .is_none_or(|seq| seq >= self.last_seq);
        if summary_is_current
            && let Some(status) = summary["verification_status"]
                .as_str()
                .or_else(|| summary["verificationStatus"].as_str())
        {
            self.verification_status = normalize_verification_status(status);
            let checks = summary
                .get("verification_checks")
                .or_else(|| summary.get("verificationChecks"))
                .and_then(Value::as_array);
            self.verification_checks = checks.map_or_else(Vec::new, |checks| {
                parse_verification_checks(checks.as_slice())
            });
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

    /// Maximum number of finished turns remembered for delta reconciliation.
    const FINALIZED_TURNS: usize = 32;

    /// Marks a turn as finished so a late delta cannot reopen it.
    fn finalize_turn(&mut self, turn_id: &str) {
        if self.is_finalized_turn(turn_id) {
            return;
        }
        if self.finalized_turns.len() == Self::FINALIZED_TURNS {
            self.finalized_turns.pop_front();
        }
        self.finalized_turns.push_back(turn_id.to_string());
    }

    /// Ends the provisional stream. Its turn becomes finished, so a delta that
    /// only that turn can name can no longer create or extend a bubble.
    pub fn close_streaming_turn(&mut self) {
        if let Some(turn_id) = self.streaming_turn.take() {
            self.finalize_turn(&turn_id);
        }
        self.streaming_provisional = false;
    }

    /// Whether a durable terminal event for `turn_id` was already applied.
    fn is_finalized_turn(&self, turn_id: &str) -> bool {
        self.finalized_turns
            .iter()
            .any(|known| known.as_str() == turn_id)
    }

    /// Clears every provisional-stream state, used when the transcript resets.
    fn reset_stream_state(&mut self) {
        self.streaming_provisional = false;
        self.streaming_turn = None;
        self.finalized_turns.clear();
        // Error suppression is scoped to one transcript: a pending note from
        // the previous session must never silence a matching error elsewhere.
        self.last_prompt_error = None;
        self.live_retry_status = None;
        self.deferred_retry_status = None;
    }

    /// Append one live assistant delta to the provisional assistant message.
    ///
    /// Deltas and durable events arrive through independent tasks, so a delta
    /// whose turn already finished durably is dropped: appending it would append
    /// text to an answer the client has already settled.
    pub fn apply_assistant_delta(
        &mut self,
        turn_id: Option<&str>,
        text: &str,
        reasoning: Option<&str>,
    ) {
        let has_reasoning = reasoning.is_some_and(|value| !value.is_empty());
        if text.is_empty() && !has_reasoning {
            return;
        }
        if let Some(turn_id) = turn_id
            && self.is_finalized_turn(turn_id)
        {
            return;
        }
        self.clear_live_retry_status();
        let last_is_assistant = self
            .messages
            .last()
            .is_some_and(|message| message.role == Role::Assistant);
        // Runs are matched by turn id, and an unknown id on either side joins
        // the in-flight run instead of splitting one answer across bubbles.
        let same_turn = match (self.streaming_turn.as_deref(), turn_id) {
            (Some(current), Some(incoming)) => current == incoming,
            (None, _) | (_, None) => true,
        } && self.streaming_provisional
            && last_is_assistant;
        if !same_turn {
            // A provisional bubble for another turn is settled as-is instead of
            // mixing two turns into one message.
            self.messages.push(Message::assistant());
            self.streaming_provisional = true;
            self.streaming_turn = turn_id.map(str::to_string);
        } else if self.streaming_turn.is_none() {
            self.streaming_turn = turn_id.map(str::to_string);
        }
        if let Some(last) = self.messages.last_mut() {
            last.text.push_str(text);
            if let Some(reasoning) = reasoning.filter(|value| !value.is_empty()) {
                last.reasoning
                    .get_or_insert_with(String::new)
                    .push_str(reasoning);
            }
        }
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
                    self.clear_live_retry_status();
                    // A new user message closes the provisional stream of the
                    // previous turn. A stream that belongs to this same turn
                    // (deltas raced ahead of the durable event) must keep
                    // streaming, or the answer would freeze mid-turn.
                    let message_turn = data["turn_id"].as_str();
                    let streaming_turn = self.streaming_turn.clone();
                    let same_stream = matches!(
                        (streaming_turn.as_deref(), message_turn),
                        (Some(streaming), Some(turn)) if streaming == turn
                    );
                    if !same_stream {
                        match streaming_turn.as_deref() {
                            Some(_) => self.close_streaming_turn(),
                            None => self.streaming_provisional = false,
                        }
                    }
                    let user_message = Message {
                        role: Role::User,
                        text: data["text"].as_str().unwrap_or("").to_string(),
                        reasoning: None,
                        reasoning_open: false,
                        tools: Vec::new(),
                        model: None,
                        usage: None,
                    };
                    if same_stream
                        && self
                            .messages
                            .last()
                            .is_some_and(|message| message.role == Role::Assistant)
                    {
                        // The trailing bubble belongs to this very turn: the
                        // journal orders the user row before the answer, so
                        // insert it under the bubble and keep the stream tail.
                        let bubble = self.messages.pop();
                        self.messages.push(user_message);
                        if let Some(bubble) = bubble {
                            self.messages.push(bubble);
                        }
                    } else {
                        self.messages.push(user_message);
                    }
                    self.verification_status = "not_checked".to_string();
                    self.verification_checks.clear();
                    self.follow = true;
                }
                Some("assistant_message") => {
                    self.clear_live_retry_status();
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
                    let turn_id = data["turn_id"].as_str();
                    // The provisional bubble is only replaced by the durable
                    // message of the turn it is streaming, and only that
                    // message ends the stream. A durable message for another
                    // (older) turn may still be catching up from the journal:
                    // it must never overwrite the live bubble nor finalize
                    // the turn that is still streaming.
                    let ends_stream = self
                        .streaming_turn
                        .as_deref()
                        .is_none_or(|streaming| turn_id.is_none_or(|turn| turn == streaming));
                    let provisional = self.streaming_provisional && ends_stream;
                    if let Some(turn_id) = turn_id {
                        self.finalize_turn(turn_id);
                    }
                    if ends_stream {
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
                        self.close_streaming_turn();
                    } else {
                        // The journal orders the older answer before the turn
                        // that is already streaming live; insert it under the
                        // live bubble so the transcript keeps journal order.
                        let bubble = if self.streaming_provisional
                            && self
                                .messages
                                .last()
                                .is_some_and(|last| last.role == Role::Assistant)
                        {
                            self.messages.pop()
                        } else {
                            None
                        };
                        self.messages.push(Message {
                            role: Role::Assistant,
                            text,
                            reasoning,
                            reasoning_open: false,
                            tools: Vec::new(),
                            model: data["model"].as_str().map(str::to_string),
                            usage,
                        });
                        if let Some(bubble) = bubble {
                            self.messages.push(bubble);
                        }
                    }
                    self.follow = true;
                }
                Some("tool_call_requested") => {
                    self.clear_live_retry_status();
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
                    self.clear_live_retry_status();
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
                Some("step_completed") => {
                    self.clear_live_retry_status();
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
                Some("notice") => {
                    if let Some(text) = data["text"]
                        .as_str()
                        .filter(|value| !value.trim().is_empty())
                    {
                        let notice = Message {
                            role: Role::System,
                            text: text.to_string(),
                            reasoning: None,
                            reasoning_open: false,
                            tools: Vec::new(),
                            model: None,
                            usage: None,
                        };
                        if self.streaming_provisional
                            && self
                                .messages
                                .last()
                                .is_some_and(|last| last.role == Role::Assistant)
                        {
                            // Deltas can race ahead of the polled journal
                            // notice. Keep the open provisional bubble last so
                            // the next delta and the turn's durable message
                            // still bind to it instead of stranding a partial
                            // answer below the notice.
                            let bubble = self.messages.pop();
                            self.messages.push(notice);
                            if let Some(bubble) = bubble {
                                self.messages.push(bubble);
                            }
                        } else {
                            self.messages.push(notice);
                        }
                        self.follow = true;
                    }
                }
                Some("turn_cancelled") => {
                    self.clear_live_retry_status();
                    if let Some(turn_id) = data["turn_id"].as_str() {
                        self.finalize_turn(turn_id);
                    }
                    self.close_streaming_turn();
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
                Some("provider_retry") => {
                    let attempt = data["attempt"].as_u64().unwrap_or(1);
                    let max_attempts = data["max_attempts"].as_u64().unwrap_or(attempt);
                    let delay_ms = data["delay_ms"].as_u64().unwrap_or(0);
                    let reason = data["reason"].as_str().unwrap_or("provider error");
                    let turn_id = data["turn_id"].as_str();
                    let text = format!(
                        "retrying in {:.1}s (attempt {attempt}/{max_attempts}): {reason}",
                        delay_ms as f64 / 1000.0
                    );
                    // The retry note is historical transcript data, but the
                    // footer wait status belongs only to the turn still in
                    // flight; replaying an old notice must not resurrect it.
                    if self.retry_event_is_live(turn_id) {
                        self.deferred_retry_status = None;
                        self.status = text.clone();
                        self.live_retry_status = Some(text.clone());
                    } else if !self.streaming_provisional {
                        // The selected session's summary may still be on its
                        // way; keep the newest replayed notice so an active
                        // summary can promote it, while an idle summary drops it.
                        // A retry from another turn must not be deferred while a
                        // live stream is already open.
                        self.deferred_retry_status = Some(text.clone());
                    }
                    self.push_retry_note(text);
                }
                Some("turn_paused") => {
                    self.clear_live_retry_status();
                    if let Some(turn_id) = data["turn_id"].as_str() {
                        self.finalize_turn(turn_id);
                    }
                    self.close_streaming_turn();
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
                Some("verification_completed") => {
                    let status = normalize_verification_status(
                        data["status"].as_str().unwrap_or("not_checked"),
                    );
                    let checks = data["checks"]
                        .as_array()
                        .map(|checks| parse_verification_checks(checks))
                        .unwrap_or_default();
                    self.verification_status = status.clone();
                    self.verification_checks = checks.clone();
                    let attempt = data["attempt"].as_u64().unwrap_or(1).max(1);
                    let max_attempts = data["max_attempts"]
                        .as_u64()
                        .unwrap_or(attempt)
                        .max(attempt);
                    let note = verification_note(self.t(), &status, &checks, attempt, max_attempts);
                    self.push_system(note);
                }
                Some("error") => {
                    self.clear_live_retry_status();
                    // An error has no turn id, so the turn that was streaming
                    // is the one this error terminated: closing it stops a
                    // straggler delta from reopening a bubble for a finished
                    // turn. Whether a live bubble was open is captured first:
                    // it distinguishes this client's own settled stream from
                    // another client's newer turn.
                    let had_live_bubble = self.streaming_provisional;
                    self.close_streaming_turn();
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
                    // The failed prompt's PromptDone may already have shown the
                    // very same message before this durable event arrived.
                    let suppressed_by_prompt =
                        self.last_prompt_error.as_deref() == Some(text.as_str());
                    let already_shown = suppressed_by_prompt
                        || self
                            .messages
                            .last()
                            .is_some_and(|last| last.role == Role::Error && last.text == text);
                    self.last_prompt_error = None;
                    if suppressed_by_prompt {
                        // The note was rendered before the provisional bubble
                        // (the only position that kept late deltas binding to
                        // it). Journal order puts the error after the settled
                        // answer, so move that note to the transcript end -
                        // but never past a bubble that is still streaming:
                        // another client may have started a newer turn in this
                        // session, and an old error must stay above its live
                        // reply.
                        if !had_live_bubble
                            && let Some(index) = self.messages.iter().rposition(|message| {
                                message.role == Role::Error && message.text == text
                            })
                            && index + 1 < self.messages.len()
                        {
                            let note = self.messages.remove(index);
                            self.messages.push(note);
                        }
                    } else if !already_shown {
                        self.messages.push(Message {
                            role: Role::Error,
                            text,
                            reasoning: None,
                            reasoning_open: false,
                            tools: Vec::new(),
                            model: None,
                            usage: None,
                        });
                    }
                    self.follow = true;
                }
                Some("approval_requested") => {
                    self.clear_live_retry_status();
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
                    self.clear_live_retry_status();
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
                    self.clear_live_retry_status();
                    self.close_streaming_turn();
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
        self.clear_active_vertical();
        self.last_seq = 0;
        self.pending = false;
        self.local_pending = false;
        self.workspace_confirmed = false;
        self.reset_stream_state();
        self.tokens_in = 0;
        self.tokens_out = 0;
        self.verification_status = "not_checked".to_string();
        self.verification_checks.clear();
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
        self.clear_active_vertical();
        self.diff_open = true;
        self.approval = None;
        self.approval_inspect = false;
        self.last_seq = 0;
        self.pending = false;
        self.local_pending = false;
        self.workspace_confirmed = false;
        self.reset_stream_state();
        self.tokens_in = 0;
        self.tokens_out = 0;
        self.verification_status = "not_checked".to_string();
        self.verification_checks.clear();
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

    /// Clear the footer wait line once progress, completion or idle supersedes
    /// it. A newer status written by another UI path is left untouched.
    fn clear_live_retry_status(&mut self) {
        self.deferred_retry_status = None;
        if let Some(text) = self.live_retry_status.take()
            && self.status == text
        {
            self.status.clear();
        }
    }

    /// Whether a retry event belongs to a turn this client is actively
    /// following rather than to historical journal replay.
    fn retry_event_is_live(&self, turn_id: Option<&str>) -> bool {
        if self.streaming_provisional {
            return match (self.streaming_turn.as_deref(), turn_id) {
                (Some(current), Some(incoming)) => current == incoming,
                (Some(_), None) => false,
                (None, _) => true,
            };
        }
        self.pending || self.local_pending || self.session_status == "active"
    }

    /// Push a provider retry note before an open provisional bubble so the
    /// live answer stays the transcript tail and late deltas bind to it.
    fn push_retry_note(&mut self, text: String) {
        let message = Message {
            role: Role::System,
            text,
            reasoning: None,
            reasoning_open: false,
            tools: Vec::new(),
            model: None,
            usage: None,
        };
        if self.streaming_provisional
            && self
                .messages
                .last()
                .is_some_and(|last| last.role == Role::Assistant)
        {
            let bubble = self.messages.pop();
            self.messages.push(message);
            if let Some(bubble) = bubble {
                self.messages.push(bubble);
            }
        } else {
            self.messages.push(message);
        }
        self.follow = true;
    }

    /// Push a local system note.
    pub fn push_system(&mut self, text: impl Into<String>) {
        let message = Message {
            role: Role::System,
            text: text.into(),
            reasoning: None,
            reasoning_open: false,
            tools: Vec::new(),
            model: None,
            usage: None,
        };
        if self.streaming_provisional
            && self
                .messages
                .last()
                .is_some_and(|last| last.role == Role::Assistant)
        {
            // Keep the live bubble last so its durable answer still replaces
            // the provisional message instead of being appended after a note.
            let bubble = self.messages.pop();
            self.messages.push(message);
            if let Some(bubble) = bubble {
                self.messages.push(bubble);
            }
        } else {
            self.messages.push(message);
        }
        self.follow = true;
    }

    /// Push a local error note.
    pub fn push_error(&mut self, text: impl Into<String>) {
        let message = Message {
            role: Role::Error,
            text: text.into(),
            reasoning: None,
            reasoning_open: false,
            tools: Vec::new(),
            model: None,
            usage: None,
        };
        if self.streaming_provisional
            && self
                .messages
                .last()
                .is_some_and(|last| last.role == Role::Assistant)
        {
            // A provisional stream is still open (its durable closing event
            // has not arrived). Keep the live bubble last: deltas that are
            // already on the wire and the turn's own durable message must
            // still find and bind to the bubble, not to a note behind it.
            let bubble = self.messages.pop();
            self.messages.push(message);
            if let Some(bubble) = bubble {
                self.messages.push(bubble);
            }
        } else {
            self.messages.push(message);
        }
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
        .or_else(|| arguments["name"].as_str())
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
    fn tool_target_reads_skill_name_arguments() {
        assert_eq!(
            tool_target(&serde_json::json!({"name": "review-guide"})),
            "review-guide"
        );
    }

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
    fn notice_events_render_as_system_messages() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "notice",
                "data": { "text": "workspace instruction file `AGENTS.md` was truncated" }
            }
        })]);
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].role, Role::System);
        assert!(state.messages[0].text.contains("truncated"));
        assert!(state.follow);
    }

    #[test]
    fn notice_inserted_before_open_provisional_bubble_keeps_it_streaming() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.apply_assistant_delta(Some("t1"), "Hel", None);
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "notice",
                "data": { "text": "workspace instruction file `AGENTS.md` was truncated" }
            }
        })]);
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[0].role, Role::System);
        assert!(state.messages[0].text.contains("truncated"));
        assert_eq!(state.messages[1].role, Role::Assistant);
        assert_eq!(state.messages[1].text, "Hel");
        assert!(state.streaming_provisional, "the stream stays open");
        assert!(state.follow);

        state.apply_assistant_delta(Some("t1"), "lo", None);
        assert_eq!(
            state.messages.len(),
            2,
            "the next delta appends to the same provisional bubble"
        );
        assert_eq!(state.messages[1].text, "Hello");

        state.apply_session_events(&[serde_json::json!({
            "seq": 2,
            "kind": {
                "type": "assistant_message",
                "data": { "turn_id": "t1", "text": "Hello" }
            }
        })]);
        assert_eq!(
            state.messages.len(),
            2,
            "the durable answer replaces the provisional bubble in place"
        );
        assert_eq!(state.messages[0].role, Role::System);
        assert_eq!(state.messages[1].role, Role::Assistant);
        assert_eq!(state.messages[1].text, "Hello");
        assert!(!state.streaming_provisional);
    }

    #[test]
    fn streaming_deltas_are_replaced_by_final_assistant_message() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            selection_generation: 7,
            ..AppState::default()
        };
        state.apply_assistant_delta(Some("t1"), "Hel", None);
        state.apply_assistant_delta(Some("t1"), "lo", Some("think "));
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

    #[test]
    fn late_deltas_for_a_finalized_turn_cannot_reopen_the_answer() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.apply_assistant_delta(Some("t1"), "Hello", None);
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "assistant_message", "data": { "turn_id": "t1", "text": "Hello" } }
        })]);
        state.apply_assistant_delta(Some("t1"), " STALE", None);
        assert_eq!(state.messages.len(), 1);
        assert_eq!(
            state.messages[0].text, "Hello",
            "deltas for a durably finished turn must be dropped"
        );

        // A different turn still streams into its own bubble.
        state.apply_assistant_delta(Some("t2"), "Next", None);
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[1].text, "Next");
    }

    #[test]
    fn deltas_mixing_turns_split_bubbles_and_unknown_ids_adopt_the_run() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        // Deltas without turn ids join the run that is already open.
        state.apply_assistant_delta(None, "He", None);
        state.apply_assistant_delta(Some("t1"), "llo", None);
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].text, "Hello");
        // A delta naming another turn starts a separate bubble instead of
        // mixing two answers together.
        state.apply_assistant_delta(Some("t2"), "Other", None);
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[0].text, "Hello");
        assert_eq!(state.messages[1].text, "Other");
    }

    #[test]
    fn assistant_deltas_no_longer_force_scroll_follow() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.follow = false;
        state.apply_assistant_delta(Some("t1"), "quiet", None);
        assert!(
            !state.follow,
            "a token delta must not drag a scrolled-up user back down"
        );
        assert_eq!(state.messages[0].text, "quiet");
    }

    #[test]
    fn durable_message_from_another_turn_does_not_overwrite_the_stream() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.apply_assistant_delta(Some("t2"), "Live answer", None);
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "assistant_message", "data": { "turn_id": "t1", "text": "Old turn" } }
        })]);
        let live = state
            .messages
            .iter()
            .any(|message| message.text == "Live answer");
        assert!(live, "the live turn's bubble must survive");
        let other = state
            .messages
            .iter()
            .any(|message| message.text == "Old turn");
        assert!(other, "the durable message is still recorded");
    }

    #[test]
    fn cancelled_turn_rejects_its_late_deltas() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.apply_assistant_delta(Some("t1"), "partial", None);
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "turn_cancelled", "data": { "turn_id": "t1", "reason": "user" } }
        })]);
        assert!(!state.streaming_provisional);
        state.apply_assistant_delta(Some("t1"), " late", None);
        assert!(
            state
                .messages
                .iter()
                .all(|message| !message.text.contains("late")),
            "a cancelled turn must not accept more streamed text"
        );
    }

    #[test]
    fn user_message_of_the_streaming_turn_does_not_freeze_it() {
        // Deltas can race ahead of the durable user_message for the same turn;
        // that event must not close the stream that belongs to its own turn.
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.apply_assistant_delta(Some("t1"), "Hel", None);
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "user_message", "data": { "turn_id": "t1", "text": "prompt" } }
        })]);
        assert!(state.streaming_provisional, "the stream stays open");
        state.apply_assistant_delta(Some("t1"), "lo", None);
        assert_eq!(state.messages.last().expect("bubble").text, "Hello");
    }

    fn rendered_text(state: &AppState) -> String {
        state
            .transcript_lines(80)
            .iter()
            .flat_map(|line| line.spans.iter())
            .map(|span| span.content.clone().into_owned())
            .collect()
    }

    #[test]
    fn the_streaming_label_never_marks_a_non_assistant_message() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.apply_assistant_delta(Some("t1"), "answer", None);
        assert!(
            rendered_text(&state).contains("streaming"),
            "the live assistant bubble carries the label"
        );
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "error", "data": { "error": { "message": "boom", "code": "backend" } } }
        })]);
        // Simulate a stale flag: even then, a trailing error note must not be
        // rendered as if it were streaming.
        state.streaming_provisional = true;
        assert_eq!(
            state.messages.last().expect("error note").role,
            Role::Error,
            "the error event ended the provisional stream"
        );
        assert!(
            !rendered_text(&state).contains("streaming"),
            "only an assistant bubble can carry the streaming label"
        );
    }

    #[test]
    fn a_durable_message_of_an_older_turn_cannot_finalize_the_running_stream() {
        // SSE deltas for the new turn can race ahead of the poller applying
        // the previous turn's durable answer. That older message must land in
        // journal order under the live bubble and must not finalize the turn
        // that is still streaming.
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.apply_assistant_delta(Some("t2"), "t2 live", None);
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "assistant_message", "data": { "turn_id": "t1", "text": "t1 durable" } }
        })]);
        let texts: Vec<&str> = state
            .messages
            .iter()
            .map(|message| message.text.as_str())
            .collect();
        assert_eq!(
            texts,
            vec!["t1 durable", "t2 live"],
            "the older answer lands above the live bubble"
        );
        assert!(state.streaming_provisional, "the running stream stays open");
        state.apply_assistant_delta(Some("t2"), " tail", None);
        assert_eq!(state.messages.last().expect("bubble").text, "t2 live tail");
        state.apply_assistant_delta(Some("t1"), " stale", None);
        assert!(
            state
                .messages
                .iter()
                .all(|message| !message.text.contains("stale")),
            "the finalized turn cannot extend any bubble"
        );
        state.apply_session_events(&[serde_json::json!({
            "seq": 2,
            "kind": { "type": "assistant_message", "data": { "turn_id": "t2", "text": "t2 live tail" } }
        })]);
        assert_eq!(state.messages.len(), 2, "no duplicate answer for t2");
        assert!(!state.streaming_provisional);
    }

    #[test]
    fn a_repeat_of_the_last_error_note_is_not_shown_twice() {
        // The prompt response already shows the failure when the poller then
        // delivers the same durable error; the transcript keeps one note.
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        let event = serde_json::json!({
            "seq": 1,
            "kind": { "type": "error", "data": { "error": { "message": "backend exploded", "code": "backend" } } }
        });
        state.apply_session_events(std::slice::from_ref(&event));
        state.apply_session_events(&[event]);
        let errors = state
            .messages
            .iter()
            .filter(|message| message.role == Role::Error)
            .count();
        assert_eq!(errors, 1);
    }

    #[test]
    fn error_suppression_does_not_follow_into_another_session() {
        // The suppression marker belongs to one transcript. After switching
        // sessions, a matching durable error in the new session must render.
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "error", "data": { "error": { "message": "backend exploded", "code": "backend" } } }
        })]);
        assert_eq!(
            state
                .messages
                .iter()
                .filter(|message| message.role == Role::Error)
                .count(),
            1
        );
        state.last_prompt_error = Some("backend exploded".to_string());
        state.switch_session("s2".to_string());
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "error", "data": { "error": { "message": "backend exploded", "code": "backend" } } }
        })]);
        assert_eq!(
            state
                .messages
                .iter()
                .filter(|message| message.role == Role::Error)
                .count(),
            1,
            "the new session's identical error must not be suppressed by the old transcript"
        );
    }

    #[test]
    fn an_old_error_note_stays_above_another_turns_live_reply() {
        // This client's t1 failed (note shown by the prompt response, and the
        // stream waits for the durable error). Meanwhile another client
        // started t2 in the same session and its live bubble must not end up
        // below the older failure note when that error settles.
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.apply_assistant_delta(Some("t1"), "t1 partial", None);
        state.push_error("backend exploded");
        state.last_prompt_error = Some("backend exploded".to_string());
        state.apply_assistant_delta(Some("t2"), "t2 live", None);
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": { "type": "error", "data": { "error": { "message": "backend exploded", "code": "backend" } } }
        })]);
        let error_at = state
            .messages
            .iter()
            .position(|message| message.role == Role::Error)
            .expect("the failure note");
        let live_at = state
            .messages
            .iter()
            .rposition(|message| message.role == Role::Assistant && message.text == "t2 live")
            .expect("the newer turn's reply");
        assert!(
            error_at < live_at,
            "an older failure note must not move past another client's newer reply"
        );
        assert_eq!(
            state
                .messages
                .iter()
                .filter(|message| message.role == Role::Error)
                .count(),
            1,
            "the durable error is still deduped against the shown note"
        );
    }

    #[test]
    fn verification_completed_not_checked_is_never_shown_as_verified() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            locale: crate::i18n::Locale::En,
            ..AppState::default()
        };
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "verification_completed",
                "data": {
                    "turn_id": "t1",
                    "attempt": 1,
                    "max_attempts": 1,
                    "status": "not_checked",
                    "checks": []
                }
            }
        })]);
        assert_eq!(state.verification_status, "not_checked");
        assert!(state.verification_checks.is_empty());
        assert_eq!(state.verification_badge().0, "Not checked");
        state.set_status("turn completed");
        let (label, _, _) = state.companion_state();
        assert_eq!(label, "not checked");
        assert!(
            state
                .messages
                .last()
                .expect("note")
                .text
                .contains("verification · not checked")
        );
    }

    #[test]
    fn current_summary_clears_stale_checks_when_list_is_omitted() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            verification_status: "failed".to_string(),
            verification_checks: vec![VerificationCheckView {
                name: "tests".to_string(),
                program: "cargo".to_string(),
                args: vec!["test".to_string()],
                passed: false,
                duration_ms: 10,
                output: "old failure".to_string(),
            }],
            last_seq: 5,
            ..AppState::default()
        };

        state.apply_summary(&serde_json::json!({
            "last_seq": 6,
            "verification_status": "not_checked"
        }));

        assert_eq!(state.verification_status, "not_checked");
        assert!(state.verification_checks.is_empty());
    }

    #[test]
    fn session_changes_clear_active_vertical_ownership_and_extensions() {
        let mut state = AppState {
            session: Some("a".to_string()),
            active_vertical: Some("Pack A".to_string()),
            active_vertical_id: Some("pack-a".to_string()),
            active_vertical_accent: Some("#E5484D".to_string()),
            active_mode: Some("focus".to_string()),
            status_pills: vec![StatusPill {
                id: "health".to_string(),
                label: "Health".to_string(),
                text: "ok".to_string(),
                tone: "ok".to_string(),
                ok: true,
            }],
            status_pills_error: Some("stale error".to_string()),
            pack_settings: vec![PackSetting {
                key: "endpoint".to_string(),
                label: "Endpoint".to_string(),
                kind: "string".to_string(),
                value: "https://a.test".to_string(),
                persisted: true,
            }],
            pack_settings_error: Some("stale settings error".to_string()),
            ..AppState::default()
        };
        state.switch_session("b".to_string());
        assert_eq!(state.active_vertical, None);
        assert_eq!(state.active_vertical_id, None);
        assert_eq!(state.active_vertical_accent, None);
        assert_eq!(state.active_mode, None);
        assert!(state.status_pills.is_empty());
        assert_eq!(state.status_pills_error, None);
        assert!(state.pack_settings.is_empty());
        assert_eq!(state.pack_settings_error, None);

        state.active_vertical = Some("Pack B".to_string());
        state.active_vertical_id = Some("pack-b".to_string());
        state.active_vertical_accent = Some("#30A46C".to_string());
        state.active_mode = Some("review".to_string());
        state.status_pills = vec![StatusPill {
            id: "health".to_string(),
            label: "Health".to_string(),
            text: "ok".to_string(),
            tone: "ok".to_string(),
            ok: true,
        }];
        state.pack_settings = vec![PackSetting {
            key: "retries".to_string(),
            label: "Retries".to_string(),
            kind: "number".to_string(),
            value: "3".to_string(),
            persisted: true,
        }];
        state.start_draft();
        assert_eq!(state.active_vertical, None);
        assert_eq!(state.active_vertical_id, None);
        assert_eq!(state.active_vertical_accent, None);
        assert_eq!(state.active_mode, None);
        assert!(state.status_pills.is_empty());
        assert!(state.pack_settings.is_empty());
    }

    #[test]
    fn provider_retry_event_formats_wait_attempt_and_reason() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            pending: true,
            ..AppState::default()
        };
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "provider_retry",
                "data": {
                    "turn_id": "t1",
                    "attempt": 2,
                    "max_attempts": 3,
                    "delay_ms": 1300,
                    "reason": "rate limited (HTTP 429)"
                }
            }
        })]);
        let note = state.messages.last().expect("retry note");
        assert_eq!(note.role, Role::System);
        assert_eq!(
            note.text,
            "retrying in 1.3s (attempt 2/3): rate limited (HTTP 429)"
        );
        assert_eq!(state.status, note.text);
        assert!(
            state.pending,
            "retry status must not settle the active turn"
        );
    }

    #[test]
    fn verification_completed_shows_passed_and_failed_checks() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            locale: crate::i18n::Locale::En,
            ..AppState::default()
        };
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "verification_completed",
                "data": {
                    "turn_id": "t1",
                    "attempt": 1,
                    "max_attempts": 2,
                    "status": "failed",
                    "checks": [{
                        "name": "tests",
                        "program": "cargo",
                        "args": ["test"],
                        "passed": false,
                        "exit_code": 101,
                        "duration_ms": 12,
                        "output": "test failed"
                    }]
                }
            }
        })]);
        assert_eq!(state.verification_status, "failed");
        assert_eq!(state.verification_checks.len(), 1);
        assert_eq!(state.verification_badge().0, "Verification failed");
        let note = &state.messages.last().expect("note").text;
        assert!(note.contains("verification · failed (1/2)"), "{note}");
        assert!(note.contains("✗ tests · cargo test (12 ms)"), "{note}");
        assert!(note.contains("test failed"), "{note}");
        assert_eq!(state.companion_state().0, "verification failed");

        state.apply_summary(&serde_json::json!({
            "id": "s1",
            "status": "idle",
            "verification_status": "passed",
            "verification_checks": [{
                "name": "tests",
                "program": "cargo",
                "args": ["test"],
                "passed": true,
                "duration_ms": 8,
                "output": "ok"
            }]
        }));
        assert_eq!(state.verification_status, "passed");
        assert_eq!(state.verification_badge().0, "Verified");
        assert_eq!(state.companion_state().0, "verified");
    }

    #[test]
    fn historical_provider_retry_replay_does_not_restore_footer_wait_status() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            session_status: "idle".to_string(),
            ..AppState::default()
        };
        let initial_status = state.status.clone();
        state.apply_session_events(&[
            serde_json::json!({
                "seq": 1,
                "kind": {
                    "type": "provider_retry",
                    "data": {
                        "turn_id": "t1",
                        "attempt": 2,
                        "max_attempts": 3,
                        "delay_ms": 1300,
                        "reason": "rate limited (HTTP 429)"
                    }
                }
            }),
            serde_json::json!({
                "seq": 2,
                "kind": {
                    "type": "assistant_message",
                    "data": { "turn_id": "t1", "text": "done", "model": "mock/model" }
                }
            }),
        ]);
        state.apply_summary(&serde_json::json!({ "status": "idle" }));
        assert!(
            state
                .messages
                .iter()
                .any(|message| message.role == Role::System
                    && message.text.starts_with("retrying in 1.3s")),
            "historical retry notes remain in the transcript"
        );
        assert_eq!(
            state.status, initial_status,
            "replaying history must not show a live retrying footer"
        );
    }

    #[test]
    fn stale_idle_summary_preserves_live_retry_status() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            session_status: "active".to_string(),
            pending: true,
            local_pending: true,
            ..AppState::default()
        };
        state.animation.turn_started = Some(std::time::Instant::now());
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "provider_retry",
                "data": {
                    "turn_id": "t1",
                    "attempt": 2,
                    "max_attempts": 3,
                    "delay_ms": 1300,
                    "reason": "rate limited (HTTP 429)"
                }
            }
        })]);
        assert_eq!(
            state.live_retry_status.as_deref(),
            Some("retrying in 1.3s (attempt 2/3): rate limited (HTTP 429)")
        );
        state.apply_summary(&serde_json::json!({ "status": "idle" }));
        assert!(state.pending, "stale idle summary must keep the local turn");
        assert!(state.local_pending);
        assert_eq!(
            state.live_retry_status.as_deref(),
            Some("retrying in 1.3s (attempt 2/3): rate limited (HTTP 429)"),
            "stale idle summary must keep the live retry footer"
        );
        assert!(state.status.starts_with("retrying in 1.3s"));
    }

    #[test]
    fn stale_retry_for_an_old_turn_is_not_deferred_while_another_turn_streams() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            ..AppState::default()
        };
        state.apply_assistant_delta(Some("t2"), "t2 live", None);
        assert!(state.streaming_provisional);
        let initial_status = state.status.clone();
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "provider_retry",
                "data": {
                    "turn_id": "t1",
                    "attempt": 2,
                    "max_attempts": 3,
                    "delay_ms": 1300,
                    "reason": "rate limited (HTTP 429)"
                }
            }
        })]);
        assert_eq!(state.deferred_retry_status, None);
        assert_eq!(state.live_retry_status, None);
        assert_eq!(state.status, initial_status);
        state.apply_summary(&serde_json::json!({ "status": "active" }));
        assert_eq!(state.deferred_retry_status, None);
        assert_eq!(state.live_retry_status, None);
        assert_eq!(
            state.status, initial_status,
            "a stale retry from t1 must not surface while t2 is streaming"
        );
    }

    #[test]
    fn replayed_active_summary_surfaces_live_retry_but_idle_does_not() {
        let mut active = AppState::default();
        active.switch_session("s1".to_string());
        active.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "provider_retry",
                "data": {
                    "turn_id": "t1",
                    "attempt": 2,
                    "max_attempts": 3,
                    "delay_ms": 1300,
                    "reason": "rate limited (HTTP 429)"
                }
            }
        })]);
        assert!(
            !active.status.contains("retrying"),
            "loading session defers the replayed wait status"
        );
        active.apply_summary(&serde_json::json!({ "status": "active" }));
        assert!(active.pending);
        assert_eq!(
            active.live_retry_status.as_deref(),
            Some("retrying in 1.3s (attempt 2/3): rate limited (HTTP 429)")
        );
        assert!(active.status.starts_with("retrying in 1.3s"));

        let mut completed = AppState::default();
        completed.switch_session("s2".to_string());
        completed.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "provider_retry",
                "data": {
                    "turn_id": "t1",
                    "attempt": 2,
                    "max_attempts": 3,
                    "delay_ms": 1300,
                    "reason": "rate limited (HTTP 429)"
                }
            }
        })]);
        let initial_status = completed.status.clone();
        completed.apply_summary(&serde_json::json!({ "status": "idle" }));
        assert_eq!(completed.live_retry_status, None);
        assert_eq!(completed.status, initial_status);
        assert!(
            completed
                .messages
                .iter()
                .any(|message| message.role == Role::System
                    && message.text.starts_with("retrying in 1.3s")),
            "historical retry note remains in the transcript"
        );
    }

    #[test]
    fn live_retry_status_clears_on_progress_and_completion() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            session_status: "active".to_string(),
            pending: true,
            ..AppState::default()
        };
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "provider_retry",
                "data": {
                    "turn_id": "t1",
                    "attempt": 2,
                    "max_attempts": 3,
                    "delay_ms": 500,
                    "reason": "rate limited (HTTP 429)"
                }
            }
        })]);
        assert!(state.status.starts_with("retrying in 0.5s"));
        state.apply_assistant_delta(Some("t1"), "partial", None);
        assert!(
            !state.status.contains("retrying"),
            "a live delta supersedes the wait status: {:?}",
            state.status
        );

        state.apply_session_events(&[serde_json::json!({
            "seq": 2,
            "kind": {
                "type": "provider_retry",
                "data": {
                    "turn_id": "t1",
                    "attempt": 3,
                    "max_attempts": 3,
                    "delay_ms": 500,
                    "reason": "rate limited (HTTP 429)"
                }
            }
        })]);
        assert!(state.status.starts_with("retrying in 0.5s"));
        state.apply_session_events(&[serde_json::json!({
            "seq": 3,
            "kind": {
                "type": "assistant_message",
                "data": { "turn_id": "t1", "text": "final", "model": "mock/model" }
            }
        })]);
        assert!(
            !state.status.contains("retrying"),
            "completion must clear the wait status: {:?}",
            state.status
        );
    }

    #[test]
    fn retry_note_is_inserted_before_an_open_provisional_bubble() {
        let mut state = AppState {
            session: Some("s1".to_string()),
            session_status: "active".to_string(),
            pending: true,
            ..AppState::default()
        };
        state.apply_assistant_delta(Some("t1"), "first partial", None);
        state.apply_session_events(&[serde_json::json!({
            "seq": 1,
            "kind": {
                "type": "provider_retry",
                "data": {
                    "turn_id": "t1",
                    "attempt": 2,
                    "max_attempts": 3,
                    "delay_ms": 500,
                    "reason": "transport"
                }
            }
        })]);
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[0].role, Role::System);
        assert!(state.messages[0].text.starts_with("retrying in 0.5s"));
        assert_eq!(state.messages[1].role, Role::Assistant);
        assert_eq!(state.messages[1].text, "first partial");

        state.apply_assistant_delta(Some("t1"), " continued", None);
        assert_eq!(state.messages.len(), 2, "no second partial bubble");
        assert_eq!(state.messages[1].text, "first partial continued");
        assert!(state.streaming_provisional);

        state.apply_session_events(&[serde_json::json!({
            "seq": 2,
            "kind": {
                "type": "assistant_message",
                "data": { "turn_id": "t1", "text": "first partial continued", "model": "mock/model" }
            }
        })]);
        assert_eq!(state.messages.len(), 2, "retry note plus one final bubble");
        assert_eq!(state.messages[0].role, Role::System);
        assert_eq!(state.messages[1].role, Role::Assistant);
        assert_eq!(state.messages[1].text, "first partial continued");
        assert!(!state.streaming_provisional);
        assert!(
            state
                .messages
                .iter()
                .filter(|message| message.role == Role::Assistant)
                .count()
                == 1,
            "the provisional bubble must not be stranded"
        );
    }
}
