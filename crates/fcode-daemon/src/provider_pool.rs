// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Live provider/key pool registry used by the daemon.
//!
//! The registry is rebuilt atomically from the on-disk [`ProvidersDocument`]
//! plus the daemon environment. It never echoes key material: only masked
//! summaries leave this module.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use fcode_core::CoreError;
use fcode_provider::config_store::{ProvidersDocument, StoredKeyEntry};
use fcode_provider::key_pool::{
    KeyHealth, KeyPool, KeySource, KeySummary, PoolKeyEntry, RotationStrategy, SelectedKey,
};
use fcode_provider::{HttpRequest, HttpTransport, VULTR_BASE_URL, WireKind};
use jiff::Timestamp;
use serde_json::{Value, json};

const DEFAULT_COOLDOWN_SECS: u64 = 15;
const DEFAULT_KEY_ID: &str = "default";
const DEFAULT_KEY_NAME: &str = "Default Env Key";

/// `(provider id, env var, canonical base_url)` for the built-in provider.
const BUILTINS: [(&str, &str, &str); 1] = [("vultr", "VULTR_INFERENCE_API_KEY", VULTR_BASE_URL)];

fn lookup_env(name: &str, env_keys: &BTreeMap<String, String>) -> Option<String> {
    env_keys
        .get(name)
        .cloned()
        .or_else(|| std::env::var(name).ok())
        .filter(|v| !v.trim().is_empty())
}

/// Resolve one env var with explicit precedence: map entries (already
/// resolved by the caller) win over the process environment.
fn default_entry(env_name: &str, env_keys: &BTreeMap<String, String>) -> Option<PoolKeyEntry> {
    let source = if let Some(secret) = env_keys.get(env_name).filter(|v| !v.trim().is_empty()) {
        KeySource::Literal(secret.clone())
    } else if std::env::var(env_name)
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
    {
        KeySource::Env(env_name.to_string())
    } else {
        return None;
    };
    Some(PoolKeyEntry::new(DEFAULT_KEY_ID, DEFAULT_KEY_NAME, source))
}

fn parse_rotation(raw: Option<&str>) -> RotationStrategy {
    match raw.unwrap_or("round_robin") {
        "priority_failover" | "priority" => RotationStrategy::PriorityFailover,
        "least_used" => RotationStrategy::LeastUsed,
        _ => RotationStrategy::RoundRobin,
    }
}

fn entry_from_stored(
    stored: &StoredKeyEntry,
    env_keys: &BTreeMap<String, String>,
) -> Option<PoolKeyEntry> {
    let source = if let Some(key) = stored
        .api_key
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        KeySource::Literal(key.to_string())
    } else {
        let env_name = stored
            .api_key_env
            .as_deref()
            .filter(|v| !v.trim().is_empty())?;
        if let Some(value) = lookup_env(env_name, env_keys) {
            KeySource::Literal(value)
        } else {
            KeySource::Env(env_name.to_string())
        }
    };

    let mut entry = PoolKeyEntry::new(stored.id.clone(), stored.name.clone(), source);
    entry.enabled = stored.enabled;
    entry.priority = stored.priority;
    entry.weight = stored.weight.max(1);
    Some(entry)
}

fn build_pool(
    rotation: RotationStrategy,
    cooldown_secs: u64,
    stored_keys: &[StoredKeyEntry],
    default_env: Option<&str>,
    env_keys: &BTreeMap<String, String>,
) -> KeyPool {
    let pool = KeyPool::new(rotation, cooldown_secs, Vec::new());

    for stored in stored_keys {
        if let Some(entry) = entry_from_stored(stored, env_keys) {
            pool.add_key(entry);
        }
    }

    if stored_keys.is_empty()
        && let Some(env_name) = default_env
        && let Some(entry) = default_entry(env_name, env_keys)
    {
        pool.add_key(entry);
    }

    pool
}

#[derive(Clone)]
struct PoolEntry {
    pool: KeyPool,
    rotation: RotationStrategy,
    local: bool,
}

fn build_registry(
    doc: &ProvidersDocument,
    env_keys: &BTreeMap<String, String>,
) -> BTreeMap<String, PoolEntry> {
    let mut pools = BTreeMap::new();

    for (id, env_name, _base_url) in BUILTINS {
        let pool = build_pool(
            RotationStrategy::RoundRobin,
            DEFAULT_COOLDOWN_SECS,
            &[],
            Some(env_name),
            env_keys,
        );
        pools.insert(
            id.to_string(),
            PoolEntry {
                pool,
                rotation: RotationStrategy::RoundRobin,
                local: false,
            },
        );
    }

    for (id, provider) in &doc.providers {
        let rotation = parse_rotation(provider.rotation.as_deref());
        let cooldown_secs = provider.cooldown_base_secs.unwrap_or(DEFAULT_COOLDOWN_SECS);
        let keys = provider.keys.as_slice();

        let fallback_env = provider.api_key_env.as_deref().or_else(|| {
            BUILTINS
                .iter()
                .find(|(b, _, _)| b == id)
                .map(|(_, e, _)| *e)
        });

        let pool = build_pool(rotation, cooldown_secs, keys, fallback_env, env_keys);
        pools.insert(
            id.clone(),
            PoolEntry {
                pool,
                rotation,
                local: crate::provider_backend::is_loopback_base(&provider.base_url),
            },
        );
    }

    pools
}

/// Thread-safe registry of provider key pools supporting live hot-reload.
#[derive(Clone)]
pub struct ProviderPoolRegistry {
    pools: Arc<RwLock<BTreeMap<String, PoolEntry>>>,
}

impl ProviderPoolRegistry {
    /// Build a registry from a persisted [`ProvidersDocument`] and resolved env vars.
    #[must_use]
    pub fn from_document_and_env(
        doc: &ProvidersDocument,
        env_keys: &BTreeMap<String, String>,
    ) -> Self {
        Self {
            pools: Arc::new(RwLock::new(build_registry(doc, env_keys))),
        }
    }

    /// Atomically replace all pools without restarting the daemon, preserving
    /// active per-key cooldown/health across unchanged key ids.
    pub fn reload_from(&self, doc: &ProvidersDocument, env_keys: &BTreeMap<String, String>) {
        let next = build_registry(doc, env_keys);
        let mut guard = match self.pools.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        for (provider_id, new_entry) in &next {
            if let Some(old_entry) = guard.get(provider_id) {
                new_entry.pool.carry_health_from(&old_entry.pool);
            }
        }
        *guard = next;
    }

    /// Return a cloned [`KeyPool`] handle for `provider_id`.
    #[must_use]
    pub fn pool(&self, provider_id: &str) -> Option<KeyPool> {
        let guard = match self.pools.read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.get(provider_id).map(|entry| entry.pool.clone())
    }

    /// Return masked summaries for every key registered under `provider_id`.
    #[must_use]
    pub fn summaries(&self, provider_id: &str) -> Vec<KeySummary> {
        let now = Timestamp::now();
        self.pool(provider_id)
            .map(|pool| pool.summaries(now))
            .unwrap_or_default()
    }

    /// Return the active [`RotationStrategy`] for `provider_id`.
    #[must_use]
    pub fn rotation(&self, provider_id: &str) -> RotationStrategy {
        let guard = match self.pools.read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard
            .get(provider_id)
            .map(|entry| entry.rotation)
            .unwrap_or(RotationStrategy::RoundRobin)
    }

    /// Provider IDs with at least one healthy selectable key (or local loopback).
    #[must_use]
    pub fn ready_provider_ids(&self) -> Vec<String> {
        let now = Timestamp::now();
        let guard = match self.pools.read() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };

        guard
            .iter()
            .filter(|(_id, entry)| {
                entry.local
                    || entry
                        .pool
                        .summaries(now)
                        .iter()
                        .any(|summary| matches!(summary.health, KeyHealth::Healthy))
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Pick one selectable key secret from `provider_id` when available.
    #[must_use]
    pub fn select_key(&self, provider_id: &str) -> Option<SelectedKey> {
        self.pool(provider_id)?.select_key(Timestamp::now())
    }
}

/// Resolve an environment key from `env_keys` or process environment.
#[must_use]
pub fn resolve_env_secret(name: &str, env_keys: &BTreeMap<String, String>) -> Option<String> {
    lookup_env(name, env_keys)
}

fn build_probe_request(base_url: &str, wire: WireKind, secret: &str) -> HttpRequest {
    let base = base_url.trim_end_matches('/');
    match wire {
        WireKind::AnthropicMessages => HttpRequest::get(format!("{base}/models"))
            .header("x-api-key", secret)
            .header("anthropic-version", "2023-06-01"),
        WireKind::GeminiNative => {
            HttpRequest::get(format!("{base}/models")).header("x-goog-api-key", secret)
        }
        WireKind::OpenAiChat
        | WireKind::OpenAiResponses
        | WireKind::Bedrock
        | WireKind::Vertex
        | WireKind::Azure
        | WireKind::Ollama => HttpRequest::get(format!("{base}/models"))
            .header("authorization", format!("Bearer {secret}")),
    }
}

fn try_extract_model_ids_from_body(body: &str) -> Result<Vec<String>, CoreError> {
    let value = serde_json::from_str::<Value>(body).map_err(|err| {
        CoreError::Backend(format!("model discovery returned invalid JSON: {err}"))
    })?;
    let mut ids = Vec::new();
    // Select a field only when it is a real array: a JSON `null` placeholder
    // such as `{"data": null, "models": [...]}` must fall back to the valid
    // `models` array instead of failing on the `null`.
    if let Some(data) = value
        .get("data")
        .filter(|v| v.is_array())
        .and_then(Value::as_array)
    {
        for entry in data {
            if let Some(id) = entry.get("id").and_then(Value::as_str) {
                ids.push(id.to_string());
            }
        }
    } else if let Some(models) = value
        .get("models")
        .filter(|v| v.is_array())
        .and_then(Value::as_array)
    {
        for entry in models {
            if let Some(name) = entry.get("name").and_then(Value::as_str) {
                ids.push(name.strip_prefix("models/").unwrap_or(name).to_string());
            }
        }
    } else if value.is_object() {
        return Err(CoreError::Backend(
            "model discovery payload missing 'data' or 'models' array".to_string(),
        ));
    } else {
        return Err(CoreError::Backend(
            "model discovery payload must be a JSON object".to_string(),
        ));
    }
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn should_record_failure(status: u16) -> bool {
    status == 401 || status == 403 || status == 429 || status >= 500
}

/// Probe a single selected key and record its health result on `pool`.
///
/// The returned JSON never contains raw key material.
pub async fn probe_provider_key(
    transport: &dyn HttpTransport,
    base_url: &str,
    wire: WireKind,
    key: &SelectedKey,
    pool: Option<&KeyPool>,
) -> Value {
    let started = Instant::now();
    if let Err(reason) = crate::provider_backend::validate_provider_base_url(base_url) {
        return json!({
            "ok": false,
            "status": Value::Null,
            "latency_ms": 0,
            "models_count": 0,
            "error": reason,
        });
    }
    let req = build_probe_request(base_url, wire, &key.secret);
    let result = transport.send(req).await;
    let latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let now = Timestamp::now();

    match result {
        Ok(resp) => {
            let status = resp.status;
            if resp.is_success() {
                if let Some(pool) = pool {
                    pool.report_success(&key.id, now);
                }
                // An HTTP 200 with a malformed body (invalid JSON, HTML login
                // page, non-array fields) must not be reported as verified.
                match try_extract_model_ids_from_body(&resp.body_text()) {
                    Ok(model_ids) => {
                        let count = model_ids.len();
                        json!({
                            "ok": true,
                            "status": status,
                            "latency_ms": latency_ms,
                            "models_count": count,
                            "models": model_ids,
                            "error": Value::Null,
                        })
                    }
                    Err(err) => json!({
                        "ok": false,
                        "status": status,
                        "latency_ms": latency_ms,
                        "models_count": 0,
                        "error": err.to_string(),
                    }),
                }
            } else {
                if should_record_failure(status)
                    && let Some(pool) = pool
                {
                    pool.report_failure(&key.id, Some(status), now);
                }
                json!({
                    "ok": false,
                    "status": status,
                    "latency_ms": latency_ms,
                    "models_count": 0,
                    "error": format!("probe returned HTTP {status}"),
                })
            }
        }
        Err(err) => {
            if let Some(pool) = pool {
                pool.report_failure(&key.id, None, now);
            }
            json!({
                "ok": false,
                "status": Value::Null,
                "latency_ms": latency_ms,
                "models_count": 0,
                "error": err.to_string(),
            })
        }
    }
}

/// Discover and return sorted, de-duplicated remote model identifiers.
///
/// Uses the wire-specific auth header (`x-api-key` for Anthropic, query key
/// for Gemini, Bearer for OpenAI-compatible wires) so any properly configured
/// provider can discover its models.
pub async fn discover_models_remote(
    transport: &dyn HttpTransport,
    base_url: &str,
    wire: WireKind,
    api_key: Option<&str>,
) -> Result<Vec<String>, CoreError> {
    crate::provider_backend::validate_provider_base_url(base_url)
        .map_err(|reason| CoreError::InvalidRequest(format!("blocked base URL: {reason}")))?;
    let base = base_url.trim_end_matches('/');
    let mut req = match wire {
        WireKind::AnthropicMessages => {
            let mut req = HttpRequest::get(format!("{base}/models"))
                .header("anthropic-version", "2023-06-01");
            if let Some(key) = api_key.filter(|k| !k.trim().is_empty()) {
                req = req.header("x-api-key", key);
            }
            req
        }
        WireKind::GeminiNative => {
            let mut req = HttpRequest::get(format!("{base}/models"));
            if let Some(key) = api_key.filter(|k| !k.trim().is_empty()) {
                req = req.header("x-goog-api-key", key);
            }
            req
        }
        _ => {
            let mut req = HttpRequest::get(format!("{base}/models"));
            if let Some(key) = api_key.filter(|k| !k.trim().is_empty()) {
                req = req.header("authorization", format!("Bearer {key}"));
            }
            req
        }
    };
    let _ = &mut req;

    let resp = transport
        .send(req)
        .await
        .map_err(|err| CoreError::Backend(format!("model discovery failed: {err}")))?;
    if !resp.is_success() {
        return Err(CoreError::Backend(format!(
            "model discovery returned HTTP {}",
            resp.status
        )));
    }

    try_extract_model_ids_from_body(&resp.body_text())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fcode_provider::config_store::{StoredProviderConfig, mask_secret};
    use fcode_provider::{HttpResponse, ProviderError};

    struct MockTransport {
        status: u16,
        body: String,
    }

    #[async_trait::async_trait]
    impl HttpTransport for MockTransport {
        async fn send(&self, _request: HttpRequest) -> Result<HttpResponse, ProviderError> {
            Ok(HttpResponse::new(
                self.status,
                Vec::new(),
                self.body.as_bytes().to_vec(),
            ))
        }
    }

    fn sample_key(secret: &str) -> SelectedKey {
        SelectedKey {
            id: DEFAULT_KEY_ID.to_string(),
            name: DEFAULT_KEY_NAME.to_string(),
            secret: secret.to_string(),
        }
    }

    #[test]
    fn from_document_builds_multi_key_pool_and_masks_secrets() {
        let mut providers = BTreeMap::new();
        providers.insert(
            "custom".to_string(),
            StoredProviderConfig {
                base_url: "https://api.example.test/v1".to_string(),
                api_key_env: Some("CUSTOM_API_KEY".to_string()),
                wire: Some("openai_chat".to_string()),
                rotation: Some("least_used".to_string()),
                cooldown_base_secs: Some(30),
                keys: vec![
                    StoredKeyEntry {
                        id: "k1".to_string(),
                        name: "Primary".to_string(),
                        api_key: Some("tk-primary-abcdef".to_string()),
                        api_key_env: None,
                        enabled: true,
                        priority: 1,
                        weight: 1,
                    },
                    StoredKeyEntry {
                        id: "k2".to_string(),
                        name: "Secondary".to_string(),
                        api_key: Some("tk-secondary-uvwxyz".to_string()),
                        api_key_env: None,
                        enabled: true,
                        priority: 2,
                        weight: 1,
                    },
                ],
                ..Default::default()
            },
        );
        let doc = ProvidersDocument { providers };

        let mut env = BTreeMap::new();
        env.insert(
            "VULTR_INFERENCE_API_KEY".to_string(),
            "tk-vultr-live-key".to_string(),
        );

        let registry = ProviderPoolRegistry::from_document_and_env(&doc, &env);
        assert_eq!(registry.rotation("custom"), RotationStrategy::LeastUsed);
        assert_eq!(registry.summaries("custom").len(), 2);

        let summary_text = format!("{:?}", registry.summaries("custom"));
        assert!(!summary_text.contains("tk-primary-abcdef"));
        assert!(summary_text.contains(mask_secret("tk-primary-abcdef").as_str()));

        let ready = registry.ready_provider_ids();
        assert!(ready.contains(&"custom".to_string()));
        assert!(ready.contains(&"vultr".to_string()));
    }

    #[test]
    fn reload_from_swaps_pools_live() {
        let empty = ProvidersDocument::default();
        let registry = ProviderPoolRegistry::from_document_and_env(&empty, &BTreeMap::new());
        assert!(registry.summaries("custom").is_empty());

        let mut providers = BTreeMap::new();
        providers.insert(
            "custom".to_string(),
            StoredProviderConfig {
                base_url: "https://api.example.test/v1".to_string(),
                wire: Some("openai_chat".to_string()),
                keys: vec![StoredKeyEntry {
                    id: DEFAULT_KEY_ID.to_string(),
                    name: DEFAULT_KEY_NAME.to_string(),
                    api_key: Some("tk-live-key-9999".to_string()),
                    api_key_env: None,
                    enabled: true,
                    priority: 1,
                    weight: 1,
                }],
                ..Default::default()
            },
        );
        let doc = ProvidersDocument { providers };
        registry.reload_from(&doc, &BTreeMap::new());
        assert_eq!(registry.summaries("custom").len(), 1);

        registry.reload_from(&empty, &BTreeMap::new());
        assert!(registry.summaries("custom").is_empty());
    }

    #[tokio::test]
    async fn probe_records_429_cooldown_and_200_success_without_echoing_key() {
        let secret = "tk-super-secret-1234";
        let pool = KeyPool::new(RotationStrategy::RoundRobin, 15, Vec::new());
        pool.add_key(PoolKeyEntry::new(
            DEFAULT_KEY_ID,
            DEFAULT_KEY_NAME,
            KeySource::Literal(secret.to_string()),
        ));
        let key = sample_key(secret);

        let transport = MockTransport {
            status: 429,
            body: String::new(),
        };
        let value = probe_provider_key(
            &transport,
            "https://api.example.test/v1",
            WireKind::OpenAiChat,
            &key,
            Some(&pool),
        )
        .await;
        assert_eq!(value["ok"], false);
        assert_eq!(value["status"], 429);
        assert!(!value.to_string().contains(secret));
        assert!(
            pool.summaries(Timestamp::now())
                .iter()
                .any(|summary| matches!(summary.health, KeyHealth::Cooldown))
        );

        let transport = MockTransport {
            status: 200,
            body: r#"{"data":[{"id":"m1"},{"id":"m2"}]}"#.to_string(),
        };
        let value = probe_provider_key(
            &transport,
            "https://api.example.test/v1",
            WireKind::OpenAiChat,
            &key,
            Some(&pool),
        )
        .await;
        assert_eq!(value["ok"], true);
        assert_eq!(value["models_count"], 2);
        assert!(!value.to_string().contains(secret));
        assert!(
            pool.summaries(Timestamp::now())
                .iter()
                .all(|summary| matches!(summary.health, KeyHealth::Healthy))
        );
    }

    #[tokio::test]
    async fn discover_models_remote_parses_and_sorts_ids() {
        let transport = MockTransport {
            status: 200,
            body: r#"{"data":[{"id":"z-model"},{"id":"a-model"},{"id":"a-model"}]}"#.to_string(),
        };
        let models = discover_models_remote(
            &transport,
            "https://api.example.test/v1/",
            WireKind::OpenAiChat,
            Some("tk-super-secret-1234"),
        )
        .await
        .expect("discovery succeeds");
        assert_eq!(models, vec!["a-model".to_string(), "z-model".to_string()]);
    }

    #[tokio::test]
    async fn discover_models_remote_returns_error_on_malformed_json_body() {
        let transport = MockTransport {
            status: 200,
            body: "<html>gateway error</html>".to_string(),
        };
        let err = discover_models_remote(
            &transport,
            "https://api.example.test/v1",
            WireKind::OpenAiChat,
            Some("tk-super-secret-1234"),
        )
        .await
        .expect_err("malformed JSON must fail discovery");
        assert!(
            err.to_string().contains("invalid JSON"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    async fn discover_models_remote_accepts_empty_data_array() {
        let transport = MockTransport {
            status: 200,
            body: r#"{"data":[]}"#.to_string(),
        };
        let models = discover_models_remote(
            &transport,
            "https://api.example.test/v1",
            WireKind::OpenAiChat,
            Some("tk-super-secret-1234"),
        )
        .await
        .expect("empty data array is valid");
        assert!(models.is_empty());
    }

    #[test]
    fn extracts_model_ids_falls_back_to_models_when_data_is_null() {
        let ids =
            try_extract_model_ids_from_body(r#"{"data": null, "models": [{"name": "models/m1"}]}"#)
                .expect("null 'data' must fall back to a valid 'models' array");
        assert_eq!(ids, vec!["m1".to_string()]);
    }

    #[test]
    fn extracts_model_ids_rejects_payload_without_valid_arrays() {
        let err = try_extract_model_ids_from_body(r#"{"data": null, "models": "nope"}"#)
            .expect_err("neither field is an array");
        assert!(
            err.to_string().contains("missing 'data' or 'models' array"),
            "unexpected error: {err}"
        );
    }

    #[tokio::test]
    async fn probe_provider_key_fails_verification_on_malformed_models_body() {
        let secret = "tk-super-secret-1234";
        let pool = KeyPool::new(RotationStrategy::RoundRobin, 15, Vec::new());
        pool.add_key(PoolKeyEntry::new(
            DEFAULT_KEY_ID,
            DEFAULT_KEY_NAME,
            KeySource::Literal(secret.to_string()),
        ));
        let key = sample_key(secret);
        let transport = MockTransport {
            status: 200,
            body: "<html>login required</html>".to_string(),
        };

        let value = probe_provider_key(
            &transport,
            "https://api.example.test/v1",
            WireKind::OpenAiChat,
            &key,
            Some(&pool),
        )
        .await;

        assert_eq!(value["ok"], false);
        assert_eq!(value["status"], 200);
        assert_eq!(value["models_count"], 0);
        assert!(
            value["error"]
                .as_str()
                .is_some_and(|msg| msg.contains("invalid JSON")),
            "unexpected error: {}",
            value["error"]
        );
        assert!(!value.to_string().contains(secret));
        // HTTP 200 still proves the endpoint answered with this key, so the
        // key stays healthy; only the model-listing verification failed.
        assert!(
            pool.summaries(Timestamp::now())
                .iter()
                .all(|summary| matches!(summary.health, KeyHealth::Healthy))
        );

        let transport = MockTransport {
            status: 200,
            body: r#"{"data":[]}"#.to_string(),
        };
        let value = probe_provider_key(
            &transport,
            "https://api.example.test/v1",
            WireKind::OpenAiChat,
            &key,
            Some(&pool),
        )
        .await;
        assert_eq!(value["ok"], true);
        assert_eq!(value["models_count"], 0);
    }

    #[tokio::test]
    async fn discover_uses_wire_specific_auth_headers() {
        use std::sync::Mutex;

        struct CaptureTransport {
            request: Arc<Mutex<Option<HttpRequest>>>,
        }
        #[async_trait::async_trait]
        impl HttpTransport for CaptureTransport {
            async fn send(
                &self,
                request: HttpRequest,
            ) -> Result<HttpResponse, fcode_provider::ProviderError> {
                *self.request.lock().expect("request") = Some(request);
                Ok(HttpResponse::new(
                    200,
                    Vec::new(),
                    br#"{"data":[{"id":"m1"}]}"#.to_vec(),
                ))
            }
        }

        let captured = Arc::new(Mutex::new(None));
        let transport = CaptureTransport {
            request: captured.clone(),
        };
        discover_models_remote(
            &transport,
            "https://api.example.test/v1",
            WireKind::AnthropicMessages,
            Some("tk-secret"),
        )
        .await
        .expect("anthropic discovery");
        let request = captured.lock().expect("request").take().expect("captured");
        assert!(request.url.ends_with("/v1/models"));
        assert_eq!(request.header_value("x-api-key"), Some("tk-secret"));
        assert_eq!(
            request.header_value("anthropic-version"),
            Some("2023-06-01")
        );

        discover_models_remote(
            &transport,
            "https://api.example.test/v1",
            WireKind::GeminiNative,
            Some("tk-gemini"),
        )
        .await
        .expect("gemini discovery");
        let request = captured.lock().expect("request").take().expect("captured");
        assert!(request.url.ends_with("/v1/models"));
        assert!(!request.url.contains("key="));
        assert_eq!(request.header_value("x-goog-api-key"), Some("tk-gemini"));

        discover_models_remote(
            &transport,
            "https://api.example.test/v1",
            WireKind::OpenAiChat,
            Some("tk-openai"),
        )
        .await
        .expect("openai discovery");
        let request = captured.lock().expect("request").take().expect("captured");
        assert_eq!(
            request.header_value("authorization"),
            Some("Bearer tk-openai")
        );
    }

    #[test]
    fn readiness_uses_base_url_not_provider_name_substring() {
        let mut providers = BTreeMap::new();
        providers.insert(
            "local-gateway".to_string(),
            StoredProviderConfig {
                base_url: "https://api.example.test/v1".to_string(),
                api_key_env: Some("FCODE_TEST_UNSET_LOCAL_GATEWAY_KEY".to_string()),
                wire: Some("openai_chat".to_string()),
                ..Default::default()
            },
        );
        providers.insert(
            "ollama-custom".to_string(),
            StoredProviderConfig {
                base_url: "http://127.0.0.1:11434/v1".to_string(),
                wire: Some("openai_chat".to_string()),
                ..Default::default()
            },
        );
        let doc = ProvidersDocument { providers };
        let registry = ProviderPoolRegistry::from_document_and_env(&doc, &BTreeMap::new());
        let ready = registry.ready_provider_ids();
        assert!(!ready.contains(&"local-gateway".to_string()));
        assert!(ready.contains(&"ollama-custom".to_string()));
    }

    #[test]
    fn stored_env_key_resolves_from_secrets_map() {
        let mut providers = BTreeMap::new();
        providers.insert(
            "secretprovider".to_string(),
            StoredProviderConfig {
                base_url: "https://api.example.test/v1".to_string(),
                api_key_env: Some("CUSTOM_SECRET_KEY".to_string()),
                ..Default::default()
            },
        );
        let doc = ProvidersDocument { providers };
        let mut env = BTreeMap::new();
        env.insert(
            "CUSTOM_SECRET_KEY".to_string(),
            "tk-from-secrets-env".to_string(),
        );
        let registry = ProviderPoolRegistry::from_document_and_env(&doc, &env);
        assert!(
            registry
                .ready_provider_ids()
                .contains(&"secretprovider".to_string())
        );
        assert!(registry.select_key("secretprovider").is_some());
    }
}
