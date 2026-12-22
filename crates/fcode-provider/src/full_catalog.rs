// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Embedded full provider catalog sourced from `models.dev`.
//!
//! The catalog is compiled into the binary via [`include_str!`], parsed once
//! into a [`OnceLock`], and then served through [`full_catalog`],
//! [`search_catalog`] and [`catalog_provider`] with zero I/O. It is discovery
//! data only: connecting a provider still goes through `providers.toml`, the
//! preset/env-var policy, and the daemon key pool. Scrubbed relays and
//! deprecated models must never appear in `catalog_data.json`; the tests
//! below enforce that.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// Raw embedded catalog JSON (`models.dev` snapshot, scrubbed).
const CATALOG_JSON: &str = include_str!("catalog_data.json");

/// One model offered by a catalog provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FullCatalogModel {
    /// Model id as the provider expects it.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Context window in tokens.
    pub context: u64,
    /// Maximum output tokens.
    pub output: u64,
    /// Whether the model supports native tool calling.
    pub tool_call: bool,
    /// Whether the model is a reasoning model.
    pub reasoning: bool,
}

/// One provider entry in the embedded catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FullCatalogProvider {
    /// Stable id used in routes and `providers.toml`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Ranking tier: `popular`, `local`, `cloud`, `gateway`, or `custom`.
    pub tier: String,
    /// Supported authentication modes, for example `api_key` or `oauth_device`.
    pub auth_modes: Vec<String>,
    /// Wire protocol label, parsed via [`crate::WireKind::parse`] when available.
    pub wire: String,
    /// Default endpoint; empty when the user must supply one (Azure, Bedrock).
    pub base_url: String,
    /// Environment variable holding the key; empty for zero-key local servers.
    pub api_key_env: String,
    /// Upstream documentation URL.
    pub doc: String,
    /// Whether the endpoint is expected to run on loopback.
    pub local: bool,
    /// Offered models, most relevant first.
    pub models: Vec<FullCatalogModel>,
}

impl FullCatalogProvider {
    /// Parsed wire dialect, when the catalog label is known.
    #[must_use]
    pub fn wire_kind(&self) -> Option<crate::WireKind> {
        crate::WireKind::parse(&self.wire)
    }

    /// Why this provider cannot be connected by the native drivers, or `None`
    /// when it routes through a working dialect.
    #[must_use]
    pub fn unsupported_reason(&self) -> Option<&'static str> {
        let Some(wire) = self.wire_kind() else {
            return Some("Unknown wire protocol label");
        };
        match wire {
            crate::WireKind::Bedrock => {
                return Some(
                    "Bedrock wire dialect is not implemented in native Rust; use a Bedrock-compatible OpenAI gateway",
                );
            }
            crate::WireKind::Azure => {
                return Some(
                    "Azure deployment wire dialect is not implemented; use an Azure OpenAI-compatible gateway",
                );
            }
            crate::WireKind::OpenAiChat
            | crate::WireKind::OpenAiResponses
            | crate::WireKind::AnthropicMessages
            | crate::WireKind::GeminiNative
            | crate::WireKind::Ollama
            | crate::WireKind::Vertex => {}
        }
        if self.id == "google-vertex-anthropic" {
            return Some(
                "Vertex Anthropic rawPredict requires provider-specific OAuth; use Gemini-native Vertex models or a gateway",
            );
        }
        if self.id != "google-vertex" && self.base_url.trim().is_empty() {
            return Some(
                "Provider endpoint URL is not declared; configure it in Advanced settings",
            );
        }
        None
    }

    /// Whether the catalog entry can be connected by a native dialect today.
    #[must_use]
    pub fn is_supported(&self) -> bool {
        self.unsupported_reason().is_none()
    }

    /// Whether one model id can be routed by this provider's native dialect.
    #[must_use]
    pub fn supports_model(&self, model_id: &str) -> bool {
        if self.id == "google-vertex" {
            let lower = model_id.to_ascii_lowercase();
            return lower.starts_with("gemini")
                && !lower.contains("image")
                && !lower.contains("tts")
                && !lower.contains("embedding")
                && !lower.contains("lyria");
        }
        if matches!(self.wire_kind(), Some(crate::WireKind::Vertex)) {
            let lower = model_id.to_ascii_lowercase();
            return lower.starts_with("gemini");
        }
        true
    }

    /// Catalog models filtered to those the native dialect can route.
    #[must_use]
    pub fn supported_models(&self) -> Vec<&FullCatalogModel> {
        self.models
            .iter()
            .filter(|model| self.supports_model(&model.id))
            .collect()
    }
}

/// The embedded `models.dev` provider catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FullCatalog {
    /// Schema revision of `catalog_data.json`.
    pub version: u32,
    /// Number of providers; must equal `providers.len()`.
    pub provider_count: usize,
    /// Providers in display order: `popular` first, then `local`, then the
    /// generic `cloud`/`gateway` long tail.
    pub providers: Vec<FullCatalogProvider>,
}

fn parse_catalog() -> FullCatalog {
    serde_json::from_str(CATALOG_JSON).expect("embedded catalog_data.json must deserialize")
}

/// The embedded catalog, parsed once and cached for the process lifetime.
#[must_use]
pub fn full_catalog() -> &'static FullCatalog {
    static CATALOG: OnceLock<FullCatalog> = OnceLock::new();
    CATALOG.get_or_init(parse_catalog)
}

/// Case-insensitive substring search over provider `id`, `name`, `tier`, and
/// model ids. An empty query returns every provider in catalog order, which
/// lists the popular providers before the generic cloud entries.
#[must_use]
pub fn search_catalog(query: &str) -> Vec<&'static FullCatalogProvider> {
    let needle = query.trim().to_ascii_lowercase();
    let providers = &full_catalog().providers;
    if needle.is_empty() {
        return providers.iter().collect();
    }
    providers
        .iter()
        .filter(|provider| {
            provider.id.to_ascii_lowercase().contains(&needle)
                || provider.name.to_ascii_lowercase().contains(&needle)
                || provider.tier.to_ascii_lowercase().contains(&needle)
                || provider
                    .models
                    .iter()
                    .any(|model| model.id.to_ascii_lowercase().contains(&needle))
        })
        .collect()
}

/// Exact (case-sensitive) provider lookup by id.
#[must_use]
pub fn catalog_provider(id: &str) -> Option<&'static FullCatalogProvider> {
    full_catalog().providers.iter().find(|p| p.id == id)
}

/// Declared output-token limit for a model route, used to derive a sensible
/// per-model `max_tokens` default. Provider-specific matches win.
#[must_use]
pub fn model_output_limit(provider: &str, model: &str) -> Option<u64> {
    let catalog = full_catalog();
    if let Some(entry) = catalog.providers.iter().find(|p| p.id == provider)
        && let Some(found) = entry.models.iter().find(|m| m.id == model)
    {
        return Some(found.output);
    }
    catalog.providers.iter().find_map(|entry| {
        entry
            .models
            .iter()
            .find(|m| m.id == model)
            .map(|m| m.output)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_catalog_embeds_all_models_dev_providers() {
        let catalog = full_catalog();
        assert!(
            catalog.providers.len() >= 100,
            "catalog must embed the full models.dev list, got {}",
            catalog.providers.len()
        );
        assert_eq!(catalog.version, 1);
        assert_eq!(catalog.provider_count, catalog.providers.len());
    }

    #[test]
    fn popular_providers_come_before_generic_cloud_entries() {
        let catalog = full_catalog();
        let index_of = |id: &str| {
            catalog
                .providers
                .iter()
                .position(|p| p.id == id)
                .unwrap_or_else(|| panic!("`{id}` missing from the catalog"))
        };
        let first_cloud = catalog
            .providers
            .iter()
            .position(|p| p.tier == "cloud")
            .expect("catalog has generic cloud entries");
        for id in ["openai", "anthropic", "gemini", "openrouter", "ollama"] {
            assert!(
                index_of(id) < first_cloud,
                "`{id}` must be ranked before the generic cloud tail at {first_cloud}"
            );
        }
    }

    #[test]
    fn search_catalog_is_case_insensitive_over_all_fields() {
        assert!(search_catalog("OPENAI").iter().any(|p| p.id == "openai"));
        assert!(
            search_catalog("anthropic")
                .iter()
                .any(|p| p.id == "anthropic"),
            "name/id substring must match"
        );
        assert!(
            search_catalog("gpt-5.5").iter().any(|p| p.id == "openai"),
            "model-id substring must match"
        );
        assert!(
            search_catalog("PoPuLaR")
                .iter()
                .all(|p| p.tier == "popular")
                && !search_catalog("popular").is_empty(),
            "tier substring must match"
        );
        assert_eq!(
            search_catalog("").len(),
            full_catalog().providers.len(),
            "an empty query returns every provider in order"
        );
        assert!(search_catalog("definitely-not-a-provider-xyz").is_empty());
    }

    #[test]
    fn catalog_provider_looks_up_exact_ids_only() {
        for id in ["openai", "anthropic", "gemini", "openrouter", "ollama"] {
            let provider = catalog_provider(id).unwrap_or_else(|| panic!("`{id}` missing"));
            assert!(!provider.name.is_empty());
            assert!(!provider.wire.is_empty());
            assert!(!provider.models.is_empty());
        }
        assert!(catalog_provider("OpenAI").is_none());
        assert!(catalog_provider("").is_none());
        assert!(catalog_provider("nonexistent-provider").is_none());
    }

    #[test]
    fn catalog_data_contains_no_deprecated_or_private_entries() {
        let lowered = CATALOG_JSON.to_ascii_lowercase();
        let deprecated_snapshot = concat!("10", "17");
        assert!(
            !lowered.contains(deprecated_snapshot),
            "deprecated model snapshot must not ship in the catalog"
        );
        for private_id in [concat!("arce", "hub"), concat!("xing", "chi")] {
            assert!(
                !lowered.contains(private_id),
                "non-public relay `{private_id}` must not ship in the public catalog"
            );
        }
    }
}
