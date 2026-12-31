// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Provider sign-in flows (API key, OAuth 2.0 Device Code, browser code paste).
//!
//! Device code follows RFC 8628 and is safe over SSH because the user completes
//! verification on any browser while this process only polls a token endpoint.
//! Tokens are returned to callers for storage in the existing credential store;
//! callers must not log or persist them in transcripts.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ProviderError;
use crate::transport::{HttpRequest, HttpTransport};

/// Supported sign-in methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectMethod {
    /// Paste or pass an API key.
    ApiKey,
    /// OAuth 2.0 Device Authorization Grant (RFC 8628).
    DeviceCode,
    /// Browser-based PKCE/redirect or code paste flow.
    Browser,
}

impl ConnectMethod {
    /// Parse a user-facing method name.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "api_key" | "apikey" | "key" => Some(Self::ApiKey),
            "device_code" | "device" | "oauth_device" | "device-code" => Some(Self::DeviceCode),
            "browser" | "pkce" | "oauth_browser" => Some(Self::Browser),
            _ => None,
        }
    }

    /// Stable wire/config label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ApiKey => "api_key",
            Self::DeviceCode => "device_code",
            Self::Browser => "browser",
        }
    }
}

/// Provider-declared OAuth/device settings used by the generic sign-in flow.
///
/// This is intentionally data-driven so official provider endpoints can be added
/// to the catalog without embedding provider-specific SDKs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct OAuthConfig {
    /// OAuth client identifier for the official third-party app flow.
    #[serde(default)]
    pub client_id: String,
    /// Device authorization endpoint (RFC 8628).
    #[serde(default)]
    pub device_authorization_url: Option<String>,
    /// Authorization endpoint for browser/PKCE flow.
    #[serde(default)]
    pub authorization_url: Option<String>,
    /// Token endpoint.
    #[serde(default)]
    pub token_url: Option<String>,
    /// Optional scope string.
    #[serde(default)]
    pub scope: Option<String>,
    /// Optional audience.
    #[serde(default)]
    pub audience: Option<String>,
    /// Optional redirect URI used by browser/code-paste flows.
    #[serde(default)]
    pub redirect_uri: Option<String>,
}

impl OAuthConfig {
    /// Whether device-code sign-in is configured.
    #[must_use]
    pub fn supports_device_code(&self) -> bool {
        !self.client_id.trim().is_empty()
            && self
                .device_authorization_url
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty())
            && self
                .token_url
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty())
    }

    /// Whether browser/PKCE sign-in is configured.
    #[must_use]
    pub fn supports_browser(&self) -> bool {
        !self.client_id.trim().is_empty()
            && self
                .authorization_url
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty())
            && self
                .token_url
                .as_deref()
                .is_some_and(|v| !v.trim().is_empty())
    }
}

/// Response from the device authorization endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceAuthorization {
    /// Opaque device code used for polling.
    pub device_code: String,
    /// Short code shown to the user.
    pub user_code: String,
    /// URL where the user verifies the code.
    pub verification_uri: String,
    /// Optional URL with code prefilled.
    #[serde(default)]
    pub verification_uri_complete: Option<String>,
    /// Poll interval in seconds.
    #[serde(default = "default_interval")]
    pub interval: u64,
    /// Lifetime in seconds.
    #[serde(default = "default_expires_in")]
    pub expires_in: u64,
}

fn default_interval() -> u64 {
    5
}
fn default_expires_in() -> u64 {
    600
}

/// Successful token response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthToken {
    /// Access token to store in the credential store.
    pub access_token: String,
    /// Token type, usually `bearer`.
    #[serde(default)]
    pub token_type: Option<String>,
    /// Optional refresh token.
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Optional scope.
    #[serde(default)]
    pub scope: Option<String>,
}

/// Poll result for device-code flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicePoll {
    /// User has not completed authorization yet.
    Pending {
        /// Suggested next poll interval in seconds.
        interval: u64,
    },
    /// Server asked to slow down.
    SlowDown {
        /// Suggested next poll interval in seconds.
        interval: u64,
    },
    /// Authorization completed.
    Authorized(OAuthToken),
    /// User denied or code expired.
    Terminal {
        /// OAuth error code.
        error: String,
        /// Safe description.
        description: String,
    },
}

fn redact_oauth_error(body: &str) -> String {
    // Never return raw body as it may contain tokens; parse known fields only.
    if let Ok(value) = serde_json::from_str::<Value>(body) {
        let error = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("oauth_error");
        let desc = match error {
            "authorization_pending" => "authorization pending",
            "slow_down" => "slow down",
            "access_denied" => "access denied",
            "expired_token" => "device code expired",
            "invalid_grant" => "invalid or expired grant",
            "invalid_client" => "invalid client configuration",
            "invalid_request" => "invalid request",
            "unauthorized_client" => "client is not authorized",
            "unsupported_grant_type" => "unsupported grant type",
            _ => "authorization failed",
        };
        return format!("{error}: {desc}");
    }
    "authorization request failed".to_string()
}

fn validate_oauth_endpoint(name: &str, url: &str) -> Result<(), ProviderError> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(ProviderError::InvalidConfig(format!("missing {name}")));
    }
    let lower = trimmed.to_ascii_lowercase();
    let (scheme, rest) = if let Some(rest) = lower.strip_prefix("https://") {
        ("https", rest)
    } else if let Some(rest) = lower.strip_prefix("http://") {
        ("http", rest)
    } else {
        return Err(ProviderError::InvalidConfig(format!(
            "{name} must use https (or http for loopback)"
        )));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let host = if let Some(bracketed) = host.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or(bracketed)
    } else {
        host.rsplit_once(':')
            .filter(|(name, port)| !name.is_empty() && port.chars().all(|c| c.is_ascii_digit()))
            .map(|(name, _)| name)
            .unwrap_or(host)
    };
    let is_loopback = matches!(host, "localhost" | "127.0.0.1" | "::1" | "0.0.0.0");
    match scheme {
        "https" => Ok(()),
        "http" if is_loopback => Ok(()),
        _ => Err(ProviderError::InvalidConfig(format!(
            "{name} must use https (or http for loopback)"
        ))),
    }
}

fn form_encode(pairs: &[(&str, &str)]) -> String {
    fn enc(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for b in s.bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    out.push(char::from(b));
                }
                b' ' => out.push('+'),
                _ => {
                    out.push('%');
                    out.push(char::from(b"0123456789ABCDEF"[(b >> 4) as usize]));
                    out.push(char::from(b"0123456789ABCDEF"[(b & 0x0F) as usize]));
                }
            }
        }
        out
    }
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn post_form(url: &str, pairs: &[(&str, &str)]) -> HttpRequest {
    HttpRequest::post(
        url.to_string(),
        form_encode(pairs).into_bytes(),
        "application/x-www-form-urlencoded",
    )
    .header("accept", "application/json")
}

/// Start an RFC 8628 device authorization request.
///
/// # Errors
///
/// Returns an error when the provider response is missing required fields or
/// the endpoint returns a non-success status.
pub async fn start_device_authorization(
    transport: &dyn HttpTransport,
    config: &OAuthConfig,
) -> Result<DeviceAuthorization, ProviderError> {
    let endpoint = config
        .device_authorization_url
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| {
            ProviderError::InvalidConfig("missing device_authorization_url".to_string())
        })?;
    let token_url = config
        .token_url
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| ProviderError::InvalidConfig("missing token_url".to_string()))?;
    validate_oauth_endpoint("device_authorization_url", endpoint)?;
    validate_oauth_endpoint("token_url", token_url)?;
    if config.client_id.trim().is_empty() {
        return Err(ProviderError::InvalidConfig(
            "missing client_id".to_string(),
        ));
    }
    let mut pairs: Vec<(&str, &str)> = vec![("client_id", config.client_id.as_str())];
    if let Some(scope) = config.scope.as_deref().filter(|v| !v.trim().is_empty()) {
        pairs.push(("scope", scope));
    }
    if let Some(audience) = config.audience.as_deref().filter(|v| !v.trim().is_empty()) {
        pairs.push(("audience", audience));
    }
    let response = transport.send(post_form(endpoint, &pairs)).await?;
    let body = response.body_text();
    if !response.is_success() {
        return Err(ProviderError::InvalidResponse(redact_oauth_error(&body)));
    }
    let parsed: DeviceAuthorization = serde_json::from_str(&body).map_err(|_| {
        ProviderError::InvalidResponse("invalid device authorization response".to_string())
    })?;
    if parsed.device_code.trim().is_empty()
        || parsed.user_code.trim().is_empty()
        || parsed.verification_uri.trim().is_empty()
    {
        return Err(ProviderError::InvalidResponse(
            "device authorization response missing required fields".to_string(),
        ));
    }
    Ok(parsed)
}

/// Poll the token endpoint once for a device-code flow.
///
/// # Errors
///
/// Returns an error only for transport failures or malformed success responses.
/// OAuth protocol errors are mapped to [`DevicePoll`].
pub async fn poll_device_token(
    transport: &dyn HttpTransport,
    config: &OAuthConfig,
    device_code: &str,
    current_interval: u64,
) -> Result<DevicePoll, ProviderError> {
    let endpoint = config
        .token_url
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| ProviderError::InvalidConfig("missing token_url".to_string()))?;
    validate_oauth_endpoint("token_url", endpoint)?;
    if config.client_id.trim().is_empty() || device_code.trim().is_empty() {
        return Err(ProviderError::InvalidConfig(
            "missing client_id or device_code".to_string(),
        ));
    }
    let pairs: Vec<(&str, &str)> = vec![
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ("device_code", device_code),
        ("client_id", config.client_id.as_str()),
    ];
    let response = transport.send(post_form(endpoint, &pairs)).await?;
    let body = response.body_text();
    let value: Value =
        serde_json::from_str(&body).unwrap_or_else(|_| Value::Object(Default::default()));
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return match error {
            "authorization_pending" => Ok(DevicePoll::Pending {
                interval: current_interval.max(1),
            }),
            "slow_down" => Ok(DevicePoll::SlowDown {
                interval: current_interval.max(1).saturating_add(5),
            }),
            "access_denied" | "expired_token" | "invalid_grant" => Ok(DevicePoll::Terminal {
                error: error.to_string(),
                description: redact_oauth_error(&body),
            }),
            _ => Ok(DevicePoll::Terminal {
                error: error.to_string(),
                description: redact_oauth_error(&body),
            }),
        };
    }
    if !response.is_success() {
        return Err(ProviderError::InvalidResponse(redact_oauth_error(&body)));
    }
    let access_token = value
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| {
            ProviderError::InvalidResponse("token response missing access_token".to_string())
        })?
        .to_string();
    Ok(DevicePoll::Authorized(OAuthToken {
        access_token,
        token_type: value
            .get("token_type")
            .and_then(Value::as_str)
            .map(str::to_string),
        refresh_token: value
            .get("refresh_token")
            .and_then(Value::as_str)
            .map(str::to_string),
        scope: value
            .get("scope")
            .and_then(Value::as_str)
            .map(str::to_string),
    }))
}

/// Exchange a browser authorization code for a token.
///
/// This supports code-paste/browser PKCE flows where the user completes auth in
/// a browser and pastes the resulting code back into fcode.
///
/// # Errors
///
/// Returns an error on transport failure or missing access token.
pub async fn exchange_authorization_code(
    transport: &dyn HttpTransport,
    config: &OAuthConfig,
    code: &str,
    code_verifier: Option<&str>,
    redirect_uri: Option<&str>,
) -> Result<OAuthToken, ProviderError> {
    let endpoint = config
        .token_url
        .as_deref()
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| ProviderError::InvalidConfig("missing token_url".to_string()))?;
    validate_oauth_endpoint("token_url", endpoint)?;
    if let Some(auth_url) = config
        .authorization_url
        .as_deref()
        .filter(|v| !v.trim().is_empty())
    {
        validate_oauth_endpoint("authorization_url", auth_url)?;
    }
    if let Some(redirect_uri) = redirect_uri.filter(|v| !v.trim().is_empty()) {
        validate_oauth_endpoint("redirect_uri", redirect_uri)?;
    } else if let Some(redirect_uri) = config
        .redirect_uri
        .as_deref()
        .filter(|v| !v.trim().is_empty())
    {
        validate_oauth_endpoint("redirect_uri", redirect_uri)?;
    }
    if config.client_id.trim().is_empty() || code.trim().is_empty() {
        return Err(ProviderError::InvalidConfig(
            "missing client_id or code".to_string(),
        ));
    }
    let mut pairs: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", code.trim()),
        ("client_id", config.client_id.as_str()),
    ];
    let redirect = redirect_uri.filter(|v| !v.trim().is_empty()).or(config
        .redirect_uri
        .as_deref()
        .filter(|v| !v.trim().is_empty()));
    if let Some(redirect_uri) = redirect {
        pairs.push(("redirect_uri", redirect_uri));
    }
    if let Some(verifier) = code_verifier.filter(|v| !v.trim().is_empty()) {
        pairs.push(("code_verifier", verifier));
    }
    let response = transport.send(post_form(endpoint, &pairs)).await?;
    let body = response.body_text();
    if !response.is_success() {
        return Err(ProviderError::InvalidResponse(redact_oauth_error(&body)));
    }
    let value: Value = serde_json::from_str(&body)
        .map_err(|_| ProviderError::InvalidResponse("invalid token response".to_string()))?;
    let access_token = value
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty())
        .ok_or_else(|| {
            ProviderError::InvalidResponse("token response missing access_token".to_string())
        })?
        .to_string();
    Ok(OAuthToken {
        access_token,
        token_type: value
            .get("token_type")
            .and_then(Value::as_str)
            .map(str::to_string),
        refresh_token: value
            .get("refresh_token")
            .and_then(Value::as_str)
            .map(str::to_string),
        scope: value
            .get("scope")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

/// Helper for selecting method from catalog auth modes.
#[must_use]
pub fn supported_methods(auth_modes: &[String], oauth: Option<&OAuthConfig>) -> Vec<ConnectMethod> {
    let mut out = Vec::new();
    let has = |needle: &str| {
        auth_modes.iter().any(|mode| {
            mode.eq_ignore_ascii_case(needle)
                || mode.eq_ignore_ascii_case(&needle.replace('_', "-"))
        })
    };
    if has("api_key") || auth_modes.is_empty() {
        out.push(ConnectMethod::ApiKey);
    }
    let oauth = oauth.cloned().unwrap_or_default();
    if has("device_code") || has("oauth_device") || oauth.supports_device_code() {
        out.push(ConnectMethod::DeviceCode);
    }
    if has("browser") || has("pkce") || has("oauth_browser") || oauth.supports_browser() {
        out.push(ConnectMethod::Browser);
    }
    out.sort_by_key(|m| match m {
        ConnectMethod::DeviceCode => 0,
        ConnectMethod::Browser => 1,
        ConnectMethod::ApiKey => 2,
    });
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{HttpResponse, HttpTransport};
    use async_trait::async_trait;
    use std::sync::Mutex;

    struct MockTransport {
        responses: Mutex<Vec<HttpResponse>>,
        seen: Mutex<Vec<HttpRequest>>,
    }

    impl MockTransport {
        fn new(responses: Vec<HttpResponse>) -> Self {
            Self {
                responses: Mutex::new(responses),
                seen: Mutex::new(Vec::new()),
            }
        }
        fn seen(&self) -> Vec<HttpRequest> {
            self.seen.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl HttpTransport for MockTransport {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, ProviderError> {
            self.seen.lock().unwrap().push(request);
            let mut guard = self.responses.lock().unwrap();
            if guard.is_empty() {
                return Err(ProviderError::Transport("no mock response".to_string()));
            }
            Ok(guard.remove(0))
        }
    }

    fn cfg() -> OAuthConfig {
        OAuthConfig {
            client_id: "client-123".to_string(),
            device_authorization_url: Some("https://issuer.test/device/code".to_string()),
            authorization_url: Some("https://issuer.test/authorize".to_string()),
            token_url: Some("https://issuer.test/token".to_string()),
            scope: Some("openid profile".to_string()),
            audience: None,
            redirect_uri: Some("https://app.example.test/callback".to_string()),
        }
    }

    #[tokio::test]
    async fn device_code_start_returns_verification_info() {
        let transport = MockTransport::new(vec![HttpResponse::new(
            200,
            vec![("content-type".to_string(), "application/json".to_string())],
            br#"{"device_code":"dev-secret","user_code":"ABCD-EFGH","verification_uri":"https://issuer.test/verify","verification_uri_complete":"https://issuer.test/verify?user_code=ABCD-EFGH","interval":2,"expires_in":600}"#.to_vec(),
        )]);
        let auth = start_device_authorization(&transport, &cfg())
            .await
            .expect("start");
        assert_eq!(auth.user_code, "ABCD-EFGH");
        assert_eq!(auth.verification_uri, "https://issuer.test/verify");
        assert_eq!(auth.interval, 2);
        let req = &transport.seen()[0];
        assert_eq!(req.url, "https://issuer.test/device/code");
        let body = String::from_utf8(req.body.clone()).unwrap();
        assert!(body.contains("client_id=client-123"));
        assert!(body.contains("scope=openid+profile"));
        // response contains device_code but caller stores it; debug/logging must not happen.
    }

    #[tokio::test]
    async fn device_code_poll_handles_pending_slowdown_and_success() {
        let transport = MockTransport::new(vec![
            HttpResponse::new(
                400,
                vec![],
                br#"{"error":"authorization_pending"}"#.to_vec(),
            ),
            HttpResponse::new(400, vec![], br#"{"error":"slow_down"}"#.to_vec()),
            HttpResponse::new(
                200,
                vec![],
                br#"{"access_token":"tok-secret","token_type":"bearer"}"#.to_vec(),
            ),
        ]);
        let cfg = cfg();
        let p1 = poll_device_token(&transport, &cfg, "dev-secret", 2)
            .await
            .unwrap();
        assert!(matches!(p1, DevicePoll::Pending { interval: 2 }));
        let p2 = poll_device_token(&transport, &cfg, "dev-secret", 2)
            .await
            .unwrap();
        assert!(matches!(p2, DevicePoll::SlowDown { interval: 7 }));
        let p3 = poll_device_token(&transport, &cfg, "dev-secret", 7)
            .await
            .unwrap();
        match p3 {
            DevicePoll::Authorized(tok) => assert_eq!(tok.access_token, "tok-secret"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn device_code_poll_terminal_error_is_redacted() {
        let transport = MockTransport::new(vec![HttpResponse::new(
            400,
            vec![],
            br#"{"error":"access_denied","error_description":"nope"}"#.to_vec(),
        )]);
        let p = poll_device_token(&transport, &cfg(), "dev-secret", 5)
            .await
            .unwrap();
        match p {
            DevicePoll::Terminal { error, .. } => assert_eq!(error, "access_denied"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn browser_code_exchange_sends_verifier_and_returns_token() {
        let transport = MockTransport::new(vec![HttpResponse::new(
            200,
            vec![],
            br#"{"access_token":"browser-secret","token_type":"Bearer"}"#.to_vec(),
        )]);
        let tok = exchange_authorization_code(
            &transport,
            &cfg(),
            "auth-code-123",
            Some("verifier-456"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(tok.access_token, "browser-secret");
        let req = &transport.seen()[0];
        let body = String::from_utf8(req.body.clone()).unwrap();
        assert!(body.contains("grant_type=authorization_code"));
        assert!(body.contains("code=auth-code-123"));
        assert!(body.contains("code_verifier=verifier-456"));
        assert!(body.contains("redirect_uri=https%3A%2F%2Fapp.example.test%2Fcallback"));
    }

    #[test]
    fn supported_methods_respects_catalog_modes() {
        let modes = vec!["api_key".to_string(), "oauth_device".to_string()];
        let got = supported_methods(&modes, None);
        assert_eq!(got, vec![ConnectMethod::DeviceCode, ConnectMethod::ApiKey]);
    }

    #[tokio::test]
    async fn device_code_poll_treats_http_200_oauth_error_as_pending() {
        let transport = MockTransport::new(vec![HttpResponse {
            status: 200,
            headers: Default::default(),
            body: br#"{"error":"authorization_pending","error_description":"still waiting"}"#
                .to_vec(),
        }]);
        let poll = poll_device_token(&transport, &cfg(), "dev-123", 2)
            .await
            .expect("poll");
        assert_eq!(poll, DevicePoll::Pending { interval: 2 });
    }

    #[tokio::test]
    async fn oauth_endpoints_require_https_except_loopback() {
        let mut insecure = cfg();
        insecure.token_url = Some("http://example.com/token".to_string());
        let transport = MockTransport::new(vec![]);
        let err = poll_device_token(&transport, &insecure, "dev-123", 2)
            .await
            .expect_err("must reject insecure endpoint");
        assert!(err.to_string().contains("https"));

        let mut loopback = cfg();
        loopback.token_url = Some("http://127.0.0.1:8080/token".to_string());
        loopback.device_authorization_url = Some("http://127.0.0.1:8080/device".to_string());
        let transport = MockTransport::new(vec![HttpResponse::new(
            200,
            vec![],
            br#"{"device_code":"d","user_code":"u","verification_uri":"http://127.0.0.1:8080/v","expires_in":600,"interval":5}"#.to_vec(),
        )]);
        let ok = start_device_authorization(&transport, &loopback).await;
        assert!(ok.is_ok());

        let mut ipv6 = cfg();
        ipv6.token_url = Some("http://[::1]:8080/token".to_string());
        ipv6.device_authorization_url = Some("http://[::1]:8080/device".to_string());
        let transport = MockTransport::new(vec![HttpResponse::new(
            200,
            vec![],
            br#"{"device_code":"d","user_code":"u","verification_uri":"http://[::1]:8080/v","expires_in":600,"interval":5}"#.to_vec(),
        )]);
        let ok = start_device_authorization(&transport, &ipv6).await;
        assert!(ok.is_ok());
    }
}
