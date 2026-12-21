// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Real ACP prompt executor backed by the event-sourced engine.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use fcode_acp::{ExecutorError, PromptContext, PromptExecutor, PromptReply, Stop};
use fcode_core::{SessionEngine, StartSessionRequest, TurnStop};
use fcode_protocol::{SessionId, TurnId};
use tokio::runtime::Handle;

/// Executor that runs every ACP prompt through a real fcode session.
pub struct EngineAcpExecutor {
    engine: SessionEngine,
    handle: Handle,
    sessions: Mutex<BTreeMap<String, SessionId>>,
    model: String,
}

impl EngineAcpExecutor {
    /// Build an executor on the current Tokio runtime.
    ///
    /// # Errors
    ///
    /// Panics only when called outside a Tokio runtime; the CLI constructs it
    /// inside `block_on`.
    #[must_use]
    pub fn new(engine: SessionEngine, model: impl Into<String>) -> Self {
        Self {
            engine,
            handle: Handle::current(),
            sessions: Mutex::new(BTreeMap::new()),
            model: model.into(),
        }
    }
}

impl PromptExecutor for EngineAcpExecutor {
    fn execute(&self, context: &PromptContext) -> Result<PromptReply, ExecutorError> {
        if context.text.trim().is_empty() {
            return Err(ExecutorError::Failed("prompt must not be empty".into()));
        }
        let engine = self.engine.clone();
        let model = self.model.clone();
        let session_key = context.session_id.clone();
        let cwd = context.cwd.clone();
        let text = context.text.clone();
        let cancel = Arc::clone(&context.cancel);
        let known = self
            .sessions
            .lock()
            .map_err(|error| ExecutorError::Failed(error.to_string()))?
            .get(&session_key)
            .copied();
        let sessions = &self.sessions;
        self.handle.block_on(async move {
            let session_id = match known {
                Some(session_id) => session_id,
                None => {
                    let started = engine
                        .start_session(StartSessionRequest {
                            cwd: cwd.display().to_string(),
                            model,
                            title: Some(format!("acp {session_key}")),
                            prompt: None,
                        })
                        .await
                        .map_err(|error| ExecutorError::Failed(error.to_string()))?;
                    sessions
                        .lock()
                        .map_err(|error| ExecutorError::Failed(error.to_string()))?
                        .insert(session_key, started.summary.id);
                    started.summary.id
                }
            };
            let turn_id = TurnId::new();
            let ticket = engine
                .begin_prompt(session_id, turn_id, &text)
                .map_err(|error| ExecutorError::Failed(error.to_string()))?;
            let cancel_engine = engine.clone();
            let watcher = tokio::spawn(async move {
                cancel.cancelled().await;
                let _ = cancel_engine.cancel_turn(session_id, turn_id);
            });
            let outcome = engine.run_ticket(ticket, text).await;
            watcher.abort();
            match outcome {
                Ok(outcome) if matches!(outcome.stop, TurnStop::Completed | TurnStop::Paused) => {
                    Ok(PromptReply {
                        text: outcome.assistant_text.unwrap_or_default(),
                        stop: Stop::EndTurn,
                    })
                }
                Ok(_) => Ok(PromptReply {
                    text: String::new(),
                    stop: Stop::Cancelled,
                }),
                Err(error) => Err(ExecutorError::Failed(error.to_string())),
            }
        })
    }
}
