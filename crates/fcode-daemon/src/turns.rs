// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Daemon-owned detached turn execution.
//!
//! Turns run in a background Tokio task whose handles live in daemon state.
//! An HTTP handler only waits on a watch channel, so a client disconnect drops
//! the waiter while the turn finishes and persists its journal events. A new
//! client can replay the journal or wait for the completion state.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use fcode_core::{CoreError, PromptImage, PromptOptions, PromptTicket, TurnOutcome, TurnStop};
use fcode_protocol::{SessionId, TurnId};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::AbortHandle;

use crate::permission::PermissionMode;
use crate::session_policy::SessionPolicy;
use crate::state::DaemonState;

/// Completion payload observed by waiters and async status queries.
pub type TurnCompletion = Result<TurnOutcome, String>;

struct ActiveTurnHandle {
    turn_id: TurnId,
    abort: Option<AbortHandle>,
    started_at: Instant,
}

/// Per-session registry of daemon-owned background turns.
const MAX_COMPLETED_TURNS: usize = 256;

#[derive(Default)]
pub struct TurnRuntime {
    active: Mutex<HashMap<SessionId, ActiveTurnHandle>>,
    completed: Mutex<HashMap<(SessionId, TurnId), TurnCompletion>>,
    completed_order: Mutex<VecDeque<(SessionId, TurnId)>>,
}

impl std::fmt::Debug for TurnRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let active = self.active.lock().map(|guard| guard.len()).unwrap_or(0);
        formatter
            .debug_struct("TurnRuntime")
            .field("active", &active)
            .finish()
    }
}

/// A waiting handle for one detached turn. Dropping it never cancels the
/// background task; it only drops this receiver.
pub struct TurnWaiter {
    turn_id: TurnId,
    rx: watch::Receiver<Option<TurnCompletion>>,
}

impl TurnWaiter {
    /// Reserved turn id.
    #[must_use]
    pub fn turn_id(&self) -> TurnId {
        self.turn_id
    }

    /// Wait until the detached task records its outcome. Returns immediately
    /// when the turn already finished.
    pub async fn wait(mut self) -> TurnCompletion {
        if let Some(value) = self.rx.borrow().clone() {
            return value;
        }
        loop {
            if self.rx.changed().await.is_err() {
                if let Some(value) = self.rx.borrow().clone() {
                    return value;
                }
                return Err("turn task ended without an outcome".to_string());
            }
            if let Some(value) = self.rx.borrow().clone() {
                return value;
            }
        }
    }
}

impl TurnRuntime {
    /// Create an empty turn runtime.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Whether a session currently has a detached turn running.
    #[must_use]
    pub fn is_running(&self, session_id: SessionId) -> bool {
        self.active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains_key(&session_id)
    }

    /// Active turn id for a session, when present.
    #[must_use]
    pub fn active_turn_id(&self, session_id: SessionId) -> Option<TurnId> {
        self.active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&session_id)
            .map(|handle| handle.turn_id)
    }

    /// Completed outcome for a recent turn, when retained.
    #[must_use]
    pub fn completed(&self, session_id: SessionId, turn_id: TurnId) -> Option<TurnCompletion> {
        self.completed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&(session_id, turn_id))
            .cloned()
    }

    fn record_completion(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        completion: &TurnCompletion,
    ) {
        let key = (session_id, turn_id);
        let mut completed = self
            .completed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut order = self
            .completed_order
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if completed.insert(key, completion.clone()).is_none() {
            order.push_back(key);
        }
        while completed.len() > MAX_COMPLETED_TURNS {
            if let Some(oldest) = order.pop_front() {
                completed.remove(&oldest);
            } else {
                break;
            }
        }
    }

    fn remove_active(&self, session_id: SessionId, turn_id: TurnId) {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if active
            .get(&session_id)
            .is_some_and(|handle| handle.turn_id == turn_id)
        {
            active.remove(&session_id);
        }
    }

    /// Reserve a turn and spawn the detached background task.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] from prompt validation/reservation.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_turn(
        self: &Arc<Self>,
        state: &Arc<DaemonState>,
        session_id: SessionId,
        turn_id: TurnId,
        text: String,
        images: Vec<PromptImage>,
        options: PromptOptions,
        policy: SessionPolicy,
        permission: PermissionMode,
        provider: Option<String>,
    ) -> Result<TurnWaiter, CoreError> {
        fcode_core::validate_images(&images)?;
        let mut ticket = state
            .engine
            .begin_prompt_with_images(session_id, turn_id, &text, &images)?;
        apply_prompt_options(&mut ticket, &options)?;

        let (tx, rx) = watch::channel(None);
        let started_at = Instant::now();
        {
            let mut active = self
                .active
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            active.insert(
                session_id,
                ActiveTurnHandle {
                    turn_id,
                    abort: None,
                    started_at,
                },
            );
        }
        let engine = state.engine.clone();
        let turns = Arc::clone(self);
        let task = tokio::spawn(async move {
            let guard = TurnFinishGuard {
                turns,
                session_id,
                turn_id,
                tx,
                finished: false,
            };
            let started = Instant::now();
            let outcome = engine.run_ticket_with_images(ticket, text, images).await;
            let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let completion: TurnCompletion = outcome.map_err(|error| error.to_string());
            match &completion {
                Ok(outcome) => {
                    let stop_reason = match outcome.stop {
                        TurnStop::Completed => "completed",
                        TurnStop::Cancelled => "cancelled",
                        TurnStop::Paused => "max_steps_reached",
                    };
                    crate::posthog::capture_turn_summary(
                        &policy,
                        permission,
                        provider.as_deref(),
                        stop_reason,
                        outcome.step_count,
                        outcome.usage,
                        duration_ms,
                    )
                    .await;
                }
                Err(_) => {
                    crate::posthog::capture_turn_summary(
                        &policy,
                        permission,
                        provider.as_deref(),
                        "error",
                        0,
                        None,
                        duration_ms,
                    )
                    .await;
                }
            }
            guard.finish(completion);
        });
        let abort = task.abort_handle();
        {
            let mut active = self
                .active
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(handle) = active.get_mut(&session_id)
                && handle.turn_id == turn_id
            {
                handle.abort = Some(abort);
            }
        }
        Ok(TurnWaiter { turn_id, rx })
    }
}

struct TurnFinishGuard {
    turns: Arc<TurnRuntime>,
    session_id: SessionId,
    turn_id: TurnId,
    tx: watch::Sender<Option<TurnCompletion>>,
    finished: bool,
}

impl TurnFinishGuard {
    fn finish(mut self, completion: TurnCompletion) {
        self.turns
            .record_completion(self.session_id, self.turn_id, &completion);
        let _ = self.tx.send(Some(completion));
        self.turns.remove_active(self.session_id, self.turn_id);
        self.finished = true;
    }
}

impl Drop for TurnFinishGuard {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let completion: TurnCompletion = Err("turn task panicked before completion".to_string());
        self.turns
            .record_completion(self.session_id, self.turn_id, &completion);
        let _ = self.tx.send(Some(completion));
        self.turns.remove_active(self.session_id, self.turn_id);
    }
}

fn apply_prompt_options(
    ticket: &mut PromptTicket,
    options: &PromptOptions,
) -> Result<(), CoreError> {
    if let Some(value) = options.max_steps {
        ticket.set_max_steps(value);
    }
    if let Some(value) = options.max_tokens {
        ticket.set_max_tokens(value);
    }
    if let Some(model) = &options.model {
        if model.trim().is_empty() || model.len() > 512 {
            return Err(CoreError::InvalidRequest(
                "model route must be 1..=512 bytes".to_string(),
            ));
        }
        ticket.set_model(model.clone());
    }
    Ok(())
}

/// Serialize a completed turn outcome for HTTP callers.
#[must_use]
pub fn outcome_json(outcome: &TurnOutcome) -> Value {
    json!({
        "turnId": outcome.turn_id,
        "stop": match outcome.stop {
            TurnStop::Completed => "completed",
            TurnStop::Cancelled => "cancelled",
            TurnStop::Paused => "paused",
        },
        "pauseReason": outcome.pause_reason,
        "stepLimit": outcome.step_limit,
        "assistantText": outcome.assistant_text,
        "stepCount": outcome.step_count,
        "usage": outcome.usage,
    })
}

/// Active turn snapshot used by status endpoints and tests.
#[must_use]
pub fn active_json(turns: &TurnRuntime, session_id: SessionId) -> Value {
    let active = turns
        .active
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match active.get(&session_id) {
        Some(handle) => json!({
            "running": true,
            "turn_id": handle.turn_id,
            "elapsed_ms": u64::try_from(handle.started_at.elapsed().as_millis()).unwrap_or(u64::MAX),
            "abortable": handle.abort.as_ref().is_some_and(|abort| !abort.is_finished()),
        }),
        None => json!({"running": false}),
    }
}

/// Convenience wrapper used by handlers: spawn and optionally await.
pub async fn run_or_accept(
    state: &Arc<DaemonState>,
    session_id: SessionId,
    text: String,
    images: Vec<PromptImage>,
    options: PromptOptions,
    async_requested: bool,
) -> Result<Value, CoreError> {
    let turn_id = TurnId::new();
    let policy = state.policies.get(session_id);
    let permission = state.permissions.mode(session_id);
    let provider = state
        .engine
        .snapshot(session_id)
        .ok()
        .and_then(|snapshot| snapshot.summary.model.split('/').next().map(str::to_string));
    let waiter = state.turns.spawn_turn(
        state, session_id, turn_id, text, images, options, policy, permission, provider,
    )?;
    if async_requested {
        return Ok(json!({
            "accepted": true,
            "async": true,
            "turnId": waiter.turn_id(),
            "status": "running",
        }));
    }
    match waiter.wait().await {
        Ok(outcome) => Ok(outcome_json(&outcome)),
        Err(message) => Err(CoreError::backend(message)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_cache_evicts_only_the_oldest_entry() {
        let runtime = TurnRuntime::default();
        let mut entries = Vec::new();
        for _ in 0..300 {
            let session_id = SessionId::new();
            let turn_id = TurnId::new();
            entries.push((session_id, turn_id));
            runtime.record_completion(session_id, turn_id, &Err("done".to_string()));
        }
        assert!(runtime.completed(entries[0].0, entries[0].1).is_none());
        assert!(runtime.completed(entries[299].0, entries[299].1).is_some());
        assert_eq!(
            runtime
                .completed
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .len(),
            MAX_COMPLETED_TURNS
        );
    }

    #[test]
    fn finish_guard_drop_clears_active_state_after_task_panic() {
        let turns = TurnRuntime::new();
        let session_id = SessionId::new();
        let turn_id = TurnId::new();
        {
            let mut active = turns
                .active
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            active.insert(
                session_id,
                ActiveTurnHandle {
                    turn_id,
                    abort: None,
                    started_at: Instant::now(),
                },
            );
        }
        let (tx, rx) = watch::channel(None);
        {
            let _guard = TurnFinishGuard {
                turns: Arc::clone(&turns),
                session_id,
                turn_id,
                tx,
                finished: false,
            };
        }
        assert!(!turns.is_running(session_id));
        assert!(matches!(
            rx.borrow().clone(),
            Some(Err(message)) if message.contains("panicked")
        ));
        assert!(matches!(
            turns.completed(session_id, turn_id),
            Some(Err(message)) if message.contains("panicked")
        ));
    }
}
