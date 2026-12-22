// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Anthropic Messages, Gemini native, and OpenAI Responses wire dialects.
//!
//! Each dialect converts the engine's OpenAI-shaped [`ChatRequest`] into the
//! provider's native body and converts the answer back into [`ChatResponse`],
//! preserving text, reasoning, tool calls, and token usage. The strict policy is
//! checked before any HTTP request is built.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::auth::ApiKey;
use crate::driver::normalize_base_url;
use crate::error::ProviderError;
use crate::policy::{ModelCapability, ModelPolicy, ProviderId};
use crate::presets::WireKind;
use crate::transport::{HttpRequest, HttpTransport, parse_retry_after};
use crate::vertex::{VertexAuth, vertex_url};
use crate::wire::{
    ChatChoice, ChatMessage, ChatRequest, ChatResponse, ChatRole, MAX_REQUEST_BYTES, ToolCall,
    Usage,
};

/// Anthropic Messages API version header.
pub const ANTHROPIC_VERSION: &str = "2023-06-01";

#[derive(Debug)]
struct VertexTarget {
    project: String,
    location: String,
    auth: VertexAuth,
}

/// A provider driver for one non-OpenAI-chat dialect.
#[derive(Debug)]
pub struct DialectDriver<T: HttpTransport> {
    provider: ProviderId,
    base_url: String,
    api_key: Option<ApiKey>,
    policy: ModelPolicy,
    wire: WireKind,
    transport: T,
    vertex: Option<VertexTarget>,
}

impl<T: HttpTransport> DialectDriver<T> {
    /// Build a dialect driver.
    ///
    /// # Errors
    ///
    /// Returns a configuration error for an invalid URL, a policy/provider
    /// mismatch, or an unsupported wire kind.
    pub fn new(
        provider: ProviderId,
        base_url: impl Into<String>,
        api_key: ApiKey,
        policy: ModelPolicy,
        wire: WireKind,
        transport: T,
    ) -> Result<Self, ProviderError> {
        if !matches!(
            wire,
            WireKind::AnthropicMessages | WireKind::GeminiNative | WireKind::OpenAiResponses
        ) {
            return Err(ProviderError::InvalidConfig(format!(
                "`{}` uses OpenAiChatDriver",
                wire.as_str()
            )));
        }
        if policy.provider() != &provider {
            return Err(ProviderError::InvalidConfig(format!(
                "policy for `{}` cannot be used for `{provider}`",
                policy.provider()
            )));
        }
        let base_url = normalize_base_url(&provider, &base_url.into())?;
        Ok(Self {
            provider,
            base_url,
            api_key: Some(api_key),
            policy,
            wire,
            transport,
            vertex: None,
        })
    }

    /// Build a native Google Vertex AI driver using Application Default
    /// Credentials (no static API key). The endpoint is derived from
    /// `project`, `location`, and the requested model.
    ///
    /// # Errors
    ///
    /// Returns a configuration error for a policy/provider mismatch.
    pub fn vertex(
        provider: ProviderId,
        project: impl Into<String>,
        location: impl Into<String>,
        policy: ModelPolicy,
        transport: T,
    ) -> Result<Self, ProviderError> {
        let auth = VertexAuth::from_env();
        let project = auth
            .project()
            .map(str::to_string)
            .unwrap_or_else(|| project.into());
        let location = {
            let requested = location.into();
            if requested.trim().is_empty() {
                auth.location().to_string()
            } else {
                requested
            }
        };
        Self::vertex_with_auth(provider, project, location, auth, policy, transport)
    }

    /// Build a Vertex driver with an explicit [`VertexAuth`] source (tests).
    ///
    /// # Errors
    ///
    /// Returns a configuration error for a policy/provider mismatch.
    pub fn vertex_with_auth(
        provider: ProviderId,
        project: impl Into<String>,
        location: impl Into<String>,
        auth: VertexAuth,
        policy: ModelPolicy,
        transport: T,
    ) -> Result<Self, ProviderError> {
        if policy.provider() != &provider {
            return Err(ProviderError::InvalidConfig(format!(
                "policy for `{}` cannot be used for `{provider}`",
                policy.provider()
            )));
        }
        Ok(Self {
            provider,
            base_url: String::new(),
            api_key: None,
            policy,
            wire: WireKind::Vertex,
            transport,
            vertex: Some(VertexTarget {
                project: project.into(),
                location: location.into(),
                auth,
            }),
        })
    }

    /// Wire kind used by this driver.
    #[must_use]
    pub const fn wire(&self) -> WireKind {
        self.wire
    }

    /// Send one non-streaming completion and normalize the result.
    ///
    /// # Errors
    ///
    /// Returns a policy, transport, HTTP, or schema error.
    pub async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse, ProviderError> {
        self.policy
            .authorize(&request.model, ModelCapability::Chat)?;
        let (url, headers, body) = match self.wire {
            WireKind::AnthropicMessages => {
                let body = anthropic_body(request)?;
                let key = self
                    .api_key
                    .as_ref()
                    .ok_or_else(|| ProviderError::MissingCredential(self.provider.clone()))?;
                (
                    format!("{}/messages", self.base_url),
                    vec![
                        ("x-api-key", key.expose().to_string()),
                        ("anthropic-version", ANTHROPIC_VERSION.to_string()),
                    ],
                    body,
                )
            }
            WireKind::GeminiNative => {
                let body = gemini_body(request)?;
                let key = self
                    .api_key
                    .as_ref()
                    .ok_or_else(|| ProviderError::MissingCredential(self.provider.clone()))?;
                (
                    format!("{}/models/{}:generateContent", self.base_url, request.model),
                    vec![("x-goog-api-key", key.expose().to_string())],
                    body,
                )
            }
            WireKind::OpenAiResponses => {
                let body = responses_body(request)?;
                let key = self
                    .api_key
                    .as_ref()
                    .ok_or_else(|| ProviderError::MissingCredential(self.provider.clone()))?;
                (
                    format!("{}/responses", self.base_url),
                    vec![("authorization", format!("Bearer {}", key.expose()))],
                    body,
                )
            }
            WireKind::Vertex => {
                let body = gemini_body(request)?;
                let vertex = self.vertex.as_ref().ok_or_else(|| {
                    ProviderError::InvalidConfig(
                        "vertex dialect requires a VertexAuth target".to_string(),
                    )
                })?;
                let token = vertex.auth.bearer(&self.transport).await?;
                let url = vertex_url(&vertex.project, &vertex.location, &request.model)?;
                (
                    url,
                    vec![("authorization", format!("Bearer {token}"))],
                    body,
                )
            }
            WireKind::OpenAiChat | WireKind::Bedrock | WireKind::Azure | WireKind::Ollama => {
                return Err(ProviderError::InvalidConfig(format!(
                    "wire dialect `{}` is not handled by DialectDriver",
                    self.wire.as_str()
                )));
            }
        };
        let bytes = serde_json::to_vec(&body)
            .map_err(|error| ProviderError::InvalidConfig(error.to_string()))?;
        if bytes.len() > MAX_REQUEST_BYTES {
            return Err(ProviderError::InvalidConfig(format!(
                "request body is {} bytes, limit is {MAX_REQUEST_BYTES}",
                bytes.len()
            )));
        }
        let mut http = HttpRequest::post_json(url, bytes)
            .header("accept", "application/json")
            .header("content-type", "application/json");
        for (name, value) in headers {
            http = http.header(name, value);
        }
        let response = self.transport.send(http).await?;
        if !response.is_success() {
            let retry_after_secs = response
                .header("retry-after")
                .and_then(|value| parse_retry_after(value, jiff::Timestamp::now()));
            return Err(ProviderError::Http {
                provider: self.provider.clone(),
                status: response.status,
                message: "non-success response; body withheld to avoid echoing credentials"
                    .to_string(),
                retry_after_secs,
            });
        }
        let parsed: Value = serde_json::from_slice(&response.body).map_err(|error| {
            ProviderError::InvalidResponse(format!(
                "HTTP {} body is not JSON ({:?} at line {} column {}); body withheld",
                response.status,
                error.classify(),
                error.line(),
                error.column()
            ))
        })?;
        match self.wire {
            WireKind::AnthropicMessages => anthropic_response(&parsed, &request.model),
            WireKind::GeminiNative | WireKind::Vertex => gemini_response(&parsed, &request.model),
            WireKind::OpenAiResponses => responses_response(&parsed, &request.model),
            WireKind::OpenAiChat | WireKind::Bedrock | WireKind::Azure | WireKind::Ollama => {
                Err(ProviderError::InvalidConfig(format!(
                    "wire dialect `{}` is not handled by DialectDriver",
                    self.wire.as_str()
                )))
            }
        }
    }
}

fn system_text(request: &ChatRequest) -> String {
    request
        .messages
        .iter()
        .filter(|message| message.role == ChatRole::System)
        .filter_map(|message| message.content.as_deref())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn parse_arguments(arguments: &Value) -> Value {
    match arguments {
        Value::String(raw) => serde_json::from_str(raw).unwrap_or_else(|_| json!({})),
        value => value.clone(),
    }
}

fn anthropic_body(request: &ChatRequest) -> Result<Value, ProviderError> {
    let mut messages = Vec::new();
    let mut pending_text: Option<(String, String)> = None;
    let flush = |pending: &mut Option<(String, String)>, messages: &mut Vec<Value>| {
        if let Some((role, text)) = pending.take() {
            messages.push(json!({"role": role, "content": [{"type": "text", "text": text}]}));
        }
    };
    for message in &request.messages {
        match message.role {
            ChatRole::System => {}
            ChatRole::User => {
                flush(&mut pending_text, &mut messages);
                let text = message.content.clone().unwrap_or_default();
                let mut blocks = Vec::new();
                if !text.is_empty() {
                    blocks.push(json!({"type": "text", "text": text}));
                }
                for image in &message.images {
                    blocks.push(json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": image.mime_type,
                            "data": image.data_base64,
                        },
                    }));
                }
                if blocks.is_empty() {
                    continue;
                }
                // Merge consecutive user messages into one turn.
                if let Some(last) = messages.last_mut()
                    && last["role"] == json!("user")
                    && let Some(content) = last["content"].as_array_mut()
                {
                    content.extend(blocks);
                    continue;
                }
                messages.push(json!({"role": "user", "content": blocks}));
            }
            ChatRole::Assistant => {
                flush(&mut pending_text, &mut messages);
                let mut content = Vec::new();
                if let Some(text) = &message.content
                    && !text.is_empty()
                {
                    content.push(json!({"type": "text", "text": text}));
                }
                for call in &message.tool_calls {
                    content.push(json!({
                        "type": "tool_use",
                        "id": call.id,
                        "name": call.function.name,
                        "input": parse_arguments(&Value::String(call.function.arguments.clone())),
                    }));
                }
                if !content.is_empty() {
                    messages.push(json!({"role": "assistant", "content": content}));
                }
            }
            ChatRole::Tool => {
                let text = message.content.clone().unwrap_or_default();
                let id = message.tool_call_id.clone().unwrap_or_default();
                if let Some(last) = messages.last_mut()
                    && last["role"] == json!("user")
                    && let Some(content) = last["content"].as_array_mut()
                {
                    content.push(json!({
                        "type": "tool_result",
                        "tool_use_id": id,
                        "content": text,
                    }));
                } else {
                    messages.push(json!({
                        "role": "user",
                        "content": [{
                            "type": "tool_result",
                            "tool_use_id": id,
                            "content": text,
                        }],
                    }));
                }
            }
        }
    }
    if messages.is_empty() {
        return Err(ProviderError::InvalidConfig(
            "Anthropic request has no messages".to_string(),
        ));
    }
    let system = system_text(request);
    let mut body = json!({
        "model": request.model,
        "max_tokens": request.max_tokens.unwrap_or(8192),
        "messages": messages,
    });
    if !system.is_empty() {
        body["system"] = json!(system);
    }
    if request.temperature.is_some() {
        body["temperature"] = json!(request.temperature);
    }
    if let Some(effort) = &request.reasoning_effort {
        let budget = effort_budget(effort);
        let max_tokens = request.max_tokens.unwrap_or(8192).max(budget + 1024);
        body["max_tokens"] = json!(max_tokens);
        body["thinking"] = json!({"type": "enabled", "budget_tokens": budget});
        if let Some(object) = body.as_object_mut() {
            object.remove("temperature");
        }
    }
    if !request.tools.is_empty() {
        body["tools"] = json!(
            request
                .tools
                .iter()
                .map(|tool| json!({
                    "name": tool.function.name,
                    "description": tool.function.description,
                    "input_schema": tool.function.parameters,
                }))
                .collect::<Vec<_>>()
        );
    }
    Ok(body)
}

fn effort_budget(effort: &str) -> u32 {
    match effort {
        "low" => 1024,
        "medium" => 4096,
        "high" => 8192,
        "max" => 16384,
        "ultra" => 32768,
        _ => 4096,
    }
}

fn anthropic_response(
    parsed: &Value,
    requested_model: &str,
) -> Result<ChatResponse, ProviderError> {
    let content = parsed["content"].as_array().cloned().unwrap_or_default();
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut calls = Vec::new();
    for block in content {
        match block["type"].as_str().unwrap_or_default() {
            "text" => text.push_str(block["text"].as_str().unwrap_or_default()),
            "thinking" => reasoning.push_str(block["thinking"].as_str().unwrap_or_default()),
            "tool_use" => {
                let id = block["id"].as_str().ok_or_else(|| {
                    ProviderError::InvalidResponse("Anthropic tool_use omitted id".to_string())
                })?;
                let name = block["name"].as_str().ok_or_else(|| {
                    ProviderError::InvalidResponse("Anthropic tool_use omitted name".to_string())
                })?;
                calls.push(ToolCall::function(
                    id,
                    name,
                    serde_json::to_string(&block["input"]).unwrap_or_else(|_| "{}".to_string()),
                ));
            }
            _ => {}
        }
    }
    if text.is_empty() && calls.is_empty() {
        return Err(ProviderError::InvalidResponse(
            "Anthropic response contained no text or tool call".to_string(),
        ));
    }
    let mut message = ChatMessage::text(ChatRole::Assistant, &text);
    if text.is_empty() {
        message.content = None;
    }
    message.reasoning_content = (!reasoning.is_empty()).then_some(reasoning);
    message.tool_calls = calls;
    let usage = parsed["usage"].as_object().map(|usage| Usage {
        prompt_tokens: usage
            .get("input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        completion_tokens: usage
            .get("output_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        total_tokens: 0,
        cached_prompt_tokens: usage
            .get("cache_read_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        reasoning_tokens: 0,
    });
    Ok(ChatResponse {
        id: parsed["id"].as_str().map(str::to_string),
        model: parsed["model"]
            .as_str()
            .filter(|model| !model.is_empty())
            .unwrap_or(requested_model)
            .to_string(),
        choices: vec![ChatChoice {
            index: 0,
            message: Some(message),
            finish_reason: parsed["stop_reason"].as_str().map(str::to_string),
        }],
        usage: usage.map(|mut usage| {
            usage.total_tokens = usage.prompt_tokens + usage.completion_tokens;
            usage
        }),
        created: None,
    })
}

fn gemini_body(request: &ChatRequest) -> Result<Value, ProviderError> {
    let mut contents: Vec<Value> = Vec::new();
    let mut call_names: HashMap<String, String> = HashMap::new();
    let mut pending_tool_parts: Vec<Value> = Vec::new();
    fn flush_tools(pending: &mut Vec<Value>, contents: &mut Vec<Value>) {
        if !pending.is_empty() {
            let parts = std::mem::take(pending);
            contents.push(json!({"role": "user", "parts": parts}));
        }
    }
    for message in &request.messages {
        match message.role {
            ChatRole::System => {}
            ChatRole::User => {
                flush_tools(&mut pending_tool_parts, &mut contents);
                let text = message.content.clone().unwrap_or_default();
                let mut parts = Vec::new();
                if !text.is_empty() {
                    parts.push(json!({"text": text}));
                }
                for image in &message.images {
                    parts.push(json!({"inlineData": {
                        "mimeType": image.mime_type,
                        "data": image.data_base64,
                    }}));
                }
                if !parts.is_empty() {
                    contents.push(json!({"role": "user", "parts": parts}));
                }
            }
            ChatRole::Assistant => {
                flush_tools(&mut pending_tool_parts, &mut contents);
                let mut parts = Vec::new();
                if let Some(text) = &message.content
                    && !text.is_empty()
                {
                    let mut part = json!({"text": text});
                    if let Some(signature) = &message.thought_signature {
                        part["thoughtSignature"] = json!(signature);
                    }
                    parts.push(part);
                }
                for call in &message.tool_calls {
                    call_names.insert(call.id.clone(), call.function.name.clone());
                    let mut function_call = json!({
                        "name": call.function.name,
                        "args": parse_arguments(&Value::String(call.function.arguments.clone())),
                    });
                    if !call.id.is_empty() {
                        function_call["id"] = json!(call.id);
                    }
                    let mut part = json!({"functionCall": function_call});
                    if let Some(signature) = &call.thought_signature {
                        part["thoughtSignature"] = json!(signature);
                    }
                    parts.push(part);
                }
                if !parts.is_empty() {
                    contents.push(json!({"role": "model", "parts": parts}));
                }
            }
            ChatRole::Tool => {
                let text = message.content.clone().unwrap_or_default();
                let id = message.tool_call_id.clone().unwrap_or_default();
                let name = message
                    .name
                    .clone()
                    .or_else(|| call_names.get(&id).cloned())
                    .unwrap_or_else(|| "tool".to_string());
                // Gemini functionResponse.response must be a JSON object.
                let response = match serde_json::from_str::<Value>(&text) {
                    Ok(Value::Object(map)) => Value::Object(map),
                    _ => json!({"content": text}),
                };
                let mut function_response = json!({
                    "name": name,
                    "response": response,
                });
                if !id.is_empty() {
                    function_response["id"] = json!(id);
                }
                pending_tool_parts.push(json!({"functionResponse": function_response}));
            }
        }
    }
    flush_tools(&mut pending_tool_parts, &mut contents);
    if contents.is_empty() {
        return Err(ProviderError::InvalidConfig(
            "Gemini request has no contents".to_string(),
        ));
    }
    let mut body = json!({"contents": contents});
    let system = system_text(request);
    if !system.is_empty() {
        body["systemInstruction"] = json!({"parts": [{"text": system}]});
    }
    if !request.tools.is_empty() {
        body["tools"] = json!([{
            "functionDeclarations": request.tools.iter().map(|tool| json!({
                "name": tool.function.name,
                "description": tool.function.description,
                "parameters": tool.function.parameters,
            })).collect::<Vec<_>>(),
        }]);
    }
    let mut generation = json!({
        "maxOutputTokens": request.max_tokens.unwrap_or(8192),
    });
    if let Some(temperature) = request.temperature {
        generation["temperature"] = json!(temperature);
    }
    if let Some(effort) = &request.reasoning_effort {
        generation["thinkingConfig"] = json!({"thinkingBudget": effort_budget(effort)});
    }
    body["generationConfig"] = generation;
    Ok(body)
}

fn gemini_response(parsed: &Value, requested_model: &str) -> Result<ChatResponse, ProviderError> {
    let candidate = parsed["candidates"]
        .as_array()
        .and_then(|candidates| candidates.first())
        .ok_or_else(|| {
            ProviderError::InvalidResponse("Gemini returned no candidates".to_string())
        })?;
    let parts = candidate["content"]["parts"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut text = String::new();
    let mut thought = String::new();
    let mut calls = Vec::new();
    let mut message_signature: Option<String> = None;
    for (index, part) in parts.into_iter().enumerate() {
        let signature = part
            .get("thoughtSignature")
            .or_else(|| part.get("thought_signature"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if part["thought"].as_bool().unwrap_or(false) {
            thought.push_str(part["text"].as_str().unwrap_or_default());
        } else if let Some(value) = part["text"].as_str() {
            text.push_str(value);
            if signature.is_some() && message_signature.is_none() {
                message_signature.clone_from(&signature);
            }
        }
        if let Some(call) = part.get("functionCall") {
            let name = call["name"].as_str().ok_or_else(|| {
                ProviderError::InvalidResponse("Gemini functionCall omitted name".to_string())
            })?;
            let id = call["id"]
                .as_str()
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("gemini_call_{index}"));
            let call_signature = signature.or_else(|| {
                call.get("thoughtSignature")
                    .or_else(|| call.get("thought_signature"))
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
            });
            let mut tool_call = ToolCall::function(
                id,
                name,
                serde_json::to_string(&call["args"]).unwrap_or_else(|_| "{}".to_string()),
            );
            tool_call.thought_signature = call_signature;
            calls.push(tool_call);
        }
    }
    if text.is_empty() && calls.is_empty() {
        return Err(ProviderError::InvalidResponse(
            "Gemini response contained no text or tool call".to_string(),
        ));
    }
    let mut message = ChatMessage::text(ChatRole::Assistant, &text);
    if text.is_empty() {
        message.content = None;
    }
    message.reasoning_content = (!thought.is_empty()).then_some(thought);
    message.tool_calls = calls;
    message.thought_signature = message_signature;
    let usage = parsed["usageMetadata"].as_object().map(|usage| {
        let prompt = usage
            .get("promptTokenCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let completion = usage
            .get("candidatesTokenCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        Usage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: usage
                .get("totalTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(prompt + completion),
            cached_prompt_tokens: usage
                .get("cachedContentTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            reasoning_tokens: usage
                .get("thoughtsTokenCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        }
    });
    Ok(ChatResponse {
        id: parsed["responseId"].as_str().map(str::to_string),
        model: parsed["modelVersion"]
            .as_str()
            .filter(|model| !model.is_empty())
            .unwrap_or(requested_model)
            .to_string(),
        choices: vec![ChatChoice {
            index: 0,
            message: Some(message),
            finish_reason: candidate["finishReason"].as_str().map(str::to_string),
        }],
        usage,
        created: None,
    })
}

fn responses_body(request: &ChatRequest) -> Result<Value, ProviderError> {
    let mut input = Vec::new();
    for message in &request.messages {
        match message.role {
            ChatRole::System => {}
            ChatRole::User => {
                let mut parts = vec![json!({
                    "type": "input_text",
                    "text": message.content.clone().unwrap_or_default(),
                })];
                for image in &message.images {
                    parts.push(json!({
                        "type": "input_image",
                        "image_url": image.data_url(),
                    }));
                }
                input.push(json!({"role": "user", "content": parts}));
            }
            ChatRole::Assistant => {
                if let Some(text) = &message.content
                    && !text.is_empty()
                {
                    input.push(json!({
                        "role": "assistant",
                        "content": [{"type": "output_text", "text": text}],
                    }));
                }
                for call in &message.tool_calls {
                    input.push(json!({
                        "type": "function_call",
                        "call_id": call.id,
                        "name": call.function.name,
                        "arguments": call.function.arguments,
                    }));
                }
            }
            ChatRole::Tool => input.push(json!({
                "type": "function_call_output",
                "call_id": message.tool_call_id.clone().unwrap_or_default(),
                "output": message.content.clone().unwrap_or_default(),
            })),
        }
    }
    if input.is_empty() {
        return Err(ProviderError::InvalidConfig(
            "Responses request has no input items".to_string(),
        ));
    }
    let mut body = json!({
        "model": request.model,
        "input": input,
        "store": false,
    });
    let system = system_text(request);
    if !system.is_empty() {
        body["instructions"] = json!(system);
    }
    if !request.tools.is_empty() {
        body["tools"] = json!(
            request
                .tools
                .iter()
                .map(|tool| json!({
                    "type": "function",
                    "name": tool.function.name,
                    "description": tool.function.description,
                    "parameters": tool.function.parameters,
                }))
                .collect::<Vec<_>>()
        );
    }
    if request.max_tokens.is_some() {
        body["max_output_tokens"] = json!(request.max_tokens);
    }
    if request.temperature.is_some() {
        body["temperature"] = json!(request.temperature);
    }
    if let Some(effort) = &request.reasoning_effort {
        body["reasoning"] = json!({"effort": effort});
    }
    Ok(body)
}

fn responses_response(
    parsed: &Value,
    requested_model: &str,
) -> Result<ChatResponse, ProviderError> {
    if !parsed["error"].is_null() {
        return Err(ProviderError::InvalidResponse(
            "Responses API returned an error object".to_string(),
        ));
    }
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut calls = Vec::new();
    for item in parsed["output"].as_array().cloned().unwrap_or_default() {
        match item["type"].as_str().unwrap_or_default() {
            "reasoning" => {
                for summary in item["summary"].as_array().cloned().unwrap_or_default() {
                    reasoning.push_str(summary["text"].as_str().unwrap_or_default());
                }
            }
            "message" => {
                for part in item["content"].as_array().cloned().unwrap_or_default() {
                    if part["type"] == json!("output_text") {
                        text.push_str(part["text"].as_str().unwrap_or_default());
                    }
                }
            }
            "function_call" => {
                let id = item["call_id"].as_str().ok_or_else(|| {
                    ProviderError::InvalidResponse(
                        "Responses function_call omitted call_id".to_string(),
                    )
                })?;
                let name = item["name"].as_str().ok_or_else(|| {
                    ProviderError::InvalidResponse(
                        "Responses function_call omitted name".to_string(),
                    )
                })?;
                calls.push(ToolCall::function(
                    id,
                    name,
                    item["arguments"].as_str().unwrap_or("{}"),
                ));
            }
            _ => {}
        }
    }
    if text.is_empty() && calls.is_empty() {
        return Err(ProviderError::InvalidResponse(
            "Responses API returned no text or function call".to_string(),
        ));
    }
    let mut message = ChatMessage::text(ChatRole::Assistant, &text);
    if text.is_empty() {
        message.content = None;
    }
    message.reasoning_content = (!reasoning.is_empty()).then_some(reasoning);
    message.tool_calls = calls;
    let usage = parsed["usage"].as_object().map(|usage| Usage {
        prompt_tokens: usage
            .get("input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        completion_tokens: usage
            .get("output_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        total_tokens: usage
            .get("total_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cached_prompt_tokens: usage
            .get("input_tokens_details")
            .and_then(|details| details.get("cached_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        reasoning_tokens: usage
            .get("output_tokens_details")
            .and_then(|details| details.get("reasoning_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
    });
    Ok(ChatResponse {
        id: parsed["id"].as_str().map(str::to_string),
        model: parsed["model"]
            .as_str()
            .filter(|model| !model.is_empty())
            .unwrap_or(requested_model)
            .to_string(),
        choices: vec![ChatChoice {
            index: 0,
            message: Some(message),
            finish_reason: parsed["status"].as_str().map(str::to_string),
        }],
        usage,
        created: None,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use futures::executor::block_on;

    use super::*;
    use crate::transport::HttpResponse;

    #[derive(Debug, Default)]
    struct MockTransport {
        seen: Mutex<Vec<HttpRequest>>,
        responses: Mutex<Vec<HttpResponse>>,
    }

    impl MockTransport {
        fn with_response(response: HttpResponse) -> Arc<Self> {
            Self::with_responses(vec![response])
        }

        fn with_responses(responses: Vec<HttpResponse>) -> Arc<Self> {
            let transport = Arc::new(Self::default());
            *transport.responses.lock().expect("response lock") = responses;
            transport
        }
    }

    #[async_trait]
    impl HttpTransport for Arc<MockTransport> {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, ProviderError> {
            self.seen.lock().expect("seen lock").push(request);
            let mut responses = self.responses.lock().expect("response lock");
            if responses.len() > 1 {
                Ok(responses.remove(0))
            } else {
                Ok(responses.first().cloned().expect("mock response"))
            }
        }
    }

    fn policy() -> ModelPolicy {
        ModelPolicy::custom(
            ProviderId::Custom("demo".to_string()),
            ["demo-model".to_string()],
            [],
        )
        .expect("policy")
    }

    fn driver(wire: WireKind, transport: Arc<MockTransport>) -> DialectDriver<Arc<MockTransport>> {
        DialectDriver::new(
            ProviderId::Custom("demo".to_string()),
            "https://example.com/v1",
            ApiKey::new(&ProviderId::Custom("demo".to_string()), "secret").expect("key"),
            policy(),
            wire,
            transport,
        )
        .expect("driver")
    }

    #[test]
    fn anthropic_body_and_response_round_trip_tool_calls() {
        let transport = MockTransport::with_response(HttpResponse::new(
            200,
            std::collections::BTreeMap::new(),
            br#"{"id":"msg_1","model":"demo-model","content":[{"type":"text","text":"checking"},{"type":"tool_use","id":"tu_1","name":"read_file","input":{"path":"a.rs"}}],"stop_reason":"tool_use","usage":{"input_tokens":12,"output_tokens":4}}"#.to_vec(),
        ));
        let driver = driver(WireKind::AnthropicMessages, transport.clone());
        let mut request = ChatRequest::new("demo-model", "read a.rs");
        request
            .messages
            .insert(0, ChatMessage::text(ChatRole::System, "be precise"));
        let response = block_on(driver.chat(&request)).expect("response");
        let message = response.assistant_message().expect("message");
        assert_eq!(message.content.as_deref(), Some("checking"));
        assert_eq!(message.tool_calls[0].function.name, "read_file");
        assert_eq!(response.usage.expect("usage").total_tokens, 16);
        let seen = transport.seen.lock().expect("seen");
        assert_eq!(seen[0].header_value("x-api-key"), Some("secret"));
        let body: Value = serde_json::from_slice(&seen[0].body).expect("body");
        assert_eq!(body["system"], json!("be precise"));
        assert_eq!(body["messages"][0]["role"], json!("user"));
    }

    #[test]
    fn gemini_body_and_response_round_trip_function_calls() {
        let transport = MockTransport::with_response(HttpResponse::new(
            200,
            std::collections::BTreeMap::new(),
            br#"{"responseId":"r1","modelVersion":"demo-model","candidates":[{"content":{"parts":[{"text":"look"},{"functionCall":{"name":"glob_files","args":{"pattern":"*.rs"}}}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":7,"candidatesTokenCount":3,"totalTokenCount":10}}"#.to_vec(),
        ));
        let driver = driver(WireKind::GeminiNative, transport.clone());
        let request = ChatRequest::new("demo-model", "find files");
        let response = block_on(driver.chat(&request)).expect("response");
        let message = response.assistant_message().expect("message");
        assert_eq!(message.content.as_deref(), Some("look"));
        assert_eq!(message.tool_calls[0].function.name, "glob_files");
        let seen = transport.seen.lock().expect("seen");
        assert!(seen[0].url.ends_with("/models/demo-model:generateContent"));
        assert_eq!(seen[0].header_value("x-goog-api-key"), Some("secret"));
        let body: Value = serde_json::from_slice(&seen[0].body).expect("body");
        assert_eq!(body["contents"][0]["role"], json!("user"));
    }

    #[test]
    fn responses_body_and_response_round_trip_tool_calls() {
        let transport = MockTransport::with_response(HttpResponse::new(
            200,
            std::collections::BTreeMap::new(),
            br#"{"id":"resp_1","model":"demo-model","status":"completed","output":[{"type":"reasoning","summary":[{"text":"plan"}]},{"type":"message","content":[{"type":"output_text","text":"working"}]},{"type":"function_call","call_id":"call_1","name":"read_file","arguments":"{\"path\":\"b.rs\"}"}],"usage":{"input_tokens":9,"output_tokens":2,"total_tokens":11}}"#.to_vec(),
        ));
        let driver = driver(WireKind::OpenAiResponses, transport.clone());
        let request = ChatRequest::new("demo-model", "read b.rs");
        let response = block_on(driver.chat(&request)).expect("response");
        let message = response.assistant_message().expect("message");
        assert_eq!(message.reasoning_content.as_deref(), Some("plan"));
        assert_eq!(message.tool_calls[0].id, "call_1");
        let seen = transport.seen.lock().expect("seen");
        assert_eq!(seen[0].header_value("authorization"), Some("Bearer secret"));
        let body: Value = serde_json::from_slice(&seen[0].body).expect("body");
        assert_eq!(body["input"][0]["content"][0]["type"], json!("input_text"));
    }

    #[test]
    fn anthropic_body_serializes_user_images_as_base64_source_blocks() {
        use crate::wire::ImageAttachment;
        let user = ChatMessage::text(ChatRole::User, "describe the chart").with_images(vec![
            ImageAttachment::new("chart.png", "image/png", "aW1hZ2U="),
        ]);
        let image_only = ChatMessage::text(ChatRole::User, "")
            .with_images(vec![ImageAttachment::new("frame.gif", "image/gif", "Z2lm")]);
        let request = ChatRequest::new("demo-model", "").with_messages(vec![user, image_only]);
        let body = anthropic_body(&request).expect("anthropic body");
        let messages = body["messages"].as_array().expect("messages");
        // Consecutive user messages merge into one Anthropic turn, so all
        // text and image blocks land in a single content array.
        assert_eq!(messages.len(), 1);
        let blocks = messages[0]["content"].as_array().expect("content blocks");
        assert_eq!(
            blocks[0],
            json!({"type": "text", "text": "describe the chart"})
        );
        assert_eq!(
            blocks[1],
            json!({
                "type": "image",
                "source": {"type": "base64", "media_type": "image/png", "data": "aW1hZ2U="},
            })
        );
        // The image-only user turn still contributes its block even with no text.
        assert_eq!(
            blocks[2],
            json!({
                "type": "image",
                "source": {"type": "base64", "media_type": "image/gif", "data": "Z2lm"},
            })
        );
    }

    #[test]
    fn gemini_body_serializes_user_images_as_inline_data_parts() {
        use crate::wire::ImageAttachment;
        let user = ChatMessage::text(ChatRole::User, "read the diagram").with_images(vec![
            ImageAttachment::new("diagram.webp", "image/webp", "d2Vi"),
        ]);
        let request = ChatRequest::new("demo-model", "").with_messages(vec![user]);
        let body = gemini_body(&request).expect("gemini body");
        let parts = body["contents"][0]["parts"].as_array().expect("parts");
        assert_eq!(parts[0], json!({"text": "read the diagram"}));
        assert_eq!(
            parts[1],
            json!({"inlineData": {"mimeType": "image/webp", "data": "d2Vi"}})
        );
    }

    #[test]
    fn responses_body_serializes_user_images_as_input_image_parts() {
        use crate::wire::ImageAttachment;
        let user = ChatMessage::text(ChatRole::User, "inspect the photo").with_images(vec![
            ImageAttachment::new("photo.jpeg", "image/jpeg", "anBlZw=="),
        ]);
        let request = ChatRequest::new("demo-model", "").with_messages(vec![user]);
        let body = responses_body(&request).expect("responses body");
        let parts = body["input"][0]["content"]
            .as_array()
            .expect("content parts");
        assert_eq!(
            parts[0],
            json!({"type": "input_text", "text": "inspect the photo"})
        );
        assert_eq!(
            parts[1],
            json!({
                "type": "input_image",
                "image_url": "data:image/jpeg;base64,anBlZw==",
            })
        );
    }

    #[test]
    fn openai_chat_is_rejected_by_the_dialect_driver() {
        let transport = Arc::new(MockTransport::default());
        assert!(
            DialectDriver::new(
                ProviderId::Custom("demo".to_string()),
                "https://example.com/v1",
                ApiKey::new(&ProviderId::Custom("demo".to_string()), "secret").expect("key"),
                policy(),
                WireKind::OpenAiChat,
                transport,
            )
            .is_err()
        );
    }

    #[test]
    fn gemini_round_trips_function_response_thought_signature_and_cached_tokens() {
        let transport = MockTransport::with_response(HttpResponse::new(
            200,
            std::collections::BTreeMap::new(),
            br#"{"responseId":"r2","modelVersion":"demo-model","candidates":[{"content":{"parts":[{"text":"done"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":2,"totalTokenCount":13,"cachedContentTokenCount":5,"thoughtsTokenCount":3}}"#.to_vec(),
        ));
        let driver = driver(WireKind::GeminiNative, transport.clone());
        let first_response = ChatResponse {
            id: Some("r1".to_string()),
            model: "demo-model".to_string(),
            choices: vec![ChatChoice {
                index: 0,
                message: Some(
                    ChatMessage::text(ChatRole::Assistant, "").with_tool_calls(vec![
                        ToolCall::function("gemini_call_0", "glob_files", r#"{"pattern":"*.rs"}"#)
                            .with_thought_signature("sig-1"),
                    ]),
                ),
                finish_reason: Some("STOP".to_string()),
            }],
            usage: None,
            created: None,
        };
        let mut message = first_response.assistant_message().expect("assistant");
        message.content = None;
        let request = ChatRequest::new("demo-model", "find files").with_messages(vec![
            ChatMessage::text(ChatRole::User, "find files"),
            message,
            ChatMessage::tool_result("gemini_call_0", r#"{"matches":["a.rs"]}"#)
                .with_name("glob_files"),
        ]);
        let response = block_on(driver.chat(&request)).expect("response");
        let seen = transport.seen.lock().expect("seen");
        let body: Value = serde_json::from_slice(&seen[0].body).expect("body");
        let model_part = &body["contents"][1]["parts"][0];
        assert_eq!(model_part["functionCall"]["name"], json!("glob_files"));
        assert_eq!(model_part["thoughtSignature"], json!("sig-1"));
        let tool_part = &body["contents"][2]["parts"][0];
        assert_eq!(tool_part["functionResponse"]["name"], json!("glob_files"));
        assert_eq!(
            tool_part["functionResponse"]["response"]["matches"][0],
            json!("a.rs")
        );
        assert_eq!(tool_part["functionResponse"]["id"], json!("gemini_call_0"));
        assert_eq!(
            response
                .assistant_message()
                .expect("msg")
                .content
                .as_deref(),
            Some("done")
        );
        let usage = response.usage.expect("usage");
        assert_eq!(usage.cached_prompt_tokens, 5);
        assert_eq!(usage.reasoning_tokens, 3);
    }

    #[test]
    fn gemini_response_preserves_thought_signature_on_function_calls() {
        let transport = MockTransport::with_response(HttpResponse::new(
            200,
            std::collections::BTreeMap::new(),
            br#"{"candidates":[{"content":{"parts":[{"functionCall":{"id":"call_abc","name":"read_file","args":{"path":"a.rs"}},"thoughtSignature":"sig-xyz"}]},"finishReason":"STOP"}]}"#.to_vec(),
        ));
        let driver = driver(WireKind::GeminiNative, transport);
        let request = ChatRequest::new("demo-model", "read");
        let response = block_on(driver.chat(&request)).expect("response");
        let message = response.assistant_message().expect("message");
        assert_eq!(message.tool_calls[0].id, "call_abc");
        assert_eq!(
            message.tool_calls[0].thought_signature.as_deref(),
            Some("sig-xyz")
        );
        let body = gemini_body(
            &ChatRequest::new("demo-model", "x")
                .with_messages(vec![ChatMessage::text(ChatRole::User, "x"), message]),
        )
        .expect("body");
        assert_eq!(
            body["contents"][1]["parts"][0]["thoughtSignature"],
            json!("sig-xyz")
        );
    }

    #[test]
    fn vertex_exchanges_adc_token_caches_it_and_calls_regional_endpoint() {
        use crate::vertex::{AdcCredential, VertexAuth};
        let transport = MockTransport::with_responses(vec![
            HttpResponse::new(
                200,
                std::collections::BTreeMap::new(),
                br#"{"access_token":"ya29.mock","expires_in":3600,"token_type":"Bearer"}"#.to_vec(),
            ),
            HttpResponse::new(
                200,
                std::collections::BTreeMap::new(),
                br#"{"responseId":"v1","modelVersion":"gemini-4-neon","candidates":[{"content":{"parts":[{"text":"hello from vertex"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":4,"candidatesTokenCount":3,"totalTokenCount":7}}"#.to_vec(),
            ),
            HttpResponse::new(
                200,
                std::collections::BTreeMap::new(),
                br#"{"responseId":"v2","modelVersion":"gemini-4-neon","candidates":[{"content":{"parts":[{"text":"second"}]},"finishReason":"STOP"}]}"#.to_vec(),
            ),
        ]);
        let credential = AdcCredential::AuthorizedUser {
            client_id: "cid".to_string(),
            client_secret: "csecret".to_string(),
            refresh_token: "refresh-token".to_string(),
            token_uri: "https://oauth2.googleapis.com/token".to_string(),
        };
        let auth = VertexAuth::with_credential(
            credential,
            Some("demo-project".to_string()),
            "europe-west4",
        );
        let provider = ProviderId::Custom("google-vertex".to_string());
        let policy = ModelPolicy::custom(provider.clone(), ["gemini-4-neon".to_string()], [])
            .expect("policy");
        let driver = DialectDriver::vertex_with_auth(
            provider,
            "demo-project",
            "europe-west4",
            auth,
            policy,
            transport.clone(),
        )
        .expect("driver");
        let request = ChatRequest::new("gemini-4-neon", "hi");
        let response = block_on(driver.chat(&request)).expect("response");
        assert_eq!(
            response
                .assistant_message()
                .expect("msg")
                .content
                .as_deref(),
            Some("hello from vertex")
        );
        let second = block_on(driver.chat(&request)).expect("second");
        assert_eq!(
            second.assistant_message().expect("msg").content.as_deref(),
            Some("second")
        );
        let seen = transport.seen.lock().expect("seen");
        assert_eq!(seen.len(), 3, "token exchange must be cached across calls");
        assert_eq!(seen[0].url, "https://oauth2.googleapis.com/token");
        assert_eq!(
            seen[0].header_value("content-type"),
            Some("application/x-www-form-urlencoded")
        );
        let form = String::from_utf8_lossy(&seen[0].body);
        assert!(form.contains("grant_type=refresh_token"));
        assert!(form.contains("refresh_token=refresh-token"));
        assert_eq!(
            seen[1].url,
            "https://europe-west4-aiplatform.googleapis.com/v1/projects/demo-project/locations/europe-west4/publishers/google/models/gemini-4-neon:generateContent"
        );
        assert_eq!(
            seen[1].header_value("authorization"),
            Some("Bearer ya29.mock")
        );
    }
}
