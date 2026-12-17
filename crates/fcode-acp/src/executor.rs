// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Prompt execution boundary between ACP transports and the session engine.
//!
//! The ACP server delegates prompt handling through [`PromptExecutor`], keeping
//! protocol code independent from the concrete execution backend.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use thiserror::Error;
use tokio::sync::Notify;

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

/// One prompt handed to the executor.
#[derive(Debug, Clone)]
pub struct PromptContext {
    /// ACP session identifier.
    pub session_id: String,
    /// Canonical workspace directory.
    pub cwd: PathBuf,
    /// Concatenated text blocks from the prompt.
    pub text: String,
    /// Cooperative per-turn cancellation. Executors must poll or race this.
    pub cancel: Arc<CancelToken>,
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
