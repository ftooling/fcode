// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Model-backend boundary for the session loop.
//!
//! The engine owns journaling, turn ownership, write-ahead tool claims, and
//! cancellation. A backend performs exactly one provider inference step and
//! reports a final answer or a batch of requested tool calls. The engine
//! validates, dispatches, journals, and feeds results back, so a backend can
//! never bypass the event log or execute a tool without a durable claim.

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use fcode_protocol::{SessionId, TokenUsage, TurnId};
use serde_json::Value;

use crate::error::CoreError;

/// Conversation role in a model request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRole {
    /// User turn.
    User,
    /// Assistant turn.
    Assistant,
    /// Tool result turn.
    Tool,
}

/// One tool call requested by the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelToolCall {
    /// Upstream provider call identifier used to correlate the result.
    pub provider_call_id: String,
    /// Registered tool name.
    pub tool: String,
    /// Validated JSON arguments, or a string when the provider emitted invalid
    /// JSON (the dispatcher then returns a correctable tool error).
    pub arguments: Value,
}

/// One prior journal message included as model context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelTurn {
    /// Role.
    pub role: ModelRole,
    /// Text.
    pub text: String,
    /// Provider reasoning text, preserved for strict upstreams.
    pub reasoning: Option<String>,
    /// Tool calls emitted by an assistant turn.
    pub tool_calls: Vec<ModelToolCall>,
    /// Correlates a tool result with its request.
    pub provider_call_id: Option<String>,
    /// Tool name for a result turn.
    pub tool_name: Option<String>,
}

impl ModelTurn {
    /// A user text turn.
    #[must_use]
    pub fn user(text: impl Into<String>) -> Self {
        Self {
            role: ModelRole::User,
            text: text.into(),
            reasoning: None,
            tool_calls: Vec::new(),
            provider_call_id: None,
            tool_name: None,
        }
    }

    /// An assistant text turn.
    #[must_use]
    pub fn assistant(text: impl Into<String>, reasoning: Option<String>) -> Self {
        Self {
            role: ModelRole::Assistant,
            text: text.into(),
            reasoning,
            tool_calls: Vec::new(),
            provider_call_id: None,
            tool_name: None,
        }
    }

    /// An assistant turn that requested tools.
    #[must_use]
    pub fn assistant_calls(
        text: impl Into<String>,
        reasoning: Option<String>,
        tool_calls: Vec<ModelToolCall>,
    ) -> Self {
        Self {
            role: ModelRole::Assistant,
            text: text.into(),
            reasoning,
            tool_calls,
            provider_call_id: None,
            tool_name: None,
        }
    }

    /// A tool result turn.
    #[must_use]
    pub fn tool_result(
        provider_call_id: impl Into<String>,
        tool: impl Into<String>,
        output: impl Into<String>,
    ) -> Self {
        Self {
            role: ModelRole::Tool,
            text: output.into(),
            reasoning: None,
            tool_calls: Vec::new(),
            provider_call_id: Some(provider_call_id.into()),
            tool_name: Some(tool.into()),
        }
    }
}

/// One prompt submitted to a backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRequest {
    /// Session being advanced.
    pub session_id: SessionId,
    /// Turn identifier.
    pub turn_id: TurnId,
    /// Provider/model pair.
    pub model: String,
    /// Canonical workspace.
    pub cwd: PathBuf,
    /// New prompt text.
    pub prompt: String,
    /// Prior journal messages, oldest first.
    pub history: Vec<ModelTurn>,
    /// Assistant/tool turns produced earlier in this same agent loop.
    pub tool_context: Vec<ModelTurn>,
}

/// One provider inference step.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModelStep {
    /// Assistant text. Intermediate text is retained when calls are present.
    pub text: String,
    /// Reasoning text retained for DeepSeek-compatible providers.
    pub reasoning: Option<String>,
    /// Token accounting when reported.
    pub usage: Option<TokenUsage>,
    /// Tool calls requested by this step. Empty means the answer is final.
    pub calls: Vec<ModelToolCall>,
}

impl ModelStep {
    /// Whether this step completes the turn.
    #[must_use]
    pub fn is_final(&self) -> bool {
        self.calls.is_empty()
    }
}

/// A final backend answer, retained for single-step backends and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelReply {
    /// Assistant text.
    pub text: String,
    /// Reasoning text retained for DeepSeek-compatible providers.
    pub reasoning: Option<String>,
    /// Token accounting when reported.
    pub usage: Option<TokenUsage>,
}

/// Async model backend.
#[async_trait]
pub trait ModelBackend: Send + Sync + 'static {
    /// Answer one prompt in a single step.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] when the provider fails. The engine journals an
    /// `Error` event and returns the session to idle.
    async fn complete(&self, request: ModelRequest) -> Result<ModelReply, CoreError>;

    /// Perform one inference step. The default adapter keeps single-step
    /// backends working; multi-step tool backends override it.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] when the provider fails or emits an invalid step.
    async fn step(&self, request: ModelRequest) -> Result<ModelStep, CoreError> {
        let reply = self.complete(request).await?;
        Ok(ModelStep {
            text: reply.text,
            reasoning: reply.reasoning,
            usage: reply.usage,
            calls: Vec::new(),
        })
    }
}

/// Backend handle stored by the engine.
pub type SharedBackend = Arc<dyn ModelBackend>;
