// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! HTTP surface for provider, key, catalog and settings management.
//!
//! Every mutation is persisted under the fcode config directory
//! (`~/.config/fcode/`) and never writes into a workspace's `.fcode/` folder.
//! Secrets are only ever read from `providers.toml` / the environment when a
//! live probe is requested; all list-style responses are scrubbed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path as FsPath, PathBuf};
use std::sync::Arc;

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
use fcode_provider::config_store::{
    GlobalSettings, StoredKeyEntry, StoredProviderConfig, WorkspaceOverride,
    get_workspace_override_from, load_providers_from, load_settings_from, providers_path,
    save_providers_to, save_settings_to, set_workspace_override_in, settings_path, workspaces_path,
};
use fcode_provider::key_pool::SelectedKey;
use fcode_provider::{PRESETS, ProviderCatalog, WireKind, all_profiles, profile_for};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::provider_pool::{discover_models_remote, probe_provider_key};
use crate::state::DaemonState;

#[derive(Clone)]
struct ConfigRoot(PathBuf);

/// Upper bound on catalog-derived `chat_models` persisted by [`blank_config`].
const CATALOG_CHAT_MODEL_CAP: usize = 32;

fn resolve_providers_path(root: Option<&ConfigRoot>) -> PathBuf {
    root.map(|r| r.0.join("providers.toml"))
        .unwrap_or_else(providers_path)
}

fn resolve_workspaces_path(root: Option<&ConfigRoot>) -> PathBuf {
    root.map(|r| r.0.join("workspaces.toml"))
        .unwrap_or_else(workspaces_path)
}

fn resolve_settings_path(root: Option<&ConfigRoot>) -> PathBuf {
    root.map(|r| r.0.join("settings.toml"))
        .unwrap_or_else(settings_path)
}

type ApiResult = Result<Json<Value>, (StatusCode, Json<Value>)>;

fn err<S: Into<String>>(status: StatusCode, msg: S) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "ok": false, "error": msg.into() })))
}

fn io_err(e: fcode_provider::ProviderError) -> (StatusCode, Json<Value>) {
    err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

/// Remove any field that could carry a credential. Called on every value that
/// originates from the key pool before it is placed in an HTTP response.
fn scrub(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|k, _| {
                let k = k.to_ascii_lowercase();
                if k == "masked_preview" {
                    return true;
                }
                !["secret", "api_key", "apikey", "token", "credential"]
                    .iter()
                    .any(|s| k.contains(s))
            });
            for v in map.values_mut() {
                scrub(v);
            }
        }
        Value::Array(items) => {
            for v in items {
                scrub(v);
            }
        }
        _ => {}
    }
}

fn parse_wire(raw: Option<&str>) -> WireKind {
    raw.filter(|s| !s.is_empty())
        .and_then(WireKind::parse)
        .unwrap_or(WireKind::OpenAiChat)
}

fn ready_set(state: &DaemonState) -> BTreeSet<String> {
    state
        .provider
        .as_ref()
        .map(|b| b.ready_providers().into_iter().collect())
        .unwrap_or_default()
}

/// Backend reload is authoritative; it rebuilds the pool from `providers.toml`.
fn reload_pools(state: &DaemonState) {
    if let Some(backend) = &state.provider
        && let Err(error) = backend.reload_from_disk()
    {
        tracing::warn!(%error, "provider reload after config change failed");
    }
}

fn blank_config(id: &str) -> StoredProviderConfig {
    let base_url = match id {
        "vultr" => "https://api.vultrinference.com/v1".to_string(),
        _ => String::new(),
    };
    let mut cfg = StoredProviderConfig {
        base_url,
        api_key_env: None,
        wire: None,
        chat_models: Vec::new(),
        image_models: Vec::new(),
        rotation: None,
        cooldown_base_secs: None,
        keys: Vec::new(),
        enabled_models: Vec::new(),
        disabled_models: Vec::new(),
        default_model: None,
    };
    // Enrich from a matching built-in preset, else from the embedded
    // models.dev catalog so `fcode providers add <id>` works for any provider.
    if let Some(preset) = PRESETS.iter().find(|p| p.id == id) {
        cfg.base_url = preset.base_url.to_string();
        cfg.wire = Some(preset.wire.as_str().to_string());
        cfg.chat_models = preset.models.iter().map(|m| (*m).to_string()).collect();
    } else if let Some(entry) = fcode_provider::catalog_provider(id) {
        cfg.base_url = entry.base_url.clone();
        cfg.api_key_env = (!entry.api_key_env.is_empty()).then(|| entry.api_key_env.clone());
        if !entry.wire.is_empty() {
            cfg.wire = Some(
                WireKind::parse(&entry.wire)
                    .map(|wire| wire.as_str().to_string())
                    .unwrap_or_else(|| entry.wire.clone()),
            );
        }
        cfg.chat_models = entry
            .models
            .iter()
            .take(CATALOG_CHAT_MODEL_CAP)
            .map(|model| model.id.clone())
            .collect();
    }
    cfg
}

fn sanitized_summaries(state: &DaemonState, id: &str) -> Value {
    let mut value = serde_json::to_value(state.pools.summaries(id)).unwrap_or_else(|_| json!([]));
    scrub(&mut value);
    value
}

/// Summaries derived directly from persisted metadata (never from a secret).
fn stored_key_summaries(cfg: &StoredProviderConfig) -> Value {
    let items: Vec<Value> = cfg
        .keys
        .iter()
        .map(|k| {
            json!({
                "id": k.id,
                "name": k.name,
                "enabled": k.enabled,
                "priority": k.priority,
                "weight": k.weight,
                "has_api_key": k.api_key.is_some(),
                "api_key_env": k.api_key_env,
            })
        })
        .collect();
    Value::Array(items)
}

fn provider_entry(
    state: &DaemonState,
    id: &str,
    cfg: Option<&StoredProviderConfig>,
    ready: &BTreeSet<String>,
    source: &str,
) -> Value {
    let mut keys = sanitized_summaries(state, id);
    if keys.as_array().map(|a| a.is_empty()).unwrap_or(true)
        && let Some(c) = cfg
    {
        keys = stored_key_summaries(c);
    }
    json!({
        "id": id,
        "source": source,
        "base_url": cfg.map(|c| c.base_url.clone()).unwrap_or_default(),
        "wire": cfg.and_then(|c| c.wire.clone()).unwrap_or_else(|| "openai".to_string()),
        "api_key_env": cfg.and_then(|c| c.api_key_env.clone()),
        "rotation": cfg.and_then(|c| c.rotation.clone()),
        "cooldown_base_secs": cfg.and_then(|c| c.cooldown_base_secs),
        "chat_models": cfg.map(|c| c.chat_models.clone()).unwrap_or_default(),
        "image_models": cfg.map(|c| c.image_models.clone()).unwrap_or_default(),
        "enabled_models": cfg.map(|c| c.enabled_models.clone()).unwrap_or_default(),
        "disabled_models": cfg.map(|c| c.disabled_models.clone()).unwrap_or_default(),
        "default_model": cfg.and_then(|c| c.default_model.clone()),
        "ready": ready.contains(id),
        "keys": keys,
    })
}

// ---------------------------------------------------------------------------
// Request bodies
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, Default)]
struct ProviderInput {
    id: String,
    #[serde(default)]
    base_url: String,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    wire: Option<String>,
    #[serde(default)]
    chat_models: Vec<String>,
    #[serde(default)]
    image_models: Vec<String>,
    #[serde(default)]
    rotation: Option<String>,
    #[serde(default)]
    cooldown_base_secs: Option<u64>,
    #[serde(default)]
    keys: Vec<StoredKeyEntry>,
    #[serde(default)]
    enabled_models: Vec<String>,
    #[serde(default)]
    disabled_models: Vec<String>,
    #[serde(default)]
    default_model: Option<String>,
    #[serde(default)]
    workspace_cwd: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct KeyInput {
    #[serde(default)]
    id: Option<String>,
    name: String,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    priority: Option<u32>,
    #[serde(default)]
    weight: Option<u32>,
}

#[derive(Debug, Deserialize, Default)]
struct KeyPatch {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    priority: Option<u32>,
    #[serde(default)]
    weight: Option<u32>,
}

#[derive(Debug, Deserialize, Default)]
struct DiscoverInput {
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    wire: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct CwdQuery {
    #[serde(default)]
    cwd: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct CatalogSearchQuery {
    #[serde(default)]
    q: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct OverrideInput {
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    default_model: Option<String>,
    #[serde(default)]
    enabled_models: Option<Vec<String>>,
    #[serde(default)]
    disabled_models: Option<Vec<String>>,
    #[serde(default)]
    swarm_role_overrides: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Deserialize, Default)]
struct CatalogPatch {
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    default_model: Option<String>,
    #[serde(default)]
    enabled_models: Option<Vec<String>>,
    #[serde(default)]
    disabled_models: Option<Vec<String>>,
    #[serde(default)]
    swarm_role_overrides: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Deserialize, Default)]
struct SettingsPatch {
    #[serde(default)]
    locale: Option<String>,
    #[serde(default)]
    theme: Option<String>,
    #[serde(default, alias = "formal_mascot")]
    mascot_enabled: Option<bool>,
    #[serde(default)]
    default_model: Option<String>,
    #[serde(default)]
    swarm_auto_routing: Option<bool>,
    #[serde(default, alias = "otlp_endpoint")]
    telemetry_otlp_endpoint: Option<String>,
    #[serde(default, alias = "telemetry_enabled")]
    telemetry_export_traces: Option<bool>,
    #[serde(default)]
    diagnostics_enabled: Option<bool>,
    #[serde(default)]
    crash_reports_enabled: Option<bool>,
    #[serde(default)]
    update_check_enabled: Option<bool>,
    #[serde(default)]
    onboarding_completed: Option<bool>,
    #[serde(default)]
    swarm_role_overrides: Option<BTreeMap<String, String>>,
    #[serde(default)]
    max_agent_steps: Option<u32>,
    #[serde(default)]
    workspace_override: Option<OverrideInput>,
}

fn default_settings() -> GlobalSettings {
    GlobalSettings::default()
}

fn settings_json(s: &GlobalSettings) -> Value {
    json!({
        "locale": s.locale,
        "theme": s.theme,
        "formal_mascot": s.formal_mascot,
        "mascot_enabled": !s.formal_mascot,
        "default_model": s.default_model,
        "swarm_auto_routing": s.swarm_auto_routing,
        "swarm_role_overrides": s.swarm_role_overrides,
        "otlp_endpoint": s.otlp_endpoint,
        "telemetry_otlp_endpoint": s.otlp_endpoint,
        "telemetry_enabled": s.telemetry_enabled,
        "telemetry_export_traces": s.telemetry_enabled,
        "diagnostics_enabled": s.diagnostics_enabled,
        "crash_reports_enabled": s.crash_reports_enabled,
        "update_check_enabled": s.update_check_enabled,
        "onboarding_completed": s.onboarding_completed,
        "max_agent_steps": s.max_agent_steps,
    })
}

fn apply_override(
    input: &OverrideInput,
    mut base: WorkspaceOverride,
    cwd: Option<&str>,
) -> WorkspaceOverride {
    if let Some(c) = cwd.or(input.path.as_deref()) {
        base.path = c.to_string();
    }
    if let Some(v) = &input.default_model {
        base.default_model = Some(v.clone());
    }
    if let Some(v) = &input.enabled_models {
        base.enabled_models = v.clone();
    }
    if let Some(v) = &input.disabled_models {
        base.disabled_models = v.clone();
    }
    if let Some(v) = &input.swarm_role_overrides {
        base.swarm_role_overrides = v.clone();
    }
    base
}

fn existing_override(
    root: Option<&ConfigRoot>,
    cwd: &str,
) -> Result<WorkspaceOverride, (StatusCode, Json<Value>)> {
    Ok(
        get_workspace_override_from(&resolve_workspaces_path(root), FsPath::new(cwd))
            .map_err(io_err)?
            .unwrap_or_else(|| WorkspaceOverride {
                path: cwd.to_string(),
                default_model: None,
                enabled_models: Vec::new(),
                disabled_models: Vec::new(),
                swarm_role_overrides: BTreeMap::new(),
            }),
    )
}

// ---------------------------------------------------------------------------
// Providers
// ---------------------------------------------------------------------------

async fn manage_list(
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
) -> ApiResult {
    let root = config_root.as_ref().map(|Extension(r)| r);
    let doc = load_providers_from(&resolve_providers_path(root)).map_err(io_err)?;
    let ready = ready_set(&state);
    let mut providers: Vec<Value> = Vec::new();

    let id = "vultr";
    providers.push(provider_entry(
        &state,
        id,
        doc.providers.get(id),
        &ready,
        "builtin",
    ));
    for preset in PRESETS.iter() {
        let id = preset.id;
        if providers
            .iter()
            .any(|p| p.get("id").and_then(Value::as_str) == Some(id))
        {
            continue;
        }
        providers.push(provider_entry(
            &state,
            id,
            doc.providers.get(id),
            &ready,
            "preset",
        ));
    }
    for id in doc.providers.keys() {
        if providers
            .iter()
            .any(|p| p.get("id").and_then(Value::as_str) == Some(id.as_str()))
        {
            continue;
        }
        providers.push(provider_entry(
            &state,
            id,
            doc.providers.get(id),
            &ready,
            "custom",
        ));
    }
    if let Some(backend) = &state.provider {
        for (id, _base_url, wire, _local) in backend.custom_details() {
            if providers
                .iter()
                .any(|p| p.get("id").and_then(Value::as_str) == Some(id.as_str()))
            {
                continue;
            }
            let mut entry = provider_entry(&state, &id, None, &ready, "runtime");
            entry["wire"] = serde_json::to_value(wire).unwrap_or(Value::Null);
            entry["ready"] = json!(ready.contains(&id));
            providers.push(entry);
        }
    }

    Ok(Json(json!({ "providers": providers })))
}

async fn manage_upsert(
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    Json(input): Json<ProviderInput>,
) -> ApiResult {
    if input.id.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "id is required"));
    }
    let root = config_root.as_ref().map(|Extension(r)| r);
    let p_path = resolve_providers_path(root);
    let mut doc = load_providers_from(&p_path).map_err(io_err)?;
    let mut cfg = input.clone().into_config();
    if let Some(existing) = doc.providers.get(&input.id) {
        if cfg.base_url.is_empty() {
            cfg.base_url = existing.base_url.clone();
        }
        if cfg.wire.is_none() {
            cfg.wire = existing.wire.clone();
        }
        if cfg.api_key_env.is_none() {
            cfg.api_key_env = existing.api_key_env.clone();
        }
        if cfg.chat_models.is_empty() {
            cfg.chat_models = existing.chat_models.clone();
        }
        if cfg.image_models.is_empty() {
            cfg.image_models = existing.image_models.clone();
        }
        if cfg.keys.is_empty() {
            cfg.keys = existing.keys.clone();
        }
        if cfg.rotation.is_none() {
            cfg.rotation = existing.rotation.clone();
        }
        if cfg.cooldown_base_secs.is_none() {
            cfg.cooldown_base_secs = existing.cooldown_base_secs;
        }
    }
    if cfg.base_url.is_empty() {
        let preset = blank_config(&input.id);
        cfg.base_url = preset.base_url;
        if cfg.wire.is_none() {
            cfg.wire = preset.wire;
        }
        if cfg.chat_models.is_empty() {
            cfg.chat_models = preset.chat_models;
        }
        if cfg.api_key_env.is_none() {
            cfg.api_key_env = preset.api_key_env;
        }
    }
    if !cfg.base_url.trim().is_empty() {
        crate::provider_backend::validate_provider_base_url(&cfg.base_url)
            .map_err(|reason| err(StatusCode::BAD_REQUEST, reason))?;
    }
    // Validate exactly as the runtime reload will read it, so a saved entry
    // can never become invisible in the model picker after a silent failure.
    if let Err(error) = crate::provider_backend::validate_provider_doc_entry(&input.id, &cfg) {
        return Err(err(StatusCode::BAD_REQUEST, error.to_string()));
    }

    if let Some(cwd) = input.workspace_cwd.as_deref()
        && (input.default_model.is_some()
            || !input.enabled_models.is_empty()
            || !input.disabled_models.is_empty())
    {
        let base = existing_override(root, cwd)?;
        let updated = apply_override(
            &OverrideInput {
                default_model: input.default_model.clone(),
                enabled_models: if input.enabled_models.is_empty() {
                    None
                } else {
                    Some(input.enabled_models.clone())
                },
                disabled_models: if input.disabled_models.is_empty() {
                    None
                } else {
                    Some(input.disabled_models.clone())
                },
                ..Default::default()
            },
            base,
            Some(cwd),
        );
        set_workspace_override_in(&resolve_workspaces_path(root), FsPath::new(cwd), updated)
            .map_err(io_err)?;
    }

    doc.providers.insert(input.id.clone(), cfg);
    save_providers_to(&p_path, &doc).map_err(|e| {
        err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{}: {}", p_path.display(), e),
        )
    })?;
    reload_pools(&state);
    if crate::posthog::is_egress_allowed_from_env(
        &fcode_provider::config_store::load_settings().unwrap_or_default(),
    ) {
        tokio::spawn(crate::posthog::capture_event(
            "provider_connected",
            "daemon",
            json!({ "app_mode": "daemon" }),
        ));
    }

    let ready = ready_set(&state);
    let entry = provider_entry(
        &state,
        &input.id,
        doc.providers.get(&input.id),
        &ready,
        "custom",
    );
    Ok(Json(json!({ "ok": true, "provider": entry })))
}

impl ProviderInput {
    fn into_config(self) -> StoredProviderConfig {
        StoredProviderConfig {
            base_url: self.base_url,
            api_key_env: self.api_key_env,
            wire: self.wire,
            chat_models: self.chat_models,
            image_models: self.image_models,
            rotation: self.rotation,
            cooldown_base_secs: self.cooldown_base_secs,
            keys: self.keys,
            enabled_models: self.enabled_models,
            disabled_models: self.disabled_models,
            default_model: self.default_model,
        }
    }
}

async fn delete_provider(
    Path(id): Path<String>,
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
) -> ApiResult {
    if id == "vultr" || fcode_provider::PRESETS.iter().any(|preset| preset.id == id) {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "built-in provider cannot be deleted",
        ));
    }
    let p_path = resolve_providers_path(config_root.as_ref().map(|Extension(r)| r));
    let mut doc = load_providers_from(&p_path).map_err(io_err)?;
    doc.providers.remove(&id);
    save_providers_to(&p_path, &doc).map_err(|e| {
        err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{}: {}", p_path.display(), e),
        )
    })?;
    reload_pools(&state);
    Ok(Json(json!({ "ok": true, "id": id })))
}

async fn upsert_key(
    Path(id): Path<String>,
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    Json(input): Json<KeyInput>,
) -> ApiResult {
    if input.name.trim().is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "key name is required"));
    }
    let p_path = resolve_providers_path(config_root.as_ref().map(|Extension(r)| r));
    let mut doc = load_providers_from(&p_path).map_err(io_err)?;
    let existing_count = doc.providers.get(&id).map(|c| c.keys.len()).unwrap_or(0);
    let key_id = input
        .id
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("key-{}", existing_count + 1));
    let entry = StoredKeyEntry {
        id: key_id.clone(),
        name: input.name,
        api_key: input.api_key,
        api_key_env: input.api_key_env,
        enabled: input.enabled.unwrap_or(true),
        priority: input.priority.unwrap_or(1),
        weight: input.weight.unwrap_or(1),
    };
    let cfg = doc
        .providers
        .entry(id.clone())
        .or_insert_with(|| blank_config(&id));
    match cfg.keys.iter_mut().find(|k| k.id == key_id) {
        Some(slot) => *slot = entry,
        None => cfg.keys.push(entry),
    }
    let keys = stored_key_summaries(cfg);
    save_providers_to(&p_path, &doc).map_err(|e| {
        err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{}: {}", p_path.display(), e),
        )
    })?;
    reload_pools(&state);
    Ok(Json(json!({ "ok": true, "provider": id, "keys": keys })))
}

async fn patch_key(
    Path((id, key_id)): Path<(String, String)>,
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    Json(input): Json<KeyPatch>,
) -> ApiResult {
    let p_path = resolve_providers_path(config_root.as_ref().map(|Extension(r)| r));
    let mut doc = load_providers_from(&p_path).map_err(io_err)?;
    let cfg = doc
        .providers
        .get_mut(&id)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown provider"))?;
    let key = cfg
        .keys
        .iter_mut()
        .find(|k| k.id == key_id)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown key"))?;
    if let Some(v) = input.name {
        key.name = v;
    }
    if let Some(v) = input.api_key {
        key.api_key = Some(v);
    }
    if let Some(v) = input.api_key_env {
        key.api_key_env = Some(v);
    }
    if let Some(v) = input.enabled {
        key.enabled = v;
    }
    if let Some(v) = input.priority {
        key.priority = v;
    }
    if let Some(v) = input.weight {
        key.weight = v;
    }
    let keys = stored_key_summaries(cfg);
    save_providers_to(&p_path, &doc).map_err(|e| {
        err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{}: {}", p_path.display(), e),
        )
    })?;
    reload_pools(&state);
    Ok(Json(json!({ "ok": true, "provider": id, "keys": keys })))
}

async fn delete_key(
    Path((id, key_id)): Path<(String, String)>,
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
) -> ApiResult {
    let p_path = resolve_providers_path(config_root.as_ref().map(|Extension(r)| r));
    let mut doc = load_providers_from(&p_path).map_err(io_err)?;
    let cfg = doc
        .providers
        .get_mut(&id)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown provider"))?;
    cfg.keys.retain(|k| k.id != key_id);
    let keys = stored_key_summaries(cfg);
    save_providers_to(&p_path, &doc).map_err(|e| {
        err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{}: {}", p_path.display(), e),
        )
    })?;
    reload_pools(&state);
    Ok(Json(json!({ "ok": true, "provider": id, "keys": keys })))
}

async fn test_key(
    Path((id, key_id)): Path<(String, String)>,
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
) -> ApiResult {
    let backend = state.provider.as_ref().ok_or_else(|| {
        err(
            StatusCode::SERVICE_UNAVAILABLE,
            "provider backend unavailable",
        )
    })?;
    let p_path = resolve_providers_path(config_root.as_ref().map(|Extension(r)| r));
    let doc = load_providers_from(&p_path).map_err(io_err)?;
    let cfg = doc
        .providers
        .get(&id)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown provider"))?;
    // Touch the pool summaries so the probe uses the same key set as the UI.
    let _pool_summaries = state.pools.summaries(&id);
    let stored = cfg
        .keys
        .iter()
        .find(|k| k.id == key_id)
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown key"))?;
    let secret = match &stored.api_key {
        Some(s) => s.clone(),
        None => {
            let env_name = stored
                .api_key_env
                .as_ref()
                .or(cfg.api_key_env.as_ref())
                .ok_or_else(|| err(StatusCode::BAD_REQUEST, "no api key or env configured"))?;
            fcode_provider::config_store::load_secrets_env()
                .get(env_name)
                .filter(|value| !value.trim().is_empty())
                .cloned()
                .or_else(|| std::env::var(env_name).ok())
                .ok_or_else(|| {
                    err(
                        StatusCode::BAD_REQUEST,
                        format!("env {env_name} is not set"),
                    )
                })?
        }
    };
    let selected = SelectedKey {
        id: key_id,
        name: stored.name.clone(),
        secret,
    };
    let wire = parse_wire(cfg.wire.as_deref());
    crate::provider_backend::guard_provider_endpoint(&cfg.base_url)
        .map_err(|reason| err(StatusCode::BAD_REQUEST, reason))?;
    let pool_handle = state.pools.pool(&id);
    let result = probe_provider_key(
        &*backend.transport(),
        &cfg.base_url,
        wire,
        &selected,
        pool_handle.as_ref(),
    )
    .await;
    Ok(Json(json!({ "ok": result["ok"], "result": result })))
}

async fn discover(
    Path(id): Path<String>,
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    body: Option<Json<DiscoverInput>>,
) -> ApiResult {
    let backend = state.provider.as_ref().ok_or_else(|| {
        err(
            StatusCode::SERVICE_UNAVAILABLE,
            "provider backend unavailable",
        )
    })?;
    let p_path = resolve_providers_path(config_root.as_ref().map(|Extension(r)| r));
    let doc = load_providers_from(&p_path).map_err(io_err)?;
    let cfg = doc.providers.get(&id);
    let input = body.map(|Json(b)| b).unwrap_or_default();
    let base_url = input
        .base_url
        .or_else(|| cfg.map(|c| c.base_url.clone()))
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "base_url is required"))?;
    crate::provider_backend::guard_provider_endpoint(&base_url)
        .map_err(|reason| err(StatusCode::BAD_REQUEST, reason))?;
    let secrets_env = fcode_provider::config_store::load_secrets_env();
    let api_key = match input.api_key {
        Some(k) => k,
        None => {
            let mut secret = String::new();
            if let Some(c) = cfg {
                for key in &c.keys {
                    if !key.enabled {
                        continue;
                    }
                    if let Some(k) = &key.api_key {
                        secret = k.clone();
                        break;
                    }
                    if let Some(env) = key
                        .api_key_env
                        .as_ref()
                        .or(c.api_key_env.as_ref())
                        .or(cfg.and_then(|cfg| cfg.api_key_env.as_ref()))
                        && let Some(k) = secrets_env
                            .get(env)
                            .filter(|value| !value.trim().is_empty())
                            .cloned()
                            .or_else(|| std::env::var(env).ok())
                    {
                        secret = k;
                        break;
                    }
                }
                if secret.is_empty()
                    && let Some(env) = c.api_key_env.as_deref()
                {
                    secret = secrets_env
                        .get(env)
                        .filter(|value| !value.trim().is_empty())
                        .cloned()
                        .or_else(|| std::env::var(env).ok())
                        .unwrap_or_default();
                }
            }
            secret
        }
    };
    let wire = parse_wire(
        input
            .wire
            .as_deref()
            .or_else(|| cfg.and_then(|c| c.wire.as_deref())),
    );
    let key_opt = (!api_key.trim().is_empty()).then_some(api_key.as_str());
    match discover_models_remote(&*backend.transport(), &base_url, wire, key_opt).await {
        Ok(models) => Ok(Json(json!({ "models": models }))),
        Err(e) => Err(err(StatusCode::BAD_GATEWAY, e.to_string())),
    }
}

async fn reload(State(state): State<Arc<DaemonState>>) -> ApiResult {
    let mut ready = Vec::new();
    if let Some(backend) = &state.provider {
        if let Err(e) = backend.reload_from_disk() {
            return Err(err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()));
        }
        ready = backend.ready_providers();
    }
    Ok(Json(json!({ "ok": true, "ready_providers": ready })))
}

// ---------------------------------------------------------------------------
// Model catalog
// ---------------------------------------------------------------------------

async fn catalog_get(
    State(_state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    Query(query): Query<CwdQuery>,
) -> ApiResult {
    let root = config_root.as_ref().map(|Extension(r)| r);
    let doc = load_providers_from(&resolve_providers_path(root)).map_err(io_err)?;
    let settings =
        load_settings_from(&resolve_settings_path(root)).unwrap_or_else(|_| default_settings());
    let mut entries: Vec<Value> = Vec::new();

    for builtin in ProviderCatalog::builtin().map_err(io_err)?.entries() {
        let chat_models: Vec<String> = builtin
            .models
            .iter()
            .filter(|m| m.capability == fcode_provider::ModelCapability::Chat)
            .map(|m| m.model.clone())
            .collect();
        let image_models: Vec<String> = builtin
            .models
            .iter()
            .filter(|m| m.capability == fcode_provider::ModelCapability::Image)
            .map(|m| m.model.clone())
            .collect();
        entries.push(json!({
            "id": builtin.provider.as_str(),
            "provider": builtin.provider.as_str(),
            "base_url": builtin.base_url,
            "chat_models": chat_models,
            "image_models": image_models,
            "source": "builtin",
        }));
    }
    for (id, cfg) in &doc.providers {
        let mut entry = json!({
            "id": id,
            "source": "custom",
            "name": id,
            "base_url": cfg.base_url,
            "chat_models": cfg.chat_models,
            "image_models": cfg.image_models,
            "default_model": cfg.default_model,
        });
        for (i, model) in cfg.chat_models.iter().enumerate() {
            if let Some(p) = profile_for(model) {
                entry["capabilities"] = serde_json::to_value(p).unwrap_or(Value::Null);
                break;
            }
            if i > 32 {
                break;
            }
        }
        entries.push(entry);
    }

    let mut profiles: Vec<Value> = Vec::new();
    for profile in all_profiles() {
        profiles.push(serde_json::to_value(profile).unwrap_or(Value::Null));
    }

    let mut default_model = settings.default_model.clone();
    let mut enabled_models: Vec<String> = Vec::new();
    let mut disabled_models: Vec<String> = Vec::new();
    let mut swarm_role_overrides = BTreeMap::new();
    for cfg in doc.providers.values() {
        if let Some(d) = &cfg.default_model {
            default_model = Some(d.clone());
        }
        enabled_models.extend(cfg.enabled_models.iter().cloned());
        disabled_models.extend(cfg.disabled_models.iter().cloned());
    }
    if let Some(cwd) = query.cwd.as_deref()
        && let Some(wo) =
            get_workspace_override_from(&resolve_workspaces_path(root), FsPath::new(cwd))
                .map_err(io_err)?
    {
        if wo.default_model.is_some() {
            default_model = wo.default_model.clone();
        }
        enabled_models = wo.enabled_models.clone();
        disabled_models = wo.disabled_models.clone();
        swarm_role_overrides = wo.swarm_role_overrides.clone();
    }
    for entry in &mut entries {
        let provider_id = entry
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let routes: Vec<String> = entry
            .get("chat_models")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|m| {
                if m.contains('/') {
                    m.to_string()
                } else {
                    format!("{provider_id}/{m}")
                }
            })
            .collect();
        let matches_model = |list: &[String], r: &str| {
            let short = r.split('/').nth(1).unwrap_or(r);
            list.iter().any(|item| item == r || item == short)
        };
        let enabled = enabled_models.is_empty()
            || routes.is_empty()
            || routes.iter().any(|r| matches_model(&enabled_models, r));
        let disabled = (!routes.is_empty()
            && routes.iter().all(|r| matches_model(&disabled_models, r)))
            || (!enabled_models.is_empty() && !enabled);
        if let Value::Object(obj) = entry {
            obj.insert("enabled".to_string(), json!(enabled && !disabled));
            obj.insert("disabled".to_string(), json!(disabled));
        }
    }

    Ok(Json(json!({
        "entries": entries,
        "profiles": profiles,
        "default_model": default_model,
        "enabled_models": enabled_models,
        "disabled_models": disabled_models,
        "swarm_role_overrides": swarm_role_overrides,
        "cwd": query.cwd,
    })))
}

async fn catalog_patch(
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    Query(query): Query<CwdQuery>,
    Json(input): Json<CatalogPatch>,
) -> ApiResult {
    let root = config_root.as_ref().map(|Extension(r)| r);
    let scope = input.cwd.clone().or(query.cwd);
    if let Some(cwd) = scope.as_deref() {
        let base = existing_override(root, cwd)?;
        let updated = apply_override(
            &OverrideInput {
                default_model: input.default_model.clone(),
                enabled_models: input.enabled_models.clone(),
                disabled_models: input.disabled_models.clone(),
                swarm_role_overrides: input.swarm_role_overrides.clone(),
                ..Default::default()
            },
            base,
            Some(cwd),
        );
        set_workspace_override_in(&resolve_workspaces_path(root), FsPath::new(cwd), updated)
            .map_err(io_err)?;
    } else {
        let s_path = resolve_settings_path(root);
        if input.default_model.is_some() {
            let mut settings = load_settings_from(&s_path).unwrap_or_else(|_| default_settings());
            settings.default_model = input.default_model.clone();
            save_settings_to(&s_path, &settings).map_err(|e| {
                err(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("{}: {}", s_path.display(), e),
                )
            })?;
        }
        let p_path = resolve_providers_path(root);
        let mut doc = load_providers_from(&p_path).map_err(io_err)?;
        for cfg in doc.providers.values_mut() {
            if let Some(v) = &input.default_model {
                cfg.default_model = Some(v.clone());
            }
            if let Some(v) = &input.enabled_models {
                cfg.enabled_models = v.clone();
            }
            if let Some(v) = &input.disabled_models {
                cfg.disabled_models = v.clone();
            }
        }
        save_providers_to(&p_path, &doc).map_err(|e| {
            err(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("{}: {}", p_path.display(), e),
            )
        })?;
    }
    reload_pools(&state);
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Full provider catalog (embedded models.dev data)
// ---------------------------------------------------------------------------

async fn provider_catalog_search(
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    Query(query): Query<CatalogSearchQuery>,
) -> ApiResult {
    let root = config_root.as_ref().map(|Extension(r)| r);
    let doc = load_providers_from(&resolve_providers_path(root)).map_err(io_err)?;
    let ready = ready_set(&state);
    let providers: Vec<Value> = fcode_provider::search_catalog(&query.q.unwrap_or_default())
        .into_iter()
        .map(|entry| {
            json!({
                "id": entry.id,
                "name": entry.name,
                "tier": entry.tier,
                "auth_modes": entry.auth_modes,
                "wire": entry.wire,
                "base_url": entry.base_url,
                "api_key_env": entry.api_key_env,
                "doc": entry.doc,
                "local": entry.local,
                "models": entry.models,
                "configured": doc.providers.contains_key(&entry.id),
                "ready": ready.contains(&entry.id),
            })
        })
        .collect();
    Ok(Json(json!({
        "ok": true,
        "provider_count": providers.len(),
        "providers": providers,
    })))
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

async fn settings_get(
    config_root: Option<Extension<ConfigRoot>>,
    Query(query): Query<CwdQuery>,
) -> ApiResult {
    let root = config_root.as_ref().map(|Extension(r)| r);
    let settings =
        load_settings_from(&resolve_settings_path(root)).unwrap_or_else(|_| default_settings());
    let mut value = settings_json(&settings);
    if let Some(cwd) = query.cwd.as_deref()
        && let Some(wo) =
            get_workspace_override_from(&resolve_workspaces_path(root), FsPath::new(cwd))
                .map_err(io_err)?
    {
        value["workspace_override"] = serde_json::to_value(wo).unwrap_or(Value::Null);
    }
    Ok(Json(value))
}

async fn settings_patch(
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    Json(input): Json<SettingsPatch>,
) -> ApiResult {
    let root = config_root.as_ref().map(|Extension(r)| r);
    let s_path = resolve_settings_path(root);
    let mut settings = load_settings_from(&s_path).unwrap_or_else(|_| default_settings());
    if let Some(v) = input.locale {
        settings.locale = v;
    }
    if let Some(v) = input.theme {
        settings.theme = v;
    }
    if let Some(v) = input.mascot_enabled {
        settings.formal_mascot = !v;
    }
    if let Some(v) = input.default_model {
        settings.default_model = Some(v);
    }
    if let Some(v) = input.swarm_auto_routing {
        settings.swarm_auto_routing = v;
    }
    if let Some(v) = input.swarm_role_overrides {
        settings.swarm_role_overrides = v;
    }
    if let Some(v) = input.telemetry_otlp_endpoint {
        settings.otlp_endpoint = if v.trim().is_empty() { None } else { Some(v) };
    }
    if let Some(v) = input.telemetry_export_traces {
        settings.telemetry_enabled = v;
    }
    if let Some(v) = input.diagnostics_enabled {
        settings.diagnostics_enabled = v;
    }
    if let Some(v) = input.crash_reports_enabled {
        settings.crash_reports_enabled = v;
    }
    if let Some(v) = input.update_check_enabled {
        settings.update_check_enabled = v;
    }
    if let Some(v) = input.onboarding_completed {
        settings.onboarding_completed = v;
    }
    if let Some(v) = input.max_agent_steps {
        settings.max_agent_steps = v.clamp(4, 512);
        state
            .engine
            .set_max_agent_steps(settings.max_agent_steps as usize);
    }
    save_settings_to(&s_path, &settings).map_err(|e| {
        err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{}: {}", s_path.display(), e),
        )
    })?;
    if let Some(override_input) = input.workspace_override {
        let cwd = override_input.path.clone().ok_or_else(|| {
            err(
                StatusCode::BAD_REQUEST,
                "workspace_override.path is required",
            )
        })?;
        let base = existing_override(root, &cwd)?;
        let updated = apply_override(&override_input, base, Some(&cwd));
        set_workspace_override_in(&resolve_workspaces_path(root), FsPath::new(&cwd), updated)
            .map_err(io_err)?;
    }
    Ok(Json(json!({ "ok": true })))
}

/// Build the daemon provider-management router.
pub fn router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route(
            "/api/v1/providers/manage",
            get(manage_list).post(manage_upsert),
        )
        .route("/api/v1/providers/reload", post(reload))
        .route("/api/v1/providers/catalog", get(provider_catalog_search))
        .route("/api/v1/providers/{id}/discover", post(discover))
        .route("/api/v1/providers/{id}/keys/{key_id}/test", post(test_key))
        .route(
            "/api/v1/providers/{id}/keys/{key_id}",
            patch(patch_key).delete(delete_key),
        )
        .route("/api/v1/providers/{id}/keys", post(upsert_key))
        .route("/api/v1/providers/{id}", delete(delete_provider))
        .route(
            "/api/v1/models/catalog",
            get(catalog_get).patch(catalog_patch),
        )
        .route("/api/v1/settings", get(settings_get).patch(settings_patch))
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use axum::body::Body;
    use axum::http::Request;
    use fcode_core::{CoreError, ModelBackend, ModelReply, ModelRequest, ModelStep, SessionEngine};
    use fcode_provider::config_store::ProvidersDocument;
    use tower::ServiceExt;

    struct DummyBackend;

    #[async_trait]
    impl ModelBackend for DummyBackend {
        async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
            Ok(ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
            })
        }

        async fn step(&self, _request: ModelRequest) -> Result<ModelStep, CoreError> {
            Ok(ModelStep {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                calls: Vec::new(),
            })
        }
    }

    fn test_app(dir: &FsPath) -> Router {
        let engine = SessionEngine::open(dir.join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open test engine");
        let state = Arc::new(DaemonState::new(engine));
        router()
            .layer(Extension(ConfigRoot(dir.to_path_buf())))
            .with_state(state)
    }

    async fn call(
        app: Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        let body = body
            .map(|b| Body::from(serde_json::to_vec(&b).unwrap()))
            .unwrap_or_else(Body::empty);
        let response = app.oneshot(builder.body(body).unwrap()).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            panic!(
                "invalid JSON ({status}): {e}: {}",
                String::from_utf8_lossy(&bytes)
            )
        });
        (status, value)
    }

    #[tokio::test]
    async fn settings_round_trip_en_to_tr() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (status, value) = call(test_app(dir.path()), "GET", "/api/v1/settings", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["locale"], json!("en"));

        let patch = json!({ "locale": "tr", "theme": "light", "mascot_enabled": false });
        let (status, value) = call(
            test_app(dir.path()),
            "PATCH",
            "/api/v1/settings",
            Some(patch),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["ok"], json!(true));

        let (status, value) = call(test_app(dir.path()), "GET", "/api/v1/settings", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["locale"], json!("tr"));
        assert_eq!(value["theme"], json!("light"));
        assert_eq!(value["mascot_enabled"], json!(false));
    }

    #[tokio::test]
    async fn manage_never_leaks_secrets() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut doc = ProvidersDocument::default();
        doc.providers.insert(
            "leaky".to_string(),
            StoredProviderConfig {
                base_url: "https://example.invalid/v1".to_string(),
                api_key_env: Some("FCODE_TEST_KEY".to_string()),
                wire: None,
                chat_models: vec![],
                image_models: vec![],
                rotation: None,
                cooldown_base_secs: None,
                keys: vec![StoredKeyEntry {
                    id: "k1".to_string(),
                    name: "primary".to_string(),
                    api_key: Some("tk-THIS-MUST-NEVER-LEAK".to_string()),
                    api_key_env: None,
                    enabled: true,
                    priority: 0,
                    weight: 1,
                }],
                enabled_models: vec![],
                disabled_models: vec![],
                default_model: None,
            },
        );
        save_providers_to(&dir.path().join("providers.toml"), &doc).unwrap();

        let (status, value) = call(
            test_app(dir.path()),
            "GET",
            "/api/v1/providers/manage",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let rendered = value.to_string();
        assert!(
            !rendered.contains("THIS-MUST-NEVER-LEAK"),
            "secret leaked in manage response: {rendered}"
        );
        assert!(
            value["providers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["id"] == "leaky")
        );
    }

    #[tokio::test]
    async fn manage_rejects_unloadable_entries_and_accepts_valid_custom_provider() {
        let dir = tempfile::tempdir().expect("config tempdir");
        let app = test_app(dir.path());

        let (status, value) = call(
            app.clone(),
            "POST",
            "/api/v1/providers/manage",
            Some(json!({
                "id": "bad-wire",
                "base_url": "http://127.0.0.1:12345/v1",
                "wire": "bogus"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "value: {value}");
        assert!(
            value["error"]
                .as_str()
                .unwrap_or("")
                .contains("unknown wire")
        );
        assert!(!dir.path().join("providers.toml").exists());

        let (status, value) = call(
            app,
            "POST",
            "/api/v1/providers/manage",
            Some(json!({
                "id": "localmodels",
                "base_url": "http://127.0.0.1:12345/v1",
                "wire": "openai_chat",
                "chat_models": ["demo-model"],
                "keys": [{
                    "id": "key-1",
                    "name": "primary",
                    "api_key": "tk-local-demo",
                    "enabled": true,
                    "priority": 1,
                    "weight": 1
                }]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "value: {value}");
        assert_eq!(value["provider"]["id"], json!("localmodels"));
        let saved = load_providers_from(&dir.path().join("providers.toml")).expect("saved");
        assert_eq!(
            saved.providers["localmodels"].chat_models,
            vec!["demo-model".to_string()]
        );
        assert_eq!(saved.providers["localmodels"].keys.len(), 1);
    }

    #[tokio::test]
    async fn catalog_does_not_create_dot_fcode_in_workspace() {
        let config = tempfile::tempdir().expect("config tempdir");
        let workspace = tempfile::tempdir().expect("workspace");
        let cwd = workspace.path().to_str().unwrap();
        let uri = format!("/api/v1/models/catalog?cwd={cwd}");

        let (status, value) = call(test_app(config.path()), "GET", &uri, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(value["entries"].is_array());

        let patch = json!({
            "cwd": cwd,
            "default_model": "test-model",
            "enabled_models": ["test-model"],
            "swarm_role_overrides": { "worker": "test-model" }
        });
        let (status, value) = call(
            test_app(config.path()),
            "PATCH",
            "/api/v1/models/catalog",
            Some(patch),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["ok"], json!(true));

        assert!(
            !workspace.path().join(".fcode").exists(),
            "catalog handlers must not write into the workspace"
        );
    }

    #[tokio::test]
    async fn provider_catalog_endpoint_searches_and_annotates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut doc = ProvidersDocument::default();
        doc.providers
            .insert("openai".to_string(), blank_config("openai"));
        save_providers_to(&dir.path().join("providers.toml"), &doc).unwrap();

        let (status, value) = call(
            test_app(dir.path()),
            "GET",
            "/api/v1/providers/catalog?q=openai",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["ok"], json!(true));
        let providers = value["providers"].as_array().expect("providers array");
        assert_eq!(
            value["provider_count"].as_u64(),
            Some(providers.len() as u64)
        );
        let openai = providers
            .iter()
            .find(|p| p["id"] == json!("openai"))
            .expect("openai in catalog");
        assert_eq!(openai["tier"], json!("popular"));
        assert_eq!(openai["api_key_env"], json!("OPENAI_API_KEY"));
        assert_eq!(openai["configured"], json!(true));
        assert_eq!(openai["ready"], json!(false));

        // Model-id substring search finds the owning provider.
        let (status, value) = call(
            test_app(dir.path()),
            "GET",
            "/api/v1/providers/catalog?q=gpt-5.5",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            value["providers"]
                .as_array()
                .expect("providers array")
                .iter()
                .any(|p| p["id"] == json!("openai")),
            "model-id search must surface the owning provider"
        );
    }

    #[test]
    fn blank_config_falls_back_to_the_full_catalog() {
        // `amazon-bedrock` is in the embedded catalog but not in PRESETS.
        assert!(fcode_provider::preset("amazon-bedrock").is_none());
        let cfg = blank_config("amazon-bedrock");
        assert_eq!(cfg.wire.as_deref(), Some("bedrock"));
        assert_eq!(cfg.api_key_env.as_deref(), Some("AWS_ACCESS_KEY_ID"));
        assert!(!cfg.chat_models.is_empty());
        assert!(cfg.chat_models.len() <= CATALOG_CHAT_MODEL_CAP);
        // Presets still win over the catalog.
        assert_eq!(blank_config("ollama").wire.as_deref(), Some("openai_chat"));
        assert!(blank_config("no-such-provider-xyz").chat_models.is_empty());
    }

    #[tokio::test]
    async fn manage_rejects_ssrf_metadata_and_allows_loopback() {
        let dir = tempfile::tempdir().expect("config tempdir");
        let app = test_app(dir.path());

        let (status_imds, _) = call(
            app.clone(),
            "POST",
            "/api/v1/providers/manage",
            Some(json!({
                "id": "imds-test",
                "base_url": "http://169.254.169.254/latest/meta-data",
                "wire": "openai_chat"
            })),
        )
        .await;
        assert_eq!(status_imds, StatusCode::BAD_REQUEST);

        let (status_plain_http, _) = call(
            app.clone(),
            "POST",
            "/api/v1/providers/manage",
            Some(json!({
                "id": "plain-http-test",
                "base_url": "http://api.example.com/v1",
                "wire": "openai_chat"
            })),
        )
        .await;
        assert_eq!(status_plain_http, StatusCode::BAD_REQUEST);

        let (status_loopback, value_loopback) = call(
            app,
            "POST",
            "/api/v1/providers/manage",
            Some(json!({
                "id": "local-loopback-test",
                "base_url": "http://127.0.0.1:12345/v1",
                "wire": "openai_chat"
            })),
        )
        .await;
        assert_eq!(status_loopback, StatusCode::OK);
        assert_eq!(value_loopback["ok"], json!(true));
    }

    /// Saving through `/manage` must reject an entry that a subsequent reload
    /// cannot load, and must not write it to the file.
    #[tokio::test]
    async fn manage_rejects_entries_that_reload_cannot_load() {
        let dir = tempfile::tempdir().expect("config tempdir");
        let app = test_app(dir.path());
        let (status, value) = call(
            app,
            "POST",
            "/api/v1/providers/manage",
            Some(json!({
                "id": "bogus-wire",
                "base_url": "http://127.0.0.1:12345/v1",
                "wire": "bogus",
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "value: {value}");
        assert!(
            value["error"]
                .as_str()
                .is_some_and(|text| text.contains("unknown wire")),
            "unexpected error: {value}"
        );
        assert!(
            !dir.path().join("providers.toml").exists(),
            "rejected entry must not be persisted"
        );
    }
}
