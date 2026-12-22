// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Native Google Vertex AI endpoint builder and pure-Rust ADC/OAuth2 auth.
//!
//! Vertex AI uses Google Cloud Application Default Credentials instead of a
//! static API key. Three credential sources are supported without any Python
//! or LiteLLM dependency:
//!
//! 1. `GOOGLE_APPLICATION_CREDENTIALS` pointing at a service-account JSON key
//!    (signed JWT bearer exchange),
//! 2. `~/.config/gcloud/application_default_credentials.json` (`authorized_user`
//!    refresh-token exchange),
//! 3. the `gcloud auth application-default print-access-token` CLI fallback.
//!
//! Access tokens are cached in memory and refreshed shortly before expiry.

use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use serde_json::Value;

use crate::error::ProviderError;
use crate::transport::{HttpRequest, HttpTransport};

/// Vertex AI global endpoint host.
pub const VERTEX_GLOBAL_HOST: &str = "https://aiplatform.googleapis.com";
/// Default Google OAuth2 token endpoint.
pub const DEFAULT_TOKEN_URI: &str = "https://oauth2.googleapis.com/token";
/// OAuth scope required for Vertex AI `generateContent`.
pub const CLOUD_PLATFORM_SCOPE: &str = "https://www.googleapis.com/auth/cloud-platform";
/// Seconds before expiry when a cached token is refreshed.
const REFRESH_MARGIN_SECS: i64 = 60;

/// Build the native Vertex AI `generateContent` endpoint URL.
///
/// `location = "global"` uses `aiplatform.googleapis.com`; regional locations
/// use `{location}-aiplatform.googleapis.com`.
///
/// # Errors
///
/// Returns [`ProviderError::InvalidConfig`] when project, location, or model
/// contain characters that could escape the URL path.
pub fn vertex_url(project: &str, location: &str, model: &str) -> Result<String, ProviderError> {
    let project = project.trim();
    let location = location.trim();
    let model = model.trim();
    if project.is_empty()
        || project == "."
        || project == ".."
        || !project
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
    {
        return Err(ProviderError::InvalidConfig(
            "Vertex project must be a non-empty Google Cloud project id".to_string(),
        ));
    }
    if location.is_empty()
        || location == "."
        || location == ".."
        || !location
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(ProviderError::InvalidConfig(
            "Vertex location must be `global` or a region such as `us-central1`".to_string(),
        ));
    }
    if model.is_empty()
        || model == "."
        || model == ".."
        || model.contains("..")
        || model.contains('/')
        || !model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'@'))
    {
        return Err(ProviderError::InvalidConfig(
            "Vertex model id contains invalid characters".to_string(),
        ));
    }
    let host = if location.eq_ignore_ascii_case("global") {
        VERTEX_GLOBAL_HOST.to_string()
    } else {
        format!("https://{location}-aiplatform.googleapis.com")
    };
    Ok(format!(
        "{host}/v1/projects/{project}/locations/{location}/publishers/google/models/{model}:generateContent"
    ))
}

/// One Google Cloud ADC credential loaded from JSON.
#[derive(Clone)]
pub enum AdcCredential {
    /// Service-account key using RS256 JWT bearer exchange.
    ServiceAccount {
        /// Service account email (`client_email`).
        client_email: String,
        /// PEM-encoded PKCS#8 private key.
        private_key_pem: String,
        /// OAuth token endpoint.
        token_uri: String,
        /// Optional `private_key_id` emitted as `kid`.
        key_id: Option<String>,
    },
    /// Installed-app `authorized_user` refresh-token credential.
    AuthorizedUser {
        /// OAuth client id.
        client_id: String,
        /// OAuth client secret.
        client_secret: String,
        /// Refresh token issued by `gcloud auth application-default login`.
        refresh_token: String,
        /// OAuth token endpoint.
        token_uri: String,
    },
}

impl fmt::Debug for AdcCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self {
            Self::ServiceAccount { .. } => "service_account",
            Self::AuthorizedUser { .. } => "authorized_user",
        };
        formatter
            .debug_struct("AdcCredential")
            .field("kind", &kind)
            .field("secrets", &"<redacted>")
            .finish()
    }
}

impl AdcCredential {
    /// Parse one ADC JSON document.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::InvalidConfig`] for malformed JSON or an
    /// unsupported credential type.
    pub fn from_json(value: &Value) -> Result<Self, ProviderError> {
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let token_uri = value
            .get("token_uri")
            .and_then(Value::as_str)
            .filter(|uri| uri.starts_with("https://"))
            .unwrap_or(DEFAULT_TOKEN_URI)
            .to_string();
        match kind {
            "service_account" => {
                let client_email = required_str(value, "client_email", "service account")?;
                let private_key_pem = required_str(value, "private_key", "service account")?;
                Ok(Self::ServiceAccount {
                    client_email,
                    private_key_pem,
                    token_uri,
                    key_id: value
                        .get("private_key_id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .map(str::to_string),
                })
            }
            "authorized_user" => Ok(Self::AuthorizedUser {
                client_id: required_str(value, "client_id", "authorized user")?,
                client_secret: required_str(value, "client_secret", "authorized user")?,
                refresh_token: required_str(value, "refresh_token", "authorized user")?,
                token_uri,
            }),
            "external_account" | "impersonated_service_account" => {
                Err(ProviderError::InvalidConfig(format!(
                    "Google ADC credential type `{kind}` is not supported; use a service account or authorized_user credential"
                )))
            }
            other => Err(ProviderError::InvalidConfig(format!(
                "unknown Google ADC credential type `{other}`"
            ))),
        }
    }
}

fn required_str(value: &Value, field: &str, label: &str) -> Result<String, ProviderError> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            ProviderError::InvalidConfig(format!("Google {label} credential omitted `{field}`"))
        })
}

#[derive(Clone)]
struct CachedToken {
    token: String,
    expires_at: i64,
}

impl fmt::Debug for CachedToken {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CachedToken")
            .field("token", &"<redacted>")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// In-memory Google Cloud access-token provider with caching.
pub struct VertexAuth {
    credential: Option<AdcCredential>,
    project: Option<String>,
    location: String,
    cached: Arc<Mutex<Option<CachedToken>>>,
    refresh: Arc<tokio::sync::Mutex<()>>,
    gcloud_fallback: bool,
    credential_error: Option<String>,
}

impl fmt::Debug for VertexAuth {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let cached = self
            .cached
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false);
        formatter
            .debug_struct("VertexAuth")
            .field("has_credential", &self.credential.is_some())
            .field("has_project", &self.project.is_some())
            .field("location", &self.location)
            .field("cached", &cached)
            .field("gcloud_fallback", &self.gcloud_fallback)
            .field("credential_error", &self.credential_error.is_some())
            .finish()
    }
}

impl Clone for VertexAuth {
    fn clone(&self) -> Self {
        Self {
            credential: self.credential.clone(),
            project: self.project.clone(),
            location: self.location.clone(),
            cached: Arc::clone(&self.cached),
            refresh: Arc::clone(&self.refresh),
            gcloud_fallback: self.gcloud_fallback,
            credential_error: self.credential_error.clone(),
        }
    }
}

impl VertexAuth {
    /// Load ADC credentials from the environment or the gcloud ADC file.
    ///
    /// Missing credentials do not fail construction; `bearer` fails closed on
    /// first use (or falls back to `gcloud` when available).
    #[must_use]
    pub fn from_env() -> Self {
        let mut credential = None;
        let mut credential_error = None;
        let mut project = env_nonempty("GOOGLE_CLOUD_PROJECT")
            .or_else(|| env_nonempty("VERTEX_PROJECT"))
            .or_else(|| env_nonempty("GCLOUD_PROJECT"));
        let explicit_path = env_nonempty("GOOGLE_APPLICATION_CREDENTIALS");
        let gcloud_fallback = explicit_path.is_none();
        if let Some(path) = explicit_path {
            match read_json_file(&path).and_then(|value| {
                if project.is_none() {
                    project = value
                        .get("project_id")
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty())
                        .map(str::to_string);
                }
                AdcCredential::from_json(&value)
            }) {
                Ok(parsed) => credential = Some(parsed),
                Err(error) => {
                    credential_error = Some(format!(
                        "GOOGLE_APPLICATION_CREDENTIALS is invalid and ambient credentials are not used as a fallback: {error}"
                    ));
                }
            }
        } else {
            for path in adc_candidate_paths() {
                if let Ok(value) = read_json_file(&path) {
                    if project.is_none() {
                        project = value
                            .get("quota_project_id")
                            .and_then(Value::as_str)
                            .filter(|id| !id.is_empty())
                            .map(str::to_string)
                            .or(project);
                    }
                    if let Ok(parsed) = AdcCredential::from_json(&value) {
                        credential = Some(parsed);
                        break;
                    }
                }
            }
        }
        let location = env_nonempty("GOOGLE_CLOUD_LOCATION")
            .or_else(|| env_nonempty("VERTEX_LOCATION"))
            .unwrap_or_else(|| "global".to_string());
        Self {
            credential,
            project,
            location,
            cached: Arc::new(Mutex::new(None)),
            refresh: Arc::new(tokio::sync::Mutex::new(())),
            gcloud_fallback,
            credential_error,
        }
    }

    /// Build an auth source with one explicit credential (tests / callers).
    #[must_use]
    pub fn with_credential(
        credential: AdcCredential,
        project: Option<String>,
        location: impl Into<String>,
    ) -> Self {
        Self {
            credential: Some(credential),
            project,
            location: location.into(),
            cached: Arc::new(Mutex::new(None)),
            refresh: Arc::new(tokio::sync::Mutex::new(())),
            gcloud_fallback: false,
            credential_error: None,
        }
    }

    /// Build an auth source with an explicit pre-issued token and project.
    #[must_use]
    pub fn with_access_token_for_project(
        token: impl Into<String>,
        expires_in_secs: u64,
        project: impl Into<String>,
    ) -> Self {
        let mut auth = Self::with_access_token(token, expires_in_secs);
        auth.project = Some(project.into());
        auth
    }

    /// Build an auth source with an explicit pre-issued access token.
    #[must_use]
    pub fn with_access_token(token: impl Into<String>, expires_in_secs: u64) -> Self {
        let expires_at = jiff::Timestamp::now()
            .as_second()
            .saturating_add(i64::try_from(expires_in_secs).unwrap_or(i64::MAX));
        Self {
            credential: None,
            project: None,
            location: "global".to_string(),
            cached: Arc::new(Mutex::new(Some(CachedToken {
                token: token.into(),
                expires_at,
            }))),
            refresh: Arc::new(tokio::sync::Mutex::new(())),
            gcloud_fallback: false,
            credential_error: None,
        }
    }

    /// Whether a local ADC credential file or environment path is configured.
    #[must_use]
    pub fn has_local_credential(&self) -> bool {
        self.credential.is_some() || self.cached_token().is_some()
    }

    /// Whether a project id is available for Vertex requests.
    #[must_use]
    pub fn has_project(&self) -> bool {
        self.project
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
    }

    /// Project id resolved from project env vars or the credential JSON.
    #[must_use]
    pub fn project(&self) -> Option<&str> {
        self.project.as_deref()
    }

    /// Location resolved from env vars (`global` by default).
    #[must_use]
    pub fn location(&self) -> &str {
        &self.location
    }

    fn cached_token(&self) -> Option<String> {
        let guard = self
            .cached
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = jiff::Timestamp::now().as_second();
        guard
            .as_ref()
            .filter(|entry| entry.expires_at - REFRESH_MARGIN_SECS > now)
            .map(|entry| entry.token.clone())
    }

    fn store_token(&self, token: String, expires_in_secs: u64) {
        let now = jiff::Timestamp::now().as_second();
        let ttl = i64::try_from(expires_in_secs).unwrap_or(3600).max(0);
        let mut guard = self
            .cached
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(CachedToken {
            token,
            expires_at: now.saturating_add(ttl),
        });
    }

    /// Return a valid Bearer token, refreshing it when close to expiry.
    ///
    /// # Errors
    ///
    /// Returns a configuration, transport, HTTP, or response error when no
    /// token can be obtained. Token material is never included in errors.
    pub async fn bearer(&self, transport: &dyn HttpTransport) -> Result<String, ProviderError> {
        if let Some(token) = self.cached_token() {
            return Ok(token);
        }
        let _refresh = self.refresh.lock().await;
        if let Some(token) = self.cached_token() {
            return Ok(token);
        }
        if let Some(error) = &self.credential_error {
            return Err(ProviderError::InvalidConfig(error.clone()));
        }
        if let Some(credential) = &self.credential {
            let (token, expires_in) = exchange_credential(transport, credential).await?;
            self.store_token(token.clone(), expires_in);
            return Ok(token);
        }
        if self.gcloud_fallback {
            let token = gcloud_access_token().await?;
            self.store_token(token.clone(), 3000);
            return Ok(token);
        }
        Err(ProviderError::InvalidConfig(
            "Google Cloud ADC credentials not found: set GOOGLE_APPLICATION_CREDENTIALS, run `gcloud auth application-default login`, or provide an authorized_user ADC file".to_string(),
        ))
    }
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn read_json_file(path: &str) -> Result<Value, ProviderError> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        ProviderError::InvalidConfig(format!("cannot read Google ADC file: {error}"))
    })?;
    serde_json::from_str(&text)
        .map_err(|error| ProviderError::InvalidConfig(format!("invalid Google ADC JSON: {error}")))
}

fn adc_candidate_paths() -> Vec<String> {
    let mut paths = Vec::new();
    if let Some(dir) = env_nonempty("CLOUDSDK_CONFIG") {
        paths.push(format!("{dir}/application_default_credentials.json"));
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = env_nonempty("APPDATA") {
            paths.push(format!(
                "{appdata}\\gcloud\\application_default_credentials.json"
            ));
        }
    }
    if let Some(home) = env_nonempty("HOME").or_else(|| env_nonempty("USERPROFILE")) {
        #[cfg(windows)]
        paths.push(format!(
            "{home}\\AppData\\Roaming\\gcloud\\application_default_credentials.json"
        ));
        paths.push(format!(
            "{home}/.config/gcloud/application_default_credentials.json"
        ));
    }
    paths
}

async fn exchange_credential(
    transport: &dyn HttpTransport,
    credential: &AdcCredential,
) -> Result<(String, u64), ProviderError> {
    let (token_uri, form) = match credential {
        AdcCredential::ServiceAccount {
            client_email,
            private_key_pem,
            token_uri,
            key_id,
        } => {
            let assertion =
                service_account_jwt(client_email, private_key_pem, key_id.as_deref(), token_uri)?;
            (
                token_uri.clone(),
                format!(
                    "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={}",
                    encode_component(&assertion)
                ),
            )
        }
        AdcCredential::AuthorizedUser {
            client_id,
            client_secret,
            refresh_token,
            token_uri,
        } => (
            token_uri.clone(),
            format!(
                "grant_type=refresh_token&client_id={}&client_secret={}&refresh_token={}",
                encode_component(client_id),
                encode_component(client_secret),
                encode_component(refresh_token)
            ),
        ),
    };
    let request = HttpRequest {
        method: "POST".to_string(),
        url: token_uri,
        headers: [
            (
                "content-type".to_string(),
                "application/x-www-form-urlencoded".to_string(),
            ),
            ("accept".to_string(), "application/json".to_string()),
        ]
        .into_iter()
        .collect(),
        body: form.into_bytes(),
    };
    let response = transport.send(request).await?;
    if !response.is_success() {
        return Err(ProviderError::Http {
            provider: crate::ProviderId::Custom("google-vertex".to_string()),
            status: response.status,
            message: "Google OAuth token exchange failed; body withheld".to_string(),
            retry_after_secs: response.header("retry-after").and_then(|value| {
                crate::transport::parse_retry_after(value, jiff::Timestamp::now())
            }),
        });
    }
    let parsed: Value = serde_json::from_slice(&response.body).map_err(|error| {
        ProviderError::InvalidResponse(format!(
            "Google OAuth token response is not JSON ({:?}); body withheld",
            error.classify()
        ))
    })?;
    let token = parsed
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|token| !token.is_empty())
        .ok_or_else(|| {
            ProviderError::InvalidResponse(
                "Google OAuth token response omitted access_token".to_string(),
            )
        })?
        .to_string();
    let expires_in = parsed
        .get("expires_in")
        .and_then(|value| {
            value
                .as_u64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
        .unwrap_or(3600);
    Ok((token, expires_in))
}

fn service_account_jwt(
    client_email: &str,
    private_key_pem: &str,
    key_id: Option<&str>,
    token_uri: &str,
) -> Result<String, ProviderError> {
    let now = jiff::Timestamp::now().as_second();
    let header = match key_id {
        Some(kid) => serde_json::json!({"alg": "RS256", "typ": "JWT", "kid": kid}),
        None => serde_json::json!({"alg": "RS256", "typ": "JWT"}),
    };
    let claims = serde_json::json!({
        "iss": client_email,
        "scope": CLOUD_PLATFORM_SCOPE,
        "aud": token_uri,
        "iat": now,
        "exp": now.saturating_add(3600),
    });
    let header_part = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&header)
            .map_err(|error| ProviderError::InvalidConfig(error.to_string()))?,
    );
    let claims_part = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&claims)
            .map_err(|error| ProviderError::InvalidConfig(error.to_string()))?,
    );
    let signing_input = format!("{header_part}.{claims_part}");
    let key_bytes = pem_body(private_key_pem)?;
    let key_pair = RsaKeyPair::from_pkcs8(&key_bytes).map_err(|_| {
        ProviderError::InvalidConfig(
            "service account private_key is not a valid PKCS#8 RSA key".to_string(),
        )
    })?;
    let rng = SystemRandom::new();
    let mut signature = vec![0u8; key_pair.public().modulus_len()];
    key_pair
        .sign(
            &RSA_PKCS1_SHA256,
            &rng,
            signing_input.as_bytes(),
            &mut signature,
        )
        .map_err(|_| {
            ProviderError::InvalidConfig("failed to sign Google service-account JWT".to_string())
        })?;
    Ok(format!(
        "{signing_input}.{}",
        URL_SAFE_NO_PAD.encode(signature)
    ))
}

fn pem_body(pem: &str) -> Result<Vec<u8>, ProviderError> {
    let mut base64 = String::new();
    let mut inside = false;
    for line in pem.lines() {
        let line = line.trim();
        if line.starts_with("-----BEGIN") && line.contains("PRIVATE KEY-----") {
            inside = true;
            continue;
        }
        if line.starts_with("-----END") && line.contains("PRIVATE KEY-----") {
            break;
        }
        if inside {
            base64.push_str(line);
        }
    }
    if base64.is_empty() {
        return Err(ProviderError::InvalidConfig(
            "service account private_key PEM block not found".to_string(),
        ));
    }
    STANDARD.decode(base64).map_err(|_| {
        ProviderError::InvalidConfig(
            "service account private_key PEM is not valid base64".to_string(),
        )
    })
}

fn encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            other => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{other:02X}");
            }
        }
    }
    out
}

async fn gcloud_access_token() -> Result<String, ProviderError> {
    let output = tokio::time::timeout(
        Duration::from_secs(15),
        tokio::process::Command::new("gcloud")
            .args(["auth", "application-default", "print-access-token"])
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| {
        ProviderError::InvalidConfig(
            "`gcloud auth application-default print-access-token` timed out after 15s".to_string(),
        )
    })?
    .map_err(|_| {
        ProviderError::InvalidConfig(
            "Google Cloud ADC credentials not found and `gcloud` is not installed".to_string(),
        )
    })?;
    if !output.status.success() {
        return Err(ProviderError::InvalidConfig(
            "`gcloud auth application-default print-access-token` failed; run `gcloud auth application-default login`".to_string(),
        ));
    }
    let token = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if token.is_empty() {
        return Err(ProviderError::InvalidConfig(
            "`gcloud auth application-default print-access-token` returned an empty token"
                .to_string(),
        ));
    }
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_url_builds_global_and_regional_endpoints() {
        assert_eq!(
            vertex_url("demo-project", "global", "gemini-4-neon").expect("url"),
            "https://aiplatform.googleapis.com/v1/projects/demo-project/locations/global/publishers/google/models/gemini-4-neon:generateContent"
        );
        assert_eq!(
            vertex_url("demo-project", "europe-west4", "gemini-4-hydrogen").expect("url"),
            "https://europe-west4-aiplatform.googleapis.com/v1/projects/demo-project/locations/europe-west4/publishers/google/models/gemini-4-hydrogen:generateContent"
        );
        assert!(vertex_url("", "global", "gemini-4-neon").is_err());
        assert!(vertex_url("demo", "global", "../evil").is_err());
        assert!(vertex_url("demo", "us/central", "gemini-4-neon").is_err());
        assert!(vertex_url("..", "global", "gemini-4-neon").is_err());
        assert!(vertex_url(".", "global", "gemini-4-neon").is_err());
    }

    #[test]
    fn parses_adc_credentials_and_rejects_unsupported() {
        let user = serde_json::json!({
            "type": "authorized_user",
            "client_id": "cid",
            "client_secret": "secret",
            "refresh_token": "refresh",
            "token_uri": "https://oauth2.googleapis.com/token"
        });
        assert!(matches!(
            AdcCredential::from_json(&user).expect("cred"),
            AdcCredential::AuthorizedUser { .. }
        ));
        let external = serde_json::json!({"type": "external_account"});
        assert!(AdcCredential::from_json(&external).is_err());
    }

    #[test]
    fn cached_access_token_short_circuits_exchange() {
        let auth = VertexAuth::with_access_token("ya29.test", 3600);
        assert_eq!(auth.cached_token().as_deref(), Some("ya29.test"));
        assert!(auth.has_local_credential());
    }

    #[test]
    fn project_readiness_requires_a_project_id() {
        let token_only = VertexAuth::with_access_token("ya29.test", 3600);
        assert!(!token_only.has_project());
        assert!(token_only.has_local_credential());
        let credential = AdcCredential::AuthorizedUser {
            client_id: "cid".to_string(),
            client_secret: "secret".to_string(),
            refresh_token: "refresh".to_string(),
            token_uri: DEFAULT_TOKEN_URI.to_string(),
        };
        let with_project =
            VertexAuth::with_credential(credential, Some("demo-project".to_string()), "global");
        assert!(with_project.has_project());
    }

    #[test]
    fn debug_output_redacts_vertex_secrets() {
        let credential = AdcCredential::from_json(&serde_json::json!({
            "type": "authorized_user",
            "client_id": "cid",
            "client_secret": "super-secret-client",
            "refresh_token": "super-secret-refresh",
            "token_uri": "https://oauth2.googleapis.com/token"
        }))
        .expect("credential");
        let debug = format!("{credential:?}");
        assert!(!debug.contains("super-secret"));
        let auth = VertexAuth::with_access_token("ya29.super-secret", 3600).clone();
        let debug = format!("{auth:?}");
        assert!(!debug.contains("ya29.super-secret"));
    }

    #[test]
    fn clone_shares_the_vertex_token_cache() {
        let auth = VertexAuth::with_access_token("ya29.shared", 3600);
        let cloned = auth.clone();
        auth.store_token("ya29.refreshed".to_string(), 3600);
        assert_eq!(cloned.cached_token().as_deref(), Some("ya29.refreshed"));
        cloned.store_token("ya29.back".to_string(), 3600);
        assert_eq!(auth.cached_token().as_deref(), Some("ya29.back"));
    }
}
