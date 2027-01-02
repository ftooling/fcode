// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Minimal HTTP transport abstraction.
//!
//! The concrete `reqwest` transport is added with the health-probe task so the
//! wire drivers and the policy gate stay fully testable without network access.

use std::collections::BTreeMap;
use std::fmt;

use async_trait::async_trait;

use crate::error::ProviderError;

/// Header names whose values must never appear in logs or debug output.
const SENSITIVE_HEADERS: &[&str] = &[
    "authorization",
    "x-api-key",
    "api-key",
    "proxy-authorization",
];

/// One outbound HTTP request.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpRequest {
    /// HTTP method.
    pub method: String,
    /// Absolute URL.
    pub url: String,
    /// Headers with lowercase names.
    pub headers: BTreeMap<String, String>,
    /// Raw body.
    pub body: Vec<u8>,
}

impl HttpRequest {
    /// Build an empty GET request.
    #[must_use]
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: "GET".to_string(),
            url: url.into(),
            headers: BTreeMap::new(),
            body: Vec::new(),
        }
    }

    /// Build a POST request with a JSON content type.
    #[must_use]
    pub fn post_json(url: impl Into<String>, body: Vec<u8>) -> Self {
        Self::post(url, body, "application/json")
    }

    /// Build a POST request with an explicit content type.
    #[must_use]
    pub fn post(url: impl Into<String>, body: Vec<u8>, content_type: &str) -> Self {
        let mut headers = BTreeMap::new();
        headers.insert("content-type".to_string(), content_type.to_string());
        Self {
            method: "POST".to_string(),
            url: url.into(),
            headers,
            body,
        }
    }

    /// Insert a header; names are normalized to lowercase.
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.insert(name.to_ascii_lowercase(), value.into());
        self
    }

    /// Read a header case-insensitively.
    #[must_use]
    pub fn header_value(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// Whether the request carries a credential header.
    #[must_use]
    pub fn has_credential_header(&self) -> bool {
        self.headers
            .keys()
            .any(|name| SENSITIVE_HEADERS.contains(&name.as_str()))
    }
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers: BTreeMap<&str, &str> = self
            .headers
            .iter()
            .map(|(name, value)| {
                if SENSITIVE_HEADERS.contains(&name.as_str()) {
                    (name.as_str(), "<redacted>")
                } else {
                    (name.as_str(), value.as_str())
                }
            })
            .collect();
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &headers)
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// One HTTP response.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// Status code.
    pub status: u16,
    /// Headers with lowercase names.
    pub headers: BTreeMap<String, String>,
    /// Raw body.
    pub body: Vec<u8>,
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let safe_headers: BTreeMap<&str, &str> = self
            .headers
            .iter()
            .map(|(name, value)| {
                if SENSITIVE_HEADERS.contains(&name.as_str())
                    || name.eq_ignore_ascii_case("set-cookie")
                {
                    (name.as_str(), "<redacted>")
                } else {
                    (name.as_str(), value.as_str())
                }
            })
            .collect();
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("headers", &safe_headers)
            .field("body_len", &self.body.len())
            .finish()
    }
}

impl HttpResponse {
    /// Build a response for tests or adapters.
    #[must_use]
    pub fn new(
        status: u16,
        headers: impl IntoIterator<Item = (String, String)>,
        body: Vec<u8>,
    ) -> Self {
        Self {
            status,
            headers: headers
                .into_iter()
                .map(|(name, value)| (name.to_ascii_lowercase(), value))
                .collect(),
            body,
        }
    }

    /// Whether the status is 2xx.
    #[must_use]
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Read a header case-insensitively.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// Lossy body text for error messages, truncated by the caller.
    #[must_use]
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Parse an HTTP `Retry-After` value (integer seconds or RFC 2822 HTTP-date)
/// into a non-negative whole-second delay, rounded up.
pub(crate) fn parse_retry_after(value: &str, now: jiff::Timestamp) -> Option<u64> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(seconds);
    }
    let retry_at = jiff::fmt::rfc2822::parse(value).ok()?;
    let seconds = retry_at
        .timestamp()
        .duration_since(now)
        .as_secs_f64()
        .max(0.0)
        .ceil();
    Some(seconds as u64)
}

/// Asynchronous HTTP transport used by every wire driver.
#[async_trait]
pub trait HttpTransport: Send + Sync {
    /// Send one request and return the complete response.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::Transport`] when the request cannot be sent.
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, ProviderError>;

    /// Send one request and forward response-body bytes to `on_chunk` as they
    /// arrive.
    ///
    /// The default implementation buffers through [`Self::send`] and degrades
    /// cleanly for transports that do not expose incremental bodies.
    ///
    /// # Errors
    ///
    /// Returns the same transport errors as [`Self::send`].
    async fn send_streaming(
        &self,
        request: HttpRequest,
        on_chunk: &(dyn for<'a> Fn(&'a [u8]) + Send + Sync),
    ) -> Result<HttpResponse, ProviderError> {
        let response = self.send(request).await?;
        if !response.body.is_empty() {
            on_chunk(&response.body);
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_credential_headers_and_body() {
        let request = HttpRequest::post_json(
            "https://example.test/v1/chat/completions",
            b"secret-body".to_vec(),
        )
        .header("Authorization", "Bearer super-secret")
        .header("X-Api-Key", "another-secret");
        let debug = format!("{request:?}");
        assert!(!debug.contains("super-secret"));
        assert!(!debug.contains("another-secret"));
        assert!(!debug.contains("secret-body"));
        assert!(debug.contains("<redacted>"));
        assert!(request.has_credential_header());
    }

    #[test]
    fn response_debug_redacts_headers_and_body() {
        let response = HttpResponse::new(
            200,
            [
                ("authorization".to_string(), "Bearer secret".to_string()),
                ("set-cookie".to_string(), "session=secret".to_string()),
                ("content-type".to_string(), "application/json".to_string()),
            ],
            b"{\"token\":\"secret\"}".to_vec(),
        );
        let debug = format!("{response:?}");
        assert!(!debug.contains("Bearer secret"));
        assert!(!debug.contains("session=secret"));
        assert!(!debug.contains("\"token\""));
        assert!(debug.contains("<redacted>"));
        assert!(debug.contains("body_len"));
    }

    #[test]
    fn header_lookup_is_case_insensitive() {
        let request = HttpRequest::get("https://example.test").header("X-Trace", "abc");
        assert_eq!(request.header_value("x-trace"), Some("abc"));
        let response = HttpResponse::new(
            200,
            [("Retry-After".to_string(), "7".to_string())],
            Vec::new(),
        );
        assert_eq!(response.header("retry-after"), Some("7"));
        assert!(response.is_success());
    }
}
