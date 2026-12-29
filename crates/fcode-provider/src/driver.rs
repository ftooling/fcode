// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! OpenAI-compatible chat-completions wire driver.

use crate::auth::ApiKey;
use crate::error::ProviderError;
use crate::policy::{ModelCapability, ModelPolicy, ProviderId};
use crate::transport::{HttpRequest, HttpTransport, parse_retry_after};
use crate::wire::{ChatRequest, ChatResponse};

/// Default OpenAI-compatible base URL for the built-in provider.
pub const VULTR_BASE_URL: &str = "https://api.vultrinference.com/v1";

/// Chat driver shared by OpenAI-compatible providers.
#[derive(Debug)]
pub struct OpenAiChatDriver<T: HttpTransport> {
    provider: ProviderId,
    base_url: String,
    api_key: ApiKey,
    policy: ModelPolicy,
    transport: T,
}

impl<T: HttpTransport> OpenAiChatDriver<T> {
    /// Build a driver for a built-in provider with the strict policy.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ModelNotAllowed`] for a custom provider (which
    /// must use [`Self::with_policy`]), [`ProviderError::InvalidConfig`] for an
    /// insecure base URL, and [`ProviderError::MissingCredential`] for an empty
    /// key.
    pub fn new(
        provider: ProviderId,
        base_url: impl Into<String>,
        api_key: ApiKey,
        transport: T,
    ) -> Result<Self, ProviderError> {
        let policy = ModelPolicy::builtin(provider.clone())?;
        Self::with_policy(provider, base_url, api_key, policy, transport)
    }

    /// Build a driver with an explicit policy, used for custom providers.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::InvalidConfig`] for an invalid base URL, and
    /// [`ProviderError::MissingCredential`] for an empty key (checked by
    /// [`ApiKey::new`] before this call).
    pub fn with_policy(
        provider: ProviderId,
        base_url: impl Into<String>,
        api_key: ApiKey,
        policy: ModelPolicy,
        transport: T,
    ) -> Result<Self, ProviderError> {
        let base_url = normalize_base_url(&provider, &base_url.into())?;
        if policy.provider() != &provider {
            return Err(ProviderError::InvalidConfig(format!(
                "policy for `{}` cannot be used for `{provider}`",
                policy.provider()
            )));
        }
        Ok(Self {
            provider,
            base_url,
            api_key,
            policy,
            transport,
        })
    }

    /// Provider covered by this driver.
    #[must_use]
    pub fn provider(&self) -> &ProviderId {
        &self.provider
    }

    /// Strict policy used before every request.
    #[must_use]
    pub fn policy(&self) -> &ModelPolicy {
        &self.policy
    }

    /// Send one non-streaming chat completion.
    ///
    /// The strict allowlist is checked before the transport sees the request.
    /// Built-in gateway responses must echo the requested model exactly.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ModelNotAllowed`] for an unlisted model,
    /// [`ProviderError::ModelMismatch`] when the gateway answers with another
    /// model, and transport/HTTP/schema errors from the provider.
    pub async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse, ProviderError> {
        let response = self.send(request, false).await?;
        self.decode_response(&response, &request.model)
    }

    /// Send a chat completion and merge an SSE response into one completion.
    ///
    /// Some gateways return `text/event-stream` even when `stream: false`, so
    /// `stream: true` is allowed here too. The merged message preserves
    /// `reasoning_content` and assembled tool calls for the next turn.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::chat`], plus
    /// [`ProviderError::InvalidResponse`] for a malformed SSE stream.
    pub async fn chat_merged(&self, request: &ChatRequest) -> Result<ChatResponse, ProviderError> {
        let response = self.send(request, true).await?;
        self.decode_response(&response, &request.model)
    }

    /// Send a chat completion and emit incremental text/reasoning deltas as
    /// SSE chunks arrive.
    ///
    /// The final merged response preserves reasoning and assembled tool calls.
    /// Gateways that answer with plain JSON return the parsed completion
    /// without emitting any deltas.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::chat_merged`].
    pub async fn stream_chat(
        &self,
        request: &ChatRequest,
        on_delta: &(dyn for<'a, 'b> Fn(&'a str, Option<&'b str>) + Send + Sync),
    ) -> Result<ChatResponse, ProviderError> {
        const MAX_STREAM_RAW_BYTES: usize = 16 * 1024 * 1024;
        let http_request = self.build_http_request(request, true)?;
        let collector = std::sync::Mutex::new(StreamCollector::default());
        let response = self
            .transport
            .send_streaming(http_request, &|chunk: &[u8]| {
                let mut guard = collector
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if guard.error.is_some() {
                    return;
                }
                if guard.raw.len().saturating_add(chunk.len()) > MAX_STREAM_RAW_BYTES {
                    guard.error = Some(ProviderError::InvalidResponse(
                        "streaming response body exceeds the size limit".to_string(),
                    ));
                    return;
                }
                guard.raw.extend_from_slice(chunk);
                if let Err(error) = guard.emitter.feed(chunk, on_delta) {
                    guard.error = Some(error);
                }
            })
            .await?;
        if !response.is_success() {
            return Err(self.http_error(&response));
        }
        let mut guard = collector
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let is_sse = crate::sse::is_event_stream(response.header("content-type"), &guard.raw);
        if is_sse {
            if let Some(error) = guard.error.take() {
                return Err(error);
            }
            let emitter = std::mem::take(&mut guard.emitter);
            drop(guard);
            let parsed = emitter.finish(on_delta)?;
            return self.validate_model(parsed, &request.model);
        }
        if let Some(error) = guard.error.take() {
            return Err(error);
        }
        let raw = std::mem::take(&mut guard.raw);
        drop(guard);
        let parsed: ChatResponse = serde_json::from_slice(&raw).map_err(|error| {
            ProviderError::InvalidResponse(format!(
                "HTTP {} body is not chat-completions JSON ({:?} at line {} column {}); body withheld",
                response.status,
                error.classify(),
                error.line(),
                error.column()
            ))
        })?;
        self.validate_model(parsed, &request.model)
    }

    fn build_http_request(
        &self,
        request: &ChatRequest,
        allow_stream: bool,
    ) -> Result<HttpRequest, ProviderError> {
        self.policy
            .authorize(&request.model, ModelCapability::Chat)?;
        if request.stream && !allow_stream {
            return Err(ProviderError::InvalidConfig(
                "streaming requires the SSE adapter; use chat_merged".to_string(),
            ));
        }
        let body = request.to_body()?;
        let url = format!("{}/chat/completions", self.base_url);
        let mut http = HttpRequest::post_json(url, body)
            .header("authorization", format!("Bearer {}", self.api_key.expose()))
            .header(
                "accept",
                if allow_stream {
                    "application/json, text/event-stream"
                } else {
                    "application/json"
                },
            )
            .header("user-agent", concat!("fcode/", env!("CARGO_PKG_VERSION")));
        if is_perplexity_api_base(&self.base_url) {
            http = http.header("x-pplx-integration", "fcode");
        }
        Ok(http)
    }

    fn http_error(&self, response: &crate::transport::HttpResponse) -> ProviderError {
        let retry_after_secs = response
            .header("retry-after")
            .and_then(|value| parse_retry_after(value, jiff::Timestamp::now()));
        let hint = classify_http_error_body(&response.body)
            .map(|category| format!(" ({category})"))
            .unwrap_or_default();
        let status_hint = if response.status == 404 {
            "; verify the base URL, model route, or local server port (possible port conflict or unsupported endpoint), and run `/connect` or `fcode doctor`"
        } else {
            ""
        };
        ProviderError::Http {
            provider: self.provider.clone(),
            status: response.status,
            message: format!(
                "non-success response{hint}{status_hint}; body withheld to avoid echoing credentials"
            ),
            retry_after_secs,
        }
    }

    async fn send(
        &self,
        request: &ChatRequest,
        allow_stream: bool,
    ) -> Result<crate::transport::HttpResponse, ProviderError> {
        let http_request = self.build_http_request(request, allow_stream)?;
        let response = self.transport.send(http_request).await?;
        if !response.is_success() {
            return Err(self.http_error(&response));
        }
        Ok(response)
    }

    fn validate_model(
        &self,
        parsed: ChatResponse,
        requested_model: &str,
    ) -> Result<ChatResponse, ProviderError> {
        if self.provider == ProviderId::Vultr && parsed.model != requested_model {
            return Err(ProviderError::ModelMismatch {
                provider: self.provider.clone(),
                requested: requested_model.to_string(),
            });
        }
        Ok(parsed)
    }

    fn decode_response(
        &self,
        response: &crate::transport::HttpResponse,
        requested_model: &str,
    ) -> Result<ChatResponse, ProviderError> {
        let parsed = if crate::sse::is_event_stream(response.header("content-type"), &response.body)
        {
            let text = std::str::from_utf8(&response.body)
                .map_err(|_| ProviderError::InvalidResponse("SSE body is not UTF-8".to_string()))?;
            crate::sse::merge_sse_chat(text)?
        } else {
            serde_json::from_slice(&response.body).map_err(|error| {
                ProviderError::InvalidResponse(format!(
                    "HTTP {} body is not chat-completions JSON ({:?} at line {} column {}); body withheld",
                    response.status,
                    error.classify(),
                    error.line(),
                    error.column()
                ))
            })?
        };
        self.validate_model(parsed, requested_model)
    }
}

#[derive(Default)]
struct StreamCollector {
    emitter: crate::sse::SseDeltaEmitter,
    raw: Vec<u8>,
    error: Option<ProviderError>,
}

/// Build a chat driver for the serverless inference provider with the strict
/// built-in allowlist.
///
/// # Errors
///
/// See [`OpenAiChatDriver::new`].
pub fn vultr<T: HttpTransport>(
    api_key: ApiKey,
    transport: T,
) -> Result<OpenAiChatDriver<T>, ProviderError> {
    OpenAiChatDriver::new(ProviderId::Vultr, VULTR_BASE_URL, api_key, transport)
}

/// Extract a bounded, non-PII category from an OpenAI-style error body
/// without retaining or echoing raw upstream text. The response body itself is
/// still never surfaced to callers, logs, or telemetry.
fn classify_http_error_body(body: &[u8]) -> Option<&'static str> {
    if body.is_empty() || body.len() > 64 * 1024 {
        return None;
    }
    let text = std::str::from_utf8(body).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(text).ok()?;
    let error = parsed.get("error")?;
    let message = error
        .get("message")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let code = error
        .get("code")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let error_type = error
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if message.contains("image") || code.contains("image") || error_type.contains("image") {
        return Some("unsupported_image");
    }
    if (message.contains("context") || error_type.contains("context"))
        && (message.contains("length") || message.contains("token") || message.contains("limit"))
    {
        return Some("context_length");
    }
    if message.contains("max_tokens")
        || message.contains("maximum tokens")
        || message.contains("token limit")
    {
        return Some("max_tokens");
    }
    if message.contains("tool") || error_type.contains("tool") {
        return Some("tool_schema");
    }
    if message.contains("rate") || error_type.contains("rate") {
        return Some("rate_limit");
    }
    if message.contains("api key")
        || message.contains("credential")
        || message.contains("unauthor")
        || message.contains("forbidden")
    {
        return Some("auth_error");
    }
    if message.contains("model") || error_type.contains("model") {
        return Some("model_error");
    }
    if !message.is_empty() || !code.is_empty() || !error_type.is_empty() {
        return Some("invalid_request");
    }
    None
}

pub(crate) fn normalize_base_url(
    provider: &ProviderId,
    base_url: &str,
) -> Result<String, ProviderError> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) {
        return Err(ProviderError::InvalidConfig(
            "base URL must be a non-empty URL without whitespace".to_string(),
        ));
    }
    let https = trimmed.starts_with("https://");
    let http = trimmed.starts_with("http://");
    if !https && !http {
        return Err(ProviderError::InvalidConfig(format!(
            "base URL `{trimmed}` must start with https:// or http://"
        )));
    }
    if provider.is_builtin() && !https {
        return Err(ProviderError::InvalidConfig(format!(
            "built-in provider `{provider}` requires https://"
        )));
    }
    if http && provider.is_builtin() {
        return Err(ProviderError::InvalidConfig(
            "plain http is not allowed for built-in providers".to_string(),
        ));
    }
    if http && !is_loopback_url(trimmed) {
        return Err(ProviderError::InvalidConfig(
            "custom providers may use plain http only for loopback endpoints".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

fn is_loopback_url(url: &str) -> bool {
    let rest = url.trim_start_matches("http://");
    let authority = rest.split('/').next().unwrap_or_default();
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}


fn is_perplexity_api_base(base_url: &str) -> bool {
    let trimmed = base_url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or("");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or("");
    let host = host.split(':').next().unwrap_or("");
    host.eq_ignore_ascii_case("api.perplexity.ai")
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use futures::executor::block_on;

    use super::*;
    use crate::transport::HttpResponse;
    use crate::wire::{ChatMessage, ChatRole};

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

    fn ok_response(model: &str) -> HttpResponse {
        let body = serde_json::json!({
            "id": "chatcmpl-1",
            "model": model,
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "ok"}
            }],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        });
        HttpResponse::new(
            200,
            [("content-type".to_string(), "application/json".to_string())],
            serde_json::to_vec(&body).expect("response body"),
        )
    }

    fn chat_driver(
        response: HttpResponse,
    ) -> (OpenAiChatDriver<Arc<MockTransport>>, Arc<MockTransport>) {
        let transport = MockTransport::with_response(response);
        let provider = ProviderId::Custom("mock-openai".to_string());
        let policy = ModelPolicy::custom(
            provider.clone(),
            ["mock-model-fast".to_string(), "mock-model-slow".to_string()],
            [],
        )
        .expect("policy");
        let key = ApiKey::new(&provider, "test-key").expect("key");
        let driver = OpenAiChatDriver::with_policy(
            provider,
            "https://mock-openai.local/v1",
            key,
            policy,
            Arc::clone(&transport),
        )
        .expect("driver");
        (driver, transport)
    }

    fn streaming_driver(
        response: HttpResponse,
    ) -> (OpenAiChatDriver<Arc<MockTransport>>, Arc<MockTransport>) {
        let transport = MockTransport::with_response(response);
        let provider = ProviderId::Custom("mock-openai".to_string());
        let policy = ModelPolicy::custom(
            provider.clone(),
            ["mock-model-fast".to_string(), "mock-model-slow".to_string()],
            [],
        )
        .expect("policy");
        let key = ApiKey::new(&provider, "test-key").expect("key");
        let driver = OpenAiChatDriver::with_policy(
            provider,
            "https://mock-openai.local/v1",
            key,
            policy,
            Arc::clone(&transport),
        )
        .expect("driver");
        (driver, transport)
    }

    fn sse_response(body: &str) -> HttpResponse {
        HttpResponse::new(
            200,
            [(
                "content-type".to_string(),
                "text/event-stream; charset=utf-8".to_string(),
            )],
            body.as_bytes().to_vec(),
        )
    }

    fn request(model: &str) -> ChatRequest {
        ChatRequest::new(model, "hello").with_messages(vec![
            ChatMessage::text(ChatRole::System, "be brief"),
            ChatMessage::text(ChatRole::User, "hello"),
        ])
    }

    #[test]
    fn allowed_model_is_sent_and_matching_echo_is_accepted() {
        let (driver, transport) = chat_driver(ok_response("mock-model-fast"));
        let response = block_on(driver.chat(&request("mock-model-fast"))).expect("chat");
        assert_eq!(response.model, "mock-model-fast");

        let seen = transport.seen();
        assert_eq!(seen.len(), 1);
        let sent = &seen[0];
        assert_eq!(sent.method, "POST");
        assert_eq!(sent.url, "https://mock-openai.local/v1/chat/completions");
        assert_eq!(sent.header_value("authorization"), Some("Bearer test-key"));
        let body: serde_json::Value = serde_json::from_slice(&sent.body).expect("request body");
        assert_eq!(body["model"], "mock-model-fast");
        assert_eq!(body["stream"], false);
        assert!(!format!("{sent:?}").contains("test-key"));
    }

    #[test]
    fn denied_model_never_reaches_the_transport() {
        let (driver, transport) = chat_driver(ok_response("unexpected-model"));
        let error = block_on(driver.chat(&request("unexpected-model"))).expect_err("denied model");
        assert!(matches!(error, ProviderError::ModelNotAllowed { .. }));
        assert!(transport.seen().is_empty());
    }

    #[test]
    fn mismatched_echo_is_rejected_without_leaking_upstream_value() {
        // Use a built-in provider policy to exercise the mismatch guard.
        let transport = MockTransport::with_response(ok_response("secret-upstream-model"));
        let provider = ProviderId::Vultr;
        let policy = ModelPolicy::builtin(provider.clone()).expect("policy");
        let key = ApiKey::new(&provider, "test-key").expect("key");
        let driver = OpenAiChatDriver::with_policy(
            provider,
            VULTR_BASE_URL,
            key,
            policy,
            Arc::clone(&transport),
        )
        .expect("driver");
        let requested = "deepseek-v4.1-flash-1214:free";
        let error = block_on(driver.chat(&request(requested))).expect_err("mismatched model");
        assert!(matches!(error, ProviderError::ModelMismatch { .. }));
        let display = format!("{error}");
        let debug = format!("{error:?}");
        assert!(!display.contains("secret-upstream-model"));
        assert!(!debug.contains("secret-upstream-model"));
        assert_eq!(transport.seen().len(), 1);
    }

    #[test]
    fn http_429_preserves_retry_after_and_is_retryable() {
        let response = HttpResponse::new(
            429,
            [("retry-after".to_string(), "7".to_string())],
            b"rate limited".to_vec(),
        );
        let (driver, _transport) = chat_driver(response);
        let error = block_on(driver.chat(&request("mock-model-fast"))).expect_err("429");
        assert!(matches!(
            error,
            ProviderError::Http {
                status: 429,
                retry_after_secs: Some(7),
                ..
            }
        ));
        assert!(error.is_retryable());
    }

    #[test]
    fn error_formatting_never_echoes_credentials_from_the_body() {
        let response = HttpResponse::new(
            401,
            [("content-type".to_string(), "text/html".to_string())],
            b"<html>authorization: Bearer test-key</html>".to_vec(),
        );
        let (driver, _transport) = chat_driver(response);
        let error = block_on(driver.chat(&request("mock-model-fast"))).expect_err("http error");
        let display = format!("{error}");
        let debug = format!("{error:?}");
        assert!(matches!(error, ProviderError::Http { status: 401, .. }));
        assert!(!display.contains("test-key"));
        assert!(!debug.contains("test-key"));

        let invalid = HttpResponse::new(
            200,
            [("content-type".to_string(), "text/html".to_string())],
            b"<html>authorization: Bearer test-key</html>".to_vec(),
        );
        let (driver, _transport) = chat_driver(invalid);
        let error =
            block_on(driver.chat(&request("mock-model-fast"))).expect_err("invalid response");
        let display = format!("{error}");
        assert!(matches!(error, ProviderError::InvalidResponse(_)));
        assert!(!display.contains("test-key"));
    }

    #[test]
    fn http_error_category_is_classified_without_echoing_body() {
        let response = HttpResponse::new(
            400,
            [("content-type".to_string(), "application/json".to_string())],
            br#"{"error":{"message":"Unsupported image format for Bearer test-key","type":"invalid_request_error"}}"#.to_vec(),
        );
        let (driver, _transport) = chat_driver(response);
        let error = block_on(driver.chat(&request("mock-model-fast"))).expect_err("http error");
        let display = format!("{error}");
        assert!(matches!(error, ProviderError::Http { status: 400, .. }));
        assert!(display.contains("unsupported_image"));
        assert!(display.contains("body withheld"));
        assert!(!display.contains("test-key"));
        assert!(!display.contains("Unsupported image format"));
    }

    #[test]
    fn http_404_includes_actionable_hint_without_echoing_body() {
        let response = HttpResponse::new(
            404,
            [("content-type".to_string(), "application/json".to_string())],
            br#"{"error":{"message":"model local-model not found for Bearer test-key","type":"model_error"}}"#.to_vec(),
        );
        let (driver, _transport) = chat_driver(response);
        let error = block_on(driver.chat(&request("mock-model-fast"))).expect_err("http 404");
        let display = format!("{error}");
        assert!(matches!(error, ProviderError::Http { status: 404, .. }));
        assert!(display.contains("model_error"));
        assert!(display.contains("port conflict"));
        assert!(display.contains("`/connect`"));
        assert!(display.contains("fcode doctor"));
        assert!(display.contains("body withheld"));
        assert!(!display.contains("test-key"));
        assert!(!display.contains("local-model not found"));
    }

    #[test]
    fn retry_after_supports_seconds_and_http_dates() {
        let now = jiff::Timestamp::from_second(1_766_000_000).expect("fixed now");
        assert_eq!(parse_retry_after("7", now), Some(7));
        assert_eq!(
            parse_retry_after("Wed, 17 Dec 2025 19:40:00 GMT", now),
            Some(400)
        );
        assert_eq!(parse_retry_after("not-a-date", now), None);
        assert_eq!(parse_retry_after("0", now), Some(0));
    }

    #[test]
    fn streaming_requests_are_rejected_until_the_sse_adapter_lands() {
        let (driver, transport) = chat_driver(ok_response("mock-model-fast"));
        let mut request = request("mock-model-fast");
        request.stream = true;
        let error = block_on(driver.chat(&request)).expect_err("streaming");
        assert!(matches!(error, ProviderError::InvalidConfig(_)));
        assert!(transport.seen().is_empty());
    }

    #[test]
    fn sse_response_merges_without_stream_flag_and_preserves_reasoning() {
        let body = concat!(
            "data: {\"id\":\"c1\",\"model\":\"mock-model-fast\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"reasoning_content\":\"think \"}}]}\n\n",
            "data: {\"id\":\"c1\",\"model\":\"mock-model-fast\",\"choices\":[{\"index\":0,\"delta\":{\"reasoning_content\":\"hard\",\"content\":\"done\"}}]}\n\n",
            "data: {\"id\":\"c1\",\"model\":\"mock-model-fast\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"type\":\"function\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"path\\\":\\\"README.md\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let (driver, transport) = streaming_driver(sse_response(body));
        let request = request("mock-model-fast");
        let merged = block_on(driver.chat_merged(&request)).expect("merged sse");
        assert_eq!(merged.model, "mock-model-fast");
        let message = merged.assistant_message().expect("assistant message");
        assert_eq!(message.content.as_deref(), Some("done"));
        assert_eq!(message.reasoning_content.as_deref(), Some("think hard"));
        assert_eq!(message.tool_calls[0].id, "call_1");

        let next = ChatRequest::new("mock-model-fast", "next").with_messages(vec![
            ChatMessage::text(ChatRole::User, "read the file"),
            message,
            ChatMessage::tool_result("call_1", "contents"),
        ]);
        let json = serde_json::to_value(&next).expect("next request");
        assert_eq!(json["messages"][1]["reasoning_content"], "think hard");
        assert_eq!(json["messages"][1]["tool_calls"][0]["id"], "call_1");

        let seen = transport.seen();
        assert_eq!(
            seen[0].header_value("accept"),
            Some("application/json, text/event-stream")
        );
        let sent: serde_json::Value = serde_json::from_slice(&seen[0].body).expect("sent body");
        assert_eq!(sent["stream"], false);
    }

    #[test]
    fn plain_chat_path_merges_an_sse_response_too() {
        let body = concat!(
            "data: {\"model\":\"mock-model-fast\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let (driver, _transport) = streaming_driver(sse_response(body));
        let response = block_on(driver.chat(&request("mock-model-fast"))).expect("plain chat");
        assert_eq!(
            response
                .first_message()
                .expect("message")
                .content
                .as_deref(),
            Some("ok")
        );
    }

    #[test]
    fn stream_true_and_json_fallbacks_are_accepted_by_merged_path() {
        let body = concat!(
            "data: {\"model\":\"mock-model-fast\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"}}]}\n\n",
            "data: [DONE]\n\n"
        );
        let (driver, _transport) = streaming_driver(sse_response(body));
        let mut stream_request = request("mock-model-fast");
        stream_request.stream = true;
        let merged = block_on(driver.chat_merged(&stream_request)).expect("stream true sse");
        assert_eq!(
            merged.first_message().expect("message").content.as_deref(),
            Some("ok")
        );
        assert!(matches!(
            block_on(driver.chat(&stream_request)),
            Err(ProviderError::InvalidConfig(_))
        ));

        let (driver, _transport) = streaming_driver(ok_response("mock-model-slow"));
        let merged =
            block_on(driver.chat_merged(&request("mock-model-slow"))).expect("json response");
        assert_eq!(merged.model, "mock-model-slow");
    }

    #[test]
    fn denied_model_never_reaches_the_transport_for_merged_path() {
        let (driver, transport) = streaming_driver(sse_response("data: [DONE]\n\n"));
        let error =
            block_on(driver.chat_merged(&request("not-allowed"))).expect_err("denied model");
        assert!(matches!(error, ProviderError::ModelNotAllowed { .. }));
        assert!(transport.seen().is_empty());
    }

    #[test]
    fn sse_error_frames_are_surfaced() {
        let (driver, _transport) = streaming_driver(sse_response(
            "data: {\"error\":{\"message\":\"upstream unavailable\"}}\n\n",
        ));
        assert!(matches!(
            block_on(driver.chat_merged(&request("mock-model-fast"))),
            Err(ProviderError::InvalidResponse(_))
        ));
    }

    #[test]
    fn builtin_providers_require_https_and_custom_http_is_loopback_only() {
        let transport = Arc::new(MockTransport::default());
        let provider = ProviderId::BUILTINS[0].clone();
        let key = ApiKey::new(&provider, "key").expect("key");
        let insecure = format!("http://{}", VULTR_BASE_URL.trim_start_matches("https://"));
        assert!(matches!(
            OpenAiChatDriver::new(provider, insecure, key.clone(), Arc::clone(&transport)),
            Err(ProviderError::InvalidConfig(_))
        ));

        let custom = ProviderId::Custom("mock-local".to_string());
        let policy = ModelPolicy::custom(custom.clone(), ["mock-model-fast".to_string()], [])
            .expect("custom policy");
        let key = ApiKey::new(&custom, "key").expect("key");
        assert!(
            OpenAiChatDriver::with_policy(
                custom.clone(),
                "http://localhost:11434/v1",
                key.clone(),
                policy.clone(),
                Arc::clone(&transport)
            )
            .is_ok()
        );
        assert!(matches!(
            OpenAiChatDriver::with_policy(
                custom.clone(),
                "http://example.com/v1",
                key.clone(),
                policy,
                Arc::clone(&transport)
            ),
            Err(ProviderError::InvalidConfig(_))
        ));
        assert!(matches!(
            OpenAiChatDriver::with_policy(
                custom,
                "https://example.com/v1",
                key,
                ModelPolicy::custom(
                    ProviderId::Custom("other".to_string()),
                    ["mock-model-fast".to_string()],
                    []
                )
                .expect("other policy"),
                transport
            ),
            Err(ProviderError::InvalidConfig(_))
        ));
    }

    #[test]
    fn stream_chat_emits_deltas_and_returns_merged_completion() {
        let body = concat!(
            "data: {\"id\":\"c1\",\"model\":\"mock-model-fast\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hel\"}}]}\n\n",
            "data: {\"id\":\"c1\",\"model\":\"mock-model-fast\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n"
        );
        let (driver, transport) = streaming_driver(sse_response(body));
        let deltas = Mutex::new(Vec::<String>::new());
        let on_delta = |text: &str, _reasoning: Option<&str>| {
            deltas.lock().expect("deltas").push(text.to_string());
        };
        let mut request = request("mock-model-fast");
        request.stream = true;
        let response = block_on(driver.stream_chat(&request, &on_delta)).expect("stream");
        assert_eq!(
            response
                .assistant_message()
                .ok()
                .and_then(|message| message.content.clone())
                .as_deref(),
            Some("Hello")
        );
        assert_eq!(deltas.lock().expect("deltas").as_slice(), &["Hel", "lo"]);
        let seen = transport.seen();
        assert_eq!(seen.len(), 1);
        let sent: serde_json::Value = serde_json::from_slice(&seen[0].body).expect("request body");
        assert_eq!(sent["stream"], true);
    }
}
