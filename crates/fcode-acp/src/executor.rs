// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Prompt execution boundary between ACP transports and the session engine.
//!
//! The ACP server delegates prompt handling through [`PromptExecutor`], keeping
//! protocol code independent from the concrete execution backend.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fcode_protocol::TokenUsage;
use serde_json::Value;
use thiserror::Error;
use tokio::sync::Notify;

use crate::options::PromptContextOptions;

/// Why the executor could not answer a prompt.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ExecutorError {
    /// The backend rejected the prompt.
    #[error("{0}")]
    Failed(String),
    /// No backend is configured. The server fails closed instead of inventing
    /// an answer.
    #[error("no prompt executor is configured")]
    Unconfigured,
}

/// How a prompt turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The answer completed.
    EndTurn,
    /// The agent refused the prompt.
    Refusal,
    /// The turn was cancelled.
    Cancelled,
}

/// Cooperative cancellation signal for one foreground turn.
#[derive(Debug, Default)]
pub struct CancelToken {
    cancelled: AtomicBool,
    notify: Notify,
}

impl CancelToken {
    /// Fresh, uncancelled token.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Ask the executor to stop.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    /// Whether cancellation was requested.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Resolve when cancellation is requested.
    pub async fn cancelled(&self) {
        // Register interest before checking the flag; otherwise a cancel
        // between the check and the first poll would be missed because
        // `notify_waiters` only wakes already-registered waiters.
        let notified = self.notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

/// Structured executor event forwarded as an ACP session update.
#[derive(Debug, Clone, PartialEq)]
pub enum ExecutorEvent {
    /// Incremental assistant text emitted before the turn completes.
    AssistantDelta {
        /// Turn identifier.
        turn_id: String,
        /// Incremental assistant text.
        text: String,
        /// Incremental reasoning text when the provider emitted one.
        reasoning: Option<String>,
    },
    /// The model requested one tool call.
    ToolCallStarted {
        /// Turn identifier.
        turn_id: String,
        /// Local fcode call id.
        call_id: String,
        /// Upstream provider call id when available.
        provider_call_id: Option<String>,
        /// Tool name.
        tool: String,
        /// Validated arguments.
        arguments: Value,
    },
    /// One tool call finished.
    ToolCallCompleted {
        /// Turn identifier.
        turn_id: String,
        /// Local fcode call id.
        call_id: String,
        /// Tool name.
        tool: String,
        /// Whether the call succeeded.
        ok: bool,
        /// Tool output or error text.
        output: String,
        /// Wall-clock duration in milliseconds.
        duration_ms: u64,
    },
    /// One model inference step finished with token accounting.
    StepCompleted {
        /// Turn identifier.
        turn_id: String,
        /// One-based step index.
        step: u32,
        /// Model that produced the step.
        model: String,
        /// Token usage for this step.
        usage: TokenUsage,
        /// Tool calls requested by this step.
        tool_calls: u32,
        /// Wall-clock duration in milliseconds.
        duration_ms: u64,
    },
}

/// Sink receiving structured executor events.
pub type EventSink = Arc<dyn Fn(ExecutorEvent) + Send + Sync>;

/// Cap on text tracked while reconciling streamed chunks with the authoritative
/// reply. A longer stream falls back to delivering the reply whole instead of
/// growing a per-turn buffer without bound.
const MAX_TRACKED_STREAM_BYTES: usize = 4 * 1024 * 1024;

/// What an ACP client still needs before the authoritative reply is complete.
#[derive(Debug)]
pub(crate) enum MissingReply<'a> {
    /// Every character of the reply already reached the client as a chunk.
    Complete,
    /// `text` completes the message the client has been streaming and must be
    /// delivered under the same message id.
    Tail {
        /// Message id the client concatenates this tail into.
        message_id: String,
        /// Text the client never received.
        text: &'a str,
    },
    /// Nothing usable was streamed, or the stream diverged from the reply: the
    /// reply must be delivered as one complete message.
    Whole,
}

/// Tracks streamed assistant text so a cut or lagged stream cannot silently
/// drop part of the answer the journal considers authoritative.
#[derive(Debug, Default)]
pub(crate) struct StreamReplay {
    text: String,
    message_turn_id: Option<String>,
    overflowed: bool,
    /// Message boundaries crossed within the tracked turn. The message id
    /// rotates with each boundary so a client that concatenates chunks by id
    /// never merges two engine messages into one.
    sequence: u32,
    /// A boundary was reported but not applied yet: the next recorded delta
    /// starts the new message. Applying it lazily keeps the text of a
    /// completed model step available for reconciliation until a newer step
    /// actually begins streaming.
    pending_break: bool,
}

impl StreamReplay {
    /// Records one streamed delta for `turn_id`.
    pub(crate) fn record(&mut self, turn_id: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.message_turn_id.as_deref() != Some(turn_id) {
            self.message_turn_id = Some(turn_id.to_string());
            self.text.clear();
            self.overflowed = false;
            self.sequence = 0;
            self.pending_break = false;
        }
        if self.pending_break {
            self.pending_break = false;
            if !self.text.is_empty() {
                self.sequence = self.sequence.saturating_add(1);
            }
            self.text.clear();
            self.overflowed = false;
        }
        if self.overflowed {
            return;
        }
        if self.text.len().saturating_add(text.len()) > MAX_TRACKED_STREAM_BYTES {
            self.overflowed = true;
            self.text.clear();
            return;
        }
        self.text.push_str(text);
    }

    /// Ends the tracked message. The engine starts a new assistant message with
    /// each model step, while the authoritative reply only reports the last one.
    /// The break takes effect when the next delta arrives, so the completed
    /// step's text stays comparable until a newer step begins.
    pub(crate) fn break_message(&mut self) {
        self.pending_break = true;
    }

    /// The id chunks of the currently tracked message are delivered under.
    /// Messages after a boundary carry a one-based ordinal so two engine
    /// messages of one turn never share a concatenation id.
    pub(crate) fn message_id(&self, turn_id: &str) -> String {
        if self.message_turn_id.as_deref() == Some(turn_id) && self.sequence > 0 {
            format!("fcode-turn-{turn_id}-{}", self.sequence + 1)
        } else {
            format!("fcode-turn-{turn_id}")
        }
    }

    /// Compares the message the client most recently streamed with the
    /// authoritative `reply`. The journal reply carries only the final engine
    /// step, so comparing against the last tracked message (rather than every
    /// streamed byte) is what suppresses an exact repeat after a wrap-up step.
    pub(crate) fn missing<'a>(&self, reply: &'a str) -> MissingReply<'a> {
        if self.overflowed || self.text.is_empty() {
            return MissingReply::Whole;
        }
        if self.text == reply {
            return MissingReply::Complete;
        }
        match reply.strip_prefix(self.text.as_str()) {
            Some(text) => MissingReply::Tail {
                message_id: self
                    .message_turn_id
                    .as_deref()
                    .map_or_else(|| "fcode-turn".to_string(), |turn| self.message_id(turn)),
                text,
            },
            None => MissingReply::Whole,
        }
    }
}

/// One prompt handed to the executor.
#[derive(Clone)]
pub struct PromptContext {
    /// ACP session identifier.
    pub session_id: String,
    /// Canonical workspace directory.
    pub cwd: PathBuf,
    /// Concatenated text blocks from the prompt.
    pub text: String,
    /// Cooperative per-turn cancellation. Executors must poll or race this.
    pub cancel: Arc<CancelToken>,
    /// Session and per-prompt extension options.
    pub options: PromptContextOptions,
    /// Optional structured event sink used to emit tool/usage updates.
    pub events: Option<EventSink>,
}

impl std::fmt::Debug for PromptContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PromptContext")
            .field("session_id", &self.session_id)
            .field("cwd", &self.cwd)
            .field("text_len", &self.text.len())
            .field("options", &self.options)
            .field("events", &self.events.is_some())
            .finish()
    }
}

/// One completed answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptReply {
    /// Assistant text streamed to the client.
    pub text: String,
    /// Why the turn ended.
    pub stop: Stop,
}

/// Backend that turns a prompt into an answer.
pub trait PromptExecutor: Send + Sync + 'static {
    /// Execute one prompt synchronously. The ACP server runs it on a blocking
    /// thread so the JSON-RPC loop stays responsive.
    ///
    /// Implementations must poll [`PromptContext::cancel`] and return
    /// [`Stop::Cancelled`] promptly when it fires; the server keeps the
    /// session's foreground slot owned until this method returns.
    ///
    /// # Errors
    ///
    /// Returns [`ExecutorError`] when no answer can be produced.
    fn execute(&self, context: &PromptContext) -> Result<PromptReply, ExecutorError>;

    /// Whether the backend is configured to accept prompts.
    ///
    /// ACP v2 checks this before inserting the user message so an unconfigured
    /// prompt is rejected with `AUTH_REQUIRED` without emitting a `UserMessage`
    /// update. Executors that can fail only after insertion may still return
    /// [`ExecutorError::Unconfigured`]; the v2 server reports that through an
    /// error idle state.
    fn is_ready(&self) -> bool {
        true
    }

    /// Release per-session resources (external MCP clients, registries) when
    /// the host closes a session.
    fn close_session(&self, _session_id: &str) {}
}

/// Deterministic protocol-fixture executor used by tests and the standalone
/// binary until the daemon supplies the real engine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EchoExecutor {
    prefix: String,
}

impl EchoExecutor {
    /// Build an echo executor with a fixed prefix.
    #[must_use]
    pub fn new(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
        }
    }
}

/// Executor used when no model backend is configured: every prompt fails
/// closed instead of fabricating an answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnconfiguredExecutor;

impl PromptExecutor for UnconfiguredExecutor {
    fn execute(&self, _context: &PromptContext) -> Result<PromptReply, ExecutorError> {
        Err(ExecutorError::Unconfigured)
    }

    fn is_ready(&self) -> bool {
        false
    }
}

impl PromptExecutor for EchoExecutor {
    fn execute(&self, context: &PromptContext) -> Result<PromptReply, ExecutorError> {
        if context.text.trim().is_empty() {
            return Err(ExecutorError::Failed(
                "prompt text must not be empty".into(),
            ));
        }
        if context.cancel.is_cancelled() {
            return Ok(PromptReply {
                text: String::new(),
                stop: Stop::Cancelled,
            });
        }
        Ok(PromptReply {
            text: format!("{}: {}", self.prefix, context.text),
            stop: Stop::EndTurn,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{MissingReply, StreamReplay};

    #[test]
    fn complete_stream_suppresses_the_reply() {
        let mut replay = StreamReplay::default();
        replay.record("t1", "Hel");
        replay.record("t1", "lo");
        assert!(matches!(replay.missing("Hello"), MissingReply::Complete));
    }

    #[test]
    fn truncated_stream_yields_the_missing_tail_under_the_same_turn() {
        let mut replay = StreamReplay::default();
        replay.record("t1", "Hel");
        match replay.missing("Hello") {
            MissingReply::Tail { message_id, text } => {
                assert_eq!(message_id, "fcode-turn-t1");
                assert_eq!(text, "lo");
            }
            other => panic!("expected a tail, got {other:?}"),
        }
    }

    #[test]
    fn empty_stream_delivers_the_whole_reply() {
        let replay = StreamReplay::default();
        assert!(matches!(replay.missing("Hello"), MissingReply::Whole));
    }

    #[test]
    fn divergent_stream_delivers_the_whole_reply() {
        let mut replay = StreamReplay::default();
        replay.record("t1", "Xyz");
        assert!(matches!(replay.missing("Hello"), MissingReply::Whole));
    }

    #[test]
    fn a_new_turn_resets_the_tracked_message() {
        let mut replay = StreamReplay::default();
        replay.record("t1", "Hello");
        replay.record("t2", "Hel");
        match replay.missing("Hello") {
            MissingReply::Tail { message_id, text } => {
                assert_eq!(message_id, "fcode-turn-t2");
                assert_eq!(text, "lo");
            }
            other => panic!("expected a tail for the new turn, got {other:?}"),
        }
    }

    #[test]
    fn message_ids_rotate_after_a_boundary() {
        let mut replay = StreamReplay::default();
        replay.record("t1", "Step one ");
        assert_eq!(replay.message_id("t1"), "fcode-turn-t1");
        replay.break_message();
        replay.record("t1", "Hel");
        assert_eq!(replay.message_id("t1"), "fcode-turn-t1-2");
        match replay.missing("Hello") {
            MissingReply::Tail { message_id, text } => {
                assert_eq!(message_id, "fcode-turn-t1-2");
                assert_eq!(text, "lo");
            }
            other => panic!("expected a tail under the rotated id, got {other:?}"),
        }
    }

    #[test]
    fn the_last_tracked_message_stays_comparable_across_a_trailing_break() {
        // The final model step emits StepCompleted before the reply arrives.
        // Clearing the buffer there would drop exactly the text the final
        // reconciliation must compare against and re-send the whole reply.
        let mut replay = StreamReplay::default();
        replay.record("t1", "Summary");
        replay.break_message();
        assert!(matches!(replay.missing("Summary"), MissingReply::Complete));
    }

    #[test]
    fn a_wrap_up_reply_suppresses_against_its_own_step_message() {
        // The engine runs a wrap-up step without a tool boundary between it
        // and the previous step. The reply equals only the wrap-up text, so it
        // must suppress against that step's message, not the merged stream.
        let mut replay = StreamReplay::default();
        replay.record("t1", "Working ");
        replay.break_message();
        replay.record("t1", "Summary");
        replay.break_message();
        assert!(matches!(replay.missing("Summary"), MissingReply::Complete));
    }

    #[test]
    fn a_tool_boundary_drops_earlier_step_text() {
        let mut replay = StreamReplay::default();
        replay.record("t1", "Step one ");
        replay.break_message();
        replay.record("t1", "Hel");
        replay.record("t1", "lo");
        assert!(matches!(replay.missing("Hello"), MissingReply::Complete));
    }

    #[test]
    fn an_overflowed_stream_falls_back_to_the_whole_reply() {
        let mut replay = StreamReplay::default();
        let huge = "x".repeat(super::MAX_TRACKED_STREAM_BYTES + 1);
        replay.record("t1", &huge);
        assert!(matches!(replay.missing("x"), MissingReply::Whole));
        // Tracking resumes for a later message once the buffer is reset.
        replay.break_message();
        replay.record("t1", "Hel");
        assert!(matches!(replay.missing("Hello"), MissingReply::Tail { .. }));
    }
}
