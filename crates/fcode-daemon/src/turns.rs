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

use fcode_core::{
    CoreError, PromptImage, PromptOptions, PromptTicket, SessionEngine, TurnOutcome, TurnStop,
};
use fcode_protocol::{SessionId, TurnId};
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};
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
}

/// Per-session registry of daemon-owned background turns.
const MAX_COMPLETED_TURNS: usize = 256;

#[derive(Clone)]
struct QueuedPrompt {
    pub(crate) text: String,
    pub(crate) images: Vec<PromptImage>,
    options: PromptOptions,
    pub(crate) policy: SessionPolicy,
    pub(crate) permission: PermissionMode,
    pub(crate) provider: Option<String>,
}

#[derive(Debug, Clone, Copy, Default)]
struct QueueGate {
    generation: u64,
    paused: bool,
}

#[derive(Default)]
pub struct TurnRuntime {
    active: Mutex<HashMap<SessionId, ActiveTurnHandle>>,
    completed: Mutex<HashMap<(SessionId, TurnId), Arc<TurnCompletion>>>,
    completed_order: Mutex<VecDeque<(SessionId, TurnId)>>,
    queued: Mutex<HashMap<SessionId, VecDeque<QueuedPrompt>>>,
    drain_lock: Mutex<()>,
    queue_gates: Mutex<HashMap<SessionId, QueueGate>>,
}

pub struct ReservedPromptRequest {
    text: String,
    images: Vec<PromptImage>,
    policy: SessionPolicy,
    permission: PermissionMode,
    provider: Option<String>,
}

struct ReservedTurnParts {
    session_id: SessionId,
    turn_id: TurnId,
    generation: u64,
    ticket: fcode_core::PromptTicket,
    tx: watch::Sender<Option<Arc<TurnCompletion>>>,
    rx: watch::Receiver<Option<Arc<TurnCompletion>>>,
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

/// Reserved turn admission state held while prompt hooks run.
pub struct ReservedTurn {
    turns: Arc<TurnRuntime>,
    session_id: SessionId,
    turn_id: TurnId,
    generation: u64,
    ticket: Option<fcode_core::PromptTicket>,
    tx: Option<watch::Sender<Option<Arc<TurnCompletion>>>>,
    rx: watch::Receiver<Option<Arc<TurnCompletion>>>,
    finished: bool,
}

impl ReservedTurn {
    #[must_use]
    pub fn turn_id(&self) -> TurnId {
        self.turn_id
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.ticket.as_ref().is_some_and(|t| t.is_cancelled())
    }

    /// Record a final completion, publish it to waiters, and release the
    /// queue gate for this reservation.
    fn complete(mut self, completion: TurnCompletion) {
        let completion = Arc::new(completion);
        self.turns
            .record_completion(self.session_id, self.turn_id, Arc::clone(&completion));
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(completion));
        }
        self.turns
            .finish_turn_gate(self.session_id, self.turn_id, self.generation, false, None);
        self.finished = true;
    }

    fn finish_cancelled(self, engine: &SessionEngine) -> TurnId {
        let turn_id = self.turn_id;
        let session_id = self.session_id;
        // Journal and publish the cancellation through the engine before
        // completing the reservation, so the transcript note and other live
        // clients see it the same way as an engine-owned cancellation.
        let completion = match engine.finalize_cancelled_reservation(session_id, turn_id) {
            Ok(()) => Ok(TurnOutcome {
                turn_id,
                stop: TurnStop::Cancelled,
                assistant_text: None,
                pause_reason: None,
                step_limit: None,
                step_count: 0,
                usage: None,
            }),
            Err(error) => Err(Arc::new(error)),
        };
        self.complete(completion);
        turn_id
    }

    fn into_parts(mut self) -> ReservedTurnParts {
        self.finished = true;
        let tx = self.tx.take().expect("reserved turn sender");
        ReservedTurnParts {
            session_id: self.session_id,
            turn_id: self.turn_id,
            generation: self.generation,
            ticket: self.ticket.take().expect("reserved turn ticket"),
            tx,
            rx: self.rx.clone(),
        }
    }
}

impl Drop for ReservedTurn {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let completion: TurnCompletion = Err(Arc::new(CoreError::SessionBusy(self.session_id)));
        let completion = Arc::new(completion);
        self.turns
            .record_completion(self.session_id, self.turn_id, Arc::clone(&completion));
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Some(completion));
        }
        self.turns
            .finish_turn_gate(self.session_id, self.turn_id, self.generation, false, None);
        self.finished = true;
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
    ) -> usize {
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
        });
        queue.len()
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
        count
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
                return;
            };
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
            ) {
                Ok(_) => return,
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
    ) -> Result<TurnWaiter, CoreError> {
        let reserved = self.reserve_turn(state, session_id, turn_id, &text, &images, &options)?;
        Ok(self.spawn_reserved_turn(
            state,
            reserved,
            ReservedPromptRequest {
                text,
                images,
                policy,
                permission,
                provider,
            },
        ))
    }

    /// Reserve a turn slot and engine admission before any prompt hooks run.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] from prompt validation/reservation.
    pub fn reserve_turn(
        self: &Arc<Self>,
        state: &Arc<DaemonState>,
        session_id: SessionId,
        turn_id: TurnId,
        text: &str,
        images: &[PromptImage],
        options: &PromptOptions,
    ) -> Result<ReservedTurn, CoreError> {
        state.ensure_prompt_environment_ready(session_id)?;
        fcode_core::validate_images(images)?;
        let mut ticket = state
            .engine
            .begin_prompt_with_images(session_id, turn_id, text, images)?;
        apply_prompt_options(&mut ticket, options)?;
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
                },
            );
        }
        Ok(ReservedTurn {
            turns: Arc::clone(self),
            session_id,
            turn_id,
            generation,
            ticket: Some(ticket),
            tx: Some(tx),
            rx,
            finished: false,
        })
    }

    /// Spawn a previously reserved turn.
    pub fn spawn_reserved_turn(
        self: &Arc<Self>,
        state: &Arc<DaemonState>,
        reserved: ReservedTurn,
        request: ReservedPromptRequest,
    ) -> TurnWaiter {
        let parts = reserved.into_parts();
        let session_id = parts.session_id;
        let turn_id = parts.turn_id;
        let generation = parts.generation;
        let ticket = parts.ticket;
        let tx = parts.tx;
        let rx = parts.rx;
        let text = request.text;
        let images = request.images;
        let policy = request.policy;
        let permission = request.permission;
        let provider = request.provider;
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
        TurnWaiter { turn_id, rx }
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
    enqueue: bool,
) -> Result<Value, Arc<CoreError>> {
    let turn_id = TurnId::new();
    let policy = state.policies.get(session_id);
    let permission = state.permissions.mode(session_id);
    let snapshot = state.engine.snapshot(session_id).ok();
    let provider = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.summary.model.split('/').next().map(str::to_string));

    let reserved = match state
        .turns
        .reserve_turn(state, session_id, turn_id, &text, &images, &options)
    {
        Ok(reserved) => reserved,
        Err(CoreError::SessionBusy(session)) if enqueue => {
            let position = state
                .turns
                .queue_prompt(session, text, images, options, policy, permission, provider);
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

    // Ownership of the reservation moves into a daemon-owned task before the
    // first `prompt_sent` hook await. A disconnecting HTTP client drops only
    // this handler future and its oneshot receiver, so an admitted prompt is
    // never silently discarded and the session queue gate is never left
    // paused as `SessionBusy`.
    let (tx, rx) = oneshot::channel();
    let task_state = Arc::clone(state);
    tokio::spawn(async move {
        let outcome = complete_reserved_prompt(
            &task_state,
            reserved,
            session_id,
            text,
            images,
            policy,
            permission,
            provider,
            async_requested,
        )
        .await;
        let _ = tx.send(outcome);
    });
    rx.await
        .map_err(|_| Arc::new(CoreError::backend("prompt task ended without an outcome")))
        .and_then(|outcome| outcome)
}

/// Dispatch the `prompt_sent` hooks for a reserved turn and run (or finish)
/// the turn. This runs inside a daemon-owned task, so the reservation and the
/// admitted prompt survive the caller being cancelled.
#[allow(clippy::too_many_arguments)]
async fn complete_reserved_prompt(
    state: &Arc<DaemonState>,
    reserved: ReservedTurn,
    session_id: SessionId,
    text: String,
    images: Vec<PromptImage>,
    policy: SessionPolicy,
    permission: PermissionMode,
    provider: Option<String>,
    async_requested: bool,
) -> Result<Value, Arc<CoreError>> {
    let mut prompt_hook_report = None;
    if let Ok(snapshot) = state.engine.snapshot(session_id) {
        let summary = &snapshot.summary;
        let text_chars = text.chars().count();
        let payload = crate::hooks::event_payload(
            "prompt_sent",
            json!({
                "session_id": session_id.to_string(),
                "cwd": summary.cwd,
                "model": summary.model,
                "title": summary.title,
                "turn_id": reserved.turn_id().to_string(),
                "text": crate::hooks::bound_hook_text(
                    &text,
                    crate::hooks::MAX_HOOK_PROMPT_TEXT_CHARS,
                ),
                "text_truncated": text_chars > crate::hooks::MAX_HOOK_PROMPT_TEXT_CHARS,
                "image_count": images.len(),
            }),
        );
        prompt_hook_report = Some(
            crate::hooks::dispatch_state_hooks(
                state,
                "prompt_sent",
                payload,
                &crate::hooks::hook_workspace(&summary.cwd),
            )
            .await,
        );
    }
    let attach_hooks = |mut value: Value| -> Value {
        if let Some(report) = &prompt_hook_report {
            value["hooks"] = json!({ "prompt_sent": report });
        }
        value
    };

    if reserved.is_cancelled() {
        let turn_id = reserved.finish_cancelled(&state.engine);
        return Ok(attach_hooks(json!({
            "turnId": turn_id,
            "stop": "cancelled",
            "pauseReason": Value::Null,
            "stepLimit": Value::Null,
            "assistantText": Value::Null,
            "stepCount": 0,
            "usage": Value::Null,
        })));
    }

    let waiter = state.turns.spawn_reserved_turn(
        state,
        reserved,
        ReservedPromptRequest {
            text,
            images,
            policy,
            permission,
            provider,
        },
    );
    if async_requested {
        return Ok(attach_hooks(json!({
            "accepted": true,
            "async": true,
            "turnId": waiter.turn_id(),
            "status": "running",
        })));
    }
    waiter
        .wait()
        .await
        .map(|outcome| attach_hooks(outcome_json(&outcome)))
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
