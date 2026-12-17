// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! OpenTelemetry GenAI semantic-convention spans.
//!
//! The engine emits `gen_ai.*` tracing fields on a `gen_ai.chat` span. A daemon
//! can install a `tracing-opentelemetry` layer to export them through OTLP; the
//! span contract is stable and testable without a collector.
//!
//! Prompt and output text are privacy-sensitive and therefore opt-in via
//! `FCODE_OTEL_PROMPT_CAPTURE` (never enabled by default).

use fcode_protocol::SessionId;
use tracing::Span;

use crate::backend::{ModelReply, ModelRequest, ModelStep};

/// Environment variable that enables prompt/output capture.
pub const PROMPT_CAPTURE_ENV: &str = "FCODE_OTEL_PROMPT_CAPTURE";

/// Whether prompt capture is enabled.
#[must_use]
pub fn prompt_capture_enabled() -> bool {
    matches!(
        std::env::var(PROMPT_CAPTURE_ENV).as_deref(),
        Ok("1" | "true" | "TRUE" | "yes" | "on")
    )
}

/// Provider portion of a `provider/model` pair.
#[must_use]
pub fn provider_name(model: &str) -> &str {
    model
        .split_once('/')
        .map_or("fcode", |(provider, _)| provider)
}

/// Start one `gen_ai.chat` span for a model request.
#[must_use]
pub fn model_span(request: &ModelRequest, capture_prompt: bool) -> Span {
    let span = tracing::info_span!(
        "gen_ai.chat",
        gen_ai.operation.name = "chat",
        gen_ai.provider.name = provider_name(&request.model),
        gen_ai.request.model = %request.model,
        gen_ai.response.model = tracing::field::Empty,
        gen_ai.conversation.id = %request.session_id,
        fcode.turn.id = %request.turn_id,
        gen_ai.usage.input_tokens = tracing::field::Empty,
        gen_ai.usage.output_tokens = tracing::field::Empty,
        gen_ai.input.messages = tracing::field::Empty,
        gen_ai.output.messages = tracing::field::Empty,
    );
    if capture_prompt {
        span.record(
            "gen_ai.input.messages",
            tracing::field::display(&request.prompt),
        );
    }
    span
}

/// Record model, usage, and (opt-in) output for one inference step.
pub fn record_step(span: &Span, step: &ModelStep, capture_output: bool, model: &str) {
    span.record("gen_ai.response.model", tracing::field::display(model));
    if let Some(usage) = step.usage {
        span.record("gen_ai.usage.input_tokens", usage.input_tokens);
        span.record("gen_ai.usage.output_tokens", usage.output_tokens);
    }
    if capture_output && !step.text.is_empty() {
        span.record(
            "gen_ai.output.messages",
            tracing::field::display(&step.text),
        );
    }
}

/// Record the model and usage attributes when a reply arrives.
pub fn record_reply(span: &Span, reply: &ModelReply, capture_output: bool, model: &str) {
    span.record("gen_ai.response.model", tracing::field::display(model));
    if let Some(usage) = reply.usage {
        span.record("gen_ai.usage.input_tokens", usage.input_tokens);
        span.record("gen_ai.usage.output_tokens", usage.output_tokens);
    }
    if capture_output {
        span.record(
            "gen_ai.output.messages",
            tracing::field::display(&reply.text),
        );
    }
}

/// Convenience for tests and daemons.
#[must_use]
pub fn span_for_session(session_id: SessionId) -> Span {
    tracing::info_span!(
        "gen_ai.session",
        gen_ai.conversation.id = %session_id,
        gen_ai.operation.name = "session"
    )
}
