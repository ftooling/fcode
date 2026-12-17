// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Provider catalog and model health probe.

use std::collections::BTreeSet;

use crate::auth::ApiKey;
use crate::driver::{ARCEHUB_BASE_URL, VULTR_BASE_URL};
use crate::error::ProviderError;
use crate::policy::{ModelCapability, ModelPolicy, ProviderId};
use crate::transport::{HttpRequest, HttpTransport};
use crate::xingchi::XINGCHI_BASE_URL;

/// Health of one catalog model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelHealth {
    /// Not probed yet; the static allowlist remains authoritative.
    Unknown,
    /// Present in the provider's live model list.
    Healthy,
    /// Absent from the provider's live model list.
    Missing,
}

/// One model entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelStatus {
    /// Model identifier.
    pub model: String,
    /// Capability it serves.
    pub capability: ModelCapability,
    /// Last health observation.
    pub health: ModelHealth,
}

/// One provider catalog entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    /// Provider id.
    pub provider: ProviderId,
    /// Base URL.
    pub base_url: String,
    /// Models with their health.
    pub models: Vec<ModelStatus>,
}

/// Static catalog for the three built-in providers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCatalog {
    entries: Vec<CatalogEntry>,
}

impl ProviderCatalog {
    /// Build the catalog from the strict allowlist. Health starts `Unknown`.
    ///
    /// # Errors
    ///
    /// Returns a policy error if a built-in policy is missing (a build
    /// invariant violation).
    pub fn builtin() -> Result<Self, ProviderError> {
        let mut entries = Vec::new();
        for (provider, base_url) in [
            (ProviderId::Vultr, VULTR_BASE_URL),
            (ProviderId::ArceHub, ARCEHUB_BASE_URL),
            (ProviderId::Xingchi, XINGCHI_BASE_URL),
        ] {
            let policy = ModelPolicy::builtin(provider.clone())?;
            let mut models = Vec::new();
            for model in policy.allowed_models(ModelCapability::Chat) {
                models.push(ModelStatus {
                    model: model.to_string(),
                    capability: ModelCapability::Chat,
                    health: ModelHealth::Unknown,
                });
            }
            for model in policy.allowed_models(ModelCapability::Image) {
                models.push(ModelStatus {
                    model: model.to_string(),
                    capability: ModelCapability::Image,
                    health: ModelHealth::Unknown,
                });
            }
            entries.push(CatalogEntry {
                provider,
                base_url: base_url.to_string(),
                models,
            });
        }
        Ok(Self { entries })
    }

    /// All entries.
    #[must_use]
    pub fn entries(&self) -> &[CatalogEntry] {
        &self.entries
    }

    /// Look up one provider.
    #[must_use]
    pub fn entry(&self, provider: &ProviderId) -> Option<&CatalogEntry> {
        self.entries
            .iter()
            .find(|entry| &entry.provider == provider)
    }

    /// Apply a probe result.
    pub fn apply_health(&mut self, provider: &ProviderId, statuses: &[ModelStatus]) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| &entry.provider == provider)
        {
            for status in statuses {
                if let Some(existing) = entry.models.iter_mut().find(|model| {
                    model.model == status.model && model.capability == status.capability
                }) {
                    existing.health = status.health;
                }
            }
        }
    }
}

/// Authenticated `/models` health probe.
#[derive(Debug)]
pub struct HealthProbe<T: HttpTransport> {
    api_key: Option<ApiKey>,
    transport: T,
}

impl<T: HttpTransport> HealthProbe<T> {
    /// Build a probe with an optional API key.
    #[must_use]
    pub fn new(api_key: Option<ApiKey>, transport: T) -> Self {
        Self { api_key, transport }
    }

    /// Probe one provider's OpenAI-compatible model list.
    ///
    /// Health is advisory: the strict allowlist always remains the request
    /// gate, even when the probe fails.
    ///
    /// # Errors
    ///
    /// Returns sanitized HTTP or schema errors.
    pub async fn probe(
        &self,
        provider: &ProviderId,
        base_url: &str,
        policy: &ModelPolicy,
    ) -> Result<Vec<ModelStatus>, ProviderError> {
        let mut request = HttpRequest::get(format!("{}/models", base_url.trim_end_matches('/')))
            .header("accept", "application/json")
            .header("user-agent", concat!("fcode/", env!("CARGO_PKG_VERSION")));
        if let Some(api_key) = &self.api_key {
            request = request.header("authorization", format!("Bearer {}", api_key.expose()));
        }
        let response = self.transport.send(request).await?;
        if !response.is_success() {
            return Err(ProviderError::Http {
                provider: provider.clone(),
                status: response.status,
                message: "model-list probe failed; body withheld".to_string(),
                retry_after_secs: None,
            });
        }
        let parsed: ModelsResponse = serde_json::from_slice(&response.body).map_err(|error| {
            ProviderError::InvalidResponse(format!(
                "model list is not JSON ({:?} at line {} column {})",
                error.classify(),
                error.line(),
                error.column()
            ))
        })?;
        let ids: BTreeSet<&str> = parsed.data.iter().map(|model| model.id.as_str()).collect();
        let mut statuses = Vec::new();
        for model in policy.allowed_models(ModelCapability::Chat) {
            statuses.push(ModelStatus {
                model: model.to_string(),
                capability: ModelCapability::Chat,
                health: if ids.contains(model) {
                    ModelHealth::Healthy
                } else {
                    ModelHealth::Missing
                },
            });
        }
        for model in policy.allowed_models(ModelCapability::Image) {
            statuses.push(ModelStatus {
                model: model.to_string(),
                capability: ModelCapability::Image,
                health: ModelHealth::Unknown,
            });
        }
        Ok(statuses)
    }
}

#[derive(Debug, serde::Deserialize)]
struct ModelsResponse {
    #[serde(default)]
    data: Vec<ModelInfo>,
}

#[derive(Debug, serde::Deserialize)]
struct ModelInfo {
    id: String,
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use futures::executor::block_on;

    use super::*;
    use crate::transport::HttpResponse;

    #[derive(Debug)]
    struct MockTransport {
        seen: Mutex<Vec<HttpRequest>>,
        response: HttpResponse,
    }

    #[async_trait]
    impl HttpTransport for Arc<MockTransport> {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, ProviderError> {
            self.seen.lock().expect("seen lock").push(request);
            Ok(self.response.clone())
        }
    }

    fn transport(response: HttpResponse) -> Arc<MockTransport> {
        Arc::new(MockTransport {
            seen: Mutex::new(Vec::new()),
            response,
        })
    }

    #[test]
    fn builtin_catalog_matches_the_strict_allowlist() {
        let catalog = ProviderCatalog::builtin().expect("catalog");
        assert_eq!(catalog.entries().len(), ProviderId::BUILTINS.len());
        for provider in ProviderId::BUILTINS {
            let entry = catalog.entry(&provider).expect("entry");
            let policy = ModelPolicy::builtin(provider.clone()).expect("policy");
            let expected = policy.allowed_models(ModelCapability::Chat).len()
                + policy.allowed_models(ModelCapability::Image).len();
            assert_eq!(entry.models.len(), expected);
            assert!(
                entry
                    .models
                    .iter()
                    .all(|model| model.health == ModelHealth::Unknown)
            );
        }
    }

    #[test]
    fn probe_marks_present_models_healthy_and_absent_models_missing() {
        let provider = ProviderId::Vultr;
        let policy = ModelPolicy::builtin(provider.clone()).expect("policy");
        let mut chat = policy.allowed_models(ModelCapability::Chat).into_iter();
        let present = chat.next().expect("present model").to_string();
        let missing = chat.next().map(str::to_string);

        let body = serde_json::json!({
            "data": [
                {"id": present},
                {"id": "some-other-model"}
            ]
        });
        let mock = transport(HttpResponse::new(
            200,
            [],
            serde_json::to_vec(&body).expect("body"),
        ));
        let key = ApiKey::new(&provider, "probe-key").expect("key");
        let probe = HealthProbe::new(Some(key), Arc::clone(&mock));
        let statuses = block_on(probe.probe(&provider, VULTR_BASE_URL, &policy)).expect("probe");
        assert_eq!(
            statuses
                .iter()
                .find(|status| status.model == present)
                .expect("present model")
                .health,
            ModelHealth::Healthy
        );
        if let Some(missing) = &missing {
            assert_eq!(
                statuses
                    .iter()
                    .find(|status| status.model == *missing)
                    .expect("absent model")
                    .health,
                ModelHealth::Missing
            );
        }
        for image in policy.allowed_models(ModelCapability::Image) {
            assert_eq!(
                statuses
                    .iter()
                    .find(|status| status.model == image)
                    .expect("image model")
                    .health,
                ModelHealth::Unknown
            );
        }

        let seen = mock.seen.lock().expect("seen lock");
        assert_eq!(seen[0].url, format!("{VULTR_BASE_URL}/models"));
        assert_eq!(
            seen[0].header_value("authorization"),
            Some("Bearer probe-key")
        );
        assert!(!format!("{:?}", seen[0]).contains("probe-key"));
    }

    #[test]
    fn probe_errors_are_sanitized_and_do_not_change_the_allowlist() {
        let provider = ProviderId::Xingchi;
        let mock = transport(HttpResponse::new(
            403,
            [],
            b"authorization: Bearer probe-key".to_vec(),
        ));
        let key = ApiKey::new(&provider, "probe-key").expect("key");
        let probe = HealthProbe::new(Some(key), mock);
        let policy = ModelPolicy::builtin(provider.clone()).expect("policy");
        let error =
            block_on(probe.probe(&provider, XINGCHI_BASE_URL, &policy)).expect_err("probe error");
        assert!(matches!(error, ProviderError::Http { status: 403, .. }));
        assert!(!format!("{error}").contains("probe-key"));
        let allowed = policy
            .allowed_models(ModelCapability::Chat)
            .first()
            .expect("allowed model")
            .to_string();
        policy
            .authorize(&allowed, ModelCapability::Chat)
            .expect("allowlist still works");
    }

    #[test]
    fn apply_health_updates_only_matching_entries() {
        let provider = ProviderId::Vultr;
        let policy = ModelPolicy::builtin(provider.clone()).expect("policy");
        let mut chat = policy.allowed_models(ModelCapability::Chat).into_iter();
        let target = chat.next().expect("target").to_string();
        let untouched = chat.next().map(str::to_string);

        let mut catalog = ProviderCatalog::builtin().expect("catalog");
        catalog.apply_health(
            &provider,
            &[ModelStatus {
                model: target.clone(),
                capability: ModelCapability::Chat,
                health: ModelHealth::Missing,
            }],
        );
        let entry = catalog.entry(&provider).expect("entry");
        assert_eq!(
            entry
                .models
                .iter()
                .find(|model| model.model == target)
                .expect("model")
                .health,
            ModelHealth::Missing
        );
        if let Some(untouched) = untouched {
            assert_eq!(
                entry
                    .models
                    .iter()
                    .find(|model| model.model == untouched)
                    .expect("model")
                    .health,
                ModelHealth::Unknown
            );
        }
    }
}
