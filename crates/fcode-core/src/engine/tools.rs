// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Tool claims, approvals, and workspace tool execution.

use super::*;

impl SessionEngine {
    /// Append a write-ahead claim before a tool runs.
    ///
    /// # Errors
    ///
    /// Returns a journal or session error.
    pub fn claim_tool_call(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        tool: String,
        arguments: Value,
    ) -> Result<ToolCallId, CoreError> {
        self.claim_tool_call_with(session_id, turn_id, None, None, None, tool, arguments)
    }

    #[allow(clippy::too_many_arguments)]
    fn claim_tool_call_with(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        provider_call_id: Option<String>,
        reasoning: Option<String>,
        thought_signature: Option<String>,
        tool: String,
        arguments: Value,
    ) -> Result<ToolCallId, CoreError> {
        if tool.trim().is_empty() {
            return Err(CoreError::InvalidRequest(
                "tool name must not be empty".into(),
            ));
        }
        let call_id = ToolCallId::new();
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
                return Err(CoreError::SessionClosed(session_id));
            }
            let event = append_locked(
                &store,
                &mut projected,
                SessionEventKind::ToolCallRequested {
                    turn_id,
                    call_id,
                    provider_call_id,
                    reasoning,
                    thought_signature,
                    tool,
                    arguments,
                },
            )?;
            JournalUpdate {
                event,
                summary: projected,
            }
        };
        self.publish_event(update)?;
        Ok(call_id)
    }

    /// Append one approval transition and publish it to subscribers.
    fn append_approval_transition(
        &self,
        session_id: SessionId,
        status: SessionStatus,
        kind: SessionEventKind,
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
                return Err(CoreError::SessionClosed(session_id));
            }
            projected.status = status;
            let event = append_locked(&store, &mut projected, kind)?;
            JournalUpdate {
                event,
                summary: projected,
            }
        };
        self.publish_event(update)
    }

    /// Execute a claimed tool and journal its completion before returning.
    ///
    /// # Errors
    ///
    /// Returns the dispatcher error after the failed completion is persisted,
    /// or a journal/session error.
    pub async fn execute_tool(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        tool: String,
        arguments: Value,
        dispatcher: Arc<dyn ToolDispatcher>,
    ) -> Result<String, CoreError> {
        self.execute_claimed_tool(
            session_id, turn_id, None, None, None, tool, arguments, dispatcher, None,
        )
        .await
    }

    /// Execute a provider-requested tool, preserving the upstream call id and
    /// reasoning on the durable claim.
    ///
    /// # Errors
    ///
    /// Returns the dispatcher error after the failed completion is persisted,
    /// or a journal/session error.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_provider_tool(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        provider_call_id: String,
        reasoning: Option<String>,
        thought_signature: Option<String>,
        tool: String,
        arguments: Value,
        dispatcher: Arc<dyn ToolDispatcher>,
        cancel: Arc<CancelGate>,
    ) -> Result<String, CoreError> {
        self.execute_claimed_tool(
            session_id,
            turn_id,
            Some(provider_call_id),
            reasoning,
            thought_signature,
            tool,
            arguments,
            dispatcher,
            Some(cancel),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn execute_claimed_tool(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        provider_call_id: Option<String>,
        reasoning: Option<String>,
        thought_signature: Option<String>,
        tool: String,
        arguments: Value,
        dispatcher: Arc<dyn ToolDispatcher>,
        cancel: Option<Arc<CancelGate>>,
    ) -> Result<String, CoreError> {
        let call_id = self.claim_tool_call_with(
            session_id,
            turn_id,
            provider_call_id,
            reasoning,
            thought_signature,
            tool.clone(),
            arguments.clone(),
        )?;
        let cwd = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            PathBuf::from(store.session(session_id)?.cwd)
        };
        let binding = if let Some(gate) = cancel.as_ref() {
            let bind = dispatcher.bind_invocation_cwd(session_id, &cwd);
            tokio::pin!(bind);
            tokio::select! {
                biased;
                result = &mut bind => Some(result),
                () = gate.cancelled() => None,
            }
        } else {
            Some(dispatcher.bind_invocation_cwd(session_id, &cwd).await)
        };
        let (bound_cwd, binding_error) = match binding {
            Some(Ok(path)) => (path, None),
            Some(Err(error)) => (cwd.clone(), Some(error)),
            None => (
                cwd.clone(),
                Some(CoreError::Backend(
                    "tool cancelled before dispatch: session is ending".into(),
                )),
            ),
        };
        let mut approved_by_user = self
            .inner
            .approvals
            .as_ref()
            .is_some_and(|gate| gate.approved_for_session(session_id));
        let mut denied = None;
        if binding_error.is_none()
            && let (Some(gate), Some(prompt)) = (
                self.inner.approvals.clone(),
                self.inner
                    .approvals
                    .as_ref()
                    .and_then(|gate| gate.classify(session_id, &tool, &arguments)),
            )
        {
            let approval_id = ApprovalId::new();
            self.append_approval_transition(
                session_id,
                SessionStatus::AwaitingApproval,
                SessionEventKind::ApprovalRequested {
                    turn_id,
                    approval_id,
                    kind: prompt.kind,
                    summary: prompt.summary.clone(),
                    arguments: Some(arguments.clone()),
                },
            )?;
            let decision = if let Some(gate_cancel) = cancel.as_ref() {
                tokio::select! {
                    biased;
                    decision = gate.request(session_id, approval_id, &prompt) => Some(decision),
                    () = gate_cancel.cancelled() => None,
                }
            } else {
                Some(gate.request(session_id, approval_id, &prompt).await)
            };
            let decision = decision.unwrap_or(ApprovalDecision::Deny);
            if decision == ApprovalDecision::Deny
                && cancel.as_ref().is_some_and(|gate| gate.is_cancelled())
            {
                gate.withdraw(session_id, approval_id);
            }
            self.append_approval_transition(
                session_id,
                SessionStatus::Active,
                SessionEventKind::ApprovalResolved {
                    approval_id,
                    decision,
                },
            )?;
            if decision == ApprovalDecision::Deny {
                denied = Some(format!(
                    "tool `{}` was denied by the user after approval request",
                    tool
                ));
            } else {
                approved_by_user = true;
            }
        }
        let invocation = ToolInvocation {
            session_id,
            cwd,
            bound_cwd: Some(bound_cwd),
            turn_id,
            call_id,
            tool: tool.clone(),
            arguments,
            approved_by_user,
        };
        let timeout_limit = dispatcher.timeout(&invocation);
        let started = Instant::now();
        let result = if let Some(error) = binding_error {
            Err(error)
        } else if let Some(reason) = denied {
            Err(CoreError::InvalidRequest(reason))
        } else if cancel.as_ref().is_some_and(|gate| gate.is_cancelled()) {
            // The claim is already durable. Fall through to the normal
            // completion transaction so a cancelled turn never leaves an
            // unmatched claim.
            Err(CoreError::Backend(
                "tool cancelled before dispatch: session is ending".into(),
            ))
        } else {
            let dispatch = AssertUnwindSafe(dispatcher.dispatch(invocation)).catch_unwind();
            tokio::pin!(dispatch);
            let run_dispatch = async {
                match timeout_limit {
                    Some(limit) => match tokio::time::timeout(limit, &mut dispatch).await {
                        Ok(result) => result.unwrap_or_else(|_| {
                            Err(CoreError::Backend("tool dispatcher panicked".into()))
                        }),
                        Err(_) => {
                            let timeout_ms = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
                            Err(CoreError::ToolTimedOut(format!(
                                "tool `{tool}` timed out after {}",
                                format_tool_timeout_label(timeout_ms)
                            )))
                        }
                    },
                    None => (&mut dispatch).await.unwrap_or_else(|_| {
                        Err(CoreError::Backend("tool dispatcher panicked".into()))
                    }),
                }
            };
            if let Some(gate) = cancel {
                tokio::select! {
                    biased;
                    result = run_dispatch => result,
                    () = gate.cancelled() => Err(CoreError::Backend(
                        "tool cancelled: session is ending".into(),
                    )),
                }
            } else {
                run_dispatch.await
            }
        };
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let (ok, output, reason, timeout_ms) = match &result {
            Ok(output) => (true, truncate(output, 64 * 1024), None, None),
            Err(CoreError::ToolTimedOut(message)) => (
                false,
                truncate(message, 64 * 1024),
                Some(message.clone()),
                timeout_limit.and_then(|limit| u64::try_from(limit.as_millis()).ok()),
            ),
            Err(error) => (false, truncate(&error.to_string(), 64 * 1024), None, None),
        };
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
                // `end_session` or crash recovery already reconciled every
                // pending claim with a synthetic completion. Return the tool's
                // own result without failing or appending after SessionEnded.
                return result.map(|_| output);
            }
            let event = append_locked(
                &store,
                &mut projected,
                SessionEventKind::ToolCallCompleted {
                    turn_id,
                    call_id,
                    ok,
                    output: output.clone(),
                    duration_ms,
                    reason: reason.clone(),
                    timeout_ms,
                },
            )?;
            JournalUpdate {
                event,
                summary: projected,
            }
        };
        self.publish_event(update)?;
        result.map(|_| output)
    }

    /// Unmatched tool claims in the journal, oldest first.
    ///
    /// # Errors
    ///
    /// Returns a journal error.
    pub fn pending_tool_calls(&self, session_id: SessionId) -> Result<Vec<ToolClaim>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pending_claims(&store, session_id)
    }
}

/// Render a timeout limit for tool error messages and journal reasons.
fn format_tool_timeout_label(timeout_ms: u64) -> String {
    if timeout_ms >= 1000 && timeout_ms % 1000 == 0 {
        format!("{}s", timeout_ms / 1000)
    } else {
        format!("{timeout_ms}ms")
    }
}
