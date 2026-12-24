// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! OpenAI-compatible chat-completions wire types.
//!
//! These structs deliberately keep unknown fields out of the public API. The
//! adapters add provider-specific fields (`reasoning_content`, SSE frames) in
//! later tasks without changing the daemon-facing contract.

use serde::{Deserialize, Serialize, ser::SerializeStruct};

/// Maximum encoded request body accepted by the driver (8 MiB).
pub const MAX_REQUEST_BYTES: usize = 8 * 1024 * 1024;

/// Role of a chat message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    /// System instructions.
    System,
    /// End-user text.
    User,
    /// Model answer.
    Assistant,
    /// Tool result.
    Tool,
}

/// One base64-encoded image attached to a user message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageAttachment {
    /// Display name (file name) of the attachment.
    pub name: String,
    /// MIME type, e.g. `image/png`.
    pub mime_type: String,
    /// Base64-encoded image bytes, without a data-URL prefix.
    pub data_base64: String,
}

impl ImageAttachment {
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

    /// RFC 2397 data URL used by the OpenAI chat and Responses wire formats.
    #[must_use]
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.mime_type, self.data_base64)
    }
}

/// One chat message.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChatMessage {
    /// Message role.
    pub role: ChatRole,
    /// Text content. Tool-call-only assistant messages may omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// DeepSeek-compatible reasoning text. Must be preserved on later turns.
    /// Some compatible gateways (Vultr) name the JSON field `reasoning`.
    #[serde(default, alias = "reasoning", skip_serializing_if = "Option::is_none")]
    pub reasoning_content: Option<String>,
    /// Tool calls emitted by the assistant.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// Correlates a tool result with its request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Optional participant name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Base64 image attachments. Only user messages carry images; when
    /// present, `content` serializes as an OpenAI content-part array.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageAttachment>,
    /// Gemini thought signature attached to a model text part. Preserved
    /// across turns so strict Gemini 3/4 reasoning models accept replay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
}

impl ChatMessage {
    /// Build a plain text message.
    #[must_use]
    pub fn text(role: ChatRole, content: impl Into<String>) -> Self {
        Self {
            role,
            content: Some(content.into()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: None,
            name: None,
            images: Vec::new(),
            thought_signature: None,
        }
    }

    /// Build a tool result message.
    #[must_use]
    pub fn tool_result(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Tool,
            content: Some(content.into()),
            reasoning_content: None,
            tool_calls: Vec::new(),
            tool_call_id: Some(call_id.into()),
            name: None,
            images: Vec::new(),
            thought_signature: None,
        }
    }

    /// Attach the upstream tool/function name to a tool result.
    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Attach a Gemini thought signature to this message.
    #[must_use]
    pub fn with_thought_signature(mut self, signature: impl Into<String>) -> Self {
        self.thought_signature = Some(signature.into());
        self
    }

    /// Attach reasoning text without changing the role.
    #[must_use]
    pub fn with_reasoning(mut self, reasoning: impl Into<String>) -> Self {
        self.reasoning_content = Some(reasoning.into());
        self
    }

    /// Attach tool calls without changing the role.
    #[must_use]
    pub fn with_tool_calls(mut self, tool_calls: Vec<ToolCall>) -> Self {
        self.tool_calls = tool_calls;
        self
    }

    /// Attach image attachments without changing the role.
    #[must_use]
    pub fn with_images(mut self, images: Vec<ImageAttachment>) -> Self {
        self.images = images;
        self
    }

    /// OpenAI content-part array for a message with images: text first, then
    /// one `image_url` part per attachment.
    fn content_parts(&self) -> Vec<serde_json::Value> {
        let mut parts = Vec::new();
        if let Some(text) = &self.content
            && !text.is_empty()
        {
            parts.push(serde_json::json!({"type": "text", "text": text}));
        }
        for image in &self.images {
            parts.push(serde_json::json!({
                "type": "image_url",
                "image_url": {"url": image.data_url()},
            }));
        }
        parts
    }
}

impl Serialize for ChatMessage {
    /// Keeps the historical plain-string `content` wire format whenever the
    /// message has no images, and switches to the OpenAI content-part array
    /// only for multimodal messages.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let has_images = !self.images.is_empty();
        let mut field_count = 1; // role is always present
        if self.content.is_some() || has_images {
            field_count += 1;
        }
        if self.reasoning_content.is_some() {
            field_count += 1;
        }
        if !self.tool_calls.is_empty() {
            field_count += 1;
        }
        if self.tool_call_id.is_some() {
            field_count += 1;
        }
        if self.name.is_some() {
            field_count += 1;
        }
        let mut state = serializer.serialize_struct("ChatMessage", field_count)?;
        state.serialize_field("role", &self.role)?;
        if has_images {
            state.serialize_field("content", &self.content_parts())?;
        } else if let Some(content) = &self.content {
            state.serialize_field("content", content)?;
        }
        if let Some(reasoning) = &self.reasoning_content {
            state.serialize_field("reasoning_content", reasoning)?;
        }
        if !self.tool_calls.is_empty() {
            state.serialize_field("tool_calls", &self.tool_calls)?;
        }
        if let Some(call_id) = &self.tool_call_id {
            state.serialize_field("tool_call_id", call_id)?;
        }
        if let Some(name) = &self.name {
            state.serialize_field("name", name)?;
        }
        state.end()
    }
}

/// A function call emitted by the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Provider-assigned call identifier.
    pub id: String,
    /// Always `function` for chat completions.
    #[serde(rename = "type", default = "function_type")]
    pub kind: String,
    /// Called function.
    pub function: FunctionCall,
    /// Gemini thought signature returned alongside this function-call part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,
}

/// Function name and JSON-encoded arguments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionCall {
    /// Registered function name.
    pub name: String,
    /// JSON-encoded arguments string, exactly as returned by the provider.
    pub arguments: String,
}

fn function_type() -> String {
    "function".to_string()
}

impl ToolCall {
    /// Build a function tool call.
    #[must_use]
    pub fn function(
        id: impl Into<String>,
        name: impl Into<String>,
        arguments: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            kind: function_type(),
            function: FunctionCall {
                name: name.into(),
                arguments: arguments.into(),
            },
            thought_signature: None,
        }
    }

    /// Attach a Gemini thought signature to this tool call.
    #[must_use]
    pub fn with_thought_signature(mut self, signature: impl Into<String>) -> Self {
        self.thought_signature = Some(signature.into());
        self
    }

    /// Parse the arguments string as JSON.
    ///
    /// # Errors
    ///
    /// Returns the provider's JSON error when the arguments are malformed.
    pub fn arguments_json(&self) -> Result<serde_json::Value, serde_json::Error> {
        serde_json::from_str(&self.function.arguments)
    }
}

/// One tool exposed to the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolDefinition {
    /// Always `function`.
    #[serde(rename = "type", default = "function_type")]
    pub kind: String,
    /// Function schema.
    pub function: FunctionDefinition,
}

/// Name, description, and JSON schema of a function.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionDefinition {
    /// Registered name.
    pub name: String,
    /// Human-readable description used for tool selection.
    pub description: String,
    /// JSON Schema object for the arguments.
    pub parameters: serde_json::Value,
}

impl ToolDefinition {
    /// Build a function tool definition.
    #[must_use]
    pub fn function(
        name: impl Into<String>,
        description: impl Into<String>,
        parameters: serde_json::Value,
    ) -> Self {
        Self {
            kind: function_type(),
            function: FunctionDefinition {
                name: name.into(),
                description: description.into(),
                parameters,
            },
        }
    }
}

/// A chat-completions request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatRequest {
    /// Requested model; checked against the strict allowlist before sending.
    pub model: String,
    /// Conversation so far.
    pub messages: Vec<ChatMessage>,
    /// Tools available to the model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolDefinition>,
    /// `auto`, `none`, or a specific tool choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<String>,
    /// Sampling temperature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Maximum generated tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// Provider-specific reasoning effort hint (`low`..`ultra`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// Streaming flag. Only the SSE-merging path may send `true`; plain
    /// chat completions always send `false`.
    #[serde(default)]
    pub stream: bool,
}

impl ChatRequest {
    /// Build a non-streaming request with one user message.
    #[must_use]
    pub fn new(model: impl Into<String>, user_text: impl Into<String>) -> Self {
        Self {
            model: model.into(),
            messages: vec![ChatMessage::text(ChatRole::User, user_text)],
            tools: Vec::new(),
            tool_choice: None,
            temperature: None,
            max_tokens: None,
            reasoning_effort: None,
            stream: false,
        }
    }

    /// Replace the message list.
    #[must_use]
    pub fn with_messages(mut self, messages: Vec<ChatMessage>) -> Self {
        self.messages = messages;
        self
    }

    /// Add a system instruction at the front.
    #[must_use]
    pub fn with_system(mut self, text: impl Into<String>) -> Self {
        self.messages
            .insert(0, ChatMessage::text(ChatRole::System, text));
        self
    }

    /// Attach tools.
    #[must_use]
    pub fn with_tools(mut self, tools: Vec<ToolDefinition>) -> Self {
        self.tools = tools;
        self
    }

    /// Set the tool-choice policy.
    #[must_use]
    pub fn with_tool_choice(mut self, choice: impl Into<String>) -> Self {
        self.tool_choice = Some(choice.into());
        self
    }

    /// Set the maximum output size.
    #[must_use]
    pub fn with_max_tokens(mut self, max_tokens: u32) -> Self {
        self.max_tokens = Some(max_tokens);
        self
    }

    /// Serialize and enforce the request size cap.
    ///
    /// # Errors
    ///
    /// Returns [`crate::ProviderError::InvalidConfig`] when the encoded body
    /// exceeds [`MAX_REQUEST_BYTES`].
    pub fn to_body(&self) -> Result<Vec<u8>, crate::ProviderError> {
        let body = serde_json::to_vec(self)
            .map_err(|error| crate::ProviderError::InvalidConfig(error.to_string()))?;
        if body.len() > MAX_REQUEST_BYTES {
            return Err(crate::ProviderError::InvalidConfig(format!(
                "request body is {} bytes, limit is {MAX_REQUEST_BYTES}",
                body.len()
            )));
        }
        Ok(body)
    }
}

/// Token usage reported by the provider.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Prompt tokens.
    #[serde(default)]
    pub prompt_tokens: u64,
    /// Completion tokens.
    #[serde(default)]
    pub completion_tokens: u64,
    /// Total tokens.
    #[serde(default)]
    pub total_tokens: u64,
    /// Prompt tokens served from provider cache (Gemini
    /// `cachedContentTokenCount`, Anthropic `cache_read_input_tokens`).
    #[serde(default)]
    pub cached_prompt_tokens: u64,
    /// Reasoning/thinking tokens when reported separately.
    #[serde(default)]
    pub reasoning_tokens: u64,
}

/// One completion choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatChoice {
    /// Choice index.
    #[serde(default)]
    pub index: u32,
    /// Final message (non-streaming). Streaming deltas use the dedicated
    /// [`crate::sse`] fragment types instead of a partial `ChatMessage`.
    #[serde(default)]
    pub message: Option<ChatMessage>,
    /// Provider stop reason.
    #[serde(default)]
    pub finish_reason: Option<String>,
}

/// A chat-completions response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatResponse {
    /// Provider request identifier.
    #[serde(default)]
    pub id: Option<String>,
    /// Model that actually answered. The gateway must echo the requested model.
    pub model: String,
    /// Completion choices.
    #[serde(default)]
    pub choices: Vec<ChatChoice>,
    /// Token accounting.
    #[serde(default)]
    pub usage: Option<Usage>,
    /// Creation timestamp supplied by some providers.
    #[serde(default)]
    pub created: Option<i64>,
}

impl ChatResponse {
    /// Return the first assistant message.
    ///
    /// # Errors
    ///
    /// Returns [`crate::ProviderError::InvalidResponse`] when the provider
    /// returned no message.
    pub fn first_message(&self) -> Result<&ChatMessage, crate::ProviderError> {
        self.choices
            .iter()
            .find_map(|choice| choice.message.as_ref())
            .ok_or_else(|| {
                crate::ProviderError::InvalidResponse(
                    "response contained no assistant message".to_string(),
                )
            })
    }

    /// Clone the first assistant message for the next multi-turn request. The
    /// reasoning field and upstream tool-call IDs are preserved verbatim.
    ///
    /// # Errors
    ///
    /// Returns [`crate::ProviderError::InvalidResponse`] when no message exists.
    pub fn assistant_message(&self) -> Result<ChatMessage, crate::ProviderError> {
        self.choices
            .iter()
            .filter_map(|choice| choice.message.as_ref())
            .find(|message| message.role == ChatRole::Assistant)
            .cloned()
            .ok_or_else(|| {
                crate::ProviderError::InvalidResponse(
                    "response contained no assistant-role message".to_string(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_serializes_as_openai_chat_completions() {
        let request = ChatRequest::new("deepseek-v4.1-flash-1214:free", "hello")
            .with_system("be brief")
            .with_tools(vec![ToolDefinition::function(
                "read_file",
                "Read a file",
                serde_json::json!({"type": "object", "properties": {"path": {"type": "string"}}}),
            )])
            .with_tool_choice("auto")
            .with_max_tokens(256);
        let json = serde_json::to_value(&request).expect("serialize request");
        assert_eq!(json["model"], "deepseek-v4.1-flash-1214:free");
        assert_eq!(json["stream"], false);
        assert_eq!(json["messages"][0]["role"], "system");
        assert_eq!(json["messages"][1]["role"], "user");
        assert_eq!(json["tools"][0]["type"], "function");
        assert_eq!(json["tools"][0]["function"]["name"], "read_file");
        assert_eq!(json["tool_choice"], "auto");
        assert_eq!(json["max_tokens"], 256);
        assert!(json.get("temperature").is_none());
    }

    #[test]
    fn response_parses_message_usage_and_tool_calls() {
        let raw = serde_json::json!({
            "id": "chatcmpl-1",
            "model": "deepseek-v4.1-flash-1214:free",
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "reasoning_content": "thinking",
                    "tool_calls": [{
                        "id": "call_1",
                        "type": "function",
                        "function": {"name": "read_file", "arguments": "{\"path\":\"README.md\"}"}
                    }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": {"prompt_tokens": 10, "completion_tokens": 4, "total_tokens": 14}
        });
        let response: ChatResponse = serde_json::from_value(raw).expect("parse response");
        let message = response.first_message().expect("message");
        assert_eq!(message.role, ChatRole::Assistant);
        assert_eq!(message.content, None);
        assert_eq!(message.reasoning_content.as_deref(), Some("thinking"));
        let call = &message.tool_calls[0];
        assert_eq!(call.kind, "function");
        assert_eq!(
            call.arguments_json().expect("arguments"),
            serde_json::json!({"path": "README.md"})
        );
        assert_eq!(response.usage.expect("usage").total_tokens, 14);
    }

    #[test]
    fn reasoning_content_round_trips_on_assistant_messages() {
        let message = ChatMessage::text(ChatRole::Assistant, "answer")
            .with_reasoning("preserve me")
            .with_tool_calls(vec![ToolCall::function("call_1", "search", "{}")]);
        let json = serde_json::to_value(&message).expect("serialize message");
        assert_eq!(json["reasoning_content"], "preserve me");
        assert_eq!(json["tool_calls"][0]["function"]["name"], "search");
        let decoded: ChatMessage = serde_json::from_value(json).expect("deserialize message");
        assert_eq!(decoded, message);
    }

    #[test]
    fn tool_result_message_carries_the_call_id() {
        let message = ChatMessage::tool_result("call_1", "file contents");
        let json = serde_json::to_value(&message).expect("serialize");
        assert_eq!(json["role"], "tool");
        assert_eq!(json["tool_call_id"], "call_1");
    }

    #[test]
    fn text_only_messages_keep_the_plain_string_content_wire_format() {
        let message = ChatMessage::text(ChatRole::User, "hello");
        let json = serde_json::to_value(&message).expect("serialize");
        assert_eq!(json["content"], serde_json::json!("hello"));
        assert!(json.get("images").is_none());
        let request = ChatRequest::new("demo-model", "hello");
        let body: serde_json::Value =
            serde_json::from_slice(&request.to_body().expect("body")).expect("request json");
        assert_eq!(body["messages"][0]["content"], serde_json::json!("hello"));
        assert!(body["messages"][0].get("images").is_none());
    }

    #[test]
    fn image_attachments_serialize_as_openai_content_parts() {
        let message =
            ChatMessage::text(ChatRole::User, "what is in these images?").with_images(vec![
                ImageAttachment::new("diagram.png", "image/png", "aGVsbG8="),
                ImageAttachment::new("photo.jpg", "image/jpeg", "d29ybGQ="),
            ]);
        let json = serde_json::to_value(&message).expect("serialize");
        let content = json["content"].as_array().expect("content parts");
        assert_eq!(
            content[0],
            serde_json::json!({"type": "text", "text": "what is in these images?"})
        );
        assert_eq!(content[1]["type"], serde_json::json!("image_url"));
        assert_eq!(
            content[1]["image_url"]["url"],
            serde_json::json!("data:image/png;base64,aGVsbG8=")
        );
        assert_eq!(
            content[2]["image_url"]["url"],
            serde_json::json!("data:image/jpeg;base64,d29ybGQ=")
        );
        // Standard OpenAI content parts carry the images; the private
        // attachment mirror and Gemini signature never leak onto the wire.
        assert!(json.get("images").is_none());
        assert!(json.get("thought_signature").is_none());
    }

    #[test]
    fn reasoning_alias_is_accepted_on_deserialization() {
        let message: ChatMessage = serde_json::from_value(serde_json::json!({
            "role": "assistant",
            "content": "ok",
            "reasoning": "from vultr"
        }))
        .expect("deserialize reasoning alias");
        assert_eq!(message.reasoning_content.as_deref(), Some("from vultr"));
        let serialized = serde_json::to_value(&message).expect("serialize");
        assert_eq!(serialized["reasoning_content"], "from vultr");
        assert!(serialized.get("reasoning").is_none());
    }

    #[test]
    fn image_only_message_serializes_image_parts_without_a_text_part() {
        let mut message = ChatMessage::text(ChatRole::User, "");
        message.content = None;
        message = message.with_images(vec![ImageAttachment::new(
            "screenshot.webp",
            "image/webp",
            "cG5n",
        )]);
        let json = serde_json::to_value(&message).expect("serialize");
        let content = json["content"].as_array().expect("content parts");
        assert_eq!(content.len(), 1);
        assert_eq!(
            content[0]["image_url"]["url"],
            serde_json::json!("data:image/webp;base64,cG5n")
        );
    }

    #[test]
    fn assistant_message_rejects_non_assistant_roles() {
        let response = ChatResponse {
            id: None,
            model: "m".to_string(),
            choices: vec![ChatChoice {
                index: 0,
                message: Some(ChatMessage::text(ChatRole::User, "not an answer")),
                finish_reason: Some("stop".to_string()),
            }],
            usage: None,
            created: None,
        };
        assert!(matches!(
            response.assistant_message(),
            Err(crate::ProviderError::InvalidResponse(_))
        ));
    }

    #[test]
    fn missing_message_is_an_invalid_response() {
        let response = ChatResponse {
            id: None,
            model: "m".to_string(),
            choices: Vec::new(),
            usage: None,
            created: None,
        };
        assert!(matches!(
            response.first_message(),
            Err(crate::ProviderError::InvalidResponse(_))
        ));
    }

    #[test]
    fn request_body_size_is_capped() {
        let request = ChatRequest::new("m", "x".repeat(MAX_REQUEST_BYTES + 1));
        assert!(matches!(
            request.to_body(),
            Err(crate::ProviderError::InvalidConfig(_))
        ));
    }
}
