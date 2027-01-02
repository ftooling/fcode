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
    /// Gemini thought signature attached to this tool call, preserved across
    /// turns.
    pub thought_signature: Option<String>,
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
    /// Gemini thought signature attached to a model text turn.
    pub thought_signature: Option<String>,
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
            thought_signature: None,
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
            thought_signature: None,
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
            thought_signature: None,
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
            thought_signature: None,
        }
    }
}

/// Maximum decoded bytes accepted for one attached prompt image.
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
/// Maximum number of images one prompt turn may attach.
pub const MAX_IMAGES_PER_TURN: usize = 4;
/// Model prompt used when a turn carries images but no user text.
pub const IMAGE_ONLY_PROMPT: &str = "Inspect the attached image(s).";
/// MIME types accepted for prompt image attachments.
pub const ALLOWED_IMAGE_MIME_TYPES: [&str; 4] =
    ["image/png", "image/jpeg", "image/webp", "image/gif"];

/// One base64-encoded image attached to a prompt.
///
/// This mirrors the provider crate's wire attachment type so the engine never
/// needs a provider dependency; the daemon maps between the two at the
/// backend boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptImage {
    /// Display name (file name) of the attachment.
    pub name: String,
    /// MIME type, validated against [`ALLOWED_IMAGE_MIME_TYPES`].
    pub mime_type: String,
    /// Base64-encoded image bytes, without a data-URL prefix.
    pub data_base64: String,
}

impl PromptImage {
    /// Build an image attachment from its parts.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        mime_type: impl Into<String>,
        data_base64: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            mime_type: mime_type.into(),
            data_base64: data_base64.into(),
        }
    }

    /// Upper bound on decoded bytes implied by a base64 payload length. Exact
    /// for canonical padded and unpadded payloads; never underestimates.
    #[must_use]
    pub fn decoded_len_bound(encoded: &str) -> usize {
        let body = encoded.trim_end_matches('=').len();
        body / 4 * 3
            + match body % 4 {
                2 => 1,
                3 => 2,
                _ => 0,
            }
    }
}

/// Validate attachment count, MIME allowlist, and per-image size cap.
///
/// # Errors
///
/// Returns [`CoreError::InvalidRequest`] when more than
/// [`MAX_IMAGES_PER_TURN`] images are attached, when a MIME type is outside
/// [`ALLOWED_IMAGE_MIME_TYPES`], or when an attachment decodes above
/// [`MAX_IMAGE_BYTES`].
pub fn validate_images(images: &[PromptImage]) -> Result<(), CoreError> {
    if images.len() > MAX_IMAGES_PER_TURN {
        return Err(CoreError::InvalidRequest(format!(
            "prompt attaches {} images, limit is {MAX_IMAGES_PER_TURN}",
            images.len()
        )));
    }
    for (index, image) in images.iter().enumerate() {
        if !ALLOWED_IMAGE_MIME_TYPES.contains(&image.mime_type.as_str()) {
            return Err(CoreError::InvalidRequest(format!(
                "image `{}` has unsupported mime type `{}`; allowed: {}",
                image_label(image, index),
                image.mime_type,
                ALLOWED_IMAGE_MIME_TYPES.join(", ")
            )));
        }
        let decoded = PromptImage::decoded_len_bound(&image.data_base64);
        if decoded > MAX_IMAGE_BYTES {
            return Err(CoreError::InvalidRequest(format!(
                "image `{}` is about {decoded} bytes, limit is {MAX_IMAGE_BYTES}",
                image_label(image, index)
            )));
        }
    }
    Ok(())
}

fn image_label(image: &PromptImage, index: usize) -> String {
    if image.name.trim().is_empty() {
        format!("image-{}", index + 1)
    } else {
        image.name.clone()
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
    /// Base64 image attachments carried by the new prompt.
    pub images: Vec<PromptImage>,
    /// Prior journal messages, oldest first.
    pub history: Vec<ModelTurn>,
    /// Assistant/tool turns produced earlier in this same agent loop.
    pub tool_context: Vec<ModelTurn>,
    /// Per-session runtime instructions appended to the system prompt.
    pub system_prompt_append: Option<String>,
    /// Explicit per-request output-token cap; `None` lets the backend derive
    /// a model-aware default.
    pub max_tokens: Option<u32>,
    /// Git baseline captured on this session's first local turn, when present.
    pub workspace_baseline: Option<crate::workspace::WorkspaceBaseline>,
    /// Untrusted repository instruction files found for this turn, when any.
    pub workspace_instructions: Option<crate::instructions::WorkspaceInstructions>,
}

/// Retry progress reported by a backend before the next provider attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryNotice {
    /// Upcoming attempt number, starting at 2 after the first failure.
    pub attempt: u32,
    /// Maximum attempts allowed for this request.
    pub max_attempts: u32,
    /// Wait before the upcoming attempt in milliseconds.
    pub delay_ms: u64,
    /// Safe, credential-free reason for the retry.
    pub reason: String,
}

/// Retry lifecycle update reported by a backend for one inference call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryEvent {
    /// The backend will wait before starting the announced attempt.
    Wait(RetryNotice),
    /// The given attempt was actually admitted and dispatched to the provider.
    AttemptStarted {
        /// One-based attempt number that started.
        attempt: u32,
    },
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
    /// Total provider attempts used by this step, including retries.
    pub attempts: u32,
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
    /// Total provider attempts used by this reply, including retries.
    pub attempts: u32,
}

/// Incremental assistant output emitted before a model step completes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModelDelta {
    /// Incremental assistant text.
    pub text: String,
    /// Incremental reasoning text.
    pub reasoning: Option<String>,
}

/// Callback receiving incremental model output before the final step.
pub type DeltaSink = Arc<dyn Fn(ModelDelta) + Send + Sync>;

/// Callback receiving retry lifecycle updates for one provider call.
pub type RetrySink = Arc<dyn Fn(RetryEvent) + Send + Sync>;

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
            attempts: reply.attempts,
        })
    }

    /// Answer one prompt in a single step while forwarding incremental deltas.
    ///
    /// Backends that cannot stream degrade cleanly by ignoring the sink and
    /// emitting only the final reply.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] when the provider fails.
    async fn complete_streaming(
        &self,
        request: ModelRequest,
        delta: Option<DeltaSink>,
    ) -> Result<ModelReply, CoreError> {
        let _ = delta;
        self.complete(request).await
    }

    /// Perform one inference step while forwarding incremental deltas.
    ///
    /// Backends that cannot stream degrade cleanly by ignoring the sink and
    /// emitting only the final step.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] when the provider fails or emits an invalid step.
    async fn step_streaming(
        &self,
        request: ModelRequest,
        delta: Option<DeltaSink>,
    ) -> Result<ModelStep, CoreError> {
        let _ = delta;
        self.step(request).await
    }

    /// Perform one inference step while forwarding deltas and retry events.
    ///
    /// Backends that do not report retry progress keep the default behavior
    /// and report the single attempt through the retry sink.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] when the provider fails or emits an invalid step.
    async fn step_streaming_with_retry(
        &self,
        request: ModelRequest,
        delta: Option<DeltaSink>,
        retry: Option<RetrySink>,
    ) -> Result<ModelStep, CoreError> {
        if let Some(sink) = &retry {
            sink(RetryEvent::AttemptStarted { attempt: 1 });
        }
        self.step_streaming(request, delta).await
    }

    /// Complete one prompt while forwarding deltas and retry events.
    ///
    /// Backends that do not report retry progress keep the default behavior
    /// and report the single attempt through the retry sink.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] when the provider fails.
    async fn complete_streaming_with_retry(
        &self,
        request: ModelRequest,
        delta: Option<DeltaSink>,
        retry: Option<RetrySink>,
    ) -> Result<ModelReply, CoreError> {
        if let Some(sink) = &retry {
            sink(RetryEvent::AttemptStarted { attempt: 1 });
        }
        self.complete_streaming(request, delta).await
    }

    /// Generate a short human title for a first user prompt without touching
    /// the conversation history or tools.
    ///
    /// Backends that do not implement title generation return an error; the
    /// engine then keeps the deterministic provisional title derived from the
    /// prompt so an offline or test backend never loses a useful title.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] when the model route is unavailable or the
    /// provider request fails.
    async fn generate_title(&self, model: &str, prompt: &str) -> Result<String, CoreError> {
        let _ = (model, prompt);
        Err(CoreError::Backend(
            "title generation is not supported by this backend".to_string(),
        ))
    }
}

/// Backend handle stored by the engine.
pub type SharedBackend = Arc<dyn ModelBackend>;

#[cfg(test)]
mod tests {
    use super::*;

    fn image(mime: &str, data: &str) -> PromptImage {
        PromptImage::new("shot.png", mime, data)
    }

    #[test]
    fn decoder_length_bound_matches_padded_base64() {
        // "aGVsbG8=" is base64 for "hello": 5 decoded bytes. The bound must
        // equal the true decoded length for canonical padded payloads, and for
        // the same payload without padding.
        assert_eq!(PromptImage::decoded_len_bound("aGVsbG8="), 5);
        assert_eq!(PromptImage::decoded_len_bound("aGVsbG8"), 5);
        assert_eq!(PromptImage::decoded_len_bound(""), 0);
        assert_eq!(PromptImage::decoded_len_bound("aGk="), 2);
        assert_eq!(PromptImage::decoded_len_bound("aGk"), 2);
        assert_eq!(PromptImage::decoded_len_bound("YQ=="), 1);
        assert_eq!(PromptImage::decoded_len_bound("YQ"), 1);
        assert_eq!(PromptImage::decoded_len_bound("YWI="), 2);
        assert_eq!(PromptImage::decoded_len_bound("YWJj"), 3);
    }

    #[test]
    fn valid_attachments_pass_validation() {
        let images = vec![
            image("image/png", "aGVsbG8="),
            image("image/jpeg", "aGk="),
            image("image/webp", "aGk="),
            image("image/gif", "aGk="),
        ];
        validate_images(&images).expect("valid");
        validate_images(&[]).expect("no images is valid");
    }

    #[test]
    fn more_than_the_maximum_images_is_rejected() {
        let images = vec![image("image/png", "aGk="); MAX_IMAGES_PER_TURN + 1];
        assert!(matches!(
            validate_images(&images),
            Err(CoreError::InvalidRequest(_))
        ));
    }

    #[test]
    fn unsupported_mime_types_are_rejected() {
        assert!(matches!(
            validate_images(&[image("application/pdf", "aGk=")]),
            Err(CoreError::InvalidRequest(_))
        ));
        assert!(matches!(
            validate_images(&[image("Image/PNG", "aGk=")]),
            Err(CoreError::InvalidRequest(_))
        ));
    }

    #[test]
    fn oversized_images_are_rejected() {
        // 11_184_812 base64 characters bound above the 8 MiB cap.
        let oversized = "A".repeat(MAX_IMAGE_BYTES / 3 * 4 + 4);
        assert!(PromptImage::decoded_len_bound(&oversized) > MAX_IMAGE_BYTES);
        assert!(matches!(
            validate_images(&[image("image/png", &oversized)]),
            Err(CoreError::InvalidRequest(_))
        ));
        // Exactly at the cap still passes. A canonical base64 body for exactly
        // MAX_IMAGE_BYTES decoded bytes is ceil(4n/3) characters; 8 MiB is not
        // divisible by 3, so a plain 4-per-3 grouping would undershoot.
        let capped = "A".repeat((MAX_IMAGE_BYTES * 4).div_ceil(3));
        assert_eq!(PromptImage::decoded_len_bound(&capped), MAX_IMAGE_BYTES);
        validate_images(&[image("image/png", &capped)]).expect("at cap");
    }

    #[test]
    fn blank_names_get_positional_labels_in_errors() {
        // A blank name (empty or whitespace-only) falls back to the positional
        // label; a named attachment keeps its own name in the message.
        let error = validate_images(&[PromptImage::new("", "video/mp4", "aGk=")])
            .expect_err("rejected by mime allowlist");
        assert!(error.to_string().contains("image-1"), "{error}");

        let error = validate_images(&[PromptImage::new("   ", "video/mp4", "aGk=")])
            .expect_err("rejected by mime allowlist");
        assert!(error.to_string().contains("image-1"), "{error}");

        let error = validate_images(&[
            image("image/png", "aGk="),
            PromptImage::new("clip.mp4", "video/mp4", "aGk="),
        ])
        .expect_err("second image rejected by mime allowlist");
        assert!(error.to_string().contains("clip.mp4"), "{error}");

        let error = validate_images(&[
            image("image/png", "aGk="),
            PromptImage::new("", "video/mp4", "aGk="),
        ])
        .expect_err("second image rejected by mime allowlist");
        assert!(error.to_string().contains("image-2"), "{error}");
    }
}
