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
use std::time::{Duration, Instant};

use fcode_core::{CoreError, PromptImage, PromptOptions, PromptTicket, TurnOutcome, TurnStop};
use fcode_protocol::{SessionId, TurnId};
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::AbortHandle;

use crate::permission::PermissionMode;
use crate::session_policy::SessionPolicy;
use crate::state::DaemonState;

/// Completion payload observed by waiters and async status queries.
pub type TurnCompletion = Result<TurnOutcome, Arc<CoreError>>;
trait CloneTurnCompletion {
    fn clone_result(&self) -> TurnCompletion;
}

impl CloneTurnCompletion for TurnCompletion {
    fn clone_result(&self) -> TurnCompletion {
        match self {
            Ok(outcome) => Ok(outcome.clone()),
            Err(error) => Err(Arc::clone(error)),
        }
    }
}

struct ActiveTurnHandle {
    turn_id: TurnId,
    abort: Option<AbortHandle>,
    started_at: Instant,
    initiator: Option<String>,
}

/// Per-session registry of daemon-owned background turns.
const MAX_COMPLETED_TURNS: usize = 256;
const MAX_QUEUE_DEVICE_RECHECK_RETRIES: u32 = 5;
const QUEUE_DEVICE_RECHECK_RETRY_BASE_MS: u64 = 50;
const QUEUE_DEVICE_RECHECK_RETRY_MAX_MS: u64 = 2_000;

#[derive(Clone)]
struct QueuedPrompt {
    text: String,
    images: Vec<PromptImage>,
    options: PromptOptions,
    policy: SessionPolicy,
    permission: PermissionMode,
    provider: Option<String>,
    initiator: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
struct QueueGate {
    generation: u64,
    paused: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct QueueRetryState {
    attempts: u32,
    scheduled: bool,
}

#[derive(Default)]
pub struct TurnRuntime {
    active: Mutex<HashMap<SessionId, ActiveTurnHandle>>,
    completed: Mutex<HashMap<(SessionId, TurnId), Arc<TurnCompletion>>>,
    completed_order: Mutex<VecDeque<(SessionId, TurnId)>>,
    queued: Mutex<HashMap<SessionId, VecDeque<QueuedPrompt>>>,
    drain_lock: Mutex<()>,
    queue_gates: Mutex<HashMap<SessionId, QueueGate>>,
    queue_retries: Mutex<HashMap<SessionId, QueueRetryState>>,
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
    rx: watch::Receiver<Option<Arc<TurnCompletion>>>,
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
        if let Some(value) = self
            .rx
            .borrow()
            .as_deref()
            .map(CloneTurnCompletion::clone_result)
        {
            return value;
        }
        loop {
            if self.rx.changed().await.is_err() {
                if let Some(value) = self
                    .rx
                    .borrow()
                    .as_deref()
                    .map(CloneTurnCompletion::clone_result)
                {
                    return value;
                }
                return Err(Arc::new(CoreError::backend(
                    "turn task ended without an outcome",
                )));
            }
            if let Some(value) = self
                .rx
                .borrow()
                .as_deref()
                .map(CloneTurnCompletion::clone_result)
            {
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

    /// Active turn id and initiating paired-device id for a session, when
    /// present. The inner `None` means the turn was started by a local-owner
    /// or static-token caller.
    #[must_use]
    pub fn active_turn_initiator(&self, session_id: SessionId) -> Option<(TurnId, Option<String>)> {
        self.active
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&session_id)
            .map(|handle| (handle.turn_id, handle.initiator.clone()))
    }

    /// Completed outcome for a recent turn, when retained.
    #[must_use]
    pub fn completed(&self, session_id: SessionId, turn_id: TurnId) -> Option<TurnCompletion> {
        self.completed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&(session_id, turn_id))
            .map(|value| (**value).clone_result())
    }

    fn record_completion(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        completion: Arc<TurnCompletion>,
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
        if completed.insert(key, completion).is_none() {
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

    /// Queue one prompt behind the active turn for this session.
    ///
    /// Returns the 1-based queue position. The queue drains FIFO only after
    /// the active turn reaches a clean normal completion; cancellation,
    /// paused turns, failures, and aborted tasks leave queued prompts paused.
    #[allow(clippy::too_many_arguments)]
    pub fn queue_prompt(
        &self,
        session_id: SessionId,
        text: String,
        images: Vec<PromptImage>,
        options: PromptOptions,
        policy: SessionPolicy,
        permission: PermissionMode,
        provider: Option<String>,
        initiator: Option<String>,
    ) -> usize {
        let position = {
            let mut queued = self
                .queued
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let queue = queued.entry(session_id).or_default();
            queue.push_back(QueuedPrompt {
                text,
                images,
                options,
                policy,
                permission,
                provider,
                initiator,
            });
            queue.len()
        };
        self.clear_queue_retry(session_id);
        position
    }

    /// Number of queued prompts for a session.
    #[must_use]
    pub fn queued_len(&self, session_id: SessionId) -> usize {
        self.queued
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&session_id)
            .map_or(0, VecDeque::len)
    }

    /// Remove every queued prompt for a session.
    ///
    /// Called when a session is deleted or ended so paused queue entries never
    /// leak into a later session lifecycle.
    pub fn clear_queue(&self, session_id: SessionId) -> usize {
        let _drain = self
            .drain_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let count = self
            .queued
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&session_id)
            .map_or(0, |queue| queue.len());
        self.queue_gates
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&session_id);
        self.clear_queue_retry(session_id);
        count
    }

    fn clear_queue_retry(&self, session_id: SessionId) {
        self.queue_retries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&session_id);
    }

    fn schedule_queue_retry(self: &Arc<Self>, state: &Arc<DaemonState>, session_id: SessionId) {
        let attempt = {
            let mut retries = self
                .queue_retries
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let entry = retries.entry(session_id).or_default();
            if entry.scheduled {
                return;
            }
            if entry.attempts == MAX_QUEUE_DEVICE_RECHECK_RETRIES {
                tracing::warn!(
                    %session_id,
                    "fast device registry retry budget exhausted; continuing capped-backoff recovery"
                );
            }
            entry.attempts = entry.attempts.saturating_add(1);
            entry.scheduled = true;
            entry.attempts
        };
        let turns = Arc::clone(self);
        let state = Arc::clone(state);
        tokio::spawn(async move {
            let shift = attempt.saturating_sub(1).min(16);
            let delay_ms = QUEUE_DEVICE_RECHECK_RETRY_BASE_MS
                .saturating_mul(1u64 << shift)
                .min(QUEUE_DEVICE_RECHECK_RETRY_MAX_MS);
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            let still_scheduled = {
                let mut retries = turns
                    .queue_retries
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                match retries.get_mut(&session_id) {
                    Some(entry) if entry.attempts == attempt => {
                        entry.scheduled = false;
                        true
                    }
                    _ => false,
                }
            };
            if still_scheduled {
                turns.drain_queue(&state, session_id);
            }
        });
    }

    fn begin_turn_generation(&self, session_id: SessionId) -> u64 {
        let mut gates = self
            .queue_gates
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let gate = gates.entry(session_id).or_default();
        gate.generation = gate.generation.wrapping_add(1);
        if gate.generation == 0 {
            gate.generation = 1;
        }
        gate.paused = false;
        gate.generation
    }

    /// Start the next queued prompt for a session when the engine is free.
    ///
    /// Enqueue-triggered drains are admitted only while the session queue is
    /// not paused and no turn handle is still releasing. Completion-triggered
    /// drains additionally verify that the finishing turn generation is still
    /// current so a stale completed turn cannot drain after a newer cancel.
    pub fn drain_queue(self: &Arc<Self>, state: &Arc<DaemonState>, session_id: SessionId) {
        let _drain = self
            .drain_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.drain_queue_locked(state, session_id, None);
    }

    fn drain_queue_locked(
        self: &Arc<Self>,
        state: &Arc<DaemonState>,
        session_id: SessionId,
        expected_generation: Option<u64>,
    ) {
        {
            let gates = self
                .queue_gates
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match expected_generation {
                Some(generation) => {
                    let current = gates
                        .get(&session_id)
                        .is_some_and(|gate| gate.generation == generation && !gate.paused);
                    if !current {
                        return;
                    }
                }
                None => {
                    if gates.get(&session_id).is_some_and(|gate| gate.paused) {
                        return;
                    }
                }
            }
        }
        if self.is_running(session_id) {
            return;
        }
        loop {
            let next = {
                let mut queued = self
                    .queued
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let Some(queue) = queued.get_mut(&session_id) else {
                    return;
                };
                let item = queue.pop_front();
                if queue.is_empty() {
                    queued.remove(&session_id);
                }
                item
            };
            let Some(item) = next else {
                self.clear_queue_retry(session_id);
                return;
            };
            if let Some(device_id) = item.initiator.as_deref() {
                match crate::remote_api::recheck_active_device(state, device_id) {
                    Ok(()) => {}
                    Err(crate::remote_api::DeviceAuthError::TransientIo) => {
                        tracing::warn!(
                            device_id,
                            %session_id,
                            "device registry unavailable; requeuing queued prompt for retry"
                        );
                        {
                            let mut queued = self
                                .queued
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            queued.entry(session_id).or_default().push_front(item);
                        }
                        self.schedule_queue_retry(state, session_id);
                        return;
                    }
                    Err(error) => {
                        tracing::warn!(
                            ?error,
                            device_id,
                            %session_id,
                            "dropping queued prompt from inactive remote device"
                        );
                        let _ = crate::remote_api::audit_event_blocking(
                            state,
                            &fcode_remote::RemoteAuditEvent::QueuedPromptDropped {
                                device_id: device_id.to_string(),
                                session_id: session_id.to_string(),
                                at_ms: crate::remote_api::now_unix_ms(),
                            },
                        );
                        continue;
                    }
                }
            }
            let retry = item.clone();
            match self.spawn_turn(
                state,
                session_id,
                TurnId::new(),
                item.text,
                item.images,
                item.options,
                item.policy,
                item.permission,
                item.provider,
                item.initiator,
            ) {
                Ok(_) => {
                    self.clear_queue_retry(session_id);
                    return;
                }
                Err(CoreError::SessionBusy(_)) => {
                    let mut queued = self
                        .queued
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    queued.entry(session_id).or_default().push_front(retry);
                    return;
                }
                Err(error) => {
                    tracing::warn!(%error, %session_id, "queued prompt could not start");
                }
            }
        }
    }

    fn finish_turn_gate(
        self: &Arc<Self>,
        session_id: SessionId,
        turn_id: TurnId,
        generation: u64,
        completed: bool,
        state: Option<&Arc<DaemonState>>,
    ) {
        let _drain = self
            .drain_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let current = {
            let mut gates = self
                .queue_gates
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match gates.get_mut(&session_id) {
                Some(gate) if gate.generation == generation => {
                    gate.paused = !completed;
                    true
                }
                _ => false,
            }
        };
        self.remove_active(session_id, turn_id);
        if completed
            && current
            && let Some(state) = state
        {
            self.drain_queue_locked(state, session_id, Some(generation));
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
        initiator: Option<String>,
    ) -> Result<TurnWaiter, CoreError> {
        state.ensure_prompt_environment_ready(session_id)?;
        fcode_core::validate_images(&images)?;
        let mut ticket = state
            .engine
            .begin_prompt_with_images(session_id, turn_id, &text, &images)?;
        apply_prompt_options(&mut ticket, &options)?;
        if let Some(working_dir) = state.session_instruction_working_dir(session_id) {
            ticket.set_instruction_working_dir(working_dir);
        }
        let generation = self.begin_turn_generation(session_id);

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
                    initiator,
                },
            );
        }
        let engine = state.engine.clone();
        let turns = Arc::clone(self);
        let drain_state = Arc::clone(state);
        let task = tokio::spawn(async move {
            let guard = TurnFinishGuard {
                turns,
                session_id,
                turn_id,
                generation,
                tx,
                finished: false,
                state: Some(drain_state),
            };
            let started = Instant::now();
            let outcome = engine.run_ticket_with_images(ticket, text, images).await;
            let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let completion: TurnCompletion = outcome.map_err(Arc::new);
            match &completion {
                Ok(outcome) => {
                    let stop_reason = match outcome.stop {
                        TurnStop::Completed => "completed",
                        TurnStop::Cancelled => "cancelled",
                        TurnStop::Paused => "max_steps_reached",
                        TurnStop::Failed => "failed",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TurnFinishOutcome {
    Completed,
    Cancelled,
    Failed,
    Aborted,
}

impl TurnFinishOutcome {
    fn from_completion(completion: &TurnCompletion) -> Self {
        match completion {
            Ok(outcome) if matches!(outcome.stop, TurnStop::Completed) => Self::Completed,
            Ok(outcome) if matches!(outcome.stop, TurnStop::Failed) => Self::Failed,
            Ok(_) => Self::Cancelled,
            Err(_) => Self::Failed,
        }
    }

    fn drains_queue(self) -> bool {
        matches!(self, Self::Completed)
    }
}

struct TurnFinishGuard {
    turns: Arc<TurnRuntime>,
    session_id: SessionId,
    turn_id: TurnId,
    generation: u64,
    tx: watch::Sender<Option<Arc<TurnCompletion>>>,
    finished: bool,
    state: Option<Arc<DaemonState>>,
}

impl TurnFinishGuard {
    fn finish(mut self, completion: TurnCompletion) {
        let finish_outcome = TurnFinishOutcome::from_completion(&completion);
        let completion = Arc::new(completion);
        self.turns
            .record_completion(self.session_id, self.turn_id, Arc::clone(&completion));
        let _ = self.tx.send(Some(completion));
        let drains = finish_outcome.drains_queue();
        let state = self.state.take();
        self.turns.finish_turn_gate(
            self.session_id,
            self.turn_id,
            self.generation,
            drains,
            state.as_ref(),
        );
        self.finished = true;
    }
}

impl Drop for TurnFinishGuard {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let completion: TurnCompletion = Err(Arc::new(CoreError::backend(
            "turn task panicked before completion",
        )));
        let finish_outcome = TurnFinishOutcome::Aborted;
        let completion = Arc::new(completion);
        self.turns
            .record_completion(self.session_id, self.turn_id, Arc::clone(&completion));
        let _ = self.tx.send(Some(completion));
        let state = self.state.take();
        self.turns.finish_turn_gate(
            self.session_id,
            self.turn_id,
            self.generation,
            finish_outcome.drains_queue(),
            state.as_ref(),
        );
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
            TurnStop::Failed => "failed",
        },
        "pauseReason": outcome.pause_reason,
        "stepLimit": outcome.step_limit,
        "assistantText": outcome.assistant_text,
        "stepCount": outcome.step_count,
        "attempts": outcome.attempts,
        "usage": outcome.usage,
        "verificationStatus": outcome.verification_status,
        "verificationChecks": outcome.verification_checks,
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

/// Prompt payload accepted by [`run_or_accept`].
pub struct RunPrompt {
    pub text: String,
    pub images: Vec<PromptImage>,
    pub options: PromptOptions,
}

/// Convenience wrapper used by handlers: spawn and optionally await.
pub async fn run_or_accept(
    state: &Arc<DaemonState>,
    session_id: SessionId,
    prompt: RunPrompt,
    async_requested: bool,
    enqueue: bool,
    initiator: Option<String>,
) -> Result<Value, Arc<CoreError>> {
    let RunPrompt {
        text,
        images,
        options,
    } = prompt;
    let turn_id = TurnId::new();
    let policy = state.policies.get(session_id);
    let permission = state.permissions.mode(session_id);
    let provider = state
        .engine
        .snapshot(session_id)
        .ok()
        .and_then(|snapshot| snapshot.summary.model.split('/').next().map(str::to_string));
    let waiter = match state.turns.spawn_turn(
        state,
        session_id,
        turn_id,
        text.clone(),
        images.clone(),
        options.clone(),
        policy.clone(),
        permission,
        provider.clone(),
        initiator.clone(),
    ) {
        Ok(waiter) => waiter,
        Err(CoreError::SessionBusy(session)) if enqueue => {
            let position = state.turns.queue_prompt(
                session, text, images, options, policy, permission, provider, initiator,
            );
            state.turns.drain_queue(state, session);
            return Ok(json!({
                "accepted": true,
                "queued": true,
                "status": "queued",
                "queuePosition": position,
            }));
        }
        Err(error) => return Err(Arc::new(error)),
    };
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
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct BlockingBackend;

    #[async_trait::async_trait]
    impl fcode_core::ModelBackend for BlockingBackend {
        async fn complete(
            &self,
            _request: fcode_core::ModelRequest,
        ) -> Result<fcode_core::ModelReply, CoreError> {
            std::future::pending().await
        }

        async fn step(
            &self,
            _request: fcode_core::ModelRequest,
        ) -> Result<fcode_core::ModelStep, CoreError> {
            std::future::pending().await
        }
    }

    #[tokio::test]
    async fn drain_queue_drops_prompt_from_revoked_remote_device() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let engine = fcode_core::SessionEngine::open(
            dir.path().join("engine.sqlite3"),
            Arc::new(BlockingBackend),
        )
        .expect("engine");
        let started = engine
            .start_session(fcode_core::StartSessionRequest {
                cwd: workspace.path().to_string_lossy().to_string(),
                model: "mock/model".to_string(),
                title: None,
                prompt: None,
                options: fcode_core::SessionOptions::default(),
            })
            .await
            .expect("start session");
        let session_id = started.summary.id;

        let devices_path = dir.path().join("remote-devices.json");
        let keypair = fcode_remote::generate_device_keypair().expect("keypair");
        let mut registry = fcode_remote::DeviceRegistry::load(&devices_path).expect("registry");
        registry
            .register_device(
                "dev-revoked",
                "phone",
                &keypair.public_key_hex(),
                fcode_remote::RemoteScope::Prompt,
                1_000,
            )
            .expect("register");
        registry.revoke_device("dev-revoked").expect("revoke");
        let audit_path = dir.path().join("remote-audit.jsonl");
        let state = Arc::new(
            DaemonState::new(engine)
                .with_remote_devices(registry)
                .with_remote_audit(fcode_remote::RemoteAuditLog::new(audit_path.clone())),
        );

        let position = state.turns.queue_prompt(
            session_id,
            "queued from revoked device".to_string(),
            Vec::new(),
            PromptOptions::default(),
            SessionPolicy::default(),
            PermissionMode::Ask,
            None,
            Some("dev-revoked".to_string()),
        );
        assert_eq!(position, 1);
        state.turns.drain_queue(&state, session_id);
        assert_eq!(state.turns.queued_len(session_id), 0);
        assert!(
            !state.turns.is_running(session_id),
            "revoked device queued prompt must not start a turn"
        );
        let events = state.engine.events(session_id, 0, 100).expect("events");
        assert!(
            !events.iter().any(|event| matches!(
                event.kind,
                fcode_protocol::SessionEventKind::UserMessage { .. }
            )),
            "revoked device queued prompt must not be journaled: {events:?}"
        );
        let audit = fcode_remote::RemoteAuditLog::new(audit_path)
            .events()
            .expect("audit events");
        assert!(
            audit.iter().any(|event| matches!(
                event,
                fcode_remote::RemoteAuditEvent::QueuedPromptDropped {
                    device_id,
                    session_id: audited_session,
                    ..
                } if device_id == "dev-revoked" && audited_session == &session_id.to_string()
            )),
            "dropped queued prompt audit event missing: {audit:?}"
        );
    }

    #[tokio::test]
    async fn drain_queue_requeues_prompt_on_registry_io_error_and_retries() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let engine = fcode_core::SessionEngine::open(
            dir.path().join("engine.sqlite3"),
            Arc::new(BlockingBackend),
        )
        .expect("engine");
        let started = engine
            .start_session(fcode_core::StartSessionRequest {
                cwd: workspace.path().to_string_lossy().to_string(),
                model: "mock/model".to_string(),
                title: None,
                prompt: None,
                options: fcode_core::SessionOptions::default(),
            })
            .await
            .expect("start session");
        let session_id = started.summary.id;

        let devices_path = dir.path().join("remote-devices.json");
        let keypair = fcode_remote::generate_device_keypair().expect("keypair");
        let mut registry = fcode_remote::DeviceRegistry::load(&devices_path).expect("registry");
        registry
            .register_device(
                "dev-retry",
                "phone",
                &keypair.public_key_hex(),
                fcode_remote::RemoteScope::Prompt,
                1_000,
            )
            .expect("register");
        let audit_path = dir.path().join("remote-audit.jsonl");
        let state = Arc::new(
            DaemonState::new(engine)
                .with_remote_devices(registry)
                .with_remote_audit(fcode_remote::RemoteAuditLog::new(audit_path.clone())),
        );

        let lock_dir = dir.path().join("remote-devices.json.lock");
        let _ = std::fs::remove_file(&lock_dir);
        std::fs::create_dir(&lock_dir).expect("lock dir");
        let position = state.turns.queue_prompt(
            session_id,
            "queued during registry outage".to_string(),
            Vec::new(),
            PromptOptions::default(),
            SessionPolicy::default(),
            PermissionMode::Ask,
            None,
            Some("dev-retry".to_string()),
        );
        assert_eq!(position, 1);
        state.turns.drain_queue(&state, session_id);
        assert_eq!(
            state.turns.queued_len(session_id),
            1,
            "transient registry error must requeue the popped prompt"
        );
        assert!(
            !state.turns.is_running(session_id),
            "prompt must not start while the registry cannot be read"
        );
        if audit_path.exists() {
            let audit = fcode_remote::RemoteAuditLog::new(audit_path.clone())
                .events()
                .expect("audit events");
            assert!(
                !audit.iter().any(|event| matches!(
                    event,
                    fcode_remote::RemoteAuditEvent::QueuedPromptDropped { .. }
                )),
                "transient registry error must not drop the prompt: {audit:?}"
            );
        }

        std::fs::remove_dir(&lock_dir).expect("remove lock dir");
        let mut retried = false;
        for _ in 0..300 {
            if state.turns.is_running(session_id) {
                retried = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            retried,
            "bounded retry must start the prompt after recovery"
        );
        assert_eq!(state.turns.queued_len(session_id), 0);
        let mut journaled = false;
        let mut events = Vec::new();
        for _ in 0..300 {
            events = state.engine.events(session_id, 0, 100).expect("events");
            if events.iter().any(|event| {
                matches!(
                    event.kind,
                    fcode_protocol::SessionEventKind::UserMessage { .. }
                )
            }) {
                journaled = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            journaled,
            "retried remote prompt must be journaled: {events:?}"
        );
    }

    #[tokio::test]
    async fn drain_queue_recovers_after_fast_retry_budget_is_exhausted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let engine = fcode_core::SessionEngine::open(
            dir.path().join("engine.sqlite3"),
            Arc::new(BlockingBackend),
        )
        .expect("engine");
        let started = engine
            .start_session(fcode_core::StartSessionRequest {
                cwd: workspace.path().to_string_lossy().to_string(),
                model: "mock/model".to_string(),
                title: None,
                prompt: None,
                options: fcode_core::SessionOptions::default(),
            })
            .await
            .expect("start session");
        let session_id = started.summary.id;

        let devices_path = dir.path().join("remote-devices.json");
        let keypair = fcode_remote::generate_device_keypair().expect("keypair");
        let mut registry = fcode_remote::DeviceRegistry::load(&devices_path).expect("registry");
        registry
            .register_device(
                "dev-recovery",
                "phone",
                &keypair.public_key_hex(),
                fcode_remote::RemoteScope::Prompt,
                1_000,
            )
            .expect("register");
        let audit_path = dir.path().join("remote-audit.jsonl");
        let state = Arc::new(
            DaemonState::new(engine)
                .with_remote_devices(registry)
                .with_remote_audit(fcode_remote::RemoteAuditLog::new(audit_path)),
        );

        let lock_dir = dir.path().join("remote-devices.json.lock");
        let _ = std::fs::remove_file(&lock_dir);
        std::fs::create_dir(&lock_dir).expect("lock dir");
        state.turns.queue_prompt(
            session_id,
            "queued through prolonged registry outage".to_string(),
            Vec::new(),
            PromptOptions::default(),
            SessionPolicy::default(),
            PermissionMode::Ask,
            None,
            Some("dev-recovery".to_string()),
        );
        state.turns.drain_queue(&state, session_id);

        let mut exhausted = false;
        for _ in 0..1_000 {
            let attempts = state
                .turns
                .queue_retries
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&session_id)
                .map_or(0, |entry| entry.attempts);
            if attempts > MAX_QUEUE_DEVICE_RECHECK_RETRIES {
                exhausted = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            exhausted,
            "fast retry budget must be exhausted before testing recovery"
        );
        assert_eq!(state.turns.queued_len(session_id), 1);
        assert!(!state.turns.is_running(session_id));

        std::fs::remove_dir(&lock_dir).expect("remove lock dir");
        let mut recovered = false;
        for _ in 0..500 {
            if state.turns.is_running(session_id) {
                recovered = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            recovered,
            "capped-backoff recovery must start the queued prompt after registry recovery"
        );
        assert_eq!(state.turns.queued_len(session_id), 0);
        let mut journaled = false;
        let mut events = Vec::new();
        for _ in 0..300 {
            events = state.engine.events(session_id, 0, 100).expect("events");
            if events.iter().any(|event| {
                matches!(
                    event.kind,
                    fcode_protocol::SessionEventKind::UserMessage { .. }
                )
            }) {
                journaled = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            journaled,
            "recovered remote prompt must be journaled: {events:?}"
        );
    }

    #[test]
    fn completion_cache_evicts_only_the_oldest_entry() {
        let runtime = TurnRuntime::default();
        let mut entries = Vec::new();
        for _ in 0..300 {
            let session_id = SessionId::new();
            let turn_id = TurnId::new();
            entries.push((session_id, turn_id));
            runtime.record_completion(
                session_id,
                turn_id,
                Arc::new(Err(Arc::new(CoreError::backend("done")))),
            );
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
    fn queue_gate_ignores_stale_completion_and_keeps_cancel_pause() {
        let runtime = TurnRuntime::new();
        let session_id = SessionId::new();
        let first = runtime.begin_turn_generation(session_id);
        let second = runtime.begin_turn_generation(session_id);
        assert_ne!(first, second);
        {
            let mut gates = runtime
                .queue_gates
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(gate) = gates.get_mut(&session_id) {
                gate.paused = true;
            }
        }
        // A stale completed generation must not clear the newer cancel pause.
        runtime.finish_turn_gate(session_id, TurnId::new(), first, true, None);
        let paused = runtime
            .queue_gates
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&session_id)
            .is_some_and(|gate| gate.paused);
        assert!(paused);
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
                    initiator: None,
                },
            );
        }
        let (tx, rx) = watch::channel(None);
        {
            let _guard = TurnFinishGuard {
                turns: Arc::clone(&turns),
                session_id,
                turn_id,
                generation: 0,
                tx,
                finished: false,
                state: None,
            };
        }
        assert!(!turns.is_running(session_id));
        assert!(matches!(
            rx.borrow().as_deref().map(CloneTurnCompletion::clone_result),
            Some(Err(error)) if error.to_string().contains("panicked")
        ));
        assert!(matches!(
            turns.completed(session_id, turn_id),
            Some(Err(error)) if error.to_string().contains("panicked")
        ));
    }

    #[test]
    fn outcome_json_exposes_total_attempts() {
        let outcome = TurnOutcome {
            turn_id: TurnId::new(),
            stop: TurnStop::Completed,
            assistant_text: Some("done".to_string()),
            pause_reason: None,
            step_limit: None,
            step_count: 2,
            attempts: 3,
            usage: None,
            verification_status: fcode_protocol::VerificationStatus::NotChecked,
            verification_checks: Vec::new(),
        };
        let value = outcome_json(&outcome);
        assert_eq!(value["stepCount"], 2);
        assert_eq!(value["attempts"], 3);
    }

    #[test]
    fn completion_preserves_non_backend_error_variant() {
        let runtime = TurnRuntime::default();
        let session_id = SessionId::new();
        let turn_id = TurnId::new();
        runtime.record_completion(
            session_id,
            turn_id,
            Arc::new(Err(Arc::new(CoreError::Store(
                fcode_memory::MemoryError::InvalidData("boom".to_string()),
            )))),
        );

        let completion = runtime.completed(session_id, turn_id).expect("completion");
        match completion {
            Err(error) => assert!(matches!(&*error, CoreError::Store(_))),
            Ok(_) => panic!("expected error completion"),
        }
    }
}
