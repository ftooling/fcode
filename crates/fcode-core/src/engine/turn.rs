// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Foreground turn execution and journal event publication.

use super::*;

/// Per-call attempt accounting that survives failures and cancellation.
///
/// Retry notices only announce an upcoming attempt before its wait starts. An
/// attempt counts once the backend reports that it actually started, so a
/// governor rejection after the announcement is never counted.
#[derive(Debug, Default)]
struct AttemptTracker {
    state: std::sync::Mutex<AttemptState>,
}

#[derive(Debug, Default)]
struct AttemptState {
    known: u32,
}

impl AttemptTracker {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn record_started(&self, attempt: u32) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.known = state.known.max(attempt.max(1));
    }

    fn finish_success(&self, reported: u32) -> u32 {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        reported.max(1).max(state.known)
    }

    fn finish_error(&self) -> u32 {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.known
    }

    fn finish_cancelled(&self) -> u32 {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.known
    }
}

type RetryJournalSink = Arc<dyn Fn(RetryNotice) + Send + Sync>;

fn tracked_retry_sink(tracker: &Arc<AttemptTracker>, journal: &RetryJournalSink) -> RetrySink {
    let tracker = Arc::clone(tracker);
    let journal = Arc::clone(journal);
    Arc::new(move |event: RetryEvent| match event {
        RetryEvent::Wait(notice) => journal(notice),
        RetryEvent::AttemptStarted { attempt } => tracker.record_started(attempt),
    })
}

/// Tool-less instruction appended for the graceful wrap-up turn.
const WRAP_UP_INSTRUCTION: &str = "The tool step budget for this turn is exhausted. Do not call any tools. Write a concise progress summary of what you found and did, the current state, and the next concrete steps so the user can continue in a new turn.";

/// Abort a spawned backend task and wait until its future has been dropped.
///
/// Aborting only marks the task cancelled: a task that is already running a
/// synchronous delta callback keeps publishing until that callback returns and
/// its future is finally dropped. Joining the aborted handle therefore makes
/// every delta the backend still publishes land *before* the terminal
/// cancellation event, so a client can never receive text after `TurnCancelled`.
async fn abort_and_join<T>(task: &mut tokio::task::JoinHandle<T>) {
    task.abort();
    let _ = task.await;
}

/// Journals the text the client actually streamed when a turn ends without a
/// complete assistant reply, so the partial answer the client already shows
/// is the durable truth for every client after a reload. As much text as the
/// journal frame budget allows is preserved; only what cannot fit is dropped.
pub(super) fn partial_events_locked(
    projected: &mut fcode_protocol::SessionSummary,
    turn_id: TurnId,
    state: &TurnState,
    events: &mut Vec<fcode_protocol::SessionEvent>,
) -> Result<(), CoreError> {
    let text = state
        .streamed
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if text.is_empty() {
        return Ok(());
    }
    let model = state.model_name();
    // Fit-to-budget: try the full text, then halve it while the journal
    // frame rejects it, so a partial that fits is preserved verbatim.
    let mut limit = text.chars().count();
    while limit > 0 {
        let kind = SessionEventKind::AssistantMessage {
            turn_id,
            text: truncate(&text, limit),
            reasoning: None,
            model: model.clone(),
            usage: None,
        };
        match next_event(projected, kind) {
            Ok(event) => {
                events.push(event);
                return Ok(());
            }
            // Halving converges: an empty draft must never block the turn's
            // own terminal event.
            Err(CoreError::EventTooLarge(_)) => limit /= 2,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

impl SessionEngine {
    fn delta_sink(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        state: &Arc<TurnState>,
    ) -> DeltaSink {
        let engine = self.clone();
        let streamed = Arc::clone(state);
        Arc::new(move |delta: ModelDelta| {
            let has_reasoning = delta
                .reasoning
                .as_deref()
                .is_some_and(|reasoning| !reasoning.is_empty());
            if delta.text.is_empty() && !has_reasoning {
                return;
            }
            if !delta.text.is_empty() {
                streamed
                    .streamed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push_str(&delta.text);
            }
            engine.publish_delta(session_id, turn_id, delta.text, delta.reasoning);
        })
    }

    pub(super) async fn run_turn(&self, request: TurnRequest) -> Result<TurnOutcome, CoreError> {
        let TurnRequest {
            session_id,
            turn_id,
            text,
            images,
            gate,
            state,
            max_steps,
            max_tokens,
            model_override,
            max_turn_cost_usd,
            max_session_cost_usd,
            instruction_working_dir,
        } = request;
        let mut verification_status = VerificationStatus::NotChecked;
        let mut verification_checks: Vec<VerificationCheckResult> = Vec::new();
        let session_options = self.session_options(session_id);
        let (summary, history) = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let summary = store.session(session_id)?;
            let history = load_history(&store, session_id)?;
            (summary, history)
        };
        let workspace_instructions = if session_options.workspace_instructions == Some(false)
            || self.is_remote_session(session_id)
        {
            None
        } else {
            let root = Path::new(&summary.cwd);
            let found = match instruction_working_dir.as_deref() {
                Some(working_dir) if working_dir != root => {
                    crate::instructions::discover_workspace_instructions_from_root(
                        root,
                        working_dir,
                    )
                }
                _ => crate::instructions::discover_workspace_instructions(root),
            };
            for warning in &found.warnings {
                tracing::warn!(%session_id, "{warning}");
            }
            if found.is_empty() { None } else { Some(found) }
        };
        let instruction_notices = workspace_instructions
            .as_ref()
            .map(crate::instructions::WorkspaceInstructions::user_notices)
            .unwrap_or_default();
        let workspace_baseline = match self.preflight_workspace(session_id, &summary.cwd).await {
            Ok(baseline) => baseline,
            Err(error) => {
                if gate.is_cancelled() {
                    self.finalize_cancelled(session_id, turn_id, &state)?;
                    return Ok(cancelled_outcome(
                        turn_id,
                        0,
                        0,
                        None,
                        verification_status,
                        verification_checks.clone(),
                    ));
                }
                let protocol = error.protocol_error();
                let _transition = self
                    .inner
                    .transition
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let store = self
                    .inner
                    .store
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut projected = store.session(session_id)?;
                if !projected.status.is_terminal() {
                    let event = next_event(
                        &mut projected,
                        SessionEventKind::Error {
                            error: protocol.clone(),
                        },
                    )?;
                    store.append_event_and_summary(&event, &projected)?;
                    self.publish_event(JournalUpdate {
                        event,
                        summary: projected,
                    })?;
                }
                return Err(error);
            }
        };
        let first_user_turn = history
            .iter()
            .all(|turn| turn.role != crate::backend::ModelRole::User);
        let manually_renamed = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.latest_title_origin(session_id)? == Some(TitleOrigin::Manual)
        };
        let provisional = if first_user_turn
            && !manually_renamed
            && is_untitled_title(&summary.title, &summary.cwd)
        {
            let source = if text.trim().is_empty() && !images.is_empty() {
                "Image prompt".to_string()
            } else {
                text.clone()
            };
            let candidate = provisional_title(&source, &summary.cwd);
            (candidate != UNTITLED_TITLE).then_some(candidate)
        } else {
            None
        };
        let mut provisional_applied = false;
        let turn_model;
        {
            let _transition = self
                .inner
                .transition
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let (mut updates, rename_update, resolved_model) = {
                let store = self
                    .inner
                    .store
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut projected = store.session(session_id)?;
                if projected.status.is_terminal() {
                    return Err(CoreError::SessionClosed(session_id));
                }
                projected.status = SessionStatus::Active;
                let mut updates = Vec::new();
                if let Some(requested) = model_override.as_deref()
                    && !requested.trim().is_empty()
                    && requested != projected.model
                {
                    let from = projected.model.clone();
                    projected.model = requested.to_string();
                    let event = append_locked(
                        &store,
                        &mut projected,
                        SessionEventKind::ModelChanged {
                            from,
                            to: requested.to_string(),
                        },
                    )?;
                    updates.push(JournalUpdate {
                        event,
                        summary: projected.clone(),
                    });
                }
                projected.verification_status = VerificationStatus::NotChecked;
                projected.verification_checks.clear();
                let event = append_locked(
                    &store,
                    &mut projected,
                    SessionEventKind::UserMessage {
                        turn_id,
                        text: text.clone(),
                    },
                )?;
                updates.push(JournalUpdate {
                    event,
                    summary: projected.clone(),
                });
                for notice in &instruction_notices {
                    let event = append_locked(
                        &store,
                        &mut projected,
                        SessionEventKind::Notice {
                            text: notice.clone(),
                        },
                    )?;
                    updates.push(JournalUpdate {
                        event,
                        summary: projected.clone(),
                    });
                }
                let rename_update = if let Some(title) = provisional.clone()
                    && store.latest_title_origin(session_id)? != Some(TitleOrigin::Manual)
                {
                    projected.title = title.clone();
                    let event = append_locked(
                        &store,
                        &mut projected,
                        SessionEventKind::SessionRenamed {
                            title,
                            origin: TitleOrigin::Provisional,
                        },
                    )?;
                    Some(JournalUpdate {
                        event,
                        summary: projected.clone(),
                    })
                } else {
                    None
                };
                (updates, rename_update, projected.model.clone())
            };
            turn_model = resolved_model;
            state.set_model(&turn_model);
            for update in updates.drain(..) {
                self.publish_event(update)?;
            }
            if let Some(rename_update) = rename_update {
                provisional_applied = true;
                if let Err(error) = self.publish_event(rename_update) {
                    tracing::warn!(%error, "provisional title published to journal but not broadcast");
                }
            }
        }
        if provisional_applied && let Some(title) = provisional {
            self.spawn_title_refinement(session_id, turn_model.clone(), text.clone(), title);
        }

        let effective_turn_cap = max_turn_cost_usd
            .or(session_options.max_turn_cost_usd)
            .and_then(cap_usd_to_micro_usd);
        let effective_session_cap = max_session_cost_usd
            .or(session_options.max_session_cost_usd)
            .and_then(cap_usd_to_micro_usd);
        // Reconstruct what every prior turn already spent from the durable
        // journal. The journal is written before this point, so the total is
        // stable for the whole turn and survives daemon/process restarts.
        let prior_session_spend_micro_usd = if effective_session_cap.is_some() {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            session_spend_from_journal(&store, session_id)?.cost_micro_usd
        } else {
            0
        };
        // Reject a turn before the first provider call when prior turns have
        // already consumed the session budget.
        if let Some(reason) = check_spend_cap_micro_usd(
            0,
            prior_session_spend_micro_usd,
            effective_turn_cap,
            effective_session_cap,
        ) {
            return self.finish_backend(
                session_id,
                turn_id,
                &state,
                &turn_model,
                Err(CoreError::InvalidRequest(reason)),
                0,
                0,
                None,
            );
        }

        let backend = Arc::clone(&self.inner.backend);
        let dispatcher = self.inner.dispatcher.clone();
        let capture = telemetry::prompt_capture_enabled();
        // An image-only turn keeps the journaled user event text clean and
        // gives the model the standing instruction instead.
        let model_prompt = if text.trim().is_empty() && !images.is_empty() {
            crate::backend::IMAGE_ONLY_PROMPT.to_string()
        } else {
            text.clone()
        };
        let request_base = ModelRequest {
            session_id,
            turn_id,
            model: turn_model.clone(),
            cwd: PathBuf::from(&summary.cwd),
            prompt: model_prompt,
            images,
            history: history.clone(),
            tool_context: Vec::new(),
            system_prompt_append: session_options.system_prompt_append.clone(),
            max_tokens: max_tokens.or(session_options.max_tokens),
            workspace_baseline,
            workspace_instructions,
        };
        let span = telemetry::model_span(&request_base, capture);
        let step_limit = max_steps
            .or(session_options.max_steps)
            .map_or_else(|| self.max_agent_steps(), clamp_agent_steps);
        let verification_specs = session_options.verification_checks.clone();
        let verification_max_attempts = session_options
            .verification_max_retries
            .unwrap_or(DEFAULT_VERIFICATION_MAX_RETRIES)
            .min(MAX_VERIFICATION_MAX_RETRIES)
            .saturating_add(1);
        let mut verification_attempt: u32 = 0;
        let mut tool_context = Vec::new();
        let mut final_step = None;
        let mut paused_limit = None;
        let mut step_count: u32 = 0;
        let mut attempts_total: u32 = 0;
        let mut usage_total: Option<TokenUsage> = None;
        let retry_sink: RetryJournalSink = {
            let engine = self.clone();
            Arc::new(move |notice: RetryNotice| {
                if let Err(error) = engine.record_provider_retry(session_id, turn_id, notice) {
                    tracing::warn!(%error, "retry status event could not be journaled");
                }
            })
        };

        for round in 0..step_limit {
            if gate.is_cancelled() {
                self.finalize_cancelled(session_id, turn_id, &state)?;
                return Ok(cancelled_outcome(
                    turn_id,
                    step_count,
                    attempts_total,
                    usage_total,
                    verification_status,
                    verification_checks.clone(),
                ));
            }
            let request = ModelRequest {
                history: history.clone(),
                tool_context: tool_context.clone(),
                ..request_base.clone()
            };
            let backend = Arc::clone(&backend);
            let span_for_task = span.clone();
            let step_started = Instant::now();
            let delta_sink = Some(self.delta_sink(session_id, turn_id, &state));
            let attempt_tracker = AttemptTracker::new();
            let call_retry = Some(tracked_retry_sink(&attempt_tracker, &retry_sink));
            // Own the backend step in a task so cancellation can abort it
            // instead of leaving a stuck provider call wedged in the turn.
            let mut backend_task = tokio::spawn(
                async move {
                    AssertUnwindSafe(
                        backend.step_streaming_with_retry(request, delta_sink, call_retry),
                    )
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| Err(CoreError::Backend("model backend panicked".into())))
                }
                .instrument(span_for_task),
            );
            let mut backend_result = None;
            tokio::select! {
                biased;
                result = &mut backend_task => backend_result = Some(result),
                () = gate.cancelled() => {}
            }
            let step = match backend_result {
                Some(Ok(Ok(step))) => step,
                Some(Ok(Err(error))) => {
                    attempts_total = attempts_total.saturating_add(attempt_tracker.finish_error());
                    return self.finish_backend(
                        session_id,
                        turn_id,
                        &state,
                        &turn_model,
                        Err(error),
                        step_count,
                        attempts_total,
                        usage_total,
                    );
                }
                Some(Err(error)) => {
                    attempts_total = attempts_total.saturating_add(attempt_tracker.finish_error());
                    return self.finish_backend(
                        session_id,
                        turn_id,
                        &state,
                        &turn_model,
                        Err(CoreError::Backend(format!(
                            "model backend task failed: {error}"
                        ))),
                        step_count,
                        attempts_total,
                        usage_total,
                    );
                }
                None => {
                    abort_and_join(&mut backend_task).await;
                    attempts_total =
                        attempts_total.saturating_add(attempt_tracker.finish_cancelled());
                    self.finalize_cancelled(session_id, turn_id, &state)?;
                    return Ok(cancelled_outcome(
                        turn_id,
                        step_count,
                        attempts_total,
                        usage_total,
                        verification_status,
                        verification_checks.clone(),
                    ));
                }
            };
            telemetry::record_step(&span, &step, capture, &turn_model);
            let step_duration_ms =
                u64::try_from(step_started.elapsed().as_millis()).unwrap_or(u64::MAX);
            step_count = step_count.saturating_add(1);
            let step_attempts = attempt_tracker.finish_success(step.attempts);
            attempts_total = attempts_total.saturating_add(step_attempts);
            accumulate_usage(&mut usage_total, step.usage);
            if let Err(error) = self.record_step_completed(
                session_id,
                turn_id,
                step_count,
                &turn_model,
                step.usage.unwrap_or_default(),
                u32::try_from(step.calls.len()).unwrap_or(u32::MAX),
                step_duration_ms,
                step_attempts,
            ) {
                tracing::warn!(%error, "step telemetry event could not be journaled");
            }
            // Spend caps are checked before the next provider call so a turn
            // never runs past its budget: the turn cost is this turn's usage,
            // the session cost adds every prior turn reconstructed from the
            // journal.
            if !step.is_final() {
                let estimated_turn_cost_micro_usd = estimate_conservative_cost_micro_usd(
                    &turn_model,
                    usage_total.unwrap_or_default(),
                );
                let cumulative_session_cost_micro_usd =
                    prior_session_spend_micro_usd.saturating_add(estimated_turn_cost_micro_usd);
                if let Some(reason) = check_spend_cap_micro_usd(
                    estimated_turn_cost_micro_usd,
                    cumulative_session_cost_micro_usd,
                    effective_turn_cap,
                    effective_session_cap,
                ) {
                    return self.finish_backend(
                        session_id,
                        turn_id,
                        &state,
                        &turn_model,
                        Err(CoreError::InvalidRequest(reason)),
                        step_count,
                        attempts_total,
                        usage_total,
                    );
                }
            }
            if step.is_final() {
                if gate.is_cancelled() {
                    self.finalize_cancelled(session_id, turn_id, &state)?;
                    return Ok(cancelled_outcome(
                        turn_id,
                        step_count,
                        attempts_total,
                        usage_total,
                        verification_status,
                        verification_checks.clone(),
                    ));
                }
                if verification_specs.is_empty() {
                    self.record_verification_attempt(
                        session_id,
                        turn_id,
                        1,
                        1,
                        VerificationStatus::NotChecked,
                        Vec::new(),
                    )?;
                    final_step = Some(step);
                    break;
                }
                verification_attempt = verification_attempt.saturating_add(1);
                // Bind the effective repository once for the whole verification
                // attempt so a selection switch between checks cannot mix
                // repositories into one pass/fail aggregate.
                let attempt_cwd: Result<PathBuf, String> = match dispatcher.as_deref() {
                    Some(dispatcher) => {
                        let bind =
                            dispatcher.bind_invocation_cwd(session_id, Path::new(&summary.cwd));
                        tokio::pin!(bind);
                        let binding = tokio::select! {
                            biased;
                            result = &mut bind => Some(result),
                            () = gate.cancelled() => None,
                        };
                        match binding {
                            None => {
                                self.finalize_cancelled(session_id, turn_id, &state)?;
                                return Ok(cancelled_outcome(
                                    turn_id,
                                    step_count,
                                    attempts_total,
                                    usage_total,
                                    verification_status,
                                    verification_checks.clone(),
                                ));
                            }
                            Some(Ok(path)) => Ok(path),
                            Some(Err(error)) => Err(error.to_string()),
                        }
                    }
                    None => Ok(PathBuf::from(&summary.cwd)),
                };
                let mut results = Vec::with_capacity(verification_specs.len());
                let mut blocked_without_retry = false;
                for spec in &verification_specs {
                    if gate.is_cancelled() {
                        self.finalize_cancelled(session_id, turn_id, &state)?;
                        return Ok(cancelled_outcome(
                            turn_id,
                            step_count,
                            attempts_total,
                            usage_total,
                            verification_status,
                            verification_checks.clone(),
                        ));
                    }
                    let output_cap = spec
                        .output_cap
                        .unwrap_or(fcode_protocol::DEFAULT_VERIFICATION_OUTPUT_CAP)
                        .clamp(MIN_VERIFICATION_OUTPUT_CAP, MAX_VERIFICATION_OUTPUT_CAP);
                    let result = match (dispatcher.as_deref(), &attempt_cwd) {
                        (Some(_), Err(error)) => failed_verification_result(
                            spec,
                            format!("verification check could not run: {error}"),
                            output_cap,
                        ),
                        (Some(dispatcher), Ok(bound_cwd)) => {
                            let workspace_root = PathBuf::from(&summary.cwd);
                            let check = dispatcher.verify_check(
                                session_id,
                                bound_cwd,
                                workspace_root.as_path(),
                                spec,
                            );
                            tokio::pin!(check);
                            let outcome = tokio::select! {
                                biased;
                                outcome = &mut check => Some(outcome),
                                () = gate.cancelled() => None,
                            };
                            match outcome {
                                None => {
                                    self.finalize_cancelled(session_id, turn_id, &state)?;
                                    return Ok(cancelled_outcome(
                                        turn_id,
                                        step_count,
                                        attempts_total,
                                        usage_total,
                                        verification_status,
                                        verification_checks.clone(),
                                    ));
                                }
                                Some(Ok(mut result)) => {
                                    result.name = spec.name.clone();
                                    result.program = spec.program.clone();
                                    result.args = spec.args.clone();
                                    result.output =
                                        bound_verification_output(&result.output, output_cap);
                                    result
                                }
                                Some(Err(error)) => {
                                    if matches!(error, CoreError::ToolPolicyDenied(_)) {
                                        blocked_without_retry = true;
                                    }
                                    failed_verification_result(
                                        spec,
                                        format!("verification check could not run: {error}"),
                                        output_cap,
                                    )
                                }
                            }
                        }
                        (None, _) => {
                            blocked_without_retry = true;
                            failed_verification_result(
                                spec,
                                "verification check could not run: no tool dispatcher is configured"
                                    .to_string(),
                                output_cap,
                            )
                        }
                    };
                    results.push(result);
                }
                let passed = results.iter().all(|result| result.passed);
                let status = if passed {
                    VerificationStatus::Passed
                } else {
                    VerificationStatus::Failed
                };
                verification_status = status;
                verification_checks = results.clone();
                self.record_verification_attempt(
                    session_id,
                    turn_id,
                    verification_attempt,
                    verification_max_attempts,
                    status,
                    results.clone(),
                )?;
                if passed {
                    final_step = Some(step);
                    break;
                }
                let retry_allowed = verification_attempt < verification_max_attempts;
                let step_room = round + 1 < step_limit;
                if retry_allowed && step_room && !blocked_without_retry {
                    // A failed check that still has retry budget triggers
                    // another provider call, so the accumulated spend must be
                    // within both caps before that call starts.
                    let estimated_turn_cost_micro_usd = estimate_conservative_cost_micro_usd(
                        &turn_model,
                        usage_total.unwrap_or_default(),
                    );
                    let cumulative_session_cost_micro_usd =
                        prior_session_spend_micro_usd.saturating_add(estimated_turn_cost_micro_usd);
                    if let Some(reason) = check_spend_cap_micro_usd(
                        estimated_turn_cost_micro_usd,
                        cumulative_session_cost_micro_usd,
                        effective_turn_cap,
                        effective_session_cap,
                    ) {
                        return self.finish_backend(
                            session_id,
                            turn_id,
                            &state,
                            &turn_model,
                            Err(CoreError::InvalidRequest(reason)),
                            step_count,
                            attempts_total,
                            usage_total,
                        );
                    }
                    let feedback = verification_feedback_message(
                        verification_attempt,
                        verification_max_attempts,
                        &results,
                    );
                    tool_context.push(ModelTurn::assistant(
                        step.text.clone(),
                        step.reasoning.clone(),
                    ));
                    tool_context.push(ModelTurn::user(feedback));
                    continue;
                }
                return self.finish_verification_failed(
                    session_id,
                    turn_id,
                    &state,
                    &turn_model,
                    step,
                    step_count,
                    attempts_total,
                    usage_total,
                );
            }
            // The final round is reserved for a tool-less wrap-up summary so a
            // long task pauses cleanly with resumable state instead of failing.
            if round + 1 >= step_limit {
                paused_limit = Some(step_limit);
                break;
            }
            let Some(dispatcher) = dispatcher.clone() else {
                let error = CoreError::Backend(
                    "backend requested tools but the engine has no dispatcher".into(),
                );
                return self.finish_backend(
                    session_id,
                    turn_id,
                    &state,
                    &turn_model,
                    Err(error),
                    step_count,
                    attempts_total,
                    usage_total,
                );
            };
            tool_context.push(ModelTurn::assistant_calls(
                step.text.clone(),
                step.reasoning.clone(),
                step.calls.clone(),
            ));
            for call in &step.calls {
                if gate.is_cancelled() {
                    self.finalize_cancelled(session_id, turn_id, &state)?;
                    return Ok(cancelled_outcome(
                        turn_id,
                        step_count,
                        attempts_total,
                        usage_total,
                        verification_status,
                        verification_checks.clone(),
                    ));
                }
                let result = self
                    .execute_provider_tool(
                        session_id,
                        turn_id,
                        call.provider_call_id.clone(),
                        step.reasoning.clone(),
                        call.thought_signature.clone(),
                        call.tool.clone(),
                        call.arguments.clone(),
                        Arc::clone(&dispatcher),
                        Arc::clone(&gate),
                    )
                    .await;
                let output = match result {
                    Ok(output) => output,
                    Err(error) => format!("tool error: {error}"),
                };
                tool_context.push(ModelTurn::tool_result(
                    call.provider_call_id.clone(),
                    call.tool.clone(),
                    output,
                ));
            }
        }

        if let Some(limit) = paused_limit {
            if gate.is_cancelled() {
                self.finalize_cancelled(session_id, turn_id, &state)?;
                return Ok(cancelled_outcome(
                    turn_id,
                    step_count,
                    attempts_total,
                    usage_total,
                    verification_status,
                    verification_checks.clone(),
                ));
            }
            let mut wrap_context = tool_context;
            wrap_context.push(ModelTurn::user(WRAP_UP_INSTRUCTION));
            let wrap_request = ModelRequest {
                history: history.clone(),
                tool_context: wrap_context,
                prompt: request_base.prompt.clone(),
                images: request_base.images.clone(),
                ..request_base.clone()
            };
            let backend = Arc::clone(&backend);
            let span_for_task = span.clone();
            let wrap_delta = Some(self.delta_sink(session_id, turn_id, &state));
            let attempt_tracker = AttemptTracker::new();
            let wrap_retry = Some(tracked_retry_sink(&attempt_tracker, &retry_sink));
            let mut wrap_task = tokio::spawn(
                async move {
                    AssertUnwindSafe(backend.complete_streaming_with_retry(
                        wrap_request,
                        wrap_delta,
                        wrap_retry,
                    ))
                    .catch_unwind()
                    .await
                    .unwrap_or_else(|_| {
                        Err(CoreError::Backend(
                            "model backend panicked while writing the wrap-up summary".into(),
                        ))
                    })
                }
                .instrument(span_for_task),
            );
            let mut wrap_result = None;
            tokio::select! {
                biased;
                result = &mut wrap_task => wrap_result = Some(result),
                () = gate.cancelled() => {}
            }
            return match wrap_result {
                None => {
                    abort_and_join(&mut wrap_task).await;
                    attempts_total =
                        attempts_total.saturating_add(attempt_tracker.finish_cancelled());
                    self.finalize_cancelled(session_id, turn_id, &state)?;
                    Ok(cancelled_outcome(
                        turn_id,
                        step_count,
                        attempts_total,
                        usage_total,
                        verification_status,
                        verification_checks.clone(),
                    ))
                }
                Some(Ok(Ok(reply))) => {
                    step_count = step_count.saturating_add(1);
                    let reply_attempts = attempt_tracker.finish_success(reply.attempts);
                    attempts_total = attempts_total.saturating_add(reply_attempts);
                    accumulate_usage(&mut usage_total, reply.usage);
                    if let Err(error) = self.record_step_completed(
                        session_id,
                        turn_id,
                        step_count,
                        &turn_model,
                        reply.usage.unwrap_or_default(),
                        0,
                        0,
                        reply_attempts,
                    ) {
                        tracing::warn!(%error, "wrap-up step telemetry event could not be journaled");
                    }
                    self.finish_paused(
                        session_id,
                        turn_id,
                        &state,
                        &turn_model,
                        limit,
                        Ok(reply),
                        step_count,
                        attempts_total,
                        usage_total,
                    )
                }
                Some(Ok(Err(error))) => {
                    attempts_total = attempts_total.saturating_add(attempt_tracker.finish_error());
                    self.finish_paused(
                        session_id,
                        turn_id,
                        &state,
                        &turn_model,
                        limit,
                        Err(error),
                        step_count,
                        attempts_total,
                        usage_total,
                    )
                }
                Some(Err(error)) => {
                    attempts_total = attempts_total.saturating_add(attempt_tracker.finish_error());
                    self.finish_paused(
                        session_id,
                        turn_id,
                        &state,
                        &turn_model,
                        limit,
                        Err(CoreError::Backend(format!("wrap-up task failed: {error}"))),
                        step_count,
                        attempts_total,
                        usage_total,
                    )
                }
            };
        }

        match final_step {
            Some(step) => self.finish_backend(
                session_id,
                turn_id,
                &state,
                &turn_model,
                Ok(step),
                step_count,
                attempts_total,
                usage_total,
            ),
            None => self.finish_backend(
                session_id,
                turn_id,
                &state,
                &turn_model,
                Err(CoreError::Backend(
                    "agent loop ended without a final answer".into(),
                )),
                step_count,
                attempts_total,
                usage_total,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn record_step_completed(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        step: u32,
        model: &str,
        usage: TokenUsage,
        tool_calls: u32,
        duration_ms: u64,
        attempts: u32,
    ) -> Result<(), CoreError> {
        let _transition = self
            .inner
            .transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let update = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut projected = store.session(session_id)?;
            if projected.status.is_terminal() {
                return Ok(());
            }
            let event = append_locked(
                &store,
                &mut projected,
                SessionEventKind::StepCompleted {
                    turn_id,
                    step,
                    model: model.to_string(),
                    usage,
                    tool_calls,
                    duration_ms,
                    attempts,
                },
            )?;
            JournalUpdate {
                event,
                summary: projected,
            }
        };
        self.publish_event(update)
    }

    /// Journal one retry notice so clients can show the upcoming wait.
    fn record_provider_retry(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        notice: RetryNotice,
    ) -> Result<(), CoreError> {
        let _transition = self
            .inner
            .transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let update = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut projected = store.session(session_id)?;
            if projected.status.is_terminal() {
                return Ok(());
            }
            let event = append_locked(
                &store,
                &mut projected,
                SessionEventKind::ProviderRetry {
                    turn_id,
                    attempt: notice.attempt,
                    max_attempts: notice.max_attempts,
                    delay_ms: notice.delay_ms,
                    reason: notice.reason,
                },
            )?;
            JournalUpdate {
                event,
                summary: projected,
            }
        };
        self.publish_event(update)
    }

    /// Persist a tool-less wrap-up summary and a resumable pause event.
    #[allow(clippy::too_many_arguments)]
    fn finish_paused(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        state: &TurnState,
        model: &str,
        step_limit: usize,
        reply: Result<crate::backend::ModelReply, CoreError>,
        step_count: u32,
        attempts_total: u32,
        usage_total: Option<TokenUsage>,
    ) -> Result<TurnOutcome, CoreError> {
        let _transition = self
            .inner
            .transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut projected = store.session(session_id)?;
        let verification_status = projected.verification_status;
        let verification_checks = projected.verification_checks.clone();
        if projected.status.is_terminal() {
            return Ok(cancelled_outcome(
                turn_id,
                step_count,
                attempts_total,
                usage_total,
                verification_status,
                verification_checks.clone(),
            ));
        }
        if !state.try_finalize() {
            projected.status = SessionStatus::Idle;
            let mut events = Vec::new();
            partial_events_locked(&mut projected, turn_id, state, &mut events)?;
            events.push(next_event(
                &mut projected,
                SessionEventKind::TurnCancelled {
                    turn_id,
                    reason: "client cancelled".to_string(),
                },
            )?);
            store.append_events_and_summary(&events, &projected)?;
            self.publish_batch(events, projected)?;
            return Ok(cancelled_outcome(
                turn_id,
                step_count,
                attempts_total,
                usage_total,
                verification_status,
                verification_checks.clone(),
            ));
        }
        projected.status = SessionStatus::Idle;
        let (summary_text, reasoning, usage) = match reply {
            Ok(reply) => (reply.text, reply.reasoning, reply.usage),
            Err(error) => {
                // The wrap-up call streamed text before it failed: that text
                // is what clients already show, so the durable pause answer
                // must start with it, not replace it with the generic note.
                let streamed = state
                    .streamed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                let note = format!(
                    "The step budget was reached before a wrap-up summary could be written ({}). Continue to resume from the saved context.",
                    truncate(&error.to_string(), 240)
                );
                (
                    if streamed.is_empty() {
                        note
                    } else {
                        format!("{streamed}\n\n{note}")
                    },
                    None,
                    None,
                )
            }
        };
        let summary_text = truncate(&summary_text, 16_000);
        let mut events = Vec::new();
        let assistant_kind = SessionEventKind::AssistantMessage {
            turn_id,
            text: summary_text.clone(),
            reasoning,
            model: model.to_string(),
            usage,
        };
        match next_event(&mut projected, assistant_kind) {
            Ok(event) => events.push(event),
            Err(error @ CoreError::EventTooLarge(_)) => {
                let fallback = SessionEventKind::AssistantMessage {
                    turn_id,
                    text: "Step budget reached. Continue to resume from the saved context."
                        .to_string(),
                    reasoning: None,
                    model: model.to_string(),
                    usage: None,
                };
                match next_event(&mut projected, fallback) {
                    Ok(event) => events.push(event),
                    Err(_) => return Err(error),
                }
            }
            Err(error) => return Err(error),
        }
        let limit = u32::try_from(step_limit).unwrap_or(u32::MAX);
        let paused = next_event(
            &mut projected,
            SessionEventKind::TurnPaused {
                turn_id,
                reason: TurnPauseReason::MaxStepsReached,
                step_limit: limit,
            },
        )?;
        events.push(paused);
        store.append_events_and_summary(&events, &projected)?;
        self.publish_batch(events, projected)?;
        Ok(TurnOutcome {
            turn_id,
            stop: TurnStop::Paused,
            assistant_text: Some(summary_text),
            pause_reason: Some(TurnPauseReason::MaxStepsReached),
            step_limit: Some(limit),
            step_count,
            attempts: attempts_total,
            usage: usage_total,
            verification_status,
            verification_checks,
        })
    }

    fn record_verification_attempt(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        attempt: u32,
        max_attempts: u32,
        status: VerificationStatus,
        checks: Vec<VerificationCheckResult>,
    ) -> Result<(), CoreError> {
        let _transition = self
            .inner
            .transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let update = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut projected = store.session(session_id)?;
            if projected.status.is_terminal() {
                return Ok(());
            }
            projected.verification_status = status;
            projected.verification_checks = checks.clone();
            let event = append_locked(
                &store,
                &mut projected,
                SessionEventKind::VerificationCompleted {
                    turn_id,
                    attempt,
                    max_attempts,
                    status,
                    checks,
                },
            )?;
            JournalUpdate {
                event,
                summary: projected,
            }
        };
        self.publish_event(update)?;
        Ok(())
    }

    /// Persist a final answer whose verification checks were still failing
    /// after the retry budget was exhausted.
    #[allow(clippy::too_many_arguments)]
    fn finish_verification_failed(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        state: &TurnState,
        model: &str,
        step: crate::backend::ModelStep,
        step_count: u32,
        attempts_total: u32,
        usage_total: Option<TokenUsage>,
    ) -> Result<TurnOutcome, CoreError> {
        let _transition = self
            .inner
            .transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut projected = store.session(session_id)?;
        let verification_status = projected.verification_status;
        let verification_checks = projected.verification_checks.clone();
        if projected.status.is_terminal() {
            return Ok(cancelled_outcome(
                turn_id,
                step_count,
                attempts_total,
                usage_total,
                verification_status,
                verification_checks.clone(),
            ));
        }
        if !state.try_finalize() {
            projected.status = SessionStatus::Idle;
            let mut events = Vec::new();
            partial_events_locked(&mut projected, turn_id, state, &mut events)?;
            events.push(next_event(
                &mut projected,
                SessionEventKind::TurnCancelled {
                    turn_id,
                    reason: "client cancelled".to_string(),
                },
            )?);
            store.append_events_and_summary(&events, &projected)?;
            self.publish_batch(events, projected)?;
            return Ok(cancelled_outcome(
                turn_id,
                step_count,
                attempts_total,
                usage_total,
                verification_status,
                verification_checks.clone(),
            ));
        }
        projected.status = SessionStatus::Idle;
        let crate::backend::ModelStep {
            text,
            reasoning,
            usage,
            calls: _,
            attempts: _,
        } = step;
        let kind = SessionEventKind::AssistantMessage {
            turn_id,
            text: text.clone(),
            reasoning,
            model: model.to_string(),
            usage,
        };
        let event = match next_event(&mut projected, kind) {
            Ok(event) => event,
            Err(error @ CoreError::EventTooLarge(_)) => {
                let protocol = ProtocolError::new(
                    fcode_protocol::ErrorCode::Internal,
                    "model output exceeded frame limit",
                );
                let event =
                    next_event(&mut projected, SessionEventKind::Error { error: protocol })?;
                store.append_event_and_summary(&event, &projected)?;
                self.publish_event(JournalUpdate {
                    event,
                    summary: projected,
                })?;
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        store.append_event_and_summary(&event, &projected)?;
        self.publish_event(JournalUpdate {
            event,
            summary: projected,
        })?;
        Ok(TurnOutcome {
            turn_id,
            stop: TurnStop::Failed,
            assistant_text: Some(text),
            pause_reason: None,
            step_limit: None,
            step_count,
            attempts: attempts_total,
            usage: usage_total,
            verification_status,
            verification_checks,
        })
    }

    /// Persist the backend outcome while holding the journal transition lock.
    ///
    /// The finalization phase is claimed under the same lock used by
    /// `end_session`, so termination and completion cannot both claim the last
    /// word.
    #[allow(clippy::too_many_arguments)]
    fn finish_backend(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        state: &TurnState,
        model: &str,
        reply: Result<crate::backend::ModelStep, CoreError>,
        step_count: u32,
        attempts_total: u32,
        usage_total: Option<TokenUsage>,
    ) -> Result<TurnOutcome, CoreError> {
        let _transition = self
            .inner
            .transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut projected = store.session(session_id)?;
        let verification_status = projected.verification_status;
        let verification_checks = projected.verification_checks.clone();
        if projected.status.is_terminal() {
            return Ok(cancelled_outcome(
                turn_id,
                step_count,
                attempts_total,
                usage_total,
                verification_status,
                verification_checks.clone(),
            ));
        }
        if !state.try_finalize() {
            projected.status = SessionStatus::Idle;
            let mut events = Vec::new();
            partial_events_locked(&mut projected, turn_id, state, &mut events)?;
            events.push(next_event(
                &mut projected,
                SessionEventKind::TurnCancelled {
                    turn_id,
                    reason: "client cancelled".to_string(),
                },
            )?);
            store.append_events_and_summary(&events, &projected)?;
            self.publish_batch(events, projected)?;
            return Ok(cancelled_outcome(
                turn_id,
                step_count,
                attempts_total,
                usage_total,
                verification_status,
                verification_checks.clone(),
            ));
        }
        projected.status = SessionStatus::Idle;
        match reply {
            Ok(reply) => {
                let crate::backend::ModelStep {
                    text,
                    reasoning,
                    usage,
                    calls: _,
                    attempts: _,
                } = reply;
                let kind = SessionEventKind::AssistantMessage {
                    turn_id,
                    text: text.clone(),
                    reasoning,
                    model: model.to_string(),
                    usage,
                };
                let event = match next_event(&mut projected, kind) {
                    Ok(event) => event,
                    Err(error @ CoreError::EventTooLarge(_)) => {
                        let protocol = ProtocolError::new(
                            fcode_protocol::ErrorCode::Internal,
                            "model output exceeded frame limit",
                        );
                        let event = next_event(
                            &mut projected,
                            SessionEventKind::Error { error: protocol },
                        )?;
                        store.append_event_and_summary(&event, &projected)?;
                        self.publish_event(JournalUpdate {
                            event,
                            summary: projected,
                        })?;
                        return Err(error);
                    }
                    Err(error) => return Err(error),
                };
                store.append_event_and_summary(&event, &projected)?;
                self.publish_event(JournalUpdate {
                    event,
                    summary: projected,
                })?;
                Ok(TurnOutcome {
                    turn_id,
                    stop: TurnStop::Completed,
                    assistant_text: Some(text),
                    pause_reason: None,
                    step_limit: None,
                    step_count,
                    attempts: attempts_total,
                    usage: usage_total,
                    verification_status,
                    verification_checks,
                })
            }
            Err(error) => {
                let mut events = Vec::new();
                partial_events_locked(&mut projected, turn_id, state, &mut events)?;
                let protocol = error.protocol_error();
                events.push(next_event(
                    &mut projected,
                    SessionEventKind::Error { error: protocol },
                )?);
                store.append_events_and_summary(&events, &projected)?;
                self.publish_batch(events, projected)?;
                Err(error)
            }
        }
    }

    /// Finalize a turn that [`Self::begin_prompt`] reserved and that the
    /// caller cancelled before its engine task started (for example while a
    /// daemon `prompt_sent` hook ran). This appends and publishes the durable
    /// `TurnCancelled` event like the in-run cancellation path, and infers no
    /// partial output.
    ///
    /// # Errors
    ///
    /// Returns a journal error; a terminal session finalizes as a no-op.
    pub fn finalize_cancelled_reservation(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
    ) -> Result<(), CoreError> {
        self.finalize_cancelled(session_id, turn_id, &TurnState::new())
    }

    fn finalize_cancelled(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        state: &TurnState,
    ) -> Result<(), CoreError> {
        let _transition = self
            .inner
            .transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let batch = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut projected = store.session(session_id)?;
            if projected.status.is_terminal() {
                return Ok(());
            }
            let mut events = Vec::new();
            partial_events_locked(&mut projected, turn_id, state, &mut events)?;
            events.push(next_event(
                &mut projected,
                SessionEventKind::TurnCancelled {
                    turn_id,
                    reason: "client cancelled".to_string(),
                },
            )?);
            projected.status = SessionStatus::Idle;
            store.append_events_and_summary(&events, &projected)?;
            (events, projected)
        };
        self.publish_batch(batch.0, batch.1)?;
        Ok(())
    }

    pub(super) fn publish_event(&self, update: JournalUpdate) -> Result<(), CoreError> {
        let _ = self
            .inner
            .bus
            .send(EngineNotification::Event(Box::new(update.clone())));
        let _ = self
            .inner
            .bus
            .send(EngineNotification::Status(update.summary));
        Ok(())
    }

    pub(super) fn publish_batch(
        &self,
        events: Vec<SessionEvent>,
        summary: SessionSummary,
    ) -> Result<(), CoreError> {
        if events.is_empty() {
            return Ok(());
        }
        let _ = self.inner.bus.send(EngineNotification::EventBatch {
            events,
            summary: summary.clone(),
        });
        let _ = self.inner.bus.send(EngineNotification::Status(summary));
        Ok(())
    }
}

fn accumulate_usage(total: &mut Option<TokenUsage>, usage: Option<TokenUsage>) {
    let Some(usage) = usage else {
        return;
    };
    let entry = total.get_or_insert_with(TokenUsage::default);
    entry.input_tokens = entry.input_tokens.saturating_add(usage.input_tokens);
    entry.output_tokens = entry.output_tokens.saturating_add(usage.output_tokens);
    entry.reasoning_tokens = match (entry.reasoning_tokens, usage.reasoning_tokens) {
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
        (a, b) => a.or(b),
    };
    entry.cached_input_tokens = match (entry.cached_input_tokens, usage.cached_input_tokens) {
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
        (a, b) => a.or(b),
    };
}

fn cancelled_outcome(
    turn_id: TurnId,
    step_count: u32,
    attempts: u32,
    usage: Option<TokenUsage>,
    verification_status: VerificationStatus,
    verification_checks: Vec<VerificationCheckResult>,
) -> TurnOutcome {
    TurnOutcome {
        turn_id,
        stop: TurnStop::Cancelled,
        assistant_text: None,
        pause_reason: None,
        step_limit: None,
        step_count,
        attempts,
        usage,
        verification_status,
        verification_checks,
    }
}

fn truncate_utf8_prefix(text: &str, max_len: usize) -> &str {
    let mut end = max_len.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn truncate_utf8_suffix(text: &str, max_len: usize) -> &str {
    let mut start = text.len().saturating_sub(max_len);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

fn bound_verification_output(output: &str, cap: usize) -> String {
    const MARKER: &str = "\n… output truncated";
    if output.len() <= cap {
        return output.to_string();
    }
    if cap == 0 {
        return String::new();
    }
    if cap <= MARKER.len() {
        return truncate_utf8_prefix(output, cap).to_string();
    }
    let keep = cap.saturating_sub(MARKER.len());
    let tail = truncate_utf8_suffix(output, keep);
    let mut bounded = String::from("… output truncated\n");
    bounded.push_str(tail);
    if bounded.len() > cap {
        bounded = truncate_utf8_suffix(&bounded, cap).to_string();
    }
    bounded
}

fn failed_verification_result(
    spec: &VerificationCheckSpec,
    message: String,
    output_cap: usize,
) -> VerificationCheckResult {
    VerificationCheckResult {
        name: spec.name.clone(),
        program: spec.program.clone(),
        args: spec.args.clone(),
        passed: false,
        exit_code: None,
        duration_ms: 0,
        timed_out: false,
        output: bound_verification_output(&message, output_cap),
    }
}

fn verification_feedback_message(
    attempt: u32,
    max_attempts: u32,
    checks: &[VerificationCheckResult],
) -> String {
    let mut message = format!(
        "Verification checks failed on attempt {attempt} of {max_attempts}. Fix the failures and finish the turn again."
    );
    for check in checks.iter().filter(|check| !check.passed) {
        let exit = check
            .exit_code
            .map_or_else(|| "no exit code".to_string(), |code| format!("exit {code}"));
        let timeout = if check.timed_out { ", timed out" } else { "" };
        let output = check.output.trim();
        let output = bound_verification_output(output, 4096);
        message.push_str(&format!(
            "\n- check `{}` (`{} {}`) failed ({exit}{timeout}):\n{}",
            check.name,
            check.program,
            check.args.join(" "),
            if output.is_empty() {
                "(no output)"
            } else {
                &output
            }
        ));
    }
    bound_verification_output(&message, 16_384)
}

#[cfg(test)]
mod attempt_tracker_tests {
    use super::*;

    fn notice(attempt: u32, delay_ms: u64) -> RetryNotice {
        RetryNotice {
            attempt,
            max_attempts: attempt + 1,
            delay_ms,
            reason: "rate limited".to_string(),
        }
    }

    fn journal() -> RetryJournalSink {
        Arc::new(|_notice: RetryNotice| {})
    }

    #[test]
    fn governor_rejection_after_retry_announcement_does_not_count_attempt() {
        let tracker = AttemptTracker::new();
        let sink = tracked_retry_sink(&tracker, &journal());
        sink(RetryEvent::AttemptStarted { attempt: 1 });
        sink(RetryEvent::Wait(notice(2, 0)));
        assert_eq!(
            tracker.finish_error(),
            1,
            "an announced retry rejected before dispatch must not count"
        );
    }

    #[test]
    fn governor_rejected_first_attempt_reports_zero_attempts() {
        let tracker = AttemptTracker::new();
        let sink = tracked_retry_sink(&tracker, &journal());
        sink(RetryEvent::Wait(notice(2, 0)));
        assert_eq!(
            tracker.finish_error(),
            0,
            "a first attempt rejected before dispatch must not count"
        );
    }

    #[test]
    fn cancelled_call_keeps_started_attempt_but_not_unstarted_retry() {
        let tracker = AttemptTracker::new();
        let sink = tracked_retry_sink(&tracker, &journal());
        sink(RetryEvent::AttemptStarted { attempt: 1 });
        sink(RetryEvent::Wait(notice(2, 60_000)));
        assert_eq!(
            tracker.finish_cancelled(),
            1,
            "the first attempt happened; the announced retry has not started"
        );
    }

    #[test]
    fn cancelled_call_counts_a_retry_only_after_the_attempt_starts() {
        let tracker = AttemptTracker::new();
        let sink = tracked_retry_sink(&tracker, &journal());
        sink(RetryEvent::AttemptStarted { attempt: 1 });
        sink(RetryEvent::Wait(notice(2, 0)));
        sink(RetryEvent::AttemptStarted { attempt: 2 });
        assert_eq!(
            tracker.finish_cancelled(),
            2,
            "a retry counts once the backend reports it started"
        );
    }

    #[test]
    fn failed_call_counts_started_attempts_and_success_never_undercounts() {
        let tracker = AttemptTracker::new();
        let sink = tracked_retry_sink(&tracker, &journal());
        sink(RetryEvent::AttemptStarted { attempt: 1 });
        sink(RetryEvent::Wait(notice(2, 500)));
        sink(RetryEvent::AttemptStarted { attempt: 2 });
        assert_eq!(tracker.finish_error(), 2);

        let tracker = AttemptTracker::new();
        let sink = tracked_retry_sink(&tracker, &journal());
        sink(RetryEvent::AttemptStarted { attempt: 1 });
        sink(RetryEvent::Wait(notice(3, 0)));
        sink(RetryEvent::AttemptStarted { attempt: 2 });
        assert_eq!(
            tracker.finish_success(1),
            2,
            "backend-reported attempts cannot drop already completed attempts"
        );
    }

    #[test]
    fn bound_verification_output_keeps_total_within_cap() {
        let input = "x".repeat(300);
        let out = super::bound_verification_output(&input, 64);
        assert!(out.len() <= 64, "len={} out={out:?}", out.len());
        assert!(out.contains("output truncated"));
        assert!(out.ends_with('x'));
    }

    #[test]
    fn verification_feedback_preserves_late_failure_line() {
        let long = format!("{}\nREAL_FAIL_LINE", "noise\n".repeat(2000));
        let checks = vec![VerificationCheckResult {
            name: "tests".to_string(),
            program: "cargo".to_string(),
            args: vec!["test".to_string()],
            passed: false,
            exit_code: Some(101),
            duration_ms: 1,
            timed_out: false,
            output: long,
        }];
        let msg = super::verification_feedback_message(1, 2, &checks);
        assert!(msg.contains("REAL_FAIL_LINE"), "{msg}");
        assert!(msg.len() <= 16_384);
    }
}
