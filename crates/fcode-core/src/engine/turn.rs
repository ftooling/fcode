// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Foreground turn execution and journal event publication.

use super::*;

impl SessionEngine {
    pub(super) async fn run_turn(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        text: String,
        images: Vec<PromptImage>,
        gate: Arc<CancelGate>,
        state: Arc<TurnState>,
    ) -> Result<TurnOutcome, CoreError> {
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
        let model_route = summary.model.clone();
        let mut provisional_applied = false;
        {
            let _transition = self
                .inner
                .transition
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let (update, rename_update) = {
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
                let event = append_locked(
                    &store,
                    &mut projected,
                    SessionEventKind::UserMessage {
                        turn_id,
                        text: text.clone(),
                    },
                )?;
                let update = JournalUpdate {
                    event,
                    summary: projected.clone(),
                };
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
                        summary: projected,
                    })
                } else {
                    None
                };
                (update, rename_update)
            };
            self.publish_event(update)?;
            if let Some(rename_update) = rename_update {
                provisional_applied = true;
                if let Err(error) = self.publish_event(rename_update) {
                    tracing::warn!(%error, "provisional title published to journal but not broadcast");
                }
            }
        }
        if provisional_applied && let Some(title) = provisional {
            self.spawn_title_refinement(session_id, model_route, text.clone(), title);
        }

        let backend = Arc::clone(&self.inner.backend);
        let dispatcher = self.inner.dispatcher.clone();
        let capture = telemetry::prompt_capture_enabled();
        let turn_model = summary.model.clone();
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
        };
        let span = telemetry::model_span(&request_base, capture);
        let mut tool_context = Vec::new();
        let mut final_step = None;

        for _round in 0..MAX_AGENT_STEPS {
            if gate.is_cancelled() {
                self.finalize_cancelled(session_id, turn_id)?;
                return Ok(TurnOutcome {
                    turn_id,
                    stop: TurnStop::Cancelled,
                    assistant_text: None,
                });
            }
            let request = ModelRequest {
                history: history.clone(),
                tool_context: tool_context.clone(),
                ..request_base.clone()
            };
            let backend = Arc::clone(&backend);
            let span_for_task = span.clone();
            // Own the backend step in a task so cancellation can abort it
            // instead of leaving a stuck provider call wedged in the turn.
            let mut backend_task = tokio::spawn(
                async move {
                    AssertUnwindSafe(backend.step(request))
                        .catch_unwind()
                        .await
                        .unwrap_or_else(|_| {
                            Err(CoreError::Backend("model backend panicked".into()))
                        })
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
                    return self.finish_backend(
                        session_id,
                        turn_id,
                        &state,
                        &turn_model,
                        Err(error),
                    );
                }
                Some(Err(error)) => {
                    return self.finish_backend(
                        session_id,
                        turn_id,
                        &state,
                        &turn_model,
                        Err(CoreError::Backend(format!(
                            "model backend task failed: {error}"
                        ))),
                    );
                }
                None => {
                    backend_task.abort();
                    self.finalize_cancelled(session_id, turn_id)?;
                    return Ok(TurnOutcome {
                        turn_id,
                        stop: TurnStop::Cancelled,
                        assistant_text: None,
                    });
                }
            };
            telemetry::record_step(&span, &step, capture, &summary.model);
            if step.is_final() {
                final_step = Some(step);
                break;
            }
            let Some(dispatcher) = dispatcher.clone() else {
                let error = CoreError::Backend(
                    "backend requested tools but the engine has no dispatcher".into(),
                );
                return self.finish_backend(session_id, turn_id, &state, &turn_model, Err(error));
            };
            tool_context.push(ModelTurn::assistant_calls(
                step.text.clone(),
                step.reasoning.clone(),
                step.calls.clone(),
            ));
            for call in &step.calls {
                if gate.is_cancelled() {
                    self.finalize_cancelled(session_id, turn_id)?;
                    return Ok(TurnOutcome {
                        turn_id,
                        stop: TurnStop::Cancelled,
                        assistant_text: None,
                    });
                }
                let result = self
                    .execute_provider_tool(
                        session_id,
                        turn_id,
                        call.provider_call_id.clone(),
                        step.reasoning.clone(),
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

        match final_step {
            Some(step) => self.finish_backend(session_id, turn_id, &state, &turn_model, Ok(step)),
            None => self.finish_backend(
                session_id,
                turn_id,
                &state,
                &turn_model,
                Err(CoreError::Backend(format!(
                    "agent loop exceeded {MAX_AGENT_STEPS} steps without a final answer"
                ))),
            ),
        }
    }

    /// Persist the backend outcome while holding the journal transition lock.
    ///
    /// The finalization phase is claimed under the same lock used by
    /// `end_session`, so termination and completion cannot both claim the last
    /// word.
    fn finish_backend(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        state: &TurnState,
        model: &str,
        reply: Result<crate::backend::ModelStep, CoreError>,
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
        if projected.status.is_terminal() {
            return Ok(TurnOutcome {
                turn_id,
                stop: TurnStop::Cancelled,
                assistant_text: None,
            });
        }
        if !state.try_finalize() {
            projected.status = SessionStatus::Idle;
            let event = next_event(
                &mut projected,
                SessionEventKind::TurnCancelled {
                    turn_id,
                    reason: "client cancelled".to_string(),
                },
            )?;
            store.append_event_and_summary(&event, &projected)?;
            self.publish_event(JournalUpdate {
                event,
                summary: projected,
            })?;
            return Ok(TurnOutcome {
                turn_id,
                stop: TurnStop::Cancelled,
                assistant_text: None,
            });
        }
        projected.status = SessionStatus::Idle;
        match reply {
            Ok(reply) => {
                let crate::backend::ModelStep {
                    text,
                    reasoning,
                    usage,
                    calls: _,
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
                            ErrorCode::Internal,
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
                })
            }
            Err(error) => {
                let protocol =
                    ProtocolError::new(ErrorCode::Internal, truncate(&error.to_string(), 4000));
                let event =
                    next_event(&mut projected, SessionEventKind::Error { error: protocol })?;
                store.append_event_and_summary(&event, &projected)?;
                self.publish_event(JournalUpdate {
                    event,
                    summary: projected,
                })?;
                Err(CoreError::Backend(error.to_string()))
            }
        }
    }

    fn finalize_cancelled(&self, session_id: SessionId, turn_id: TurnId) -> Result<(), CoreError> {
        let _ = self.finalize_turn(
            session_id,
            SessionStatus::Idle,
            SessionEventKind::TurnCancelled {
                turn_id,
                reason: "client cancelled".to_string(),
            },
        )?;
        Ok(())
    }

    fn finalize_turn(
        &self,
        session_id: SessionId,
        status: SessionStatus,
        kind: SessionEventKind,
    ) -> Result<Option<SessionSummary>, CoreError> {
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
                return Ok(None);
            }
            projected.status = status;
            let event = append_locked(&store, &mut projected, kind)?;
            JournalUpdate {
                event,
                summary: projected,
            }
        };
        self.publish_event(update.clone())?;
        Ok(Some(update.summary))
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
