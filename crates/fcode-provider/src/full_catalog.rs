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

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// Raw embedded catalog JSON (`models.dev` snapshot, scrubbed).
const CATALOG_JSON: &str = include_str!("catalog_data.json");

/// Environment variable that overrides the runtime catalog cache path.
const CATALOG_FILE_ENV: &str = "FCODE_CATALOG_FILE";

/// Tokens that must never appear in a shipped or runtime catalog.
const FORBIDDEN_CATALOG_TOKENS: [&str; 3] = ["1017", "arcehub", "xingchi"];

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

impl FullCatalog {
    /// Case-insensitive substring search over provider `id`, `name`, `tier`,
    /// and model ids.
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<&FullCatalogProvider> {
        search_catalog_in(&self.providers, query)
    }

    /// Exact (case-sensitive) provider lookup by id.
    #[must_use]
    pub fn provider(&self, id: &str) -> Option<&FullCatalogProvider> {
        catalog_provider_in(&self.providers, id)
    }
}

fn tier_rank(tier: &str) -> Option<u8> {
    match tier {
        "popular" => Some(0),
        "local" => Some(1),
        "cloud" | "gateway" => Some(2),
        "custom" => Some(3),
        _ => None,
    }
}

/// Path to the optional runtime catalog cache.
///
/// `FCODE_CATALOG_FILE` wins when set to a non-empty value. Otherwise the
/// standard fcode config directory is used (`%APPDATA%\fcode` on Windows,
/// `$XDG_CONFIG_HOME/fcode` on Linux, with the active profile suffix), so
/// every surface resolves the same cache location.
#[must_use]
pub fn active_catalog_override_path() -> PathBuf {
    catalog_override_path_from(
        &|key| std::env::var_os(key),
        crate::config_store::config_dir(),
    )
}

fn catalog_override_path_from(
    get: &dyn Fn(&str) -> Option<OsString>,
    default_dir: PathBuf,
) -> PathBuf {
    get(CATALOG_FILE_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| default_dir.join("catalog_data.json"))
}

fn check_forbidden_text(text: &str) -> Result<(), String> {
    let lowered = text.to_ascii_lowercase();
    for token in FORBIDDEN_CATALOG_TOKENS {
        if lowered.contains(token) {
            return Err(format!("catalog contains forbidden token `{token}`"));
        }
    }
    Ok(())
}

fn check_catalog_string_fields(catalog: &FullCatalog) -> Result<(), String> {
    for provider in &catalog.providers {
        for value in [
            &provider.id,
            &provider.name,
            &provider.wire,
            &provider.base_url,
            &provider.api_key_env,
            &provider.doc,
        ] {
            check_forbidden_text(value)?;
        }
        for mode in &provider.auth_modes {
            check_forbidden_text(mode)?;
        }
        for model in &provider.models {
            check_forbidden_text(&model.id)?;
            check_forbidden_text(&model.name)?;
        }
    }
    Ok(())
}

/// Parse and validate a catalog document, rejecting private relays, deprecated
/// snapshots, schema mismatches, and out-of-order tiers.
pub fn parse_and_validate_catalog(raw: &str) -> Result<FullCatalog, String> {
    let catalog: FullCatalog =
        serde_json::from_str(raw).map_err(|error| format!("invalid catalog JSON: {error}"))?;
    check_catalog_string_fields(&catalog)?;
    if catalog.version != 1 {
        return Err(format!(
            "unsupported catalog version {}; expected 1",
            catalog.version
        ));
    }
    if catalog.providers.is_empty() {
        return Err("catalog must contain at least one provider".to_string());
    }
    if catalog.provider_count != catalog.providers.len() {
        return Err(format!(
            "provider_count {} does not match providers length {}",
            catalog.provider_count,
            catalog.providers.len()
        ));
    }
    let mut previous_rank: Option<u8> = None;
    for provider in &catalog.providers {
        if provider.id.trim().is_empty() {
            return Err("catalog provider id must not be empty".to_string());
        }
        let rank = tier_rank(&provider.tier).ok_or_else(|| {
            format!(
                "unknown tier `{}` for provider `{}`",
                provider.tier, provider.id
            )
        })?;
        if let Some(previous) = previous_rank
            && rank < previous
        {
            return Err(format!(
                "provider `{}` with tier `{}` is out of order",
                provider.id, provider.tier
            ));
        }
        previous_rank = Some(rank);
        for model in &provider.models {
            if model.id.trim().is_empty() {
                return Err(format!(
                    "provider `{}` contains a model with an empty id",
                    provider.id
                ));
            }
        }
    }
    Ok(catalog)
}

/// Parse the embedded `models.dev` catalog snapshot.
///
/// # Panics
///
/// Panics when the compiled-in `catalog_data.json` fails validation. Tests and
/// compile-time guarantees keep that snapshot valid.
#[must_use]
pub fn embedded_catalog() -> FullCatalog {
    parse_and_validate_catalog(CATALOG_JSON)
        .unwrap_or_else(|error| panic!("embedded catalog_data.json must be valid: {error}"))
}

fn load_catalog_with_fallback(path: &Path) -> FullCatalog {
    match fs::read_to_string(path) {
        Ok(raw) => match parse_and_validate_catalog(&raw) {
            Ok(catalog) => catalog,
            Err(_) => embedded_catalog(),
        },
        Err(_) => embedded_catalog(),
    }
}

fn parse_catalog() -> FullCatalog {
    load_catalog_with_fallback(&active_catalog_override_path())
}

/// The active catalog, parsed once and cached for the process lifetime.
///
/// A valid runtime cache at [`active_catalog_override_path`] wins; missing,
/// unreadable, or invalid caches fall back to the embedded snapshot.
#[must_use]
pub fn full_catalog() -> &'static FullCatalog {
    static CATALOG: OnceLock<FullCatalog> = OnceLock::new();
    CATALOG.get_or_init(parse_catalog)
}

/// Validate `raw` and atomically write it to the active runtime catalog path
/// with owner-only permissions on Unix.
pub fn save_runtime_catalog_raw(raw: &str) -> Result<PathBuf, String> {
    save_runtime_catalog_raw_to(&active_catalog_override_path(), raw)
}

/// Validate `raw` and atomically write it to an explicit catalog path.
pub fn save_runtime_catalog_raw_to(path: &Path, raw: &str) -> Result<PathBuf, String> {
    parse_and_validate_catalog(raw)?;
    crate::config_store::write_atomic(path, raw).map_err(|error| error.to_string())?;
    Ok(path.to_path_buf())
}

/// Remove the active runtime catalog cache. Returns `true` when a file was
/// removed and `false` when no cache existed.
pub fn clear_runtime_catalog() -> Result<bool, String> {
    clear_runtime_catalog_at(&active_catalog_override_path())
}

/// Remove an explicit runtime catalog cache path.
pub fn clear_runtime_catalog_at(path: &Path) -> Result<bool, String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!("remove {}: {error}", path.display())),
    }
}

/// Case-insensitive substring search over provider `id`, `name`, `tier`, and
/// model ids. An empty query returns every provider in catalog order, which
/// lists the popular providers before the generic cloud entries.
#[must_use]
pub fn search_catalog(query: &str) -> Vec<&'static FullCatalogProvider> {
    search_catalog_in(&full_catalog().providers, query)
}

fn search_catalog_in<'a>(
    providers: &'a [FullCatalogProvider],
    query: &str,
) -> Vec<&'a FullCatalogProvider> {
    let needle = query.trim().to_ascii_lowercase();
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
    catalog_provider_in(&full_catalog().providers, id)
}

fn catalog_provider_in<'a>(
    providers: &'a [FullCatalogProvider],
    id: &str,
) -> Option<&'a FullCatalogProvider> {
    providers.iter().find(|p| p.id == id)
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
        let catalog = embedded_catalog();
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
        let catalog = embedded_catalog();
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
        let catalog = embedded_catalog();
        let providers = &catalog.providers;
        assert!(
            search_catalog_in(providers, "OPENAI")
                .iter()
                .any(|p| p.id == "openai")
        );
        assert!(
            search_catalog_in(providers, "anthropic")
                .iter()
                .any(|p| p.id == "anthropic"),
            "name/id substring must match"
        );
        let openai_model = providers
            .iter()
            .find(|p| p.id == "openai")
            .and_then(|p| p.models.first())
            .expect("embedded openai catalog has a model");
        assert!(
            search_catalog_in(providers, &openai_model.id)
                .iter()
                .any(|p| p.id == "openai"),
            "model-id substring must match"
        );
        assert!(
            search_catalog_in(providers, "PoPuLaR")
                .iter()
                .all(|p| p.tier == "popular")
                && !search_catalog_in(providers, "popular").is_empty(),
            "tier substring must match"
        );
        assert_eq!(
            search_catalog_in(providers, "").len(),
            providers.len(),
            "an empty query returns every provider in order"
        );
        assert!(search_catalog_in(providers, "definitely-not-a-provider-xyz").is_empty());
    }

    #[test]
    fn catalog_provider_looks_up_exact_ids_only() {
        let catalog = embedded_catalog();
        for id in ["openai", "anthropic", "gemini", "openrouter", "ollama"] {
            let provider = catalog_provider_in(&catalog.providers, id)
                .unwrap_or_else(|| panic!("`{id}` missing"));
            assert!(!provider.name.is_empty());
            assert!(!provider.wire.is_empty());
            assert!(!provider.models.is_empty());
        }
        assert!(catalog_provider_in(&catalog.providers, "OpenAI").is_none());
        assert!(catalog_provider_in(&catalog.providers, "").is_none());
        assert!(catalog_provider_in(&catalog.providers, "nonexistent-provider").is_none());
    }

    #[test]
    fn catalog_data_contains_no_deprecated_or_private_entries() {
        let catalog = parse_and_validate_catalog(CATALOG_JSON).expect("embedded catalog valid");
        check_catalog_string_fields(&catalog)
            .expect("shipped provider and model strings must not contain forbidden entries");
    }

    fn sample_catalog_json() -> String {
        serde_json::to_string(&FullCatalog {
            version: 1,
            provider_count: 1,
            providers: vec![FullCatalogProvider {
                id: "openai".to_string(),
                name: "OpenAI".to_string(),
                tier: "popular".to_string(),
                auth_modes: vec!["api_key".to_string()],
                wire: "openai_responses".to_string(),
                base_url: "https://api.openai.com/v1".to_string(),
                api_key_env: "OPENAI_API_KEY".to_string(),
                doc: "https://platform.openai.com/docs/models".to_string(),
                local: false,
                models: vec![FullCatalogModel {
                    id: "gpt-test".to_string(),
                    name: "GPT Test".to_string(),
                    context: 128000,
                    output: 8192,
                    tool_call: true,
                    reasoning: false,
                }],
            }],
        })
        .expect("serialize sample catalog")
    }

    #[test]
    fn parse_and_validate_catalog_accepts_valid_json() {
        let parsed = parse_and_validate_catalog(&sample_catalog_json()).expect("valid catalog");
        assert_eq!(parsed.version, 1);
        assert_eq!(parsed.provider_count, 1);
        assert_eq!(parsed.providers[0].id, "openai");

        let embedded = parse_and_validate_catalog(CATALOG_JSON).expect("embedded catalog valid");
        assert_eq!(embedded.provider_count, embedded.providers.len());
    }

    #[test]
    fn parse_and_validate_catalog_rejects_bad_counts_and_empty_providers() {
        let mut value: serde_json::Value =
            serde_json::from_str(&sample_catalog_json()).expect("sample json");
        value["provider_count"] = serde_json::json!(2);
        let mismatch = serde_json::to_string(&value).expect("serialize");
        let error = parse_and_validate_catalog(&mismatch).expect_err("count mismatch rejected");
        assert!(
            error.contains("provider_count"),
            "unexpected error: {error}"
        );

        let empty = r#"{"version":1,"provider_count":0,"providers":[]}"#;
        let error = parse_and_validate_catalog(empty).expect_err("empty providers rejected");
        assert!(
            error.contains("at least one provider"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn parse_and_validate_catalog_rejects_private_relays_and_deprecated_snapshots() {
        for token in [
            concat!("arce", "hub"),
            concat!("xing", "chi"),
            concat!("10", "17"),
        ] {
            let raw = sample_catalog_json().replace("gpt-test", &format!("model-{token}"));
            let error =
                parse_and_validate_catalog(&raw).expect_err("forbidden token must be rejected");
            assert!(
                error.contains("forbidden token"),
                "unexpected error for {token}: {error}"
            );
        }
        let bad_id = sample_catalog_json().replace("gpt-test", "bad-1017-model");
        let error = parse_and_validate_catalog(&bad_id).expect_err("bad-1017-model rejected");
        assert!(
            error.contains("forbidden token"),
            "unexpected error for bad-1017-model: {error}"
        );
    }

    #[test]
    fn parse_and_validate_catalog_allows_forbidden_tokens_in_numeric_fields() {
        let raw = sample_catalog_json()
            .replace("\"context\":128000", "\"context\":101750")
            .replace("\"output\":8192", "\"output\":10170");
        assert!(raw.contains("\"context\":101750"));
        assert!(raw.contains("\"output\":10170"));
        let parsed = parse_and_validate_catalog(&raw).expect("numeric limits must pass");
        assert_eq!(parsed.providers[0].models[0].context, 101_750);
        assert_eq!(parsed.providers[0].models[0].output, 10_170);
    }

    #[test]
    fn parse_and_validate_catalog_rejects_unicode_escaped_forbidden_tokens() {
        let escaped = sample_catalog_json().replace("gpt-test", r"\u0061rcehub");
        let error =
            parse_and_validate_catalog(&escaped).expect_err("escaped forbidden token rejected");
        assert!(
            error.contains("forbidden token"),
            "unexpected error: {error}"
        );

        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("catalog_data.json");
        assert!(save_runtime_catalog_raw_to(&path, &escaped).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn parse_and_validate_catalog_rejects_out_of_order_tiers() {
        let mut value: serde_json::Value =
            serde_json::from_str(&sample_catalog_json()).expect("sample json");
        let mut cloud = value["providers"][0].clone();
        cloud["id"] = serde_json::json!("cloud-provider");
        cloud["tier"] = serde_json::json!("cloud");
        value["providers"]
            .as_array_mut()
            .expect("providers array")
            .insert(0, cloud);
        value["provider_count"] = serde_json::json!(2);
        let raw = serde_json::to_string(&value).expect("serialize");
        let error = parse_and_validate_catalog(&raw).expect_err("tier order rejected");
        assert!(error.contains("out of order"), "unexpected error: {error}");
    }

    #[test]
    fn runtime_catalog_falls_back_when_override_is_missing_or_invalid() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let embedded = embedded_catalog();
        let missing = dir.path().join("missing.json");
        let from_missing = load_catalog_with_fallback(&missing);
        assert_eq!(from_missing.provider_count, embedded.provider_count);
        assert_eq!(from_missing.providers.len(), embedded.providers.len());

        let invalid = dir.path().join("invalid.json");
        fs::write(&invalid, "{not-json").expect("write invalid");
        let from_invalid = load_catalog_with_fallback(&invalid);
        assert_eq!(from_invalid.provider_count, embedded.provider_count);

        let forbidden = dir.path().join("forbidden.json");
        fs::write(
            &forbidden,
            sample_catalog_json().replace("gpt-test", concat!("10", "17")),
        )
        .expect("write forbidden");
        let from_forbidden = load_catalog_with_fallback(&forbidden);
        assert_eq!(from_forbidden.provider_count, embedded.provider_count);

        let valid = dir.path().join("valid.json");
        fs::write(&valid, sample_catalog_json()).expect("write valid");
        let from_valid = load_catalog_with_fallback(&valid);
        assert_eq!(from_valid.provider_count, 1);
        assert_eq!(from_valid.providers[0].id, "openai");
    }

    #[test]
    fn active_catalog_override_path_honors_env_var_then_config_dir() {
        let with_env = catalog_override_path_from(
            &|key| (key == CATALOG_FILE_ENV).then(|| OsString::from("/tmp/custom-catalog.json")),
            PathBuf::from("/tmp/config"),
        );
        assert_eq!(with_env, PathBuf::from("/tmp/custom-catalog.json"));

        let empty_env = catalog_override_path_from(
            &|key| (key == CATALOG_FILE_ENV).then(|| OsString::from("")),
            PathBuf::from("/tmp/config"),
        );
        assert_eq!(
            empty_env,
            PathBuf::from("/tmp/config").join("catalog_data.json")
        );

        let no_env = catalog_override_path_from(&|_| None, PathBuf::from("/tmp/config"));
        assert_eq!(
            no_env,
            PathBuf::from("/tmp/config").join("catalog_data.json")
        );
    }

    #[test]
    fn runtime_catalog_save_and_clear_round_trip() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("nested").join("catalog_data.json");
        let raw = sample_catalog_json();

        let bad = raw.replace("gpt-test", concat!("arce", "hub"));
        assert!(save_runtime_catalog_raw_to(&path, &bad).is_err());
        assert!(!path.exists());

        let saved = save_runtime_catalog_raw_to(&path, &raw).expect("save catalog");
        assert_eq!(saved, path);
        assert_eq!(fs::read_to_string(&path).expect("read"), raw);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&path).expect("metadata").permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "catalog cache must be owner-only");
        }

        assert!(clear_runtime_catalog_at(&path).expect("clear"));
        assert!(!path.exists());
        assert!(!clear_runtime_catalog_at(&path).expect("clear missing"));
    }

    #[test]
    fn runtime_catalog_save_overwrites_existing_cache() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("catalog_data.json");
        let first = sample_catalog_json().replace("GPT Test", "First Catalog");
        let second = sample_catalog_json();

        save_runtime_catalog_raw_to(&path, &first).expect("save first catalog");
        assert_eq!(fs::read_to_string(&path).expect("read first"), first);

        let saved = save_runtime_catalog_raw_to(&path, &second).expect("overwrite catalog");
        assert_eq!(saved, path);
        assert_eq!(fs::read_to_string(&path).expect("read second"), second);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&path).expect("metadata").permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "catalog cache must be owner-only");
        }
    }
}
