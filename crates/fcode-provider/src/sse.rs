// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Server-Sent Events parser and OpenAI streaming-chunk merger.
//!
//! Gateways may answer with `text/event-stream` even when the request omits
//! `stream: true`. The driver calls this module whenever the response looks
//! like SSE and returns one merged [`ChatResponse`] to the caller.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::error::ProviderError;
use crate::wire::{ChatChoice, ChatMessage, ChatResponse, ChatRole, ToolCall, Usage};

/// SSE media type.
pub const SSE_CONTENT_TYPE: &str = "text/event-stream";
/// OpenAI terminator frame.
pub const SSE_DONE: &str = "[DONE]";

/// One dispatched SSE event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// Optional `event:` name.
    pub event: Option<String>,
    /// Optional `id:` value.
    pub id: Option<String>,
    /// Joined `data:` lines.
    pub data: String,
}

/// Parse an SSE byte stream. Invalid UTF-8 is rejected by the caller.
#[must_use]
pub fn parse_sse(input: &str) -> Vec<SseEvent> {
    let mut events = Vec::new();
    let mut data = Vec::new();
    let mut event = None;
    let mut id = None;

    for raw_line in input.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.is_empty() {
            if !data.is_empty() {
                events.push(SseEvent {
                    event: event.take(),
                    id: id.take(),
                    data: data.join("\n"),
                });
                data.clear();
            }
            event = None;
            id = None;
            continue;
        }
        if line.starts_with(':') {
            continue;
        }
        let (field, raw_value) = line.split_once(':').unwrap_or((line, ""));
        let value = raw_value.strip_prefix(' ').unwrap_or(raw_value);
        match field {
            "data" => data.push(value.to_string()),
            "event" => event = Some(value.to_string()),
            "id" => id = Some(value.to_string()),
            _ => {}
        }
    }
    if !data.is_empty() {
        events.push(SseEvent {
            event,
            id,
            data: data.join("\n"),
        });
    }
    events
}

/// Incremental SSE line/event decoder that tolerates arbitrary byte splits.
#[derive(Debug, Default)]
pub struct SseStreamDecoder {
    buffer: Vec<u8>,
    data: Vec<String>,
    event: Option<String>,
    id: Option<String>,
}

impl SseStreamDecoder {
    /// Create an empty decoder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed arbitrary response bytes, returning every completed event in order.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::InvalidResponse`] when a complete line is not
    /// valid UTF-8.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<SseEvent>, ProviderError> {
        // Scan with a cursor and drop the consumed prefix once. Re-shifting the
        // buffer after every line would make a burst of short lines quadratic,
        // which a gateway sending many keep-alive lines can reach.
        let mut buffer = std::mem::take(&mut self.buffer);
        buffer.extend_from_slice(bytes);
        let mut events = Vec::new();
        let mut scanned = 0usize;
        let mut failure = None;
        while let Some(offset) = buffer[scanned..].iter().position(|byte| *byte == b'\n') {
            let end = scanned + offset;
            if let Err(error) = self.process_line(&buffer[scanned..end], &mut events) {
                failure = Some(error);
                // Consume the offending line as the previous implementation
                // did, so a later `finish` cannot reprocess it.
                scanned = end + 1;
                break;
            }
            scanned = end + 1;
        }
        buffer.drain(..scanned);
        self.buffer = buffer;
        match failure {
            Some(error) => Err(error),
            None => Ok(events),
        }
    }

    /// Flush a trailing line or pending event at end of stream.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::InvalidResponse`] when a trailing line is not
    /// valid UTF-8.
    pub fn finish(&mut self) -> Result<Vec<SseEvent>, ProviderError> {
        let mut events = Vec::new();
        if !self.buffer.is_empty() {
            let line = std::mem::take(&mut self.buffer);
            self.process_line(&line, &mut events)?;
        }
        if !self.data.is_empty() {
            events.push(SseEvent {
                event: self.event.take(),
                id: self.id.take(),
                data: self.data.join("\n"),
            });
            self.data.clear();
        }
        Ok(events)
    }

    fn process_line(
        &mut self,
        raw: &[u8],
        events: &mut Vec<SseEvent>,
    ) -> Result<(), ProviderError> {
        let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
        let line = std::str::from_utf8(raw)
            .map_err(|_| ProviderError::InvalidResponse("SSE line is not UTF-8".to_string()))?;
        if line.is_empty() {
            if !self.data.is_empty() {
                events.push(SseEvent {
                    event: self.event.take(),
                    id: self.id.take(),
                    data: self.data.join("\n"),
                });
                self.data.clear();
            }
            self.event = None;
            self.id = None;
            return Ok(());
        }
        if line.starts_with(':') {
            return Ok(());
        }
        let (field, raw_value) = line.split_once(':').unwrap_or((line, ""));
        let value = raw_value.strip_prefix(' ').unwrap_or(raw_value);
        match field {
            "data" => self.data.push(value.to_string()),
            "event" => self.event = Some(value.to_string()),
            "id" => self.id = Some(value.to_string()),
            _ => {}
        }
        Ok(())
    }
}

/// Whether a response should be decoded as SSE.
#[must_use]
pub fn is_event_stream(content_type: Option<&str>, body: &[u8]) -> bool {
    if let Some(content_type) = content_type {
        let media_type = content_type
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if media_type == SSE_CONTENT_TYPE {
            return true;
        }
    }
    let prefix = body
        .iter()
        .skip_while(|byte| byte.is_ascii_whitespace())
        .take(6)
        .copied()
        .collect::<Vec<u8>>();
    prefix.starts_with(b"data:") || prefix.starts_with(b"event:")
}

/// Merge an SSE body into one non-streaming chat response.
///
/// # Errors
///
/// Returns [`ProviderError::InvalidResponse`] for malformed JSON, an upstream
/// error frame, or a stream that contains no completion chunks.
pub fn merge_sse_chat(body: &str) -> Result<ChatResponse, ProviderError> {
    let events = parse_sse(body);
    let mut merger = ChunkMerger::default();
    let mut saw_chunk = false;
    let mut saw_done = false;
    for event in events {
        if let Some(name) = event.event.as_deref()
            && name.eq_ignore_ascii_case("error")
        {
            return Err(ProviderError::InvalidResponse(
                "SSE emitted a named error event".to_string(),
            ));
        }
        let data = event.data.trim();
        if data.is_empty() {
            continue;
        }
        if data == SSE_DONE {
            saw_done = true;
            break;
        }
        let chunk: ChatChunk = serde_json::from_str(data).map_err(|_| {
            ProviderError::InvalidResponse("SSE data is not a valid chat chunk".to_string())
        })?;
        if chunk.error.is_some() {
            return Err(ProviderError::InvalidResponse(
                "SSE emitted an error frame".to_string(),
            ));
        }
        merger.merge(chunk);
        saw_chunk = true;
    }
    if !saw_chunk {
        return Err(ProviderError::InvalidResponse(
            "SSE body contained no completion chunks".to_string(),
        ));
    }
    merger.finish(saw_done)
}

/// Incremental OpenAI SSE chunk merger that reports unseen text as it arrives.
#[derive(Debug, Default)]
pub struct SseDeltaEmitter {
    decoder: SseStreamDecoder,
    merger: ChunkMerger,
    saw_chunk: bool,
    saw_done: bool,
}

impl SseDeltaEmitter {
    /// Create an empty emitter.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one raw response-body chunk.
    ///
    /// Complete SSE events are decoded and unseen text or reasoning fragments
    /// are forwarded to `on_delta` before this method returns.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::InvalidResponse`] for malformed UTF-8, invalid
    /// JSON, an upstream error frame, or conflicting models.
    pub fn feed(
        &mut self,
        bytes: &[u8],
        on_delta: &(dyn for<'a, 'b> Fn(&'a str, Option<&'b str>) + Send + Sync),
    ) -> Result<(), ProviderError> {
        let events = self.decoder.feed(bytes)?;
        for event in events {
            if self.saw_done {
                break;
            }
            self.handle_event(event, on_delta)?;
        }
        Ok(())
    }

    /// Flush buffered bytes and return the merged chat completion.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::InvalidResponse`] when the stream is malformed
    /// or contains no completion chunks.
    pub fn finish(
        mut self,
        on_delta: &(dyn for<'a, 'b> Fn(&'a str, Option<&'b str>) + Send + Sync),
    ) -> Result<ChatResponse, ProviderError> {
        let events = self.decoder.finish()?;
        for event in events {
            if self.saw_done {
                break;
            }
            self.handle_event(event, on_delta)?;
        }
        if !self.saw_chunk {
            return Err(ProviderError::InvalidResponse(
                "SSE body contained no completion chunks".to_string(),
            ));
        }
        self.merger.finish(self.saw_done)
    }

    fn handle_event(
        &mut self,
        event: SseEvent,
        on_delta: &(dyn for<'a, 'b> Fn(&'a str, Option<&'b str>) + Send + Sync),
    ) -> Result<(), ProviderError> {
        if let Some(name) = event.event.as_deref()
            && name.eq_ignore_ascii_case("error")
        {
            return Err(ProviderError::InvalidResponse(
                "SSE emitted a named error event".to_string(),
            ));
        }
        let data = event.data.trim();
        if data.is_empty() {
            return Ok(());
        }
        if data == SSE_DONE {
            self.saw_done = true;
            return Ok(());
        }
        let chunk: ChatChunk = serde_json::from_str(data).map_err(|_| {
            ProviderError::InvalidResponse("SSE data is not a valid chat chunk".to_string())
        })?;
        if chunk.error.is_some() {
            return Err(ProviderError::InvalidResponse(
                "SSE emitted an error frame".to_string(),
            ));
        }
        let (text, reasoning) = self.merger.merge_with_delta(chunk);
        self.saw_chunk = true;
        if !text.is_empty() || reasoning.as_deref().is_some_and(|value| !value.is_empty()) {
            on_delta(&text, reasoning.as_deref());
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
struct ChunkMerger {
    id: Option<String>,
    model: Option<String>,
    model_conflict: bool,
    created: Option<i64>,
    usage: Option<Usage>,
    choices: BTreeMap<u32, PartialChoice>,
}

#[derive(Debug, Default)]
struct PartialChoice {
    role: Option<ChatRole>,
    content: String,
    reasoning: String,
    reasoning_seen: bool,
    tool_calls: BTreeMap<u32, PartialToolCall>,
    finish_reason: Option<String>,
}

#[derive(Debug, Default)]
struct PartialToolCall {
    id: String,
    kind: String,
    name: String,
    arguments: String,
}

/// Normalize provider quirks in accumulated tool call arguments.
///
/// OpenAI-compatible gateways (for example `vultr/qwen3.8-flash-next:free`)
/// emit `""` or whitespace-only `arguments` for tool calls that take no
/// parameters. That is not valid JSON, so it is normalized to an empty JSON
/// object both when validating and when emitting the merged tool call.
/// Genuinely truncated JSON such as `{"path":` is left untouched so it still
/// fails closed.
fn normalize_arguments(arguments: &str) -> &str {
    if arguments.trim().is_empty() {
        "{}"
    } else {
        arguments
    }
}

impl PartialToolCall {
    fn finish(self) -> ToolCall {
        let arguments = normalize_arguments(&self.arguments).to_string();
        ToolCall {
            id: self.id,
            kind: if self.kind.is_empty() {
                "function".to_string()
            } else {
                self.kind
            },
            function: crate::wire::FunctionCall {
                name: self.name,
                arguments,
            },
            thought_signature: None,
        }
    }
}

impl ChunkMerger {
    fn merge(&mut self, chunk: ChatChunk) {
        let _ = self.merge_with_delta(chunk);
    }

    fn merge_with_delta(&mut self, chunk: ChatChunk) -> (String, Option<String>) {
        let mut emitted_text = String::new();
        let mut emitted_reasoning: Option<String> = None;
        if chunk.id.is_some() {
            self.id = chunk.id;
        }
        if let Some(model) = chunk.model.filter(|model| !model.is_empty()) {
            match &self.model {
                Some(existing) if existing != &model => self.model_conflict = true,
                None => self.model = Some(model),
                Some(_) => {}
            }
        }
        if chunk.created.is_some() {
            self.created = chunk.created;
        }
        if chunk.usage.is_some() {
            self.usage = chunk.usage;
        }
        for choice in chunk.choices {
            let choice_index = choice.index;
            let partial = self.choices.entry(choice_index).or_default();
            if let Some(delta) = choice.delta {
                if delta.role.is_some() {
                    partial.role = delta.role;
                }
                if let Some(content) = delta.content {
                    let before = partial.content.len();
                    append_fragment(&mut partial.content, &content);
                    if choice_index == 0 && partial.content.len() > before {
                        emitted_text.push_str(&partial.content[before..]);
                    }
                }
                if let Some(reasoning) = delta.reasoning_content {
                    partial.reasoning_seen = true;
                    let before = partial.reasoning.len();
                    append_fragment(&mut partial.reasoning, &reasoning);
                    if choice_index == 0 && partial.reasoning.len() > before {
                        emitted_reasoning
                            .get_or_insert_with(String::new)
                            .push_str(&partial.reasoning[before..]);
                    }
                }
                for (fallback_index, tool_call) in delta.tool_calls.into_iter().enumerate() {
                    let index = tool_call.index.unwrap_or(fallback_index as u32);
                    let partial_call = partial.tool_calls.entry(index).or_default();
                    if let Some(id) = tool_call.id {
                        append_fragment(&mut partial_call.id, &id);
                    }
                    if let Some(kind) = tool_call.kind {
                        append_fragment(&mut partial_call.kind, &kind);
                    }
                    if let Some(function) = tool_call.function {
                        if let Some(name) = function.name {
                            append_fragment(&mut partial_call.name, &name);
                        }
                        if let Some(arguments) = &function.arguments {
                            append_fragment(&mut partial_call.arguments, arguments);
                        }
                    }
                }
            }
            if choice.finish_reason.is_some() {
                partial.finish_reason = choice.finish_reason;
            }
        }
        (emitted_text, emitted_reasoning)
    }

    fn finish(self, saw_done: bool) -> Result<ChatResponse, ProviderError> {
        if self.model_conflict {
            return Err(ProviderError::InvalidResponse(
                "SSE chunks reported conflicting models".to_string(),
            ));
        }
        let model = self
            .model
            .filter(|model| !model.is_empty())
            .ok_or_else(|| {
                ProviderError::InvalidResponse("SSE chunks never reported a model".to_string())
            })?;
        if self.choices.is_empty() {
            return Err(ProviderError::InvalidResponse(
                "SSE chunks never reported a choice".to_string(),
            ));
        }
        let choices = self
            .choices
            .into_iter()
            .map(|(index, partial)| {
                if !saw_done && partial.finish_reason.is_none() {
                    return Err(ProviderError::InvalidResponse(
                        "SSE stream ended before a completion signal".to_string(),
                    ));
                }
                let mut tool_calls = Vec::new();
                for partial_call in partial.tool_calls.into_values() {
                    if partial_call.id.is_empty() || partial_call.name.is_empty() {
                        return Err(ProviderError::InvalidResponse(
                            "SSE stream left a tool call without an id or name".to_string(),
                        ));
                    }
                    if serde_json::from_str::<serde_json::Value>(normalize_arguments(
                        &partial_call.arguments,
                    ))
                    .is_err()
                    {
                        return Err(ProviderError::InvalidResponse(
                            "SSE tool call arguments are incomplete or invalid JSON".to_string(),
                        ));
                    }
                    tool_calls.push(partial_call.finish());
                }
                Ok(ChatChoice {
                    index,
                    message: Some(ChatMessage {
                        role: partial.role.unwrap_or(ChatRole::Assistant),
                        content: if partial.content.is_empty() {
                            None
                        } else {
                            Some(partial.content)
                        },
                        reasoning_content: if partial.reasoning_seen {
                            Some(partial.reasoning)
                        } else {
                            None
                        },
                        tool_calls,
                        tool_call_id: None,
                        name: None,
                        images: Vec::new(),
                        thought_signature: None,
                    }),
                    finish_reason: partial.finish_reason,
                })
            })
            .collect::<Result<Vec<_>, ProviderError>>()?;
        Ok(ChatResponse {
            id: self.id,
            model,
            choices,
            usage: self.usage,
            created: self.created,
        })
    }
}

#[derive(Debug, Deserialize)]
struct ChatChunk {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    created: Option<i64>,
    #[serde(default, deserialize_with = "null_to_default")]
    choices: Vec<ChunkChoice>,
    #[serde(default)]
    usage: Option<Usage>,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct ChunkChoice {
    #[serde(default)]
    index: u32,
    #[serde(default)]
    delta: Option<ChatDelta>,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ChatDelta {
    #[serde(default, deserialize_with = "null_role")]
    role: Option<ChatRole>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default, alias = "reasoning")]
    reasoning_content: Option<String>,
    #[serde(default, deserialize_with = "null_to_default")]
    tool_calls: Vec<ToolCallDelta>,
}

fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn null_role<'de, D>(deserializer: D) -> Result<Option<ChatRole>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<String>::deserialize(deserializer)?;
    Ok(value.and_then(|value| match value.as_str() {
        "system" => Some(ChatRole::System),
        "user" => Some(ChatRole::User),
        "assistant" => Some(ChatRole::Assistant),
        "tool" => Some(ChatRole::Tool),
        _ => None,
    }))
}

#[derive(Debug, Deserialize)]
struct ToolCallDelta {
    #[serde(default)]
    index: Option<u32>,
    #[serde(default)]
    id: Option<String>,
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    function: Option<FunctionDelta>,
}

#[derive(Debug, Deserialize)]
struct FunctionDelta {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    arguments: Option<String>,
}

fn append_fragment(target: &mut String, fragment: &str) {
    if fragment.is_empty() {
        return;
    }
    if target.is_empty() {
        target.push_str(fragment);
        return;
    }
    let tlen = target.len();
    let flen = fragment.len();
    if flen == tlen && fragment == target.as_str() {
        // Some gateways repeat the complete value in every chunk.
        return;
    }
    if flen > tlen && fragment.starts_with(target.as_str()) {
        // A complete replay of a longer prefix appends only the unseen tail
        // instead of reallocating the full string.
        target.push_str(&fragment[tlen..]);
        return;
    }
    if flen <= tlen && target.ends_with(fragment) {
        // A repeated tail fragment is a duplicate, not new content.
        return;
    }
    target.push_str(fragment);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoder_feeds_survive_a_mebibyte_keep_alive_burst() {
        // A gateway can flush thousands of keep-alive lines in one chunk. The
        // decoder must scan with a cursor, not re-shift the buffer per line:
        // the old per-line drain made this burst quadratic and stalled the
        // stream for many seconds.
        use std::time::Instant;
        let mut decoder = SseStreamDecoder::new();
        let burst = vec![b'\n'; 1024 * 1024];
        let start = Instant::now();
        let events = decoder.feed(&burst).expect("keep-alive burst parses");
        assert!(events.is_empty(), "empty lines produce no events");
        // A real event still decodes after the burst, from a clean cursor.
        let events = decoder
            .feed(b"data: after burst\n\n")
            .expect("event after burst parses");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data, "after burst");
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "1 MiB of keep-alive lines took {elapsed:?}; per-line buffer shifting is quadratic"
        );
    }

    #[test]
    fn decoder_cursor_keeps_partial_lines_across_feeds() {
        let mut decoder = SseStreamDecoder::new();
        assert!(decoder.feed(b"event: del").expect("partial").is_empty());
        let events = decoder
            .feed(b"ta\ndata: {\"a\":1}\n\nevent: sess")
            .expect("split feed");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event.as_deref(), Some("delta"));
        assert_eq!(events[0].data, "{\"a\":1}");
        let events = decoder
            .feed(b"ion\ndata: {\"seq\":2}\n\n")
            .expect("closing feed");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event.as_deref(), Some("session"));
    }

    #[test]
    fn parse_single_and_multi_line_data() {
        let events =
            parse_sse("event: message\ndata: {\"a\":1}\n\n: comment\ndata: line1\ndata: line2\n\n");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event.as_deref(), Some("message"));
        assert_eq!(events[0].data, "{\"a\":1}");
        assert_eq!(events[1].data, "line1\nline2");
    }

    #[test]
    fn parse_handles_crlf_and_missing_final_blank_line() {
        let events = parse_sse("data: one\r\n\r\ndata: two\r\n");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].data, "one");
        assert_eq!(events[1].data, "two");
    }

    #[test]
    fn detects_sse_by_content_type_or_body_prefix() {
        assert!(is_event_stream(
            Some("text/event-stream; charset=utf-8"),
            b""
        ));
        assert!(is_event_stream(None, b"\n data: {}"));
        assert!(!is_event_stream(Some("application/json"), br#"{"a":1}"#));
    }

    #[test]
    fn merges_text_reasoning_and_tool_call_fragments() {
        let body = concat!(
            "data: {\"id\":\"c1\",\"model\":\"opencode/iceman-free\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"reasoning_content\":\"think \",\"content\":\"Hel\"}}]}\n\n",
            "data: {\"id\":\"c1\",\"model\":\"opencode/iceman-free\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"hard\",\"content\":\"lo\"}}]}\n\n",
            "data: {\"id\":\"c1\",\"model\":\"opencode/iceman-free\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n",
            "data: {\"id\":\"c1\",\"model\":\"opencode/iceman-free\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"README.md\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":4,\"total_tokens\":7}}\n\n",
            "data: [DONE]\n\n"
        );
        let response = merge_sse_chat(body).expect("merge");
        assert_eq!(response.id.as_deref(), Some("c1"));
        assert_eq!(response.model, "opencode/iceman-free");
        let message = response.first_message().expect("message");
        assert_eq!(message.content.as_deref(), Some("Hello"));
        assert_eq!(message.reasoning_content.as_deref(), Some("think hard"));
        assert_eq!(message.tool_calls.len(), 1);
        assert_eq!(message.tool_calls[0].function.name, "read_file");
        assert_eq!(
            message.tool_calls[0]
                .arguments_json()
                .expect("arguments json"),
            serde_json::json!({"path": "README.md"})
        );
        assert_eq!(response.usage.expect("usage").total_tokens, 7);
        assert_eq!(
            response.choices[0].finish_reason.as_deref(),
            Some("tool_calls")
        );
    }

    #[test]
    fn merges_multiple_choices_by_index() {
        let body = concat!(
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"a\"}},{\"index\":1,\"delta\":{\"content\":\"b\"}}]}\n\n",
            "data: [DONE]\n\n"
        );
        let response = merge_sse_chat(body).expect("merge");
        assert_eq!(response.choices.len(), 2);
        assert_eq!(
            response.choices[0]
                .message
                .as_ref()
                .and_then(|message| message.content.as_deref()),
            Some("a")
        );
        assert_eq!(
            response.choices[1]
                .message
                .as_ref()
                .and_then(|message| message.content.as_deref()),
            Some("b")
        );
    }

    #[test]
    fn named_error_events_are_rejected_after_valid_content() {
        let body = concat!(
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n",
            "event: error\ndata: {\"message\":\"authorization: Bearer secret\"}\n\n"
        );
        let error = merge_sse_chat(body).expect_err("named error");
        assert!(matches!(error, ProviderError::InvalidResponse(_)));
        assert!(!format!("{error}").contains("secret"));
        assert!(!format!("{error:?}").contains("secret"));
    }

    #[test]
    fn top_level_error_frames_are_rejected_without_echoing_the_body() {
        let body = "data: {\"error\":{\"message\":\"authorization: Bearer secret\"}}\n\n";
        let error = merge_sse_chat(body).expect_err("error frame");
        assert!(matches!(error, ProviderError::InvalidResponse(_)));
        assert!(!format!("{error}").contains("secret"));
        assert!(!format!("{error:?}").contains("secret"));
    }

    #[test]
    fn conflicting_models_are_rejected() {
        let body = concat!(
            "data: {\"model\":\"model-a\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"a\"}}]}\n\n",
            "data: {\"model\":\"model-b\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"b\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        assert!(matches!(
            merge_sse_chat(body),
            Err(ProviderError::InvalidResponse(_))
        ));
    }

    #[test]
    fn truncated_streams_and_incomplete_tool_calls_are_rejected() {
        let truncated = "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"partial\"}}]}\n\n";
        assert!(matches!(
            merge_sse_chat(truncated),
            Err(ProviderError::InvalidResponse(_))
        ));

        let incomplete_tool = concat!(
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        assert!(matches!(
            merge_sse_chat(incomplete_tool),
            Err(ProviderError::InvalidResponse(_))
        ));
    }

    #[test]
    fn empty_and_whitespace_tool_call_arguments_normalize_to_empty_json_object() {
        // OpenAI-compatible providers such as vultr/qwen3.8-flash-next:free
        // emit "" or whitespace for zero-argument tool calls; both must merge
        // into a usable "{}" argument payload instead of failing the stream.
        for arguments in ["", "  "] {
            let body = format!(
                "data: {{\"model\":\"m\",\"choices\":[{{\"index\":0,\"delta\":{{\"tool_calls\":[{{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{{\"name\":\"current_time\",\"arguments\":\"{arguments}\"}}}}]}},\"finish_reason\":\"tool_calls\"}}]}}\n\ndata: [DONE]\n\n"
            );
            let response = merge_sse_chat(&body).expect("zero-argument tool call merges cleanly");
            let message = response.assistant_message().expect("assistant");
            assert_eq!(message.tool_calls.len(), 1);
            assert_eq!(message.tool_calls[0].id, "call_1");
            assert_eq!(message.tool_calls[0].function.name, "current_time");
            assert_eq!(message.tool_calls[0].function.arguments, "{}");
            assert_eq!(
                message.tool_calls[0].arguments_json().expect("args"),
                serde_json::json!({})
            );
        }
    }

    #[test]
    fn truncated_tool_call_arguments_still_fail_closed() {
        // Normalizing empty arguments must not weaken validation: genuinely
        // truncated JSON still returns ProviderError::InvalidResponse.
        let body = concat!(
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let error = merge_sse_chat(body).expect_err("truncated arguments");
        assert!(matches!(error, ProviderError::InvalidResponse(_)));
        assert!(format!("{error}").contains("incomplete or invalid JSON"));
    }

    #[test]
    fn fragmented_tool_call_identifiers_and_names_are_assembled() {
        let body = concat!(
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_\",\"function\":{\"name\":\"read_\",\"arguments\":\"{\\\"pa\"}},{\"index\":1,\"id\":\"call_\",\"function\":{\"name\":\"write_\",\"arguments\":\"{\\\"pa\"}}]}}]}\n\n",
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"1\",\"function\":{\"name\":\"file\",\"arguments\":\"th\\\":\\\"README.md\\\"}\"}},{\"index\":1,\"id\":\"2\",\"function\":{\"name\":\"file\",\"arguments\":\"th\\\":\\\"OUT.md\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let response = merge_sse_chat(body).expect("merge fragmented calls");
        let message = response.first_message().expect("message");
        assert_eq!(message.tool_calls.len(), 2);
        assert_eq!(message.tool_calls[0].id, "call_1");
        assert_eq!(message.tool_calls[0].function.name, "read_file");
        assert_eq!(
            message.tool_calls[0].arguments_json().expect("args"),
            serde_json::json!({"path": "README.md"})
        );
        assert_eq!(message.tool_calls[1].id, "call_2");
        assert_eq!(message.tool_calls[1].function.name, "write_file");
    }

    #[test]
    fn null_tool_calls_and_usage_only_frames_merge() {
        let body = concat!(
            "data: {\"id\":\"x\",\"model\":\"mock-model\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":null,\"reasoning_content\":\"hi\",\"tool_calls\":null}}],\"usage\":null}\n\n",
            "data: {\"id\":\"x\",\"model\":\"mock-model\",\"choices\":[{\"index\":0,\"finish_reason\":\"stop\",\"delta\":{\"role\":null,\"content\":\"hello\",\"tool_calls\":null}}],\"usage\":null}\n\n",
            "data: {\"id\":\"x\",\"model\":\"mock-model\",\"choices\":[],\"usage\":{\"prompt_tokens\":3,\"completion_tokens\":2,\"total_tokens\":5}}\n\n",
            "data: [DONE]\n\n"
        );
        let merged = merge_sse_chat(body).expect("merge");
        let message = merged.first_message().expect("message");
        assert_eq!(message.content.as_deref(), Some("hello"));
        assert_eq!(message.reasoning_content.as_deref(), Some("hi"));
        assert_eq!(merged.usage.expect("usage").total_tokens, 5);
    }

    #[test]
    fn reasoning_alias_is_merged_like_reasoning_content() {
        let body = concat!(
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"reasoning\":\"plan \",\"content\":\"ok\"}}]}\n\n",
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning\":\"done\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let response = merge_sse_chat(body).expect("merge reasoning alias");
        let message = response.assistant_message().expect("assistant");
        assert_eq!(message.reasoning_content.as_deref(), Some("plan done"));
    }

    #[test]
    fn empty_reasoning_presence_is_preserved_on_the_next_turn() {
        let body = concat!(
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"\",\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let response = merge_sse_chat(body).expect("merge");
        let message = response.assistant_message().expect("assistant");
        assert_eq!(message.reasoning_content.as_deref(), Some(""));
        let json = serde_json::to_value(&message).expect("serialize");
        assert_eq!(json["reasoning_content"], "");
    }

    #[test]
    fn empty_or_malformed_streams_are_rejected() {
        assert!(matches!(
            merge_sse_chat("data: [DONE]\n\n"),
            Err(ProviderError::InvalidResponse(_))
        ));
        assert!(matches!(
            merge_sse_chat("data: not json\n\n"),
            Err(ProviderError::InvalidResponse(_))
        ));
        let without_model = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"a\"}}]}\n\n";
        assert!(matches!(
            merge_sse_chat(without_model),
            Err(ProviderError::InvalidResponse(_))
        ));
    }
}

#[cfg(test)]
mod duplicate_fragment_tests {
    use super::*;

    #[test]
    fn duplicate_full_content_and_tail_fragments_do_not_duplicate_text() {
        let body = concat!(
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"}}]}\n\n",
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let response = merge_sse_chat(body).expect("merge");
        let message = response.assistant_message().expect("message");
        assert_eq!(message.content.as_deref(), Some("Hello"));

        let tail = concat!(
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello\"}}]}\n\n",
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let response = merge_sse_chat(tail).expect("merge tail");
        assert_eq!(
            response
                .assistant_message()
                .expect("message")
                .content
                .as_deref(),
            Some("Hello")
        );
    }

    #[test]
    fn duplicate_tool_call_arguments_remain_valid_json() {
        let body = concat!(
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\\\"a\\\"}\"}}]}}]}\n\n",
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\\\"a\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let response = merge_sse_chat(body).expect("merge tool call");
        let message = response.assistant_message().expect("message");
        assert_eq!(message.tool_calls.len(), 1);
        assert_eq!(message.tool_calls[0].function.arguments, "{\"path\":\"a\"}");
    }

    #[test]
    fn append_fragment_handles_large_incremental_and_cumulative_streams() {
        let mut target = String::new();
        for idx in 0..4_000usize {
            append_fragment(&mut target, &format!("tok{idx} "));
        }
        assert!(target.starts_with("tok0 tok1 "));
        assert!(target.ends_with("tok3999 "));

        let mut cumulative = String::new();
        append_fragment(&mut cumulative, "hello");
        append_fragment(&mut cumulative, "hello");
        append_fragment(&mut cumulative, "hello world");
        append_fragment(&mut cumulative, "world");
        assert_eq!(cumulative, "hello world");
    }

    #[test]
    fn incremental_emitter_reports_deltas_before_stream_end() {
        let events = std::sync::Mutex::new(Vec::<(String, Option<String>)>::new());
        let on_delta = |text: &str, reasoning: Option<&str>| {
            events
                .lock()
                .expect("events")
                .push((text.to_string(), reasoning.map(str::to_string)));
        };
        let mut emitter = SseDeltaEmitter::new();
        let first = b"data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"think \",\"content\":\"Hel\"}}]}\n\n";
        emitter.feed(first, &on_delta).expect("first chunk");
        assert_eq!(
            events.lock().expect("events").as_slice(),
            &[("Hel".to_string(), Some("think ".to_string()))]
        );
        let second =
            "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo ✓\"}}]}\n\n"
                .as_bytes();
        let emoji = second
            .iter()
            .position(|byte| *byte >= 0x80)
            .expect("multibyte character");
        let mut offset = 0;
        for end in [7usize, emoji + 1, second.len()] {
            emitter
                .feed(&second[offset..end], &on_delta)
                .expect("split chunk");
            offset = end;
        }
        assert_eq!(
            events.lock().expect("events").len(),
            2,
            "delta arrives as soon as its frame completes"
        );
        let last = "data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        emitter
            .feed(last.as_bytes(), &on_delta)
            .expect("tail frames");
        let response = emitter.finish(&on_delta).expect("finish");
        assert_eq!(
            events.lock().expect("events").as_slice(),
            &[
                ("Hel".to_string(), Some("think ".to_string())),
                ("lo ✓".to_string(), None),
            ]
        );
        let message = response.assistant_message().expect("message");
        assert_eq!(message.content.as_deref(), Some("Hello ✓"));
        assert_eq!(message.reasoning_content.as_deref(), Some("think "));
    }

    #[test]
    fn incremental_emitter_suppresses_replayed_prefixes_and_reports_errors() {
        let deltas = std::sync::Mutex::new(Vec::<String>::new());
        let on_delta = |text: &str, _reasoning: Option<&str>| {
            deltas.lock().expect("deltas").push(text.to_string());
        };
        let mut emitter = SseDeltaEmitter::new();
        emitter
            .feed(
                b"data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"foo\"}}]}\n\n",
                &on_delta,
            )
            .expect("first");
        emitter
            .feed(
                b"data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"foobar\"}}]}\n\n",
                &on_delta,
            )
            .expect("replayed prefix");
        emitter
            .feed(
                b"data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"bar\"}}]}\n\n",
                &on_delta,
            )
            .expect("duplicate tail");
        emitter
            .feed(
                b"data: {\"model\":\"m\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                &on_delta,
            )
            .expect("finish frames");
        let response = emitter.finish(&on_delta).expect("finish");
        assert_eq!(
            deltas.lock().expect("deltas").as_slice(),
            &["foo".to_string(), "bar".to_string()]
        );
        assert_eq!(
            response
                .assistant_message()
                .ok()
                .and_then(|message| message.content.clone())
                .as_deref(),
            Some("foobar")
        );

        let mut failing = SseDeltaEmitter::new();
        let error = failing
            .feed(
                b"event: error\ndata: {\"message\":\"Bearer secret\"}\n\n",
                &on_delta,
            )
            .expect_err("named error");
        assert!(matches!(error, ProviderError::InvalidResponse(_)));
        assert!(!format!("{error}").contains("secret"));
    }
}
