// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Responses-API adapter for the built-in provider that does not accept
//! OpenAI-compatible chat-completions.
//!
//! The adapter sends `POST /v1/responses` with a strict allowlist and a fixed
//! client profile. The system prompt is lifted to the top-level `instructions`
//! field and never left in the input array.

use serde::{Deserialize, Serialize};

use crate::auth::ApiKey;
use crate::error::ProviderError;
use crate::policy::{ModelCapability, ModelPolicy, ProviderId};
use crate::transport::{HttpRequest, HttpTransport, parse_retry_after};
use crate::wire::{
    ChatChoice, ChatMessage, ChatRequest, ChatResponse, ChatRole, MAX_REQUEST_BYTES, ToolCall,
    ToolDefinition, Usage,
};

/// Default base URL for the Responses-API built-in provider.
pub const XINGCHI_BASE_URL: &str = "https://api.xingchiapi.com/v1";
/// Client profile required by the Responses-API provider.
pub const XINGCHI_CLIENT_PROFILE: &str = "opencode/2.5.1";

/// One Responses API request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResponsesRequest {
    /// Allowed model identifier.
    pub model: String,
    /// Top-level system instructions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// Conversation input, including tool history.
    pub input: Vec<ResponsesInput>,
    /// Function tools.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ResponsesTool>,
    /// Tool-choice policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<String>,
    /// Output token cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    /// Sampling temperature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Always false: the adapter is stateless.
    #[serde(default)]
    pub store: bool,
}

impl ResponsesRequest {
    /// Convert an OpenAI-style chat request into a Responses request.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::InvalidConfig`] for streaming requests or an
    /// empty input list.
    pub fn from_chat_request(request: &ChatRequest) -> Result<Self, ProviderError> {
        if request.stream {
            return Err(ProviderError::InvalidConfig(
                "Xingchi responses adapter does not support streaming".to_string(),
            ));
        }
        let mut instructions = Vec::new();
        let mut input = Vec::new();
        for message in &request.messages {
            match message.role {
                ChatRole::System => {
                    if let Some(content) = &message.content
                        && !content.is_empty()
                    {
                        instructions.push(content.clone());
                    }
                }
                ChatRole::User => input.push(ResponsesInput::Message {
                    role: ResponsesRole::User,
                    content: vec![ResponsesContent::InputText {
                        text: message.content.clone().unwrap_or_default(),
                    }],
                }),
                ChatRole::Assistant => {
                    if let Some(content) = &message.content
                        && !content.is_empty()
                    {
                        input.push(ResponsesInput::Message {
                            role: ResponsesRole::Assistant,
                            content: vec![ResponsesContent::OutputText {
                                text: content.clone(),
                            }],
                        });
                    }
                    for call in &message.tool_calls {
                        input.push(ResponsesInput::FunctionCall {
                            call_id: call.id.clone(),
                            name: call.function.name.clone(),
                            arguments: call.function.arguments.clone(),
                        });
                    }
                }
                ChatRole::Tool => input.push(ResponsesInput::FunctionCallOutput {
                    call_id: message.tool_call_id.clone().unwrap_or_default(),
                    output: message.content.clone().unwrap_or_default(),
                }),
            }
        }
        if input.is_empty() {
            return Err(ProviderError::InvalidConfig(
                "Xingchi request has no input items".to_string(),
            ));
        }
        Ok(Self {
            model: request.model.clone(),
            instructions: (!instructions.is_empty()).then(|| instructions.join("\n\n")),
            input,
            tools: request.tools.iter().map(ResponsesTool::from_tool).collect(),
            tool_choice: request.tool_choice.clone(),
            max_output_tokens: request.max_tokens,
            temperature: request.temperature,
            store: false,
        })
    }

    /// Enforce the Responses contract before serialization: the input must not
    /// contain system/developer messages, because those must be lifted to the
    /// top-level `instructions` field.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::InvalidConfig`] for an empty request or an
    /// unlifted system/developer message.
    pub fn validate(&self) -> Result<(), ProviderError> {
        if self.model.is_empty() {
            return Err(ProviderError::InvalidConfig(
                "Xingchi request has no model".to_string(),
            ));
        }
        if self.input.is_empty() {
            return Err(ProviderError::InvalidConfig(
                "Xingchi request has no input items".to_string(),
            ));
        }
        for item in &self.input {
            if let ResponsesInput::Message {
                role: ResponsesRole::System | ResponsesRole::Developer,
                ..
            } = item
            {
                return Err(ProviderError::InvalidConfig(
                    "system/developer messages must be lifted to top-level instructions"
                        .to_string(),
                ));
            }
        }
        Ok(())
    }

    /// Serialize and enforce the request size cap.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::InvalidConfig`] when encoding fails or the body
    /// exceeds the shared limit.
    pub fn to_body(&self) -> Result<Vec<u8>, ProviderError> {
        let body = serde_json::to_vec(self)
            .map_err(|error| ProviderError::InvalidConfig(error.to_string()))?;
        if body.len() > MAX_REQUEST_BYTES {
            return Err(ProviderError::InvalidConfig(format!(
                "request body is {} bytes, limit is {MAX_REQUEST_BYTES}",
                body.len()
            )));
        }
        Ok(body)
    }
}

/// Role in a Responses input message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponsesRole {
    /// End user.
    User,
    /// Previous assistant answer.
    Assistant,
    /// System instructions (only valid inside the top-level field; kept for
    /// completeness of the wire type).
    System,
    /// Developer instructions.
    Developer,
}

/// One input item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponsesInput {
    /// A user or assistant message.
    Message {
        /// Message role.
        role: ResponsesRole,
        /// Content parts.
        content: Vec<ResponsesContent>,
    },
    /// Replay of an assistant function call.
    FunctionCall {
        /// Correlation id used by the matching output item.
        call_id: String,
        /// Function name.
        name: String,
        /// JSON-encoded arguments.
        arguments: String,
    },
    /// Tool result for a previous function call.
    FunctionCallOutput {
        /// Correlation id from the function call.
        call_id: String,
        /// Tool output text.
        output: String,
    },
}

/// One content part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponsesContent {
    /// User input text.
    InputText {
        /// Text value.
        text: String,
    },
    /// Assistant output text replayed as history.
    OutputText {
        /// Text value.
        text: String,
    },
}

/// One Responses function tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResponsesTool {
    /// Always `function`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Function name.
    pub name: String,
    /// Description used for tool selection.
    pub description: String,
    /// JSON Schema arguments.
    pub parameters: serde_json::Value,
}

impl ResponsesTool {
    fn from_tool(tool: &ToolDefinition) -> Self {
        Self {
            kind: "function".to_string(),
            name: tool.function.name.clone(),
            description: tool.function.description.clone(),
            parameters: tool.function.parameters.clone(),
        }
    }
}

/// Parsed Responses API result.
#[derive(Debug, Clone, PartialEq)]
pub struct XingchiResponse {
    /// Provider response id.
    pub id: Option<String>,
    /// Model reported by the provider.
    pub model: String,
    /// Concatenated `output_text` content.
    pub text: String,
    /// Concatenated reasoning summary text, if any.
    pub reasoning: Option<String>,
    /// Function calls requested by the model.
    pub function_calls: Vec<XingchiFunctionCall>,
    /// Token usage.
    pub usage: Option<Usage>,
}

/// One function call from a Responses output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XingchiFunctionCall {
    /// Correlation id for the tool output.
    pub call_id: String,
    /// Function name.
    pub name: String,
    /// JSON-encoded arguments.
    pub arguments: String,
}

impl XingchiResponse {
    /// Convert the Responses result into the chat-completions contract used by
    /// the session core.
    #[must_use]
    pub fn into_chat_response(self) -> ChatResponse {
        let tool_calls: Vec<ToolCall> = self
            .function_calls
            .into_iter()
            .map(|call| ToolCall::function(call.call_id, call.name, call.arguments))
            .collect();
        let finish_reason = if tool_calls.is_empty() {
            "stop"
        } else {
            "tool_calls"
        };
        let content = if self.text.is_empty() && !tool_calls.is_empty() {
            None
        } else {
            Some(self.text)
        };
        ChatResponse {
            id: self.id,
            model: self.model,
            choices: vec![ChatChoice {
                index: 0,
                message: Some(ChatMessage {
                    role: ChatRole::Assistant,
                    content,
                    reasoning_content: self.reasoning.filter(|reasoning| !reasoning.is_empty()),
                    tool_calls,
                    tool_call_id: None,
                    name: None,
                    images: Vec::new(),
                }),
                finish_reason: Some(finish_reason.to_string()),
            }],
            usage: self.usage,
            created: None,
        }
    }
}

/// Responses-API driver for the built-in provider that requires this transport.
#[derive(Debug)]
pub struct XingchiDriver<T: HttpTransport> {
    base_url: String,
    api_key: ApiKey,
    policy: ModelPolicy,
    transport: T,
}

impl<T: HttpTransport> XingchiDriver<T> {
    /// Build the driver with the strict built-in allowlist.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ModelNotAllowed`] only if the built-in policy
    /// is unavailable (a build invariant violation).
    pub fn new(api_key: ApiKey, transport: T) -> Result<Self, ProviderError> {
        Self::with_base_url(XINGCHI_BASE_URL, api_key, transport)
    }

    /// Build the driver against an explicit base URL.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ModelNotAllowed`] only if the built-in policy
    /// is unavailable (a build invariant violation), or
    /// [`ProviderError::InvalidConfig`] for an invalid base URL.
    pub fn with_base_url(
        base_url: impl Into<String>,
        api_key: ApiKey,
        transport: T,
    ) -> Result<Self, ProviderError> {
        let policy = ModelPolicy::builtin(ProviderId::Xingchi)?;
        let base_url = crate::driver::normalize_base_url(&ProviderId::Xingchi, &base_url.into())?;
        Ok(Self {
            base_url,
            api_key,
            policy,
            transport,
        })
    }

    /// Strict policy used before every request.
    #[must_use]
    pub fn policy(&self) -> &ModelPolicy {
        &self.policy
    }

    /// Send one Responses API request.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ModelNotAllowed`] for an unlisted model, plus
    /// sanitized HTTP/schema failures.
    pub async fn respond(
        &self,
        request: &ResponsesRequest,
    ) -> Result<XingchiResponse, ProviderError> {
        request.validate()?;
        self.policy
            .authorize(&request.model, ModelCapability::Chat)?;
        let body = request.to_body()?;
        let url = format!("{}/responses", self.base_url);
        let http_request = HttpRequest::post_json(url, body)
            .header("authorization", format!("Bearer {}", self.api_key.expose()))
            .header("accept", "application/json")
            .header("user-agent", XINGCHI_CLIENT_PROFILE);

        let response = self.transport.send(http_request).await?;
        if !response.is_success() {
            let retry_after_secs = response
                .header("retry-after")
                .and_then(|value| parse_retry_after(value, jiff::Timestamp::now()));
            return Err(ProviderError::Http {
                provider: ProviderId::Xingchi,
                status: response.status,
                message: "non-success response; body withheld to avoid echoing credentials"
                    .to_string(),
                retry_after_secs,
            });
        }
        let parsed: ResponsesResponse = serde_json::from_slice(&response.body).map_err(|error| {
            ProviderError::InvalidResponse(format!(
                "HTTP {} body is not a Responses payload ({:?} at line {} column {}); body withheld",
                response.status,
                error.classify(),
                error.line(),
                error.column()
            ))
        })?;
        parsed.into_result(&request.model)
    }

    /// Convert a chat request, send it, and return the chat contract.
    ///
    /// # Errors
    ///
    /// See [`Self::respond`] and [`ResponsesRequest::from_chat_request`].
    pub async fn respond_chat(&self, request: &ChatRequest) -> Result<ChatResponse, ProviderError> {
        let responses_request = ResponsesRequest::from_chat_request(request)?;
        Ok(self.respond(&responses_request).await?.into_chat_response())
    }
}

#[derive(Debug, Deserialize)]
struct ResponsesResponse {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    model: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    error: Option<serde_json::Value>,
    #[serde(default)]
    output: Vec<OutputItem>,
    #[serde(default)]
    usage: Option<ResponsesUsage>,
}

impl ResponsesResponse {
    fn into_result(self, requested_model: &str) -> Result<XingchiResponse, ProviderError> {
        if self.error.is_some() {
            return Err(ProviderError::InvalidResponse(
                "Xingchi returned an error object".to_string(),
            ));
        }
        if self.status.as_deref() != Some("completed") {
            return Err(ProviderError::InvalidResponse(
                "Xingchi response did not complete".to_string(),
            ));
        }
        if self.model.is_empty() {
            return Err(ProviderError::InvalidResponse(
                "Xingchi response omitted the model".to_string(),
            ));
        }
        if self.model != requested_model {
            return Err(ProviderError::ModelMismatch {
                provider: ProviderId::Xingchi,
                requested: requested_model.to_string(),
            });
        }
        let mut text = String::new();
        let mut reasoning = String::new();
        let mut function_calls = Vec::new();
        for item in self.output {
            match item {
                OutputItem::Reasoning { summary } => {
                    for part in summary {
                        reasoning.push_str(&part.text);
                    }
                }
                OutputItem::Message { content } => {
                    for part in content
                        .into_iter()
                        .filter(|part| part.kind == "output_text")
                    {
                        text.push_str(&part.text);
                    }
                }
                OutputItem::FunctionCall {
                    call_id,
                    name,
                    arguments,
                } => {
                    if call_id.is_empty() {
                        return Err(ProviderError::InvalidResponse(
                            "Xingchi function call omitted call_id".to_string(),
                        ));
                    }
                    function_calls.push(XingchiFunctionCall {
                        call_id,
                        name,
                        arguments,
                    });
                }
                OutputItem::Other => {}
            }
        }
        Ok(XingchiResponse {
            id: self.id,
            model: self.model,
            text,
            reasoning: (!reasoning.is_empty()).then_some(reasoning),
            function_calls,
            usage: self.usage.map(ResponsesUsage::into_usage),
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum OutputItem {
    Reasoning {
        #[serde(default)]
        summary: Vec<ReasoningSummary>,
    },
    Message {
        #[serde(default)]
        content: Vec<OutputContent>,
    },
    FunctionCall {
        #[serde(default)]
        call_id: String,
        name: String,
        arguments: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
struct ReasoningSummary {
    #[serde(default)]
    text: String,
}

#[derive(Debug, Deserialize)]
struct OutputContent {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    text: String,
}

#[derive(Debug, Deserialize)]
struct ResponsesUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    total_tokens: u64,
}

impl ResponsesUsage {
    fn into_usage(self) -> Usage {
        Usage {
            prompt_tokens: self.input_tokens,
            completion_tokens: self.output_tokens,
            total_tokens: self.total_tokens,
        }
    }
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
        response: Mutex<Option<HttpResponse>>,
    }

    impl MockTransport {
        fn with_response(response: HttpResponse) -> Arc<Self> {
            let transport = Arc::new(Self::default());
            *transport.response.lock().expect("response lock") = Some(response);
            transport
        }

        fn seen(&self) -> Vec<HttpRequest> {
            self.seen.lock().expect("seen lock").clone()
        }
    }

    #[async_trait]
    impl HttpTransport for Arc<MockTransport> {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, ProviderError> {
            self.seen.lock().expect("seen lock").push(request);
            self.response
                .lock()
                .expect("response lock")
                .clone()
                .ok_or_else(|| ProviderError::Transport("mock has no response".to_string()))
        }
    }

    fn allowed_model() -> String {
        ModelPolicy::builtin(ProviderId::Xingchi)
            .expect("policy")
            .allowed_models(ModelCapability::Chat)
            .first()
            .expect("at least one model")
            .to_string()
    }

    fn driver(response: HttpResponse) -> (XingchiDriver<Arc<MockTransport>>, Arc<MockTransport>) {
        let transport = MockTransport::with_response(response);
        let key = ApiKey::new(&ProviderId::Xingchi, "mock-responses-key").expect("key");
        let driver = XingchiDriver::with_base_url(
            "https://mock-responses.local/v1",
            key,
            Arc::clone(&transport),
        )
        .expect("driver");
        (driver, transport)
    }

    fn chat_request() -> ChatRequest {
        ChatRequest::new(allowed_model(), "hello")
            .with_system("You are a precise critic.")
            .with_tools(vec![ToolDefinition::function(
                "read_file",
                "Read a file",
                serde_json::json!({"type": "object", "properties": {"path": {"type": "string"}}}),
            )])
    }

    fn ok_body() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "id": "resp_1",
            "model": allowed_model(),
            "status": "completed",
            "output": [
                {"type": "reasoning", "summary": [{"type": "summary_text", "text": "plan"}]},
                {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "OK"}]},
                {"type": "function_call", "call_id": "call_1", "name": "read_file", "arguments": "{\"path\":\"README.md\"}"}
            ],
            "usage": {"input_tokens": 10, "output_tokens": 5, "total_tokens": 15}
        }))
        .expect("body")
    }

    #[test]
    fn system_prompt_is_lifted_to_top_level_instructions() {
        let request = ResponsesRequest::from_chat_request(&chat_request()).expect("convert");
        assert_eq!(
            request.instructions.as_deref(),
            Some("You are a precise critic.")
        );
        let body = serde_json::to_value(&request).expect("serialize");
        assert_eq!(body["instructions"], "You are a precise critic.");
        assert_eq!(body["input"][0]["type"], "message");
        assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
        assert_eq!(body["store"], false);
        assert!(
            !body["input"]
                .to_string()
                .contains("You are a precise critic.")
        );
    }

    #[test]
    fn request_uses_responses_endpoint_and_allowed_client_profile() {
        let transport = MockTransport::with_response(HttpResponse::new(200, [], ok_body()));
        let key = ApiKey::new(&ProviderId::Xingchi, "mock-responses-key").expect("key");
        let driver = XingchiDriver::with_base_url(
            "https://mock-responses.local/v1",
            key,
            Arc::clone(&transport),
        )
        .expect("driver");
        let response = block_on(driver.respond_chat(&chat_request())).expect("response");
        assert_eq!(response.model, allowed_model());

        let seen = transport.seen();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].method, "POST");
        assert_eq!(seen[0].url, "https://mock-responses.local/v1/responses");
        assert_eq!(
            seen[0].header_value("user-agent"),
            Some(XINGCHI_CLIENT_PROFILE)
        );
        assert_eq!(
            seen[0].header_value("authorization"),
            Some("Bearer mock-responses-key")
        );
        let body: serde_json::Value = serde_json::from_slice(&seen[0].body).expect("body");
        assert_eq!(body["model"], allowed_model());
        assert_eq!(body["tools"][0]["type"], "function");
        assert_eq!(body["tools"][0]["name"], "read_file");
    }

    #[test]
    fn only_the_allowed_model_reaches_the_transport() {
        let (driver, transport) = driver(HttpResponse::new(200, [], ok_body()));
        let denied = ChatRequest::new("definitely-not-allowed", "hello").with_system("system");
        let error = block_on(driver.respond_chat(&denied)).expect_err("denied model");
        assert!(matches!(error, ProviderError::ModelNotAllowed { .. }));
        assert!(transport.seen().is_empty());
    }

    #[test]
    fn response_parses_text_reasoning_function_calls_and_usage() {
        let (driver, _transport) = driver(HttpResponse::new(200, [], ok_body()));
        let response = block_on(driver.respond_chat(&chat_request())).expect("response");
        assert_eq!(
            response
                .first_message()
                .expect("message")
                .content
                .as_deref(),
            Some("OK")
        );
        let message = response.assistant_message().expect("assistant");
        assert_eq!(message.reasoning_content.as_deref(), Some("plan"));
        assert_eq!(message.tool_calls[0].id, "call_1");
        assert_eq!(message.tool_calls[0].function.name, "read_file");
        assert_eq!(response.usage.expect("usage").total_tokens, 15);
        assert_eq!(
            response.choices[0].finish_reason.as_deref(),
            Some("tool_calls")
        );
    }

    #[test]
    fn tool_history_maps_to_function_call_items() {
        let request = ChatRequest::new(allowed_model(), "next")
            .with_messages(vec![
                ChatMessage::text(ChatRole::User, "read"),
                ChatMessage::text(ChatRole::Assistant, "reading").with_tool_calls(vec![
                    ToolCall::function("call_1", "read_file", "{\"path\":\"README.md\"}"),
                ]),
                ChatMessage::tool_result("call_1", "contents"),
            ])
            .with_system("system");
        let converted = ResponsesRequest::from_chat_request(&request).expect("convert");
        let body = serde_json::to_value(&converted).expect("serialize");
        assert_eq!(body["input"][1]["type"], "message");
        assert_eq!(body["input"][1]["content"][0]["type"], "output_text");
        assert_eq!(body["input"][2]["type"], "function_call");
        assert_eq!(body["input"][2]["call_id"], "call_1");
        assert_eq!(body["input"][3]["type"], "function_call_output");
        assert_eq!(body["input"][3]["output"], "contents");
    }

    #[test]
    fn http_errors_and_invalid_json_do_not_echo_secrets() {
        let (responses_driver, _transport) = driver(HttpResponse::new(
            403,
            [],
            b"authorization: Bearer mock-responses-key".to_vec(),
        ));
        let error =
            block_on(responses_driver.respond_chat(&chat_request())).expect_err("http error");
        assert!(matches!(error, ProviderError::Http { status: 403, .. }));
        assert!(!format!("{error}").contains("mock-responses-key"));
        assert!(!format!("{error:?}").contains("mock-responses-key"));

        let (responses_driver, _transport) = driver(HttpResponse::new(
            200,
            [],
            b"{\"secret\":\"mock-responses-key\"".to_vec(),
        ));
        let error = block_on(responses_driver.respond_chat(&chat_request())).expect_err("bad json");
        assert!(matches!(error, ProviderError::InvalidResponse(_)));
        assert!(!format!("{error}").contains("mock-responses-key"));
    }

    fn raw_request(input: Vec<ResponsesInput>) -> ResponsesRequest {
        ResponsesRequest {
            model: allowed_model(),
            instructions: None,
            input,
            tools: Vec::new(),
            tool_choice: None,
            max_output_tokens: None,
            temperature: None,
            store: false,
        }
    }

    #[test]
    fn mismatched_response_model_is_rejected_without_echoing_it() {
        let body = serde_json::to_vec(&serde_json::json!({
            "model": "gpt-forbidden",
            "status": "completed",
            "output": [{"type": "message", "content": [{"type": "output_text", "text": "OK"}]}]
        }))
        .expect("body");
        let (driver, _transport) = driver(HttpResponse::new(200, [], body));
        let error = block_on(driver.respond_chat(&chat_request())).expect_err("model mismatch");
        assert!(matches!(error, ProviderError::ModelMismatch { .. }));
        assert!(!format!("{error}").contains("gpt-forbidden"));
        assert!(!format!("{error:?}").contains("gpt-forbidden"));
    }

    #[test]
    fn unlifted_system_input_is_rejected_before_transport() {
        let request = raw_request(vec![ResponsesInput::Message {
            role: ResponsesRole::System,
            content: vec![ResponsesContent::InputText {
                text: "system prompt".to_string(),
            }],
        }]);
        let (driver, transport) = driver(HttpResponse::new(200, [], ok_body()));
        assert!(matches!(
            block_on(driver.respond(&request)),
            Err(ProviderError::InvalidConfig(_))
        ));
        assert!(transport.seen().is_empty());
    }

    #[test]
    fn function_call_without_call_id_is_rejected() {
        let body = serde_json::to_vec(&serde_json::json!({
            "model": allowed_model(),
            "status": "completed",
            "output": [{"type": "function_call", "call_id": "", "name": "read_file", "arguments": "{}"}]
        }))
        .expect("body");
        let (driver, _transport) = driver(HttpResponse::new(200, [], body));
        assert!(matches!(
            block_on(driver.respond_chat(&chat_request())),
            Err(ProviderError::InvalidResponse(_))
        ));
    }

    #[test]
    fn non_completed_status_and_streaming_are_rejected() {
        let body = serde_json::to_vec(&serde_json::json!({
            "model": allowed_model(),
            "status": "failed",
            "output": []
        }))
        .expect("body");
        let (driver, _transport) = driver(HttpResponse::new(200, [], body));
        assert!(matches!(
            block_on(driver.respond_chat(&chat_request())),
            Err(ProviderError::InvalidResponse(_))
        ));

        let mut streaming = chat_request();
        streaming.stream = true;
        assert!(matches!(
            ResponsesRequest::from_chat_request(&streaming),
            Err(ProviderError::InvalidConfig(_))
        ));
    }
}
