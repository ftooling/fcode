// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Event-sourced session loop.
//!
//! Every user/assistant/error/cancel transition is appended to the SQLite
//! journal in one transaction with its session projection. A foreground turn
//! owns a per-session cancellation gate; the slot is released only after the
//! terminal event and client-visible outcome are complete. A lock file makes the
//! engine the exclusive writer of a journal. Recovery reopens stale active
//! sessions with `SessionResumed` and returns them to idle.

use std::collections::HashMap;
use std::fs::File;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fcode_memory::{MemoryStore, new_summary};
use fcode_protocol::{
    ApprovalDecision, ApprovalId, DEFAULT_VERIFICATION_MAX_RETRIES, EndReason, MAX_PROMPT_BYTES,
    MAX_VERIFICATION_CHECKS, MAX_VERIFICATION_MAX_RETRIES, MAX_VERIFICATION_OUTPUT_CAP,
    MAX_VERIFICATION_TIMEOUT_MS, MIN_VERIFICATION_OUTPUT_CAP, MIN_VERIFICATION_TIMEOUT_MS,
    ProtocolError, SessionEvent, SessionEventKind, SessionId, SessionSnapshot, SessionStatus,
    SessionSummary, TitleOrigin, TokenUsage, ToolCallId, TurnId, TurnPauseReason,
    VerificationCheckResult, VerificationCheckSpec, VerificationStatus, event_fits_in_frame,
};
use fs2::FileExt;
use futures::FutureExt;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Notify, broadcast};
use tracing::Instrument;

use crate::backend::{
    DeltaSink, ModelDelta, ModelRequest, ModelTurn, PromptImage, RetryEvent, RetryNotice,
    RetrySink, SharedBackend, validate_images,
};
use crate::error::CoreError;
use crate::telemetry;
use crate::tool::{ApprovalGate, ToolClaim, ToolDispatcher, ToolInvocation};
use crate::workspace::WorkspaceBaseline;

/// Broadcast capacity for journal updates.
pub const EVENT_BUS_CAPACITY: usize = 512;
/// Maximum number of prior messages sent to a backend.
pub const MAX_HISTORY_MESSAGES: usize = 200;
/// Default maximum inference/tool rounds in one autonomous turn.
pub const DEFAULT_MAX_AGENT_STEPS: usize = 64;
/// Backward-compatible alias for the default step budget.
pub const MAX_AGENT_STEPS: usize = DEFAULT_MAX_AGENT_STEPS;
/// Smallest accepted per-turn step budget.
pub const MIN_AGENT_STEPS: usize = 4;
/// Largest accepted per-turn step budget.
pub const MAX_AGENT_STEPS_CAP: usize = 512;
/// Environment variable that overrides the configured step budget.
pub const MAX_AGENT_STEPS_ENV: &str = "FCODE_MAX_AGENT_STEPS";

/// Clamp a requested step budget into the supported range.
#[must_use]
pub fn clamp_agent_steps(value: usize) -> usize {
    value.clamp(MIN_AGENT_STEPS, MAX_AGENT_STEPS_CAP)
}

fn initial_max_agent_steps() -> usize {
    std::env::var(MAX_AGENT_STEPS_ENV)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .map(clamp_agent_steps)
        .unwrap_or(DEFAULT_MAX_AGENT_STEPS)
}

/// One journal update plus the projected summary after the append.
#[derive(Debug, Clone)]
pub struct JournalUpdate {
    /// Appended event.
    pub event: SessionEvent,
    /// Session projection after the append.
    pub summary: SessionSummary,
}

/// Push messages for daemon/TUI/desktop subscribers.
#[derive(Debug, Clone)]
pub enum EngineNotification {
    /// A journal event was appended.
    Event(Box<JournalUpdate>),
    /// Several journal events were appended atomically.
    EventBatch {
        /// Ordered events.
        events: Vec<SessionEvent>,
        /// Final projection after the batch.
        summary: SessionSummary,
    },
    /// Session metadata changed without a new journal event.
    Status(SessionSummary),
    /// Token-level streaming delta emitted before the final journaled event.
    Delta {
        /// Session producing the delta.
        session_id: SessionId,
        /// Turn producing the delta.
        turn_id: TurnId,
        /// Incremental assistant text chunk.
        text: String,
        /// Optional incremental reasoning chunk.
        reasoning: Option<String>,
    },
}

struct TurnRequest {
    session_id: SessionId,
    turn_id: TurnId,
    text: String,
    images: Vec<PromptImage>,
    gate: Arc<CancelGate>,
    state: Arc<TurnState>,
    max_steps: Option<usize>,
    max_tokens: Option<u32>,
    model_override: Option<String>,
    max_turn_cost_usd: Option<f64>,
    max_session_cost_usd: Option<f64>,
    instruction_working_dir: Option<PathBuf>,
}

/// Per-session runtime options applied to every prompt in the session.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SessionOptions {
    /// Optional per-session step budget override (clamped to 4..=512).
    pub max_steps: Option<usize>,
    /// Optional per-session output token cap override.
    pub max_tokens: Option<u32>,
    /// Optional instructions appended to the system prompt for this session.
    pub system_prompt_append: Option<String>,
    /// Optional per-turn estimated USD spend cap.
    pub max_turn_cost_usd: Option<f64>,
    /// Optional per-session cumulative estimated USD spend cap.
    pub max_session_cost_usd: Option<f64>,
    /// Bounded verification checks run when the model finishes a turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verification_checks: Vec<VerificationCheckSpec>,
    /// Optional retry budget after a failed verification run (0..=5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_max_retries: Option<u32>,
    /// Optional override for loading repository `AGENTS.md`/`CLAUDE.md`
    /// instructions. `None` and `Some(true)` load them; `Some(false)` disables
    /// them for this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_instructions: Option<bool>,
}

/// Normalize verification options into their bounded protocol ranges.
#[must_use]
pub fn normalize_verification_options(mut options: SessionOptions) -> SessionOptions {
    for spec in &mut options.verification_checks {
        spec.name = spec.name.trim().to_string();
        spec.program = spec.program.trim().to_string();
        if spec.name.is_empty() {
            spec.name = spec.program.clone();
        }
        spec.timeout_ms = spec
            .timeout_ms
            .map(|value| value.clamp(MIN_VERIFICATION_TIMEOUT_MS, MAX_VERIFICATION_TIMEOUT_MS));
        spec.output_cap = spec
            .output_cap
            .map(|value| value.clamp(MIN_VERIFICATION_OUTPUT_CAP, MAX_VERIFICATION_OUTPUT_CAP));
    }
    options
        .verification_checks
        .retain(|spec| !spec.program.is_empty());
    options
        .verification_checks
        .truncate(MAX_VERIFICATION_CHECKS);
    options.verification_max_retries = options
        .verification_max_retries
        .map(|value| value.min(MAX_VERIFICATION_MAX_RETRIES));
    options
}

/// Durable session metadata alongside runtime options in the SQLite store.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SessionOptionsRecord {
    #[serde(flatten)]
    options: SessionOptions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workspace_baseline: Option<WorkspaceBaseline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remote_workspace: Option<bool>,
}

#[derive(Debug, Clone, Default)]
struct WorkspaceMarker {
    remote: bool,
    baseline: Option<WorkspaceBaseline>,
}

/// Per-prompt overrides layered on top of [`SessionOptions`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PromptOptions {
    /// Per-turn step budget override.
    pub max_steps: Option<usize>,
    /// Per-turn output token cap override.
    pub max_tokens: Option<u32>,
    /// Per-turn provider/model route switch.
    pub model: Option<String>,
    /// Per-turn estimated USD spend cap override.
    pub max_turn_cost_usd: Option<f64>,
    /// Per-session cumulative estimated USD spend cap override.
    pub max_session_cost_usd: Option<f64>,
}

/// Evaluate whether accumulated turn or session spend has reached a configured
/// cap. Returns `Some(reason)` when the turn should pause before making another
/// provider call, or `None` when within budget.
///
/// `session_cost_usd` must be the cumulative session spend: every prior turn
/// plus the current turn. Passing only the current turn here silently disables
/// `max_session_cost_usd` after the first turn.
#[must_use]
pub fn check_spend_cap(
    turn_cost_usd: f64,
    session_cost_usd: f64,
    max_turn_cost_usd: Option<f64>,
    max_session_cost_usd: Option<f64>,
) -> Option<String> {
    check_spend_cap_micro_usd(
        cost_usd_to_micro_usd(turn_cost_usd),
        cost_usd_to_micro_usd(session_cost_usd),
        max_turn_cost_usd.and_then(cap_usd_to_micro_usd),
        max_session_cost_usd.and_then(cap_usd_to_micro_usd),
    )
}

/// Integer-unit spend-cap check shared by the turn loop and journal
/// reconstruction. Costs are exact micro-USD integers so repeated additions
/// cannot drift below an exact cap.
pub(super) fn check_spend_cap_micro_usd(
    turn_cost_micro_usd: u128,
    session_cost_micro_usd: u128,
    max_turn_cost_micro_usd: Option<u128>,
    max_session_cost_micro_usd: Option<u128>,
) -> Option<String> {
    if let Some(cap) = max_turn_cost_micro_usd
        && turn_cost_micro_usd >= cap
    {
        let turn_cost_usd = micro_usd_to_usd(turn_cost_micro_usd);
        let cap_usd = micro_usd_to_usd(cap);
        return Some(format!(
            "turn spend cap reached (${turn_cost_usd:.4} >= ${cap_usd:.4}); raise max_turn_cost_usd or start a new turn"
        ));
    }
    if let Some(cap) = max_session_cost_micro_usd
        && session_cost_micro_usd >= cap
    {
        let session_cost_usd = micro_usd_to_usd(session_cost_micro_usd);
        let cap_usd = micro_usd_to_usd(cap);
        return Some(format!(
            "session spend cap reached (${session_cost_usd:.4} >= ${cap_usd:.4}); raise max_session_cost_usd or start a new session"
        ));
    }
    None
}

/// Cumulative token usage and estimated spend of one session.
///
/// Reconstructed from the durable journal by
/// [`SessionEngine::session_spend`], so the values survive daemon and process
/// restarts and always match what the spend caps enforce.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SessionSpend {
    /// Input tokens across every journaled provider call.
    pub input_tokens: u64,
    /// Output tokens across every journaled provider call.
    pub output_tokens: u64,
    /// Cached input tokens across every journaled provider call.
    pub cached_input_tokens: u64,
    /// Conservative estimated spend in USD across the whole session.
    pub estimated_cost_usd: f64,
}

/// Request to create a session.
#[derive(Debug, Clone)]
pub struct StartSessionRequest {
    /// Workspace directory; must be absolute and exist.
    pub cwd: String,
    /// Provider/model pair.
    pub model: String,
    /// Optional title.
    pub title: Option<String>,
    /// Optional first prompt.
    pub prompt: Option<String>,
    /// Optional per-session runtime options.
    pub options: SessionOptions,
}

/// Result of creating a session.
#[derive(Debug, Clone)]
pub struct StartedSession {
    /// Projected summary.
    pub summary: SessionSummary,
    /// Turn created by the initial prompt, when supplied.
    pub turn_id: Option<TurnId>,
}

/// How a turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnStop {
    /// Assistant answer persisted.
    Completed,
    /// Client cancelled before an answer persisted.
    Cancelled,
    /// The turn paused cleanly at a configured budget and can be resumed.
    Paused,
    /// The turn finished but configured verification checks still failed.
    Failed,
}

/// Result of one prompt turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnOutcome {
    /// Turn identifier.
    pub turn_id: TurnId,
    /// How the turn ended.
    pub stop: TurnStop,
    /// Final assistant text when completed or paused with a wrap-up summary.
    pub assistant_text: Option<String>,
    /// Structured pause reason when `stop` is [`TurnStop::Paused`].
    pub pause_reason: Option<TurnPauseReason>,
    /// Step budget reached when `stop` is [`TurnStop::Paused`].
    pub step_limit: Option<u32>,
    /// Number of model inference steps executed in this turn.
    pub step_count: u32,
    /// Total provider attempts across every step, including retries.
    pub attempts: u32,
    /// Aggregated token usage across every reported step.
    pub usage: Option<TokenUsage>,
    /// Verification state after the turn's checks ran.
    pub verification_status: VerificationStatus,
    /// Bounded check outcomes from the latest verification attempt.
    pub verification_checks: Vec<VerificationCheckResult>,
}

/// Reserved foreground turn returned by [`SessionEngine::begin_prompt`].
pub struct PromptTicket {
    session_id: SessionId,
    turn_id: TurnId,
    gate: Arc<CancelGate>,
    state: Arc<TurnState>,
    guard: Option<ActiveGuard>,
    max_steps: Option<usize>,
    max_tokens: Option<u32>,
    model: Option<String>,
    max_turn_cost_usd: Option<f64>,
    max_session_cost_usd: Option<f64>,
    instruction_working_dir: Option<PathBuf>,
}

impl PromptTicket {
    /// Session owning the turn.
    #[must_use]
    pub fn session_id(&self) -> SessionId {
        self.session_id
    }
    /// Reserved turn id.
    #[must_use]
    pub fn turn_id(&self) -> TurnId {
        self.turn_id
    }
    /// Override the engine step budget for this turn only.
    pub fn set_max_steps(&mut self, value: usize) {
        self.max_steps = Some(clamp_agent_steps(value));
    }
    /// Override the output token cap for this turn only.
    pub fn set_max_tokens(&mut self, value: u32) {
        self.max_tokens = Some(value);
    }
    /// Select a provider/model route for this turn.
    pub fn set_model(&mut self, model: impl Into<String>) {
        self.model = Some(model.into());
    }
    /// Override the per-turn estimated USD spend cap for this turn.
    pub fn set_max_turn_cost_usd(&mut self, value: f64) {
        self.max_turn_cost_usd = Some(value);
    }
    /// Override the per-session estimated USD spend cap for this turn.
    pub fn set_max_session_cost_usd(&mut self, value: f64) {
        self.max_session_cost_usd = Some(value);
    }
    /// Whether cancellation was requested before this ticket started running.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.gate.is_cancelled()
    }
    /// Override the working directory used to discover repository instructions
    /// for this turn. The session workspace remains the discovery root, so
    /// instructions are loaded from the workspace root down to this directory.
    pub fn set_instruction_working_dir(&mut self, working_dir: impl Into<PathBuf>) {
        self.instruction_working_dir = Some(working_dir.into());
    }
}

/// Event-sourced session engine.
#[derive(Clone)]
pub struct SessionEngine {
    inner: Arc<Inner>,
}

struct Inner {
    store: Mutex<MemoryStore>,
    backend: SharedBackend,
    dispatcher: Option<Arc<dyn ToolDispatcher>>,
    approvals: Option<Arc<dyn ApprovalGate>>,
    active: Mutex<HashMap<SessionId, ActiveTurn>>,
    session_options: Mutex<HashMap<SessionId, SessionOptions>>,
    /// Workspace baseline captured on the first local turn of each session.
    baselines: Mutex<HashMap<SessionId, WorkspaceBaseline>>,
    /// Sessions whose cwd lives on a remote host and has no local directory.
    remote_sessions: Mutex<std::collections::BTreeSet<SessionId>>,
    max_steps: AtomicUsize,
    bus: broadcast::Sender<EngineNotification>,
    /// Serializes terminal session transitions so `SessionEnded` stays last.
    transition: Mutex<()>,
    /// Exclusive journal writer lock, held for the engine's lifetime.
    _lock: Option<File>,
}

struct ActiveTurn {
    turn_id: TurnId,
    gate: Arc<CancelGate>,
    state: Arc<TurnState>,
}

const PHASE_RUNNING: u8 = 0;
const PHASE_CANCELLED: u8 = 1;
const PHASE_FINALIZING: u8 = 2;

#[derive(Debug, Default)]
struct TurnState {
    phase: AtomicU8,
    /// Text streamed to clients during this turn. When the turn ends without a
    /// complete assistant reply (cancellation or error) this is journaled as
    /// the turn's assistant message, so every client keeps showing exactly
    /// what the journal records.
    streamed: std::sync::Mutex<String>,
    /// Model the turn runs on, set once the route is resolved; the durable
    /// partial reply is recorded under it.
    model: std::sync::Mutex<String>,
}

impl TurnState {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn set_model(&self, model: &str) {
        *self
            .model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = model.to_string();
    }

    fn model_name(&self) -> String {
        self.model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn try_cancel(&self) -> bool {
        self.phase
            .compare_exchange(
                PHASE_RUNNING,
                PHASE_CANCELLED,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_ok()
    }

    fn try_finalize(&self) -> bool {
        self.phase
            .compare_exchange(
                PHASE_RUNNING,
                PHASE_FINALIZING,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_ok()
    }

    fn phase(&self) -> u8 {
        self.phase.load(Ordering::SeqCst)
    }
}

/// Removes the active-turn slot on every exit path, including cancellation and
/// backend errors.
struct ActiveGuard {
    inner: Arc<Inner>,
    session_id: SessionId,
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.inner
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.session_id);
    }
}

#[derive(Debug, Default)]
struct CancelGate {
    cancelled: std::sync::atomic::AtomicBool,
    notify: Notify,
}

impl CancelGate {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    async fn cancelled(&self) {
        let notified = self.notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if self.cancelled.load(Ordering::SeqCst) {
            return;
        }
        notified.await;
    }
}

impl SessionEngine {
    /// Open or create a journal, take exclusive writer ownership, and recover
    /// stale active sessions.
    ///
    /// # Errors
    ///
    /// Returns a workspace, lock, store, journal, or recovery error.
    pub fn open(path: impl AsRef<Path>, backend: SharedBackend) -> Result<Self, CoreError> {
        Self::open_with_dispatcher(path, backend, None)
    }

    /// Open an engine with a tool dispatcher for the engine-owned agent loop.
    ///
    /// # Errors
    ///
    /// Returns a workspace, lock, store, journal, or recovery error.
    pub fn open_with_dispatcher(
        path: impl AsRef<Path>,
        backend: SharedBackend,
        dispatcher: Option<Arc<dyn ToolDispatcher>>,
    ) -> Result<Self, CoreError> {
        Self::open_with_parts(path, backend, dispatcher, None)
    }

    /// Open an engine with a dispatcher and a human approval boundary.
    ///
    /// # Errors
    ///
    /// Returns a workspace, lock, store, journal, or recovery error.
    pub fn open_with_parts(
        path: impl AsRef<Path>,
        backend: SharedBackend,
        dispatcher: Option<Arc<dyn ToolDispatcher>>,
        approvals: Option<Arc<dyn ApprovalGate>>,
    ) -> Result<Self, CoreError> {
        Self::open_with_parts_and_wait(
            path,
            backend,
            dispatcher,
            approvals,
            WRITER_LOCK_WAIT,
            || {},
        )
    }

    /// Test-only entry point that overrides the writer-lock wait window so
    /// tests of a live owner stay fast.
    #[doc(hidden)]
    pub fn open_with_writer_lock_wait(
        path: impl AsRef<Path>,
        backend: SharedBackend,
        wait: Duration,
    ) -> Result<Self, CoreError> {
        Self::open_with_parts_and_wait(path, backend, None, None, wait, || {})
    }

    fn open_with_parts_and_wait(
        path: impl AsRef<Path>,
        backend: SharedBackend,
        dispatcher: Option<Arc<dyn ToolDispatcher>>,
        approvals: Option<Arc<dyn ApprovalGate>>,
        wait: Duration,
        on_contention: impl FnMut(),
    ) -> Result<Self, CoreError> {
        let path = canonical_db_path(path.as_ref())?;
        let lock = acquire_writer_lock_with_wait(&path, wait, on_contention)?;
        let store = MemoryStore::open(&path)?;
        Self::from_parts(store, backend, dispatcher, approvals, Some(lock))
    }

    fn from_parts(
        store: MemoryStore,
        backend: SharedBackend,
        dispatcher: Option<Arc<dyn ToolDispatcher>>,
        approvals: Option<Arc<dyn ApprovalGate>>,
        lock: Option<File>,
    ) -> Result<Self, CoreError> {
        let (bus, _) = broadcast::channel(EVENT_BUS_CAPACITY);
        let engine = Self {
            inner: Arc::new(Inner {
                store: Mutex::new(store),
                backend,
                dispatcher,
                approvals,
                active: Mutex::new(HashMap::new()),
                session_options: Mutex::new(HashMap::new()),
                baselines: Mutex::new(HashMap::new()),
                remote_sessions: Mutex::new(std::collections::BTreeSet::new()),
                max_steps: AtomicUsize::new(initial_max_agent_steps()),
                bus,
                transition: Mutex::new(()),
                _lock: lock,
            }),
        };
        engine.recover()?;
        Ok(engine)
    }

    /// Subscribe to journal and status notifications.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<EngineNotification> {
        self.inner.bus.subscribe()
    }

    /// Current default maximum inference/tool rounds per turn.
    #[must_use]
    pub fn max_agent_steps(&self) -> usize {
        self.inner.max_steps.load(Ordering::SeqCst)
    }

    /// Update the default maximum inference/tool rounds per turn.
    pub fn set_max_agent_steps(&self, value: usize) {
        self.inner
            .max_steps
            .store(clamp_agent_steps(value), Ordering::SeqCst);
    }

    /// Atomically read, mutate, and persist per-session runtime options.
    ///
    /// The whole read-modify-write runs under the engine transition lock so
    /// concurrent handlers that update different fields cannot clobber each
    /// other. Missing sessions are rejected.
    ///
    /// # Errors
    ///
    /// Returns a store error when the session does not exist.
    pub fn update_session_options<F>(
        &self,
        session_id: SessionId,
        update: F,
    ) -> Result<SessionOptions, CoreError>
    where
        F: FnOnce(&mut SessionOptions),
    {
        let _transition = self
            .inner
            .transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let updated = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.session(session_id)?;
            let mut record = match store.session_options_json(session_id)? {
                Some(encoded) => {
                    serde_json::from_str::<SessionOptionsRecord>(&encoded).unwrap_or_default()
                }
                None => SessionOptionsRecord::default(),
            };
            update(&mut record.options);
            if record.options.max_steps.is_some() {
                record.options.max_steps = record.options.max_steps.map(clamp_agent_steps);
            }
            record.options.system_prompt_append = record
                .options
                .system_prompt_append
                .take()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty());
            record.options.max_tokens = record.options.max_tokens.filter(|value| *value > 0);
            record.options = normalize_verification_options(record.options);
            let encoded =
                serde_json::to_string(&record).map_err(fcode_memory::MemoryError::Json)?;
            store.set_session_options(session_id, &encoded)?;
            record.options
        };
        self.inner
            .session_options
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id, updated.clone());
        Ok(updated)
    }

    /// Configure per-session runtime options (step budget, token cap, system
    /// prompt append). Missing sessions are rejected.
    ///
    /// # Errors
    ///
    /// Returns a store error when the session does not exist.
    pub fn configure_session(
        &self,
        session_id: SessionId,
        options: SessionOptions,
    ) -> Result<(), CoreError> {
        self.update_session_options(session_id, move |current| *current = options)?;
        Ok(())
    }

    /// Read the configured per-session runtime options, loading durable
    /// options from the store when they are not cached in memory yet.
    #[must_use]
    pub fn session_options(&self, session_id: SessionId) -> SessionOptions {
        {
            let cache = self
                .inner
                .session_options
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(options) = cache.get(&session_id) {
                return options.clone();
            }
        }
        let loaded = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match store.session_options_json(session_id) {
                Ok(Some(encoded)) => match serde_json::from_str::<SessionOptionsRecord>(&encoded) {
                    Ok(record) => Some(record.options),
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            %session_id,
                            "stored session options could not be decoded"
                        );
                        None
                    }
                },
                Ok(None) => None,
                Err(error) => {
                    tracing::warn!(%error, %session_id, "stored session options could not be loaded");
                    None
                }
            }
        };
        let mut cache = self
            .inner
            .session_options
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(existing) = cache.get(&session_id) {
            return existing.clone();
        }
        let options = loaded.unwrap_or_default();
        cache.insert(session_id, options.clone());
        options
    }

    /// Workspace baseline recorded on this session's first local turn, if any.
    #[must_use]
    pub fn session_baseline(&self, session_id: SessionId) -> Option<WorkspaceBaseline> {
        self.cached_baseline(session_id)
    }

    /// Record the session baseline once and run the cheap pre-turn workspace
    /// check on `cwd`.
    ///
    /// Remote sessions have no directory on the daemon host and return `Ok(None)`.
    /// Plain non-git workspaces record `git: false` and only verify that the
    /// directory still exists and is readable.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Workspace`] when the workspace directory is missing
    /// or unreadable, or when a `.git` directory recorded in the baseline has
    /// vanished or broken since then.
    pub async fn preflight_workspace(
        &self,
        session_id: SessionId,
        cwd: &str,
    ) -> Result<Option<WorkspaceBaseline>, CoreError> {
        if self.is_remote_session(session_id) {
            return Ok(None);
        }
        if let Some(baseline) = self.cached_baseline(session_id) {
            crate::workspace::check_workspace_async(PathBuf::from(cwd), baseline.clone()).await?;
            return Ok(Some(baseline));
        }
        let baseline = crate::workspace::capture_baseline_async(PathBuf::from(cwd)).await?;
        let existing_or_remote = {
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
            let marker = self.load_workspace_marker_with_store(&store, session_id);
            if marker.remote {
                self.inner
                    .remote_sessions
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(session_id);
                return Ok(None);
            }
            if let Some(existing) = marker.baseline {
                Some(existing)
            } else {
                self.persist_workspace_baseline_locked(&store, session_id, Some(&baseline))?;
                None
            }
        };
        if let Some(existing) = existing_or_remote {
            crate::workspace::check_workspace_async(PathBuf::from(cwd), existing.clone()).await?;
            return Ok(Some(existing));
        }
        self.inner
            .baselines
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id, baseline.clone());
        Ok(Some(baseline))
    }

    fn is_remote_session(&self, session_id: SessionId) -> bool {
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
        let remote = self
            .inner
            .remote_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if remote.contains(&session_id) {
            return true;
        }
        drop(remote);
        let marker = self.load_workspace_marker_with_store(&store, session_id);
        if marker.remote {
            self.inner
                .remote_sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(session_id);
        }
        marker.remote
    }

    fn cached_baseline(&self, session_id: SessionId) -> Option<WorkspaceBaseline> {
        {
            let cache = self
                .inner
                .baselines
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(baseline) = cache.get(&session_id) {
                return Some(baseline.clone());
            }
        }
        let marker = self.load_workspace_marker(session_id);
        let baseline = marker.baseline?;
        self.inner
            .baselines
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(session_id, baseline.clone());
        Some(baseline)
    }

    fn load_workspace_marker(&self, session_id: SessionId) -> WorkspaceMarker {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.load_workspace_marker_with_store(&store, session_id)
    }

    fn load_workspace_marker_with_store(
        &self,
        store: &fcode_memory::MemoryStore,
        session_id: SessionId,
    ) -> WorkspaceMarker {
        let raw = match store.session_options_json(session_id) {
            Ok(Some(encoded)) => encoded,
            Ok(None) => return WorkspaceMarker::default(),
            Err(error) => {
                tracing::warn!(%error, %session_id, "stored session options could not be loaded");
                return WorkspaceMarker::default();
            }
        };
        match serde_json::from_str::<SessionOptionsRecord>(&raw) {
            Ok(record) => WorkspaceMarker {
                remote: record.remote_workspace.unwrap_or(false),
                baseline: record.workspace_baseline,
            },
            Err(error) => {
                tracing::warn!(%error, %session_id, "stored session options could not be decoded");
                WorkspaceMarker::default()
            }
        }
    }

    fn persist_workspace_baseline_locked(
        &self,
        store: &fcode_memory::MemoryStore,
        session_id: SessionId,
        baseline: Option<&WorkspaceBaseline>,
    ) -> Result<Option<WorkspaceBaseline>, CoreError> {
        let mut record = match store.session_options_json(session_id)? {
            Some(encoded) => {
                serde_json::from_str::<SessionOptionsRecord>(&encoded).unwrap_or_default()
            }
            None => SessionOptionsRecord::default(),
        };
        if baseline.is_some() && record.workspace_baseline.is_some() {
            // Baseline is recorded once at first turn and must never be overwritten.
        } else {
            record.workspace_baseline = baseline.cloned();
        }
        let encoded = serde_json::to_string(&record).map_err(fcode_memory::MemoryError::Json)?;
        store.set_session_options(session_id, &encoded)?;
        Ok(record.workspace_baseline)
    }

    fn set_remote_workspace_with_store(
        &self,
        store: &fcode_memory::MemoryStore,
        session_id: SessionId,
        is_remote: bool,
    ) -> Result<(), CoreError> {
        let mut record = match store.session_options_json(session_id)? {
            Some(encoded) => {
                serde_json::from_str::<SessionOptionsRecord>(&encoded).unwrap_or_default()
            }
            None => SessionOptionsRecord::default(),
        };
        record.remote_workspace = Some(is_remote);
        let encoded = serde_json::to_string(&record).map_err(fcode_memory::MemoryError::Json)?;
        store.set_session_options(session_id, &encoded)?;
        let mut remote = self
            .inner
            .remote_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if is_remote {
            remote.insert(session_id);
        } else {
            remote.remove(&session_id);
        }
        Ok(())
    }

    /// Mark a session as remote-backed (`true`) or local (`false`).
    ///
    /// This updates both the in-memory remote-session cache and the persisted
    /// session record so preflight and environment routing stay aligned after
    /// rebinds, restarts, branch, and handoff.
    ///
    /// # Errors
    ///
    /// Returns a store error when the session record cannot be updated.
    pub fn set_remote_workspace(
        &self,
        session_id: SessionId,
        is_remote: bool,
    ) -> Result<(), CoreError> {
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
        self.set_remote_workspace_with_store(&store, session_id, is_remote)
    }

    /// Returns `true` when the session workspace lives on a remote host.
    #[must_use]
    pub fn session_is_remote(&self, session_id: SessionId) -> bool {
        self.is_remote_session(session_id)
    }

    /// Create a session and optionally submit its first prompt.
    ///
    /// # Errors
    ///
    /// Returns a workspace, journal, or backend error.
    pub async fn start_session(
        &self,
        request: StartSessionRequest,
    ) -> Result<StartedSession, CoreError> {
        if request.model.trim().is_empty() {
            return Err(CoreError::InvalidRequest("model must not be empty".into()));
        }
        let cwd = canonical_workspace(&request.cwd)?;
        self.start_session_resolved(request, cwd.display().to_string(), false)
            .await
    }

    /// Start a session bound to a remote environment workspace path.
    ///
    /// The path is kept as supplied (for example a WSL POSIX path or a remote
    /// `ssh://host/path` URL) instead of being canonicalized on the daemon
    /// host; the environment registry and dispatcher route tools to the
    /// target machine.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidRequest`] for an empty model or an
    /// implausible remote path, or a journal/store error.
    pub async fn start_session_remote(
        &self,
        request: StartSessionRequest,
    ) -> Result<StartedSession, CoreError> {
        if request.model.trim().is_empty() {
            return Err(CoreError::InvalidRequest("model must not be empty".into()));
        }
        let cwd = request.cwd.trim().to_string();
        let plausible = cwd.starts_with('/')
            || cwd.starts_with("wsl://")
            || cwd.starts_with("ssh://")
            || cwd.contains("://");
        if !plausible {
            return Err(CoreError::InvalidRequest(
                "remote cwd must be an absolute POSIX path or remote URI".into(),
            ));
        }
        self.start_session_resolved(request, cwd, true).await
    }

    async fn start_session_resolved(
        &self,
        request: StartSessionRequest,
        cwd_text: String,
        remote_workspace: bool,
    ) -> Result<StartedSession, CoreError> {
        // Never seed a session title with the workspace folder name. The first
        // user prompt replaces the placeholder immediately and a background
        // model call may refine it further.
        let title = request
            .title
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| UNTITLED_TITLE.to_string());
        let mut summary = new_summary(title, cwd_text, request.model);
        summary.status = SessionStatus::Idle;
        let session_id = summary.id;
        let event = SessionEvent::new(
            session_id,
            1,
            SessionEventKind::SessionStarted {
                cwd: summary.cwd.clone(),
                model: summary.model.clone(),
                title: summary.title.clone(),
            },
        );
        let fits = event_fits_in_frame(&event)
            .map_err(|error| CoreError::EventTooLarge(error.to_string()))?;
        if !fits {
            return Err(CoreError::EventTooLarge(
                "SessionStarted exceeds the IPC frame limit".to_string(),
            ));
        }
        summary.last_seq = 1;
        summary.event_count = 1;
        summary.updated_at = Timestamp::now();
        {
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
            let options_json = if remote_workspace {
                let record = SessionOptionsRecord {
                    remote_workspace: Some(true),
                    ..SessionOptionsRecord::default()
                };
                Some(serde_json::to_string(&record).map_err(fcode_memory::MemoryError::Json)?)
            } else {
                None
            };
            store.insert_session_event_and_options(&summary, &event, options_json.as_deref())?;
            if remote_workspace {
                self.inner
                    .remote_sessions
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(session_id);
            }
            // Publish only after the session-creation transaction has committed.
            self.publish_event(JournalUpdate { event, summary })?;
        }
        if request.options != SessionOptions::default() {
            let options = request.options.clone();
            let _ = self.configure_session(session_id, options);
        }

        let turn_id = if let Some(prompt) = request.prompt {
            let options = PromptOptions {
                max_steps: request.options.max_steps,
                max_tokens: request.options.max_tokens,
                max_turn_cost_usd: request.options.max_turn_cost_usd,
                max_session_cost_usd: request.options.max_session_cost_usd,
                model: None,
            };
            Some(
                self.submit_prompt_with_options(session_id, TurnId::new(), prompt, options)
                    .await?
                    .turn_id,
            )
        } else {
            None
        };
        let summary = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.session(session_id)?
        };
        Ok(StartedSession { summary, turn_id })
    }

    /// Submit a prompt and drive one foreground turn.
    ///
    /// The turn runs in an engine-owned Tokio task. Dropping the caller's future
    /// does not abandon the journal transition; cancellation is explicit.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::SessionBusy`] for overlapping prompts,
    /// [`CoreError::SessionClosed`] for terminal sessions, and backend/journal
    /// errors after the failure has been journaled.
    pub async fn submit_prompt(
        &self,
        session_id: SessionId,
        text: String,
    ) -> Result<TurnOutcome, CoreError> {
        self.submit_prompt_with_turn(session_id, TurnId::new(), text)
            .await
    }

    /// Submit a prompt with a client-supplied idempotency turn id.
    ///
    /// # Errors
    ///
    /// See [`Self::begin_prompt`] and [`Self::run_ticket`].
    pub async fn submit_prompt_with_turn(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        text: String,
    ) -> Result<TurnOutcome, CoreError> {
        self.submit_prompt_with_images(session_id, turn_id, text, Vec::new())
            .await
    }

    /// Submit a prompt with base64 image attachments and a client-supplied
    /// idempotency turn id.
    ///
    /// Attachments are validated against the engine's count, MIME, and size
    /// limits, journaled as part of the text-only user event only through the
    /// original text, and delivered to the backend on every step of the turn.
    /// An empty text with images runs the model with [`IMAGE_ONLY_PROMPT`](crate::backend::IMAGE_ONLY_PROMPT).
    ///
    /// # Errors
    ///
    /// See [`Self::begin_prompt`] and [`Self::run_ticket`], plus
    /// [`validate_images`] for attachment rejection.
    pub async fn submit_prompt_with_images(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        text: String,
        images: Vec<PromptImage>,
    ) -> Result<TurnOutcome, CoreError> {
        self.submit_prompt_with_images_and_limit(session_id, turn_id, text, images, None)
            .await
    }

    /// Submit a prompt with optional per-turn step budget override.
    ///
    /// # Errors
    ///
    /// See [`Self::begin_prompt`] and [`Self::run_ticket`], plus
    /// [`validate_images`] for attachment rejection.
    pub async fn submit_prompt_with_images_and_limit(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        text: String,
        images: Vec<PromptImage>,
        max_steps: Option<usize>,
    ) -> Result<TurnOutcome, CoreError> {
        self.submit_prompt_with_images_options(
            session_id,
            turn_id,
            text,
            images,
            PromptOptions {
                max_steps,
                max_tokens: None,
                model: None,
                ..PromptOptions::default()
            },
        )
        .await
    }

    /// Submit a prompt with image attachments and per-turn options (step
    /// budget, output-token cap, model route).
    ///
    /// # Errors
    ///
    /// See [`Self::begin_prompt`] and [`Self::run_ticket`], plus
    /// [`validate_images`] for attachment rejection.
    pub async fn submit_prompt_with_options(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        text: String,
        options: PromptOptions,
    ) -> Result<TurnOutcome, CoreError> {
        self.submit_prompt_with_images_options(session_id, turn_id, text, Vec::new(), options)
            .await
    }

    /// Submit a prompt with image attachments and per-turn options.
    ///
    /// # Errors
    ///
    /// See [`Self::begin_prompt`] and [`Self::run_ticket`], plus
    /// [`validate_images`] for attachment rejection.
    pub async fn submit_prompt_with_images_options(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        text: String,
        images: Vec<PromptImage>,
        options: PromptOptions,
    ) -> Result<TurnOutcome, CoreError> {
        validate_images(&images)?;
        let mut ticket = self.begin_prompt_with_images(session_id, turn_id, &text, &images)?;
        if let Some(value) = options.max_steps {
            ticket.set_max_steps(value);
        }
        if let Some(value) = options.max_tokens {
            ticket.set_max_tokens(value);
        }
        if let Some(value) = options.max_turn_cost_usd {
            ticket.set_max_turn_cost_usd(value);
        }
        if let Some(value) = options.max_session_cost_usd {
            ticket.set_max_session_cost_usd(value);
        }
        if let Some(model) = options.model {
            if model.trim().is_empty() || model.len() > 512 {
                return Err(CoreError::InvalidRequest(
                    "model route must be 1..=512 bytes".to_string(),
                ));
            }
            ticket.set_model(model);
        }
        self.run_ticket_with_images(ticket, text, images).await
    }

    /// Validate and reserve a foreground turn synchronously.
    ///
    /// The daemon acknowledges the prompt only after this succeeds, so Busy,
    /// Closed, NotFound, and duplicate-turn errors are correlated and visible.
    /// The caller must pass the ticket to [`Self::run_ticket`].
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::SessionBusy`], [`CoreError::SessionClosed`],
    /// [`CoreError::DuplicateTurn`], or a journal error.
    pub fn begin_prompt(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        text: &str,
    ) -> Result<PromptTicket, CoreError> {
        self.begin_prompt_with_images(session_id, turn_id, text, &[])
    }

    /// Validate and reserve a foreground turn that may carry image
    /// attachments. Empty text is admitted only when images are attached;
    /// the turn then runs the model with the image-only prompt.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::begin_prompt`].
    pub fn begin_prompt_with_images(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        text: &str,
        images: &[PromptImage],
    ) -> Result<PromptTicket, CoreError> {
        if text.trim().is_empty() && images.is_empty() {
            return Err(CoreError::InvalidRequest("prompt must not be empty".into()));
        }
        if text.len() > MAX_PROMPT_BYTES {
            return Err(CoreError::InvalidRequest(format!(
                "prompt is {} bytes, limit is {MAX_PROMPT_BYTES}",
                text.len()
            )));
        }
        let gate = CancelGate::new();
        let state = TurnState::new();
        {
            // Keep the active-slot lock narrow: admission validation and journal
            // scans must not block cancellation or other session controls.
            let active = self
                .inner
                .active
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if active.contains_key(&session_id) {
                return Err(CoreError::SessionBusy(session_id));
            }
        }
        {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.session(session_id)?;
            if turn_exists(&store, session_id, turn_id)? {
                return Err(CoreError::DuplicateTurn(turn_id));
            }
        }
        let status = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.session(session_id)?.status
        };
        if matches!(
            status,
            SessionStatus::Active | SessionStatus::AwaitingApproval
        ) {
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
                if projected.status.is_terminal() || projected.status.accepts_prompts() {
                    None
                } else {
                    let from_seq = projected.last_seq;
                    projected.status = SessionStatus::Idle;
                    let event = append_locked(
                        &store,
                        &mut projected,
                        SessionEventKind::SessionResumed { from_seq },
                    )?;
                    Some(JournalUpdate {
                        event,
                        summary: projected,
                    })
                }
            };
            if let Some(update) = update {
                self.publish_event(update)?;
            }
        }
        // Re-check the session and reserve the active slot under the same
        // locks used by `delete_session`, so deletion cannot remove the row
        // between admission validation and turn execution. Lock order is
        // `active` then `transition` (matching `end_session`) to avoid a
        // submit/end lock inversion.
        let mut active = self
            .inner
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if active.contains_key(&session_id) {
            return Err(CoreError::SessionBusy(session_id));
        }
        let admission_transition = self
            .inner
            .transition
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let summary = {
            let store = self
                .inner
                .store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            store.session(session_id)?
        };
        if !summary.status.accepts_prompts() {
            return Err(CoreError::SessionClosed(session_id));
        }
        active.insert(
            session_id,
            ActiveTurn {
                turn_id,
                gate: Arc::clone(&gate),
                state: Arc::clone(&state),
            },
        );
        drop(active);
        drop(admission_transition);
        let guard = ActiveGuard {
            inner: Arc::clone(&self.inner),
            session_id,
        };
        Ok(PromptTicket {
            session_id,
            turn_id,
            gate,
            state,
            guard: Some(guard),
            max_steps: None,
            max_tokens: None,
            model: None,
            max_turn_cost_usd: None,
            max_session_cost_usd: None,
            instruction_working_dir: None,
        })
    }

    /// Run a reserved turn in an engine-owned task and await its outcome.
    ///
    /// # Errors
    ///
    /// Returns backend/journal errors after they are journaled.
    pub async fn run_ticket(
        &self,
        ticket: PromptTicket,
        text: String,
    ) -> Result<TurnOutcome, CoreError> {
        self.run_ticket_with_images(ticket, text, Vec::new()).await
    }

    /// Run a reserved turn with image attachments in an engine-owned task and
    /// await its outcome.
    ///
    /// # Errors
    ///
    /// Returns backend/journal errors after they are journaled.
    pub async fn run_ticket_with_images(
        &self,
        ticket: PromptTicket,
        text: String,
        images: Vec<PromptImage>,
    ) -> Result<TurnOutcome, CoreError> {
        let engine = self.clone();
        let mut ticket = ticket;
        let session_id = ticket.session_id;
        let turn_id = ticket.turn_id;
        let gate = Arc::clone(&ticket.gate);
        let state = Arc::clone(&ticket.state);
        let guard = ticket.guard.take();
        let max_steps = ticket.max_steps;
        let max_tokens = ticket.max_tokens;
        let model_override = ticket.model;
        let max_turn_cost_usd = ticket.max_turn_cost_usd;
        let max_session_cost_usd = ticket.max_session_cost_usd;
        let instruction_working_dir = ticket.instruction_working_dir;
        let task = tokio::spawn(async move {
            let _guard = guard;
            engine
                .run_turn(TurnRequest {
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
                })
                .await
        });
        task.await
            .map_err(|error| CoreError::Backend(format!("turn task failed: {error}")))?
    }

    /// Publish an ephemeral token-level streaming delta to live subscribers.
    ///
    /// Deltas are best-effort push notifications and are never persisted to the
    /// SQLite journal; the final `AssistantMessage` event remains authoritative.
    pub fn publish_delta(
        &self,
        session_id: SessionId,
        turn_id: TurnId,
        text: impl Into<String>,
        reasoning: Option<String>,
    ) {
        let text = text.into();
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Deltas are live-only, and end_session journals its terminal events
        // under this same store lock. Publishing while holding it means the
        // delta either precedes the terminal batch completely or is dropped
        // because the session is already terminal; otherwise an in-flight
        // backend callback could order a Delta after TurnCancelled.
        let live = store
            .session(session_id)
            .is_ok_and(|summary| !summary.status.is_terminal());
        if !live {
            return;
        }
        let _ = self.inner.bus.send(EngineNotification::Delta {
            session_id,
            turn_id,
            text,
            reasoning,
        });
    }

    /// Cancel the session's active turn and return its identifier.
    #[must_use]
    pub fn cancel_active_turn(&self, session_id: SessionId) -> Option<TurnId> {
        let active = self
            .inner
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let turn = active.get(&session_id)?;
        if !turn.state.try_cancel() {
            return None;
        }
        turn.gate.cancel();
        Some(turn.turn_id)
    }

    /// Cancel the matching active turn.
    #[must_use]
    pub fn cancel_turn(&self, session_id: SessionId, turn_id: TurnId) -> bool {
        let active = self
            .inner
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(turn) = active.get(&session_id)
            && turn.turn_id == turn_id
        {
            if !turn.state.try_cancel() {
                return false;
            }
            turn.gate.cancel();
            return true;
        }
        false
    }

    /// Append `SessionEnded`, cancel outstanding work, and close the session.
    ///
    /// # Errors
    ///
    /// Returns a journal or not-found error.
    pub fn end_session(&self, session_id: SessionId, reason: EndReason) -> Result<(), CoreError> {
        let active = self
            .inner
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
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
                None
            } else {
                let mut events = Vec::new();
                for claim in pending_claims(&store, session_id)? {
                    let event = next_event(
                        &mut projected,
                        SessionEventKind::ToolCallCompleted {
                            turn_id: claim.turn_id,
                            call_id: claim.call_id,
                            ok: false,
                            output: "indeterminate: session ended while the tool was running; filesystem changes may have occurred".to_string(),
                            duration_ms: 0,
                            reason: None,
                            timeout_ms: None,
                        },
                    )?;
                    events.push(event);
                }
                if let Some(turn) = active.get(&session_id) {
                    let latest = store.latest_event(session_id)?;
                    let persisted_turn = matches!(
                        latest.as_ref().map(|event| &event.kind),
                        Some(
                            SessionEventKind::UserMessage { .. }
                                | SessionEventKind::ProviderRetry { .. }
                                | SessionEventKind::ToolCallRequested { .. }
                                | SessionEventKind::ToolCallCompleted { .. }
                        )
                    );
                    let phase = turn.state.phase();
                    let cancel_owns = persisted_turn
                        && (phase == PHASE_CANCELLED
                            || (phase == PHASE_RUNNING && turn.state.try_cancel()));
                    if cancel_owns {
                        turn.gate.cancel();
                        turn::partial_events_locked(
                            &mut projected,
                            turn.turn_id,
                            &turn.state,
                            &mut events,
                        )?;
                        let event = next_event(
                            &mut projected,
                            SessionEventKind::TurnCancelled {
                                turn_id: turn.turn_id,
                                reason: "session ended".to_string(),
                            },
                        )?;
                        events.push(event);
                    } else {
                        turn.gate.cancel();
                    }
                }
                projected.status = SessionStatus::Ended;
                let event = next_event(&mut projected, SessionEventKind::SessionEnded { reason })?;
                events.push(event);
                store.append_events_and_summary(&events, &projected)?;
                Some((events, projected))
            }
        };
        self.inner
            .session_options
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&session_id);
        if let Some((events, summary)) = batch {
            self.publish_batch(events, summary)?;
        }
        Ok(())
    }

    /// Delete a session and its journal. Active turns reject the deletion so
    /// a running turn can never write into a vanished session.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::SessionNotFound`] for an unknown session,
    /// [`CoreError::SessionBusy`] while a turn is active, or a store error.
    pub fn delete_session(&self, session_id: SessionId) -> Result<(), CoreError> {
        // Hold the active lock then transition across the check and deletion
        // so prompt admission cannot reserve a turn for a session being deleted.
        let active = self
            .inner
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if active.contains_key(&session_id) {
            return Err(CoreError::SessionBusy(session_id));
        }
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
        store.delete_session(session_id)?;
        drop(store);
        self.inner
            .session_options
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&session_id);
        self.inner
            .baselines
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&session_id);
        self.inner
            .remote_sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&session_id);
        Ok(())
    }

    /// List sessions, newest first.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn list_sessions(&self, limit: u32) -> Result<Vec<SessionSummary>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.list_sessions(limit.clamp(1, fcode_protocol::MAX_SESSION_PAGE))?)
    }

    /// List every persisted session, newest first.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn list_all_sessions(&self) -> Result<Vec<SessionSummary>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.list_sessions(u32::MAX)?)
    }

    /// Load a journal window.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn events(
        &self,
        session_id: SessionId,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<SessionEvent>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.load_events(
            session_id,
            after_seq,
            limit.clamp(1, fcode_protocol::MAX_EVENT_PAGE),
        )?)
    }

    /// Return the newest `limit` events for a session, oldest-first.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn recent_events(
        &self,
        session_id: SessionId,
        limit: u32,
    ) -> Result<Vec<SessionEvent>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.recent_events(session_id, limit.clamp(1, fcode_protocol::MAX_EVENT_PAGE))?)
    }

    /// Whether newer events exist after `seq`.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn has_events_after(&self, session_id: SessionId, seq: u64) -> Result<bool, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.has_events_after(session_id, seq)?)
    }

    /// Switch the provider/model without losing journal context.
    ///
    /// # Errors
    ///
    /// Returns a journal/session error, or [`CoreError::InvalidRequest`] for an
    /// empty route or a terminal session.
    pub fn set_session_model(
        &self,
        session_id: SessionId,
        model: String,
    ) -> Result<SessionSummary, CoreError> {
        if model.trim().is_empty() || model.len() > 512 {
            return Err(CoreError::InvalidRequest(
                "model route must be 1..=512 bytes".to_string(),
            ));
        }
        if self
            .inner
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(&session_id)
        {
            return Err(CoreError::SessionBusy(session_id));
        }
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
            let from = projected.model.clone();
            // Mode switches and repeated selections can re-submit the active
            // route. Never journal a no-op ModelChanged event or surface a
            // fake `model switched · X → X` system note.
            if from == model {
                return Ok(projected);
            }
            projected.model = model.clone();
            let event = append_locked(
                &store,
                &mut projected,
                SessionEventKind::ModelChanged { from, to: model },
            )?;
            JournalUpdate {
                event,
                summary: projected,
            }
        };
        let summary = update.summary.clone();
        self.publish_event(update)?;
        Ok(summary)
    }

    /// Rename a session explicitly (Desktop modal or TUI `/rename`).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidRequest`] for an empty or overlong title, or
    /// a journal/session error.
    pub fn rename_session(
        &self,
        session_id: SessionId,
        title: String,
    ) -> Result<SessionSummary, CoreError> {
        let title = sanitize_manual_title(&title).map_err(CoreError::InvalidRequest)?;
        self.apply_title(session_id, title, None, false, TitleOrigin::Manual)
    }

    fn apply_generated_title(
        &self,
        session_id: SessionId,
        expected_current: &str,
        title: String,
    ) -> Result<(), CoreError> {
        self.apply_title(
            session_id,
            title,
            Some(expected_current),
            true,
            TitleOrigin::Generated,
        )?;
        Ok(())
    }

    fn apply_title(
        &self,
        session_id: SessionId,
        title: String,
        expected_current: Option<&str>,
        skip_terminal: bool,
        origin: TitleOrigin,
    ) -> Result<SessionSummary, CoreError> {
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
            if skip_terminal && projected.status.is_terminal() {
                return Ok(projected);
            }
            let latest_origin = store.latest_title_origin(session_id)?;
            if origin != TitleOrigin::Manual && latest_origin == Some(TitleOrigin::Manual) {
                return Ok(projected);
            }
            if let Some(expected) = expected_current
                && projected.title != expected
            {
                return Ok(projected);
            }
            if projected.title == title
                && (origin != TitleOrigin::Manual || latest_origin == Some(TitleOrigin::Manual))
            {
                return Ok(projected);
            }
            projected.title = title.clone();
            let event = append_locked(
                &store,
                &mut projected,
                SessionEventKind::SessionRenamed { title, origin },
            )?;
            JournalUpdate {
                event,
                summary: projected,
            }
        };
        let summary = update.summary.clone();
        self.publish_event(update)?;
        Ok(summary)
    }

    fn spawn_title_refinement(
        &self,
        session_id: SessionId,
        model: String,
        prompt: String,
        provisional: String,
    ) {
        if prompt.trim().is_empty() || model.trim().is_empty() {
            return;
        }
        let engine = self.clone();
        let prompt = prompt.chars().take(2_000).collect::<String>();
        tokio::spawn(async move {
            let generated = tokio::time::timeout(
                Duration::from_secs(15),
                engine.inner.backend.generate_title(&model, &prompt),
            )
            .await;
            let Ok(Ok(raw)) = generated else {
                return;
            };
            let Some(title) = sanitize_generated_title(&raw) else {
                return;
            };
            if title.eq_ignore_ascii_case(&provisional) {
                return;
            }
            let _ = engine.apply_generated_title(session_id, &provisional, title);
        });
    }

    /// Branch a session: create a new idle session with a copy of the source
    /// conversation and a visible parent link.
    ///
    /// `remote_workspace` controls the persisted workspace marker for the new
    /// child. Pass `true` only when the child session is actually bound to a
    /// remote execution environment.
    ///
    /// # Errors
    ///
    /// Returns a journal/session error.
    pub fn branch_session(
        &self,
        source: SessionId,
        title: Option<String>,
        remote_workspace: bool,
    ) -> Result<SessionSummary, CoreError> {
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
        let source_summary = store.session(source)?;
        let title = title.unwrap_or_else(|| format!("{} · branch", source_summary.title));
        let mut summary = fcode_memory::new_summary(
            title,
            source_summary.cwd.clone(),
            source_summary.model.clone(),
        );
        summary.parent_id = Some(source);
        summary.status = SessionStatus::Idle;
        let started = SessionEvent::new(
            summary.id,
            1,
            SessionEventKind::SessionStarted {
                cwd: summary.cwd.clone(),
                model: summary.model.clone(),
                title: summary.title.clone(),
            },
        );
        summary.last_seq = 1;
        summary.event_count = 1;
        let options_json = if remote_workspace {
            let record = SessionOptionsRecord {
                remote_workspace: Some(true),
                ..SessionOptionsRecord::default()
            };
            Some(serde_json::to_string(&record).map_err(fcode_memory::MemoryError::Json)?)
        } else {
            None
        };
        store.insert_session_event_and_options(&summary, &started, options_json.as_deref())?;
        if remote_workspace {
            self.inner
                .remote_sessions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(summary.id);
        }
        // Publish only after the session-creation transaction has committed.
        self.publish_event(JournalUpdate {
            event: started,
            summary: summary.clone(),
        })?;
        let branched = append_locked(
            &store,
            &mut summary,
            SessionEventKind::SessionBranched { parent: source },
        )?;
        self.publish_event(JournalUpdate {
            event: branched,
            summary: summary.clone(),
        })?;
        for event in store.recent_events(source, 200)? {
            let keep = matches!(
                event.kind,
                SessionEventKind::UserMessage { .. }
                    | SessionEventKind::AssistantMessage { .. }
                    | SessionEventKind::ToolCallRequested { .. }
                    | SessionEventKind::ToolCallCompleted { .. }
                    | SessionEventKind::ModelChanged { .. }
            );
            if !keep {
                continue;
            }
            let copied = append_locked(&store, &mut summary, event.kind)?;
            self.publish_event(JournalUpdate {
                event: copied,
                summary: summary.clone(),
            })?;
        }
        drop(store);
        drop(_transition);
        Ok(summary)
    }

    /// Store one user- or agent-authored CoALA memory item.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn remember(
        &self,
        layer: fcode_memory::MemoryLayer,
        content: String,
    ) -> Result<fcode_memory::MemoryItem, CoreError> {
        let item = fcode_memory::MemoryItem::new(layer, content);
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        store.put_memory_item(&item)?;
        Ok(item)
    }

    /// List CoALA memory items in one layer, newest first.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn memories(
        &self,
        layer: fcode_memory::MemoryLayer,
        limit: u32,
    ) -> Result<Vec<fcode_memory::MemoryItem>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.list_memory(layer, limit)?)
    }

    /// Delete one CoALA memory item.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn forget(&self, id: fcode_memory::MemoryId) -> Result<(), CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        store.delete_memory_item(id)?;
        Ok(())
    }

    /// Add a per-session note stored beside the journal.
    ///
    /// # Errors
    ///
    /// Returns a store error when the session is missing, the note is invalid,
    /// or SQLite fails.
    pub fn add_note(
        &self,
        session_id: SessionId,
        title: &str,
        body: &str,
    ) -> Result<fcode_memory::SessionNote, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.add_session_note(session_id, title, body)?)
    }

    /// List notes for one session in creation order.
    ///
    /// # Errors
    ///
    /// Returns a store error when the session is missing or SQLite fails.
    pub fn notes(
        &self,
        session_id: SessionId,
        limit: u32,
    ) -> Result<Vec<fcode_memory::SessionNote>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.list_session_notes(session_id, limit)?)
    }

    /// List notes across all sessions, newest first.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn all_notes(&self, limit: u32) -> Result<Vec<fcode_memory::SessionNote>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.list_all_session_notes(limit)?)
    }

    /// Delete one note scoped to its owning session.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn delete_note(&self, session_id: SessionId, note_id: &str) -> Result<bool, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.delete_session_note(session_id, note_id)?)
    }

    /// Full-text search across the durable journal.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn search_journal(
        &self,
        query: &str,
        limit: u32,
    ) -> Result<Vec<fcode_memory::SearchHit>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.search(query, limit)?)
    }

    /// Full-text search across the durable journal with selectable mode.
    ///
    /// `SearchMode::Exact` preserves existing behavior. `SearchMode::Hybrid`
    /// applies deterministic local reranking over FTS5 candidates with no
    /// remote network calls.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn search_journal_with_mode(
        &self,
        query: &str,
        limit: u32,
        mode: fcode_memory::SearchMode,
    ) -> Result<Vec<fcode_memory::JournalSearchHit>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.search_journal(query, limit, mode, None)?)
    }

    /// Full-text search across stored CoALA memory items.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn search_memory_items(
        &self,
        query: &str,
        limit: u32,
        mode: fcode_memory::SearchMode,
    ) -> Result<Vec<fcode_memory::MemoryItemHit>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.search_memory_items(query, limit, mode, None)?)
    }

    /// Read the CoALA oplog.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn memory_oplog(&self, limit: u32) -> Result<Vec<fcode_memory::OplogEntry>, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(store.oplog(limit)?)
    }

    /// Summary plus the newest journal page.
    ///
    /// # Errors
    ///
    /// Returns a store error.
    pub fn snapshot(&self, session_id: SessionId) -> Result<SessionSnapshot, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let summary = store.session(session_id)?;
        let events = store.load_events(session_id, 0, fcode_protocol::DEFAULT_EVENT_PAGE)?;
        Ok(SessionSnapshot { summary, events })
    }

    /// Cumulative token usage and estimated spend of a session, reconstructed
    /// from the durable journal.
    ///
    /// This is the same total the `max_session_cost_usd` cap enforces, so a
    /// client readout can never disagree with the cap.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::SessionNotFound`] for an unknown session or a
    /// store error when a journal page cannot be read.
    pub fn session_spend(&self, session_id: SessionId) -> Result<SessionSpend, CoreError> {
        let store = self
            .inner
            .store
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        store.session(session_id)?;
        Ok(session_spend_from_journal(&store, session_id)?.spend)
    }
}

mod helpers;
mod recovery;
mod tools;
mod turn;

use helpers::*;

#[cfg(test)]
mod verification_options_tests {
    use super::{SessionOptions, normalize_verification_options};
    use fcode_protocol::VerificationCheckSpec;

    #[test]
    fn normalize_verification_options_filters_blank_programs_before_cap() {
        let mut checks = Vec::new();
        for _ in 0..8 {
            checks.push(VerificationCheckSpec {
                name: "blank".to_string(),
                program: "   ".to_string(),
                args: Vec::new(),
                timeout_ms: None,
                output_cap: None,
            });
        }
        checks.push(VerificationCheckSpec {
            name: String::new(),
            program: "cargo".to_string(),
            args: vec!["test".to_string()],
            timeout_ms: None,
            output_cap: None,
        });
        let options = normalize_verification_options(SessionOptions {
            verification_checks: checks,
            ..SessionOptions::default()
        });
        assert_eq!(options.verification_checks.len(), 1);
        assert_eq!(options.verification_checks[0].program, "cargo");
        assert_eq!(options.verification_checks[0].name, "cargo");
    }
}

#[cfg(test)]
mod spend_cap_tests {
    use super::check_spend_cap;

    #[test]
    fn spend_cap_enforces_turn_and_session_limits_and_ignores_invalid() {
        assert_eq!(check_spend_cap(0.05, 0.20, Some(0.10), Some(0.50)), None);
        assert!(
            check_spend_cap(0.10, 0.10, Some(0.10), Some(0.50))
                .expect("turn cap")
                .contains("turn spend cap")
        );
        assert!(
            check_spend_cap(0.05, 0.50, Some(0.10), Some(0.50))
                .expect("session cap")
                .contains("session spend cap")
        );
        assert_eq!(check_spend_cap(1.0, 2.0, Some(0.0), Some(f64::NAN)), None);
    }

    #[test]
    fn session_cap_compares_cumulative_spend_and_reports_both_amounts() {
        // A cheap current turn must still trip when prior turns already used
        // the session budget: the session argument is cumulative by contract.
        let reason = check_spend_cap(0.01, 0.60, Some(1.0), Some(0.50))
            .expect("cumulative session spend must trip the cap");
        assert!(reason.contains("session spend cap reached"), "{reason}");
        assert!(reason.contains("$0.6000 >= $0.5000"), "{reason}");
        // Structured hints stay in the English core message; clients localize
        // by matching the stable `spend cap reached` marker.
        assert!(reason.contains("max_session_cost_usd"), "{reason}");

        let turn_reason = check_spend_cap(0.60, 1.80, Some(0.50), Some(5.0))
            .expect("turn cap must win before the session cap");
        assert!(
            turn_reason.contains("turn spend cap reached"),
            "{turn_reason}"
        );
        assert!(turn_reason.contains("$0.6000 >= $0.5000"), "{turn_reason}");
        assert!(turn_reason.contains("max_turn_cost_usd"), "{turn_reason}");
    }
}

#[cfg(test)]
mod session_spend_tests {
    use super::*;

    fn step_event(
        session: SessionId,
        seq: u64,
        turn: TurnId,
        model: &str,
        input_tokens: u64,
        output_tokens: u64,
    ) -> SessionEvent {
        SessionEvent::new(
            session,
            seq,
            SessionEventKind::StepCompleted {
                turn_id: turn,
                step: u32::try_from(seq).unwrap_or(u32::MAX),
                model: model.to_string(),
                usage: TokenUsage {
                    input_tokens,
                    output_tokens,
                    reasoning_tokens: None,
                    cached_input_tokens: None,
                },
                tool_calls: 0,
                duration_ms: 1,
                attempts: 1,
            },
        )
    }

    fn assistant_event(
        session: SessionId,
        seq: u64,
        turn: TurnId,
        model: &str,
        input_tokens: u64,
        output_tokens: u64,
    ) -> SessionEvent {
        SessionEvent::new(
            session,
            seq,
            SessionEventKind::AssistantMessage {
                turn_id: turn,
                text: "answer".to_string(),
                reasoning: None,
                model: model.to_string(),
                usage: Some(TokenUsage {
                    input_tokens,
                    output_tokens,
                    reasoning_tokens: None,
                    cached_input_tokens: None,
                }),
            },
        )
    }

    #[test]
    fn journal_reconstruction_counts_every_turn_exactly_once() {
        let store = MemoryStore::open_in_memory().expect("store");
        let summary = new_summary("spend", "/workspace/fcode", "mock-alpha/model-fast");
        let session = summary.id;
        store.upsert_session(&summary).expect("session");

        let journaled = TurnId::new();
        let legacy = TurnId::new();
        let free = TurnId::new();
        // Turn with step telemetry: two $0.30 steps plus the duplicate usage
        // on the assistant message that must not be counted twice.
        store
            .append_event(&step_event(
                session,
                1,
                journaled,
                "mock-alpha/model-fast",
                60_000,
                8_000,
            ))
            .expect("step 1");
        store
            .append_event(&step_event(
                session,
                2,
                journaled,
                "mock-alpha/model-fast",
                60_000,
                8_000,
            ))
            .expect("step 2");
        store
            .append_event(&assistant_event(
                session,
                3,
                journaled,
                "mock-alpha/model-fast",
                60_000,
                8_000,
            ))
            .expect("assistant");
        // Turn from a journal written before step telemetry existed: only the
        // assistant message carries usage, so it is the fallback.
        store
            .append_event(&assistant_event(
                session,
                4,
                legacy,
                "mock-alpha/model-fast",
                100_000,
                20_000,
            ))
            .expect("legacy assistant");
        // Free and local models never contribute spend.
        store
            .append_event(&step_event(
                session,
                5,
                free,
                "openrouter/demo:free",
                500,
                500,
            ))
            .expect("free step");

        let reconstructed = session_spend_from_journal(&store, session).expect("spend");
        let spend = reconstructed.spend;
        assert!(
            (spend.estimated_cost_usd - 1.2).abs() < 1e-9,
            "{}",
            spend.estimated_cost_usd
        );
        assert_eq!(reconstructed.cost_micro_usd, 1_200_000);
        // Tokens are counted for every model; only the cost of free/local
        // models collapses to zero.
        assert_eq!(spend.input_tokens, 220_500);
        assert_eq!(spend.output_tokens, 36_500);
    }

    #[test]
    fn partial_step_journal_failure_uses_the_higher_assistant_usage() {
        let store = MemoryStore::open_in_memory().expect("store");
        let summary = new_summary("partial", "/workspace/fcode", "mock-alpha/model-fast");
        let session = summary.id;
        store.upsert_session(&summary).expect("session");

        let turn = TurnId::new();
        // Two steps were attempted, but only one StepCompleted write landed.
        store
            .append_event(&step_event(
                session,
                1,
                turn,
                "mock-alpha/model-fast",
                60_000,
                8_000,
            ))
            .expect("step 1");
        // The assistant message still records the final step; taking the max
        // keeps the recorded turn from undercounting the failed step telemetry.
        store
            .append_event(&assistant_event(
                session,
                2,
                turn,
                "mock-alpha/model-fast",
                100_000,
                20_000,
            ))
            .expect("assistant");

        let reconstructed = session_spend_from_journal(&store, session).expect("spend");
        assert_eq!(reconstructed.cost_micro_usd, 600_000);
        assert_eq!(reconstructed.spend.estimated_cost_usd, 0.6);
        assert_eq!(reconstructed.spend.input_tokens, 100_000);
        assert_eq!(reconstructed.spend.output_tokens, 20_000);
    }

    #[test]
    fn ten_exact_steps_reach_the_exact_session_cap() {
        let usage = TokenUsage {
            input_tokens: 60_000,
            output_tokens: 8_000,
            reasoning_tokens: None,
            cached_input_tokens: None,
        };
        let step = estimate_conservative_cost_micro_usd("mock-alpha/model-fast", usage);
        assert_eq!(step, 300_000);
        let total = (0..10).fold(0_u128, |sum, _| sum.saturating_add(step));
        assert_eq!(total, 3_000_000);
        let cap = cap_usd_to_micro_usd(3.0).expect("positive cap");
        assert_eq!(cap, 3_000_000);
        let reason =
            check_spend_cap_micro_usd(0, total, None, Some(cap)).expect("exact cap must trip");
        assert!(reason.contains("session spend cap reached"), "{reason}");
        assert!(reason.contains("$3.0000 >= $3.0000"), "{reason}");
        // The public f64 helper also rounds conservatively to integer micro-USD.
        let reason = check_spend_cap(
            2.999_999_999_999_999_6,
            2.999_999_999_999_999_6,
            None,
            Some(3.0),
        )
        .expect("rounded public sum must trip at the exact cap");
        assert!(reason.contains("$3.0000 >= $3.0000"), "{reason}");
    }

    #[test]
    fn reconstruction_for_an_empty_session_is_zero() {
        let store = MemoryStore::open_in_memory().expect("store");
        let summary = new_summary("empty", "/workspace/fcode", "mock-alpha/model-fast");
        let session = summary.id;
        store.upsert_session(&summary).expect("session");
        let spend = session_spend_from_journal(&store, session)
            .expect("spend")
            .spend;
        assert_eq!(spend, SessionSpend::default());
    }
}
