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

use crate::provider_connect::{PendingBrowserFlow, PendingConnectFlow, PendingDeviceFlow};
use crate::provider_pool::{discover_models_remote, probe_provider_key};
use fcode_provider::{
    ConnectMethod, DevicePoll, OAuthConfig, exchange_authorization_code, poll_device_token,
    start_device_authorization,
};

use crate::state::DaemonState;

#[derive(Clone)]
struct ConfigRoot(PathBuf);

#[derive(Clone)]
struct CatalogSource(Arc<fcode_provider::FullCatalog>);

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

async fn check_vertex_auth(
    auth: &fcode_provider::VertexAuth,
    transport: &dyn fcode_provider::HttpTransport,
) -> Result<(), String> {
    auth.bearer(transport)
        .await
        .map_err(|error| error.to_string())?;
    if !auth.has_project() {
        return Err(
            "Vertex project missing: set GOOGLE_CLOUD_PROJECT or configure ADC project_id"
                .to_string(),
        );
    }
    Ok(())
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

fn blank_config_with_catalog(
    id: &str,
    catalog: &fcode_provider::FullCatalog,
) -> StoredProviderConfig {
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
    // models.dev catalog so `fcode providers connect <id>` works for any provider.
    if let Some(preset) = PRESETS.iter().find(|p| p.id == id) {
        cfg.base_url = preset.base_url.to_string();
        cfg.wire = Some(preset.wire.as_str().to_string());
        cfg.chat_models = preset.models.iter().map(|m| (*m).to_string()).collect();
    } else if let Some(entry) = catalog.provider(id) {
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
            .supported_models()
            .into_iter()
            .take(CATALOG_CHAT_MODEL_CAP)
            .map(|model| model.id.clone())
            .collect();
    }
    cfg
}

fn blank_config(id: &str) -> StoredProviderConfig {
    blank_config_with_catalog(id, fcode_provider::full_catalog())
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
struct ConnectInput {
    #[serde(default)]
    id: String,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    wire: Option<String>,
    #[serde(default)]
    chat_models: Option<Vec<String>>,
    #[serde(default)]
    default_model: Option<String>,
    #[serde(default)]
    test: Option<bool>,
    #[serde(default)]
    oauth: Option<OAuthConfig>,
}

#[derive(Debug, Deserialize, Default)]
struct ConnectStartInput {
    #[serde(default)]
    id: String,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    wire: Option<String>,
    #[serde(default)]
    oauth: Option<OAuthConfig>,
}

#[derive(Debug, Deserialize, Default)]
struct ConnectPollInput {
    #[serde(default)]
    flow_id: String,
}

#[derive(Debug, Deserialize, Default)]
struct ConnectCompleteInput {
    #[serde(default)]
    flow_id: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    code_verifier: Option<String>,
    #[serde(default)]
    redirect_uri: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
struct ConnectVerifyInput {
    #[serde(default)]
    id: String,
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
    update_channel: Option<String>,
    #[serde(default)]
    update_auto_download_enabled: Option<bool>,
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
        "update_channel": s.update_channel,
        "update_auto_download_enabled": s.update_auto_download_enabled,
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
        let origin_changed =
            !input.base_url.trim().is_empty() && input.base_url.trim() != existing.base_url.trim();
        if !origin_changed {
            if cfg.base_url.is_empty() {
                cfg.base_url = existing.base_url.clone();
            }
            if cfg.api_key_env.is_none() {
                cfg.api_key_env = existing.api_key_env.clone();
            }
            if cfg.keys.is_empty() {
                cfg.keys = existing.keys.clone();
            }
        }
        if cfg.wire.is_none() {
            cfg.wire = existing.wire.clone();
        }
        if cfg.chat_models.is_empty() {
            cfg.chat_models = existing.chat_models.clone();
        }
        if cfg.image_models.is_empty() {
            cfg.image_models = existing.image_models.clone();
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
    if id == "vultr" {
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
    let requested_base_url = input
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let base_url = requested_base_url
        .clone()
        .or_else(|| cfg.map(|c| c.base_url.clone()))
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, "base_url is required"))?;
    crate::provider_backend::guard_provider_endpoint(&base_url)
        .map_err(|reason| err(StatusCode::BAD_REQUEST, reason))?;
    let origin_changed = cfg.is_some_and(|c| c.base_url.trim() != base_url.trim());
    let explicit_api_key = input
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    if origin_changed && explicit_api_key.is_none() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "changing base_url requires an explicit api_key",
        ));
    }
    let secrets_env = fcode_provider::config_store::load_secrets_env();
    let api_key = match explicit_api_key {
        Some(k) => k,
        None if origin_changed => String::new(),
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

async fn local_probe(State(state): State<Arc<DaemonState>>) -> ApiResult {
    let backend = state.provider.as_ref().ok_or_else(|| {
        err(
            StatusCode::SERVICE_UNAVAILABLE,
            "provider backend unavailable",
        )
    })?;
    let transport = backend.transport();
    let mut servers = Vec::new();
    for preset in PRESETS.iter().filter(|preset| preset.local) {
        let Some(models) = fcode_provider::probe_local_preset(
            &*transport,
            preset.id,
            preset.base_url,
            fcode_provider::LOCAL_PROBE_TIMEOUT,
        )
        .await
        else {
            continue;
        };
        if models.is_empty() {
            continue;
        }
        servers.push(json!({
            "id": preset.id,
            "name": preset.name,
            "base_url": preset.base_url,
            "wire": preset.wire.as_str(),
            "local": true,
            "detected": true,
            "models": models,
            "description": preset.description,
        }));
    }
    Ok(Json(json!({ "ok": true, "servers": servers })))
}

fn validate_provider_id(id: &str) -> Result<String, (StatusCode, Json<Value>)> {
    let id = id.trim().to_ascii_lowercase();
    if id.is_empty()
        || id.len() > 48
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "provider id must be 1..=48 lowercase letters, digits, '-' or '_'",
        ));
    }
    Ok(id)
}

fn provider_oauth_config(
    _catalog: &fcode_provider::FullCatalog,
    _id: &str,
    input: Option<OAuthConfig>,
) -> Option<OAuthConfig> {
    input.filter(|cfg| cfg.supports_device_code() || cfg.supports_browser())
}

fn supported_connect_methods(
    catalog: &fcode_provider::FullCatalog,
    id: &str,
    oauth: Option<&OAuthConfig>,
) -> Vec<ConnectMethod> {
    let mut methods = vec![ConnectMethod::ApiKey];
    // Device/browser sign-in is available only when explicit OAuth endpoints are supplied.
    // Catalog auth_modes may advertise OAuth capability, but runtime requires concrete endpoints.
    if oauth.is_some_and(OAuthConfig::supports_device_code) {
        methods.push(ConnectMethod::DeviceCode);
    }
    if oauth.is_some_and(OAuthConfig::supports_browser) {
        methods.push(ConnectMethod::Browser);
    }
    // Keep catalog id referenced for future provider-declared oauth metadata.
    let _ = catalog.provider(id);
    methods
}

fn method_not_supported(
    id: &str,
    method: ConnectMethod,
    methods: &[ConnectMethod],
) -> (StatusCode, Json<Value>) {
    let supported = methods
        .iter()
        .map(|m| m.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let hint = match method {
        ConnectMethod::DeviceCode | ConnectMethod::Browser => {
            " Provide oauth endpoints (client_id, token_url, and device_authorization_url/authorization_url) via API, or use --method api_key."
        }
        ConnectMethod::ApiKey => "",
    };
    err(
        StatusCode::BAD_REQUEST,
        format!(
            "provider `{id}` does not support method `{}` with current configuration; supported: {supported}.{hint}",
            method.as_str()
        ),
    )
}

fn new_flow_id(prefix: &str, provider_id: &str) -> String {
    let nanos = jiff::Timestamp::now().as_nanosecond();
    format!("{prefix}-{provider_id}-{nanos:x}")
}

fn sanitize_provider_test_result(mut result: Value) -> Value {
    // never leak secrets; only keep safe fields
    if let Some(obj) = result.as_object_mut() {
        for k in [
            "access_token",
            "refresh_token",
            "id_token",
            "api_key",
            "secret",
            "token",
        ] {
            obj.remove(k);
        }
        if let Some(err) = obj.get("error").and_then(Value::as_str) {
            let err = err.to_string();
            // remove anything that looks like a token
            let lower = err.to_ascii_lowercase();
            if lower.contains("bearer ")
                || lower.contains("sk-")
                || lower.contains("token") && lower.contains("eyj")
            {
                obj.insert(
                    "error".to_string(),
                    Value::String("verification failed".to_string()),
                );
            }
        }
    }
    result
}

async fn verify_provider_config(
    state: &Arc<DaemonState>,
    id: &str,
    cfg: &StoredProviderConfig,
    api_key_override: Option<String>,
) -> Result<Value, (StatusCode, Json<Value>)> {
    let backend = state.provider.as_ref().ok_or_else(|| {
        err(
            StatusCode::SERVICE_UNAVAILABLE,
            "provider backend unavailable for live test",
        )
    })?;
    let transport = backend.transport();
    let wire = parse_wire(cfg.wire.as_deref());
    let started = std::time::Instant::now();
    if wire == WireKind::Vertex {
        let auth = backend.vertex_auth();
        return match check_vertex_auth(&auth, &*transport).await {
            Ok(()) => Ok(json!({
                "ok": true,
                "skipped": false,
                "status": Value::Null,
                "latency_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                "models_count": cfg.chat_models.len(),
                "error": Value::Null,
                "auth": "google_adc",
            })),
            Err(_) => Ok(json!({
                "ok": false,
                "skipped": false,
                "status": Value::Null,
                "latency_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                "models_count": 0,
                "error": "vertex authentication verification failed",
            })),
        };
    }

    let local = crate::provider_backend::is_loopback_base(&cfg.base_url);
    let secret = match resolve_provider_secret(id, cfg, api_key_override) {
        Some(secret) => secret,
        None if local => "fcode-local-no-key".to_string(),
        None => {
            return Ok(json!({
                "ok": false,
                "skipped": false,
                "status": Value::Null,
                "latency_ms": 0,
                "models_count": 0,
                "error": "missing API key: complete sign-in or configure an environment variable",
            }));
        }
    };
    let selected = SelectedKey {
        id: "connect".to_string(),
        name: "default".to_string(),
        secret: secret.clone(),
    };
    let pool_handle = state.pools.pool(id);
    let mut result = probe_provider_key(
        &*transport,
        &cfg.base_url,
        wire,
        &selected,
        pool_handle.as_ref(),
    )
    .await;
    // Do not expose raw errors that may contain secrets.
    if result.get("ok").and_then(Value::as_bool) != Some(true)
        && let Some(obj) = result.as_object_mut()
    {
        obj.insert(
            "error".to_string(),
            Value::String("provider verification failed".to_string()),
        );
    }
    Ok(sanitize_provider_test_result(result))
}

fn store_api_key(cfg: &mut StoredProviderConfig, secret: &str) {
    if let Some(slot) = cfg.keys.iter_mut().find(|key| key.name == "default") {
        slot.api_key = Some(secret.to_string());
        slot.enabled = true;
    } else {
        let key_id = format!("key-{}", cfg.keys.len() + 1);
        cfg.keys.push(StoredKeyEntry {
            id: key_id,
            name: "default".to_string(),
            api_key: Some(secret.to_string()),
            api_key_env: None,
            enabled: true,
            priority: 1,
            weight: 1,
        });
    }
}

fn apply_verified_models(cfg: &mut StoredProviderConfig, test: &Value) {
    if !cfg.chat_models.is_empty() {
        return;
    }
    let Some(models) = test.get("models").and_then(Value::as_array) else {
        return;
    };
    let mut ids = models
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    if !ids.is_empty() {
        cfg.chat_models = ids;
    }
}

fn persist_provider_config(
    state: &Arc<DaemonState>,
    root: Option<&ConfigRoot>,
    id: &str,
    cfg: StoredProviderConfig,
) -> Result<Value, (StatusCode, Json<Value>)> {
    let p_path = resolve_providers_path(root);
    let mut doc = load_providers_from(&p_path).map_err(io_err)?;
    doc.providers.insert(id.to_string(), cfg);
    save_providers_to(&p_path, &doc).map_err(|e| {
        err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{}: {}", p_path.display(), e),
        )
    })?;
    reload_pools(state);
    let ready = ready_set(state);
    let source = if fcode_provider::PRESETS.iter().any(|preset| preset.id == id) {
        "preset"
    } else {
        "custom"
    };
    let entry = provider_entry(state, id, doc.providers.get(id), &ready, source);
    let models = doc
        .providers
        .get(id)
        .map(|c| c.chat_models.clone())
        .unwrap_or_default();
    Ok(json!({"provider": entry, "models": models}))
}

fn resolve_provider_secret(
    id: &str,
    cfg: &StoredProviderConfig,
    api_key_override: Option<String>,
) -> Option<String> {
    if let Some(secret) = api_key_override
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return Some(secret.to_string());
    }
    let secrets_env = fcode_provider::config_store::load_secrets_env();
    let preset_env = PRESETS
        .iter()
        .find(|preset| preset.id == id)
        .map(|preset| preset.api_key_env)
        .filter(|env| !env.is_empty());
    for key in cfg.keys.iter().filter(|key| key.enabled) {
        if let Some(secret) = key
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            return Some(secret.to_string());
        }
        let key_env = key
            .api_key_env
            .as_deref()
            .or(cfg.api_key_env.as_deref())
            .or(preset_env);
        if let Some(env) = key_env {
            if let Some(secret) = secrets_env
                .get(env)
                .map(String::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                return Some(secret.to_string());
            }
            if let Ok(secret) = std::env::var(env)
                && !secret.trim().is_empty()
            {
                return Some(secret);
            }
        }
    }
    let env = cfg.api_key_env.as_deref().or(preset_env);
    env.and_then(|env| {
        secrets_env
            .get(env)
            .map(String::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| {
                std::env::var(env)
                    .ok()
                    .filter(|value| !value.trim().is_empty())
            })
    })
}

fn apply_pending_endpoint(
    cfg: &mut StoredProviderConfig,
    base_url: &str,
    wire: Option<&str>,
) -> Result<bool, (StatusCode, Json<Value>)> {
    let mut changed = false;
    let base_url = base_url.trim();
    if !base_url.is_empty() && cfg.base_url.trim() != base_url {
        changed = true;
        cfg.base_url = base_url.to_string();
    }
    if let Some(wire) = wire.map(str::trim).filter(|value| !value.is_empty()) {
        let current = cfg.wire.as_deref().unwrap_or_default();
        if current != wire {
            changed = true;
            cfg.wire = Some(wire.to_string());
        }
    }
    if changed {
        let wire_kind = parse_wire(cfg.wire.as_deref());
        if wire_kind == WireKind::Vertex {
            crate::provider_backend::validate_provider_base_url(&cfg.base_url)
                .map_err(|reason| err(StatusCode::BAD_REQUEST, reason))?;
        } else {
            crate::provider_backend::guard_provider_endpoint(&cfg.base_url)
                .map_err(|reason| err(StatusCode::BAD_REQUEST, reason))?;
        }
    }
    Ok(changed)
}
async fn connect_provider(
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    catalog_source: Option<Extension<CatalogSource>>,
    Json(input): Json<ConnectInput>,
) -> ApiResult {
    let id = validate_provider_id(&input.id)?;
    let root = config_root.as_ref().map(|Extension(r)| r);
    let p_path = resolve_providers_path(root);
    let mut doc = load_providers_from(&p_path).map_err(io_err)?;
    let mut cfg = doc
        .providers
        .get(&id)
        .cloned()
        .unwrap_or_else(|| blank_config(&id));
    let original_base_url = cfg.base_url.trim().to_string();
    let requested_api_key_env = input
        .api_key_env
        .as_deref()
        .map(str::trim)
        .is_some_and(|value| !value.is_empty());
    if let Some(url) = input
        .base_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        cfg.base_url = url.to_string();
    }
    if let Some(wire) = input
        .wire
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if fcode_provider::WireKind::parse(wire).is_none() {
            return Err(err(
                StatusCode::BAD_REQUEST,
                format!(
                    "unknown wire `{wire}`; use openai_chat, openai_responses, anthropic_messages, gemini_native, vertex, or ollama"
                ),
            ));
        }
        cfg.wire = Some(wire.to_string());
    }
    if let Some(env) = input
        .api_key_env
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if !env
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
        {
            return Err(err(
                StatusCode::BAD_REQUEST,
                "api_key_env must be an uppercase environment variable name",
            ));
        }
        cfg.api_key_env = Some(env.to_string());
    }
    if let Some(models) = input
        .chat_models
        .as_ref()
        .filter(|models| !models.is_empty())
    {
        cfg.chat_models.clone_from(models);
    }
    if let Some(default_model) = input
        .default_model
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        cfg.default_model = Some(default_model.to_string());
    }
    let api_key = input
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let wire = parse_wire(cfg.wire.as_deref());
    let local = crate::provider_backend::is_loopback_base(&cfg.base_url);
    let base_url_changed = cfg.base_url.trim() != original_base_url;
    let requested_method = match input.method.as_deref() {
        Some(raw) => ConnectMethod::parse(raw).ok_or_else(|| {
            err(
                StatusCode::BAD_REQUEST,
                "method must be one of: api_key, device_code, browser",
            )
        })?,
        None => ConnectMethod::ApiKey,
    };
    let catalog = catalog_source
        .as_ref()
        .map(|Extension(source)| source.0.as_ref())
        .unwrap_or_else(|| fcode_provider::full_catalog());
    let oauth = provider_oauth_config(catalog, &id, input.oauth.clone());
    let methods = supported_connect_methods(catalog, &id, oauth.as_ref());
    if !methods.contains(&requested_method) {
        return Err(method_not_supported(&id, requested_method, &methods));
    }
    if base_url_changed {
        if !local && wire != WireKind::Vertex && api_key.is_none() && !requested_api_key_env {
            return Err(err(
                StatusCode::BAD_REQUEST,
                "changing base_url requires an explicit api_key or api_key_env",
            ));
        }
        cfg.keys.clear();
        if !requested_api_key_env {
            cfg.api_key_env = None;
        }
    }
    match requested_method {
        ConnectMethod::ApiKey => {
            if let Some(secret) = api_key.as_ref() {
                store_api_key(&mut cfg, secret);
            }
        }
        ConnectMethod::DeviceCode | ConnectMethod::Browser => {
            return Err(err(
                StatusCode::BAD_REQUEST,
                format!(
                    "method `{}` requires /api/v1/providers/connect/start and flow completion endpoints",
                    requested_method.as_str()
                ),
            ));
        }
    }
    if cfg.base_url.trim().is_empty() {
        if let Some(entry) = fcode_provider::catalog_provider(&id)
            && let Some(reason) = entry.unsupported_reason()
        {
            return Err(err(
                StatusCode::BAD_REQUEST,
                format!("provider `{id}` is unsupported: {reason}"),
            ));
        }
        return Err(err(
            StatusCode::BAD_REQUEST,
            format!("provider `{id}` requires a base_url; use Advanced settings"),
        ));
    }
    if wire == WireKind::Vertex {
        crate::provider_backend::validate_provider_base_url(&cfg.base_url)
            .map_err(|reason| err(StatusCode::BAD_REQUEST, reason))?;
    } else {
        crate::provider_backend::guard_provider_endpoint(&cfg.base_url)
            .map_err(|reason| err(StatusCode::BAD_REQUEST, reason))?;
    }
    if let Err(error) = crate::provider_backend::validate_provider_doc_entry_shape(&id, &cfg) {
        return Err(err(StatusCode::BAD_REQUEST, error.to_string()));
    }
    let wants_test = input.test.unwrap_or(true);
    let mut test_result = json!({
        "ok": true,
        "skipped": true,
        "status": Value::Null,
        "latency_ms": 0,
        "models_count": cfg.chat_models.len(),
        "error": Value::Null,
    });
    if wants_test {
        test_result = verify_provider_config(&state, &id, &cfg, api_key.clone()).await?;
        if test_result["ok"].as_bool().unwrap_or(false) {
            let local = crate::provider_backend::is_loopback_base(&cfg.base_url);
            let wire_kind = parse_wire(cfg.wire.as_deref());
            let transport = state
                .provider
                .as_ref()
                .ok_or_else(|| {
                    err(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "provider backend unavailable for live test",
                    )
                })?
                .transport();
            let secret_for_discovery = resolve_provider_secret(&id, &cfg, api_key.clone())
                .or_else(|| local.then(|| "fcode-local-no-key".to_string()));
            if (cfg.chat_models.is_empty() || local)
                && let Some(secret) = secret_for_discovery
                && let Ok(discovered) = discover_models_remote(
                    &*transport,
                    &cfg.base_url,
                    wire_kind,
                    Some(secret.as_str()),
                )
                .await
                && !discovered.is_empty()
            {
                cfg.chat_models = discovered.clone();
                if let Some(obj) = test_result.as_object_mut() {
                    obj.insert("models_count".to_string(), json!(discovered.len()));
                }
            }
        }
    }
    doc.providers.insert(id.clone(), cfg);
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
            json!({ "app_mode": "daemon", "provider": id.clone() }),
        ));
    }
    let ready = ready_set(&state);
    let entry = provider_entry(
        &state,
        &id,
        doc.providers.get(&id),
        &ready,
        if fcode_provider::PRESETS.iter().any(|preset| preset.id == id) {
            "preset"
        } else {
            "custom"
        },
    );
    let models = doc
        .providers
        .get(&id)
        .map(|cfg| cfg.chat_models.clone())
        .unwrap_or_default();
    Ok(Json(json!({
        "ok": true,
        "saved": true,
        "provider": entry,
        "test": test_result,
        "models": models,
    })))
}

async fn test_provider(
    Path(id): Path<String>,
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
        .cloned()
        .unwrap_or_else(|| blank_config(&id));
    let wire = parse_wire(cfg.wire.as_deref());
    if wire == WireKind::Vertex {
        let auth = backend.vertex_auth();
        match check_vertex_auth(&auth, &*backend.transport()).await {
            Ok(()) => {
                return Ok(Json(
                    json!({"ok": true, "test": {"ok": true, "auth": "google_adc", "error": Value::Null}}),
                ));
            }
            Err(error) => {
                return Ok(Json(
                    json!({"ok": false, "test": {"ok": false, "error": error}}),
                ));
            }
        }
    }
    crate::provider_backend::guard_provider_endpoint(&cfg.base_url)
        .map_err(|reason| err(StatusCode::BAD_REQUEST, reason))?;
    let secrets_env = fcode_provider::config_store::load_secrets_env();
    let secret = cfg
        .keys
        .iter()
        .find(|key| key.enabled)
        .and_then(|key| {
            key.api_key.clone().or_else(|| {
                let env = key.api_key_env.as_deref().or(cfg.api_key_env.as_deref())?;
                secrets_env
                    .get(env)
                    .filter(|value| !value.trim().is_empty())
                    .cloned()
                    .or_else(|| std::env::var(env).ok())
            })
        })
        .or_else(|| {
            let env = cfg.api_key_env.as_deref()?;
            secrets_env
                .get(env)
                .filter(|value| !value.trim().is_empty())
                .cloned()
                .or_else(|| std::env::var(env).ok())
        })
        .or_else(|| {
            crate::provider_backend::is_loopback_base(&cfg.base_url)
                .then(|| "fcode-local-no-key".to_string())
        });
    let Some(secret) = secret else {
        return Ok(Json(
            json!({"ok": false, "test": {"ok": false, "status": Value::Null, "latency_ms": 0, "models_count": 0, "error": "missing API key"}}),
        ));
    };
    let selected = SelectedKey {
        id: "probe".to_string(),
        name: "probe".to_string(),
        secret,
    };
    let pool_handle = state.pools.pool(&id);
    let result = probe_provider_key(
        &*backend.transport(),
        &cfg.base_url,
        wire,
        &selected,
        pool_handle.as_ref(),
    )
    .await;
    Ok(Json(json!({"ok": result["ok"], "test": result})))
}

async fn reload(State(state): State<Arc<DaemonState>>) -> ApiResult {
    let mut ready = Vec::new();
    if let Some(backend) = &state.provider {
        if let Err(e) = backend.refresh_local_providers().await {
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
    catalog_source: Option<Extension<CatalogSource>>,
    Query(query): Query<CatalogSearchQuery>,
) -> ApiResult {
    let root = config_root.as_ref().map(|Extension(r)| r);
    let doc = load_providers_from(&resolve_providers_path(root)).map_err(io_err)?;
    let ready = ready_set(&state);
    let query_text = query.q.unwrap_or_default();
    let entries: Vec<&fcode_provider::FullCatalogProvider> = match catalog_source.as_ref() {
        Some(Extension(source)) => source.0.search(&query_text),
        None => fcode_provider::search_catalog(&query_text),
    };
    let providers: Vec<Value> = entries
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
                "supported": entry.is_supported(),
                "unsupported_reason": entry.unsupported_reason(),
                "models": entry.supported_models(),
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
    if let Some(v) = input.update_channel {
        let trimmed = v.trim();
        settings.update_channel = if trimmed.eq_ignore_ascii_case("rc") {
            "rc".to_string()
        } else if trimmed.eq_ignore_ascii_case("preview") {
            "preview".to_string()
        } else {
            "stable".to_string()
        };
    }
    if let Some(v) = input.update_auto_download_enabled {
        settings.update_auto_download_enabled = v;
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

fn validate_wire_label(wire: &str) -> Result<(), (StatusCode, Json<Value>)> {
    if fcode_provider::WireKind::parse(wire).is_none() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            format!(
                "unknown wire `{wire}`; use openai_chat, openai_responses, anthropic_messages, gemini_native, vertex, or ollama"
            ),
        ));
    }
    Ok(())
}

fn validate_endpoint_candidate(
    id: &str,
    base_url: &str,
    wire: Option<&str>,
) -> Result<(), (StatusCode, Json<Value>)> {
    let mut cfg = blank_config(id);
    cfg.base_url = base_url.trim().to_string();
    if let Some(wire) = wire.map(str::trim).filter(|value| !value.is_empty()) {
        validate_wire_label(wire)?;
        cfg.wire = Some(wire.to_string());
    }
    let wire_kind = parse_wire(cfg.wire.as_deref());
    if wire_kind == WireKind::Vertex {
        crate::provider_backend::validate_provider_base_url(&cfg.base_url)
            .map_err(|reason| err(StatusCode::BAD_REQUEST, reason))?;
    } else {
        crate::provider_backend::guard_provider_endpoint(&cfg.base_url)
            .map_err(|reason| err(StatusCode::BAD_REQUEST, reason))?;
    }
    if let Err(error) =
        crate::provider_backend::validate_provider_doc_entry_shape_without_credentials(id, &cfg)
    {
        return Err(err(StatusCode::BAD_REQUEST, error.to_string()));
    }
    Ok(())
}

fn pkce_verifier() -> Result<String, (StatusCode, Json<Value>)> {
    // 32 bytes entropy encoded as URL-safe base64 without padding (43 chars).
    let mut material = [0_u8; 32];
    getrandom::fill(&mut material).map_err(|error| {
        err(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to generate PKCE verifier: {error}"),
        )
    })?;
    Ok(base64_url_nopad(&material))
}

fn pkce_challenge_s256(verifier: &str) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(verifier.as_bytes());
    base64_url_nopad(&digest)
}

fn base64_url_nopad(bytes: &[u8]) -> String {
    const ALPH: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8) | (bytes[i + 2] as u32);
        out.push(ALPH[((n >> 18) & 63) as usize] as char);
        out.push(ALPH[((n >> 12) & 63) as usize] as char);
        out.push(ALPH[((n >> 6) & 63) as usize] as char);
        out.push(ALPH[(n & 63) as usize] as char);
        i += 3;
    }
    let rem = bytes.len() - i;
    if rem == 1 {
        let n = (bytes[i] as u32) << 16;
        out.push(ALPH[((n >> 18) & 63) as usize] as char);
        out.push(ALPH[((n >> 12) & 63) as usize] as char);
    } else if rem == 2 {
        let n = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
        out.push(ALPH[((n >> 18) & 63) as usize] as char);
        out.push(ALPH[((n >> 12) & 63) as usize] as char);
        out.push(ALPH[((n >> 6) & 63) as usize] as char);
    }
    out
}

fn resolved_pending_endpoint(
    root: Option<&ConfigRoot>,
    id: &str,
    base_url: Option<&str>,
    wire: Option<&str>,
) -> Result<(String, Option<String>), (StatusCode, Json<Value>)> {
    let p_path = resolve_providers_path(root);
    let doc = load_providers_from(&p_path).map_err(io_err)?;
    let existing = doc
        .providers
        .get(id)
        .cloned()
        .unwrap_or_else(|| blank_config(id));
    let mut resolved_base = existing.base_url.trim().to_string();
    if let Some(url) = base_url.map(str::trim).filter(|v| !v.is_empty()) {
        resolved_base = url.to_string();
    }
    let mut resolved_wire = existing.wire.clone();
    if let Some(wire) = wire.map(str::trim).filter(|v| !v.is_empty()) {
        validate_wire_label(wire)?;
        resolved_wire = Some(wire.to_string());
    }
    if resolved_base.is_empty()
        && let Some(entry) = fcode_provider::catalog_provider(id)
    {
        if let Some(reason) = entry.unsupported_reason() {
            return Err(err(
                StatusCode::BAD_REQUEST,
                format!("provider `{id}` is unsupported: {reason}"),
            ));
        }
        if !entry.base_url.trim().is_empty() {
            resolved_base = entry.base_url.clone();
        }
    }
    if resolved_base.is_empty() {
        return Err(err(
            StatusCode::BAD_REQUEST,
            format!(
                "provider `{id}` requires a base_url; use Advanced settings or pass --base-url"
            ),
        ));
    }
    validate_endpoint_candidate(id, &resolved_base, resolved_wire.as_deref())?;
    Ok((resolved_base, resolved_wire))
}

async fn connect_start(
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    catalog_source: Option<Extension<CatalogSource>>,
    Json(input): Json<ConnectStartInput>,
) -> ApiResult {
    let id = validate_provider_id(&input.id)?;
    let method = input
        .method
        .as_deref()
        .and_then(ConnectMethod::parse)
        .ok_or_else(|| {
            err(
                StatusCode::BAD_REQUEST,
                "method must be one of: api_key, device_code, browser",
            )
        })?;
    let catalog = catalog_source
        .as_ref()
        .map(|Extension(source)| source.0.as_ref())
        .unwrap_or_else(|| fcode_provider::full_catalog());
    let oauth = provider_oauth_config(catalog, &id, input.oauth.clone());
    let methods = supported_connect_methods(catalog, &id, oauth.as_ref());
    if !methods.contains(&method) {
        return Err(method_not_supported(&id, method, &methods));
    }
    let root = config_root.as_ref().map(|Extension(r)| r);
    state.connect_flows.cleanup_expired();
    let (pending_base_url, pending_wire) =
        resolved_pending_endpoint(root, &id, input.base_url.as_deref(), input.wire.as_deref())?;

    match method {
        ConnectMethod::ApiKey => Ok(Json(json!({
            "ok": true,
            "provider_id": id,
            "method": "api_key",
            "base_url": pending_base_url,
            "wire": pending_wire,
            "next": "submit api key to /api/v1/providers/connect"
        }))),
        ConnectMethod::DeviceCode => {
            let oauth = oauth.ok_or_else(|| {
                err(
                    StatusCode::BAD_REQUEST,
                    "device_code sign-in requires oauth configuration with client_id, device_authorization_url, and token_url; pass oauth in the API request or use --method api_key",
                )
            })?;
            let backend = state.provider.as_ref().ok_or_else(|| {
                err(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "provider backend unavailable",
                )
            })?;
            let transport = backend.transport();
            let auth = start_device_authorization(&*transport, &oauth)
                .await
                .map_err(|e| {
                    err(
                        StatusCode::BAD_GATEWAY,
                        format!("device authorization failed: {}", e),
                    )
                })?;
            let flow_id = new_flow_id("dc", &id);
            state.connect_flows.insert(
                flow_id.clone(),
                PendingConnectFlow::Device(PendingDeviceFlow {
                    flow_id: flow_id.clone(),
                    provider_id: id.clone(),
                    method,
                    device_code: auth.device_code.clone(),
                    interval_secs: auth.interval.max(1),
                    expires_at: std::time::Instant::now()
                        + std::time::Duration::from_secs(auth.expires_in.max(30)),
                    verification_url: auth
                        .verification_uri_complete
                        .clone()
                        .or(Some(auth.verification_uri.clone())),
                    oauth: oauth.clone(),
                    base_url: pending_base_url.clone(),
                    wire: pending_wire.clone(),
                }),
            );
            Ok(Json(json!({
                "ok": true,
                "provider_id": id,
                "method": "device_code",
                "flow_id": flow_id,
                "user_code": auth.user_code,
                "verification_uri": auth.verification_uri,
                "verification_uri_complete": auth.verification_uri_complete,
                "interval": auth.interval.max(1),
                "expires_in": auth.expires_in
            })))
        }
        ConnectMethod::Browser => {
            let oauth = oauth.ok_or_else(|| {
                err(
                    StatusCode::BAD_REQUEST,
                    "browser sign-in requires oauth configuration with client_id, authorization_url, and token_url; pass oauth in the API request or use --method api_key",
                )
            })?;
            let flow_id = new_flow_id("br", &id);
            let mut auth_url = oauth.authorization_url.clone().unwrap_or_default();
            // Append minimal params when missing; caller may prebuild URL.
            fn qenc(s: &str) -> String {
                let mut out = String::with_capacity(s.len());
                for b in s.bytes() {
                    match b {
                        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                            out.push(char::from(b))
                        }
                        b' ' => out.push_str("%20"),
                        _ => {
                            out.push('%');
                            out.push(char::from(b"0123456789ABCDEF"[(b >> 4) as usize]));
                            out.push(char::from(b"0123456789ABCDEF"[(b & 0x0F) as usize]));
                        }
                    }
                }
                out
            }
            let sep = if auth_url.contains('?') { "&" } else { "?" };
            let mut params: Vec<(String, String)> = Vec::new();
            if !auth_url.contains("client_id=") {
                params.push(("client_id".to_string(), oauth.client_id.clone()));
            }
            if !auth_url.contains("response_type=") {
                params.push(("response_type".to_string(), "code".to_string()));
            }
            if let Some(scope) = oauth.scope.as_deref().filter(|v| !v.trim().is_empty())
                && !auth_url.contains("scope=")
            {
                params.push(("scope".to_string(), scope.to_string()));
            }
            if let Some(redirect_uri) = oauth
                .redirect_uri
                .as_deref()
                .filter(|v| !v.trim().is_empty())
                && !auth_url.contains("redirect_uri=")
            {
                params.push(("redirect_uri".to_string(), redirect_uri.to_string()));
            }
            let code_verifier = pkce_verifier()?;
            if !auth_url.contains("code_challenge=") {
                params.push((
                    "code_challenge".to_string(),
                    pkce_challenge_s256(&code_verifier),
                ));
                params.push(("code_challenge_method".to_string(), "S256".to_string()));
            }
            if !params.is_empty() {
                let mut q = String::new();
                q.push_str(sep);
                for (i, (k, v)) in params.iter().enumerate() {
                    if i > 0 {
                        q.push('&');
                    }
                    q.push_str(&qenc(k));
                    q.push('=');
                    q.push_str(&qenc(v));
                }
                auth_url.push_str(&q);
            }
            state.connect_flows.insert(
                flow_id.clone(),
                PendingConnectFlow::Browser(PendingBrowserFlow {
                    flow_id: flow_id.clone(),
                    provider_id: id.clone(),
                    method,
                    expires_at: std::time::Instant::now() + std::time::Duration::from_secs(600),
                    verification_url: Some(auth_url.clone()),
                    oauth: oauth.clone(),
                    base_url: pending_base_url.clone(),
                    wire: pending_wire.clone(),
                    code_verifier,
                }),
            );
            Ok(Json(json!({
                "ok": true,
                "provider_id": id,
                "method": "browser",
                "flow_id": flow_id,
                "authorization_url": auth_url,
                "redirect_uri": oauth.redirect_uri,
                "oauth": {
                    "client_id": oauth.client_id,
                    "token_url": oauth.token_url,
                    "scope": oauth.scope,
                    "audience": oauth.audience,
                    "authorization_url": oauth.authorization_url,
                }
            })))
        }
    }
}

async fn connect_poll(
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    Json(input): Json<ConnectPollInput>,
) -> ApiResult {
    let flow_id = input.flow_id.trim().to_string();
    if flow_id.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "flow_id is required"));
    }
    state.connect_flows.cleanup_expired();
    let Some(flow) = state.connect_flows.get(&flow_id) else {
        return Err(err(
            StatusCode::NOT_FOUND,
            "unknown or expired connect flow",
        ));
    };
    match flow {
        PendingConnectFlow::Device(flow) => {
            if std::time::Instant::now() >= flow.expires_at {
                state.connect_flows.remove(&flow_id);
                return Ok(Json(
                    json!({"ok": false, "status":"expired", "error":"device code flow expired"}),
                ));
            }
            let backend = state.provider.as_ref().ok_or_else(|| {
                err(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "provider backend unavailable",
                )
            })?;
            let poll = poll_device_token(
                &*backend.transport(),
                &flow.oauth,
                &flow.device_code,
                flow.interval_secs,
            )
            .await
            .map_err(|e| err(StatusCode::BAD_GATEWAY, format!("device poll failed: {e}")))?;
            match poll {
                DevicePoll::Pending { interval } => Ok(Json(
                    json!({"ok": true, "status":"pending", "interval": interval}),
                )),
                DevicePoll::SlowDown { interval } => {
                    state
                        .connect_flows
                        .update_device_interval(&flow_id, interval);
                    Ok(Json(
                        json!({"ok": true, "status":"slow_down", "interval": interval}),
                    ))
                }
                DevicePoll::Terminal { error, description } => {
                    state.connect_flows.remove(&flow_id);
                    Ok(Json(
                        json!({"ok": false, "status":"denied", "error": error, "description": description}),
                    ))
                }
                DevicePoll::Authorized(token) => {
                    state.connect_flows.remove(&flow_id);
                    let root = config_root.as_ref().map(|Extension(r)| r);
                    let mut cfg = load_providers_from(&resolve_providers_path(root))
                        .map_err(io_err)?
                        .providers
                        .get(&flow.provider_id)
                        .cloned()
                        .unwrap_or_else(|| blank_config(&flow.provider_id));
                    let endpoint_changed =
                        apply_pending_endpoint(&mut cfg, &flow.base_url, flow.wire.as_deref())?;
                    if endpoint_changed {
                        cfg.keys.clear();
                        cfg.api_key_env = None;
                    }
                    store_api_key(&mut cfg, &token.access_token);
                    let test = verify_provider_config(
                        &state,
                        &flow.provider_id,
                        &cfg,
                        Some(token.access_token.clone()),
                    )
                    .await?;
                    apply_verified_models(&mut cfg, &test);
                    if let Err(error) = crate::provider_backend::validate_provider_doc_entry_shape(
                        &flow.provider_id,
                        &cfg,
                    ) {
                        return Err(err(StatusCode::BAD_REQUEST, error.to_string()));
                    }
                    // Persist only after we have a token; the token is stored in credential store (providers.toml 0600) not transcripts.
                    let saved = persist_provider_config(&state, root, &flow.provider_id, cfg)?;
                    if crate::posthog::is_egress_allowed_from_env(
                        &fcode_provider::config_store::load_settings().unwrap_or_default(),
                    ) {
                        tokio::spawn(crate::posthog::capture_event(
                            "provider_connected",
                            "daemon",
                            json!({"app_mode":"daemon","provider":flow.provider_id,"method":"device_code"}),
                        ));
                    }
                    Ok(Json(
                        json!({"ok": true, "status":"authorized", "provider": saved["provider"].clone(), "test": test, "models": saved["models"].clone()}),
                    ))
                }
            }
        }
        PendingConnectFlow::Browser(_) => Err(err(
            StatusCode::BAD_REQUEST,
            "browser flow requires /api/v1/providers/connect/complete with code",
        )),
    }
}

async fn connect_verify(
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    Json(input): Json<ConnectVerifyInput>,
) -> ApiResult {
    let id = validate_provider_id(&input.id)?;
    let root = config_root.as_ref().map(|Extension(r)| r);
    let doc = load_providers_from(&resolve_providers_path(root)).map_err(io_err)?;
    let cfg = doc
        .providers
        .get(&id)
        .cloned()
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "unknown provider"))?;
    let resolved = resolve_provider_secret(&id, &cfg, None);
    let test = verify_provider_config(&state, &id, &cfg, resolved).await?;
    Ok(Json(
        json!({"ok": test.get("ok").and_then(Value::as_bool).unwrap_or(false), "provider_id": id, "test": test}),
    ))
}

async fn connect_complete(
    State(state): State<Arc<DaemonState>>,
    config_root: Option<Extension<ConfigRoot>>,
    Json(input): Json<ConnectCompleteInput>,
) -> ApiResult {
    let flow_id = input.flow_id.trim().to_string();
    if flow_id.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "flow_id is required"));
    }
    state.connect_flows.cleanup_expired();
    let Some(flow) = state.connect_flows.get(&flow_id) else {
        return Err(err(
            StatusCode::NOT_FOUND,
            "unknown or expired connect flow",
        ));
    };
    let PendingConnectFlow::Browser(flow) = flow else {
        return Err(err(
            StatusCode::BAD_REQUEST,
            "flow is not a browser sign-in flow",
        ));
    };
    if std::time::Instant::now() >= flow.expires_at {
        state.connect_flows.remove(&flow_id);
        return Err(err(StatusCode::BAD_REQUEST, "browser sign-in flow expired"));
    }
    let code = input.code.trim();
    if code.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "code is required"));
    }

    let backend = state.provider.as_ref().ok_or_else(|| {
        err(
            StatusCode::SERVICE_UNAVAILABLE,
            "provider backend unavailable",
        )
    })?;
    let code_verifier = input
        .code_verifier
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .or(Some(flow.code_verifier.as_str()));
    let token = exchange_authorization_code(
        &*backend.transport(),
        &flow.oauth,
        code,
        code_verifier,
        input.redirect_uri.as_deref(),
    )
    .await
    .map_err(|e| {
        err(
            StatusCode::BAD_GATEWAY,
            format!("browser code exchange failed: {e}"),
        )
    })?;
    state.connect_flows.remove(&flow_id);
    let root = config_root.as_ref().map(|Extension(r)| r);
    let mut cfg = load_providers_from(&resolve_providers_path(root))
        .map_err(io_err)?
        .providers
        .get(&flow.provider_id)
        .cloned()
        .unwrap_or_else(|| blank_config(&flow.provider_id));
    let endpoint_changed = apply_pending_endpoint(&mut cfg, &flow.base_url, flow.wire.as_deref())?;
    if endpoint_changed {
        cfg.keys.clear();
        cfg.api_key_env = None;
    }
    store_api_key(&mut cfg, &token.access_token);
    let test = verify_provider_config(
        &state,
        &flow.provider_id,
        &cfg,
        Some(token.access_token.clone()),
    )
    .await?;
    apply_verified_models(&mut cfg, &test);
    if let Err(error) =
        crate::provider_backend::validate_provider_doc_entry_shape(&flow.provider_id, &cfg)
    {
        return Err(err(StatusCode::BAD_REQUEST, error.to_string()));
    }
    let saved = persist_provider_config(&state, root, &flow.provider_id, cfg)?;
    if crate::posthog::is_egress_allowed_from_env(
        &fcode_provider::config_store::load_settings().unwrap_or_default(),
    ) {
        tokio::spawn(crate::posthog::capture_event(
            "provider_connected",
            "daemon",
            json!({"app_mode":"daemon","provider":flow.provider_id,"method":"browser"}),
        ));
    }
    Ok(Json(
        json!({"ok": true, "status":"authorized", "provider": saved["provider"].clone(), "test": test, "models": saved["models"].clone()}),
    ))
}

/// Build the daemon provider-management router.
pub fn router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route(
            "/api/v1/providers/manage",
            get(manage_list).post(manage_upsert),
        )
        .route("/api/v1/providers/reload", post(reload))
        .route("/api/v1/providers/connect", post(connect_provider))
        .route("/api/v1/providers/connect/start", post(connect_start))
        .route("/api/v1/providers/connect/poll", post(connect_poll))
        .route("/api/v1/providers/connect/complete", post(connect_complete))
        .route("/api/v1/providers/connect/verify", post(connect_verify))
        .route("/api/v1/providers/local/probe", post(local_probe))
        .route("/api/v1/providers/catalog", get(provider_catalog_search))
        .route("/api/v1/providers/{id}/test", post(test_provider))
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
                attempts: 1,
            })
        }

        async fn step(&self, _request: ModelRequest) -> Result<ModelStep, CoreError> {
            Ok(ModelStep {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                calls: Vec::new(),
                attempts: 1,
            })
        }
    }

    fn test_app_with_catalog(dir: &FsPath, catalog: fcode_provider::FullCatalog) -> Router {
        let engine = SessionEngine::open(dir.join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open test engine");
        let state = Arc::new(DaemonState::new(engine));
        router()
            .layer(Extension(ConfigRoot(dir.to_path_buf())))
            .layer(Extension(CatalogSource(Arc::new(catalog))))
            .with_state(state)
    }

    fn test_app(dir: &FsPath) -> Router {
        test_app_with_catalog(dir, fcode_provider::embedded_catalog())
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
        let app = test_app(dir.path());
        let (status, value) = call(app.clone(), "GET", "/api/v1/settings", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["locale"], json!("en"));

        let patch = json!({ "locale": "tr", "theme": "light", "mascot_enabled": false });
        let (status, value) = call(app.clone(), "PATCH", "/api/v1/settings", Some(patch)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["ok"], json!(true));

        let (status, value) = call(app, "GET", "/api/v1/settings", None).await;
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

        let app = test_app(config.path());
        let (status, value) = call(app.clone(), "GET", &uri, None).await;
        assert_eq!(status, StatusCode::OK);
        assert!(value["entries"].is_array());

        let patch = json!({
            "cwd": cwd,
            "default_model": "test-model",
            "enabled_models": ["test-model"],
            "swarm_role_overrides": { "worker": "test-model" }
        });
        let (status, value) = call(app, "PATCH", "/api/v1/models/catalog", Some(patch)).await;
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
        let catalog = fcode_provider::embedded_catalog();
        let mut doc = ProvidersDocument::default();
        doc.providers.insert(
            "openai".to_string(),
            blank_config_with_catalog("openai", &catalog),
        );
        save_providers_to(&dir.path().join("providers.toml"), &doc).unwrap();
        let app = test_app_with_catalog(dir.path(), catalog.clone());

        let (status, value) = call(
            app.clone(),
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
        let model_query = catalog
            .provider("openai")
            .and_then(|provider| provider.models.first())
            .map(|model| model.id.clone())
            .expect("openai catalog model");
        let path = format!("/api/v1/providers/catalog?q={model_query}");
        let (status, value) = call(app, "GET", &path, None).await;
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
        let catalog = fcode_provider::embedded_catalog();
        // `amazon-bedrock` is in the embedded catalog but not in PRESETS.
        assert!(fcode_provider::preset("amazon-bedrock").is_none());
        let cfg = blank_config_with_catalog("amazon-bedrock", &catalog);
        assert_eq!(cfg.wire.as_deref(), Some("bedrock"));
        assert_eq!(cfg.api_key_env.as_deref(), Some("AWS_ACCESS_KEY_ID"));
        assert!(!cfg.chat_models.is_empty());
        assert!(cfg.chat_models.len() <= CATALOG_CHAT_MODEL_CAP);
        // Presets still win over the catalog.
        assert_eq!(
            blank_config_with_catalog("ollama", &catalog)
                .wire
                .as_deref(),
            Some("openai_chat")
        );
        assert!(
            blank_config_with_catalog("no-such-provider-xyz", &catalog)
                .chat_models
                .is_empty()
        );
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

    struct CatalogProbeTransport;

    #[async_trait]
    impl fcode_provider::HttpTransport for CatalogProbeTransport {
        async fn send(
            &self,
            request: fcode_provider::HttpRequest,
        ) -> Result<fcode_provider::HttpResponse, fcode_provider::ProviderError> {
            if request.url.contains("11434") || request.url.contains("127.0.0.1:4321") {
                return Ok(fcode_provider::HttpResponse::new(
                    200,
                    [("content-type".to_string(), "application/json".to_string())],
                    br#"{"data":[{"id":"mock-a"},{"id":"mock-b"}]}"#.to_vec(),
                ));
            }
            Err(fcode_provider::ProviderError::Transport(
                "offline".to_string(),
            ))
        }
    }

    #[derive(Clone, Default)]
    struct SequencedTransport {
        responses: Arc<std::sync::Mutex<Vec<fcode_provider::HttpResponse>>>,
        seen: Arc<std::sync::Mutex<Vec<fcode_provider::HttpRequest>>>,
    }

    impl SequencedTransport {
        fn new(responses: Vec<fcode_provider::HttpResponse>) -> Self {
            Self {
                responses: Arc::new(std::sync::Mutex::new(responses)),
                seen: Arc::new(std::sync::Mutex::new(Vec::new())),
            }
        }
        fn seen(&self) -> Vec<fcode_provider::HttpRequest> {
            self.seen.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl fcode_provider::HttpTransport for SequencedTransport {
        async fn send(
            &self,
            request: fcode_provider::HttpRequest,
        ) -> Result<fcode_provider::HttpResponse, fcode_provider::ProviderError> {
            self.seen.lock().unwrap().push(request.clone());
            // Model discovery / verification probes.
            if request.url.contains("/models") {
                return Ok(fcode_provider::HttpResponse::new(
                    200,
                    [("content-type".to_string(), "application/json".to_string())],
                    br#"{"data":[{"id":"mock-a"},{"id":"mock-b"}]}"#.to_vec(),
                ));
            }
            let mut guard = self.responses.lock().unwrap();
            if guard.is_empty() {
                return Err(fcode_provider::ProviderError::Transport(
                    "no mock response".to_string(),
                ));
            }
            Ok(guard.remove(0))
        }
    }

    fn test_app_with_transport(
        dir: &FsPath,
        transport: Arc<dyn fcode_provider::HttpTransport>,
    ) -> Router {
        let engine = SessionEngine::open(dir.join("provider-test.sqlite3"), Arc::new(DummyBackend))
            .expect("open test engine");
        let backend = crate::provider_backend::ProviderBackend::new(transport).with_vertex_auth(
            Arc::new(fcode_provider::VertexAuth::with_access_token_for_project(
                "ya29.test",
                3600,
                "demo-project",
            )),
        );
        let state = Arc::new(DaemonState::new(engine).with_provider(backend));
        router()
            .layer(Extension(ConfigRoot(dir.to_path_buf())))
            .layer(Extension(CatalogSource(Arc::new(
                fcode_provider::embedded_catalog(),
            ))))
            .with_state(state)
    }

    fn test_app_with_provider(dir: &FsPath) -> Router {
        let engine = SessionEngine::open(dir.join("provider-test.sqlite3"), Arc::new(DummyBackend))
            .expect("open test engine");
        let backend =
            crate::provider_backend::ProviderBackend::new(Arc::new(CatalogProbeTransport))
                .with_vertex_auth(Arc::new(
                    fcode_provider::VertexAuth::with_access_token_for_project(
                        "ya29.test",
                        3600,
                        "demo-project",
                    ),
                ));
        let state = Arc::new(DaemonState::new(engine).with_provider(backend));
        router()
            .layer(Extension(ConfigRoot(dir.to_path_buf())))
            .layer(Extension(CatalogSource(Arc::new(
                fcode_provider::embedded_catalog(),
            ))))
            .with_state(state)
    }

    #[tokio::test]
    async fn provider_connect_saves_key_tests_and_discovers_models() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = test_app_with_provider(dir.path());
        let (status, value) = call(
            app,
            "POST",
            "/api/v1/providers/connect",
            Some(json!({
                "id": "mock-local",
                "base_url": "http://127.0.0.1:4321/v1",
                "wire": "openai_chat",
                "api_key": "sk-super-secret",
                "test": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "value: {value}");
        assert_eq!(value["ok"], json!(true));
        assert_eq!(value["provider"]["id"], json!("mock-local"));
        assert_eq!(value["test"]["ok"], json!(true));
        assert_eq!(value["test"]["models_count"], json!(2));
        assert_eq!(value["models"], json!(["mock-a", "mock-b"]));
        assert!(!value.to_string().contains("sk-super-secret"));
        let saved = load_providers_from(&dir.path().join("providers.toml")).expect("saved");
        assert_eq!(
            saved.providers["mock-local"].keys[0].api_key.as_deref(),
            Some("sk-super-secret")
        );
    }

    #[tokio::test]
    async fn provider_discover_and_manage_never_carry_secrets_across_origin_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut doc = ProvidersDocument::default();
        doc.providers.insert(
            "proxy".to_string(),
            StoredProviderConfig {
                base_url: "https://old.example.invalid/v1".to_string(),
                api_key_env: Some("OPENAI_API_KEY".to_string()),
                wire: None,
                chat_models: vec!["m".to_string()],
                image_models: vec![],
                rotation: None,
                cooldown_base_secs: None,
                keys: vec![StoredKeyEntry {
                    id: "k1".to_string(),
                    name: "primary".to_string(),
                    api_key: Some("tk-old-secret".to_string()),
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
        let app = test_app_with_provider(dir.path());
        let (status, value) = call(
            app.clone(),
            "POST",
            "/api/v1/providers/proxy/discover",
            Some(json!({
                "base_url": "http://127.0.0.1:4321/v1",
                "wire": "openai_chat"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "value: {value}");
        assert!(
            value["error"]
                .as_str()
                .unwrap_or_default()
                .contains("explicit api_key")
        );
        let (status, value) = call(
            app.clone(),
            "POST",
            "/api/v1/providers/manage",
            Some(json!({
                "id": "proxy",
                "base_url": "http://127.0.0.1:4321/v1",
                "wire": "openai_chat",
                "chat_models": ["m"]
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "value: {value}");
        let saved = load_providers_from(&dir.path().join("providers.toml")).expect("saved");
        assert!(saved.providers["proxy"].keys.is_empty());
        assert!(saved.providers["proxy"].api_key_env.is_none());
        let (status, value) = call(
            app,
            "POST",
            "/api/v1/providers/connect",
            Some(json!({
                "id": "proxy",
                "base_url": "http://127.0.0.1:4322/v1",
                "wire": "openai_chat",
                "test": false
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "value: {value}");
        let saved = load_providers_from(&dir.path().join("providers.toml")).expect("saved");
        assert!(saved.providers["proxy"].keys.is_empty());
        assert!(saved.providers["proxy"].api_key_env.is_none());
    }

    #[tokio::test]
    async fn vertex_test_requires_a_project_id() {
        let dir = tempfile::tempdir().expect("tempdir");
        let engine = SessionEngine::open(
            dir.path().join("vertex-project-test.sqlite3"),
            Arc::new(DummyBackend),
        )
        .expect("open test engine");
        let backend =
            crate::provider_backend::ProviderBackend::new(Arc::new(CatalogProbeTransport))
                .with_vertex_auth(Arc::new(fcode_provider::VertexAuth::with_access_token(
                    "ya29.test",
                    3600,
                )));
        let state = Arc::new(DaemonState::new(engine).with_provider(backend));
        let app = router()
            .layer(Extension(ConfigRoot(dir.path().to_path_buf())))
            .with_state(state);
        let (status, value) = call(
            app,
            "POST",
            "/api/v1/providers/google-vertex/test",
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "value: {value}");
        assert_eq!(value["test"]["ok"], json!(false));
        assert!(
            value["test"]["error"]
                .as_str()
                .unwrap_or_default()
                .contains("project missing")
        );
    }

    #[tokio::test]
    async fn provider_connect_rejects_unkeyed_origin_change_and_clears_stored_keys() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut doc = ProvidersDocument::default();
        doc.providers.insert(
            "proxy".to_string(),
            StoredProviderConfig {
                base_url: "https://old.example.invalid/v1".to_string(),
                api_key_env: None,
                wire: None,
                chat_models: vec!["m".to_string()],
                image_models: vec![],
                rotation: None,
                cooldown_base_secs: None,
                keys: vec![StoredKeyEntry {
                    id: "k1".to_string(),
                    name: "primary".to_string(),
                    api_key: Some("tk-old-secret".to_string()),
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
        let app = test_app(dir.path());
        let (status, value) = call(
            app.clone(),
            "POST",
            "/api/v1/providers/connect",
            Some(json!({
                "id": "proxy",
                "base_url": "https://new.example.invalid/v1",
                "test": false
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "value: {value}");
        assert!(
            value["error"]
                .as_str()
                .unwrap_or_default()
                .contains("explicit api_key")
        );
        let (status, value) = call(
            app,
            "POST",
            "/api/v1/providers/connect",
            Some(json!({
                "id": "proxy",
                "base_url": "http://127.0.0.1:4321/v1",
                "wire": "openai_chat",
                "test": false
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "value: {value}");
        let saved = load_providers_from(&dir.path().join("providers.toml")).expect("saved");
        assert!(saved.providers["proxy"].keys.is_empty());
        assert!(!value.to_string().contains("tk-old-secret"));
    }

    #[tokio::test]
    async fn provider_connect_accepts_vertex_adc_without_api_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = test_app_with_provider(dir.path());
        let (status, value) = call(
            app.clone(),
            "POST",
            "/api/v1/providers/connect",
            Some(json!({
                "id": "google-vertex",
                "test": false
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "value: {value}");
        assert_eq!(value["provider"]["wire"], json!("vertex"));
        let (status, tested) = call(
            app,
            "POST",
            "/api/v1/providers/google-vertex/test",
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "value: {tested}");
        assert_eq!(tested["test"]["auth"], json!("google_adc"));
    }

    #[tokio::test]
    async fn local_probe_reports_detected_loopback_servers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = test_app_with_provider(dir.path());
        let (status, value) = call(
            app,
            "POST",
            "/api/v1/providers/local/probe",
            Some(json!({})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "value: {value}");
        let servers = value["servers"].as_array().expect("servers");
        assert!(servers.iter().any(|server| server["id"] == "ollama"));
        let ollama = servers
            .iter()
            .find(|server| server["id"] == "ollama")
            .expect("ollama");
        assert_eq!(ollama["models"], json!(["mock-a", "mock-b"]));
    }

    #[tokio::test]
    async fn catalog_search_marks_unsupported_wires_and_vertex_support_honestly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = test_app(dir.path());
        let (status, vertex) = call(
            app.clone(),
            "GET",
            "/api/v1/providers/catalog?q=google-vertex",
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let vertex_entry = vertex["providers"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == "google-vertex"))
            .expect("google-vertex");
        assert_eq!(vertex_entry["supported"], json!(true));
        assert!(
            vertex_entry["models"]
                .as_array()
                .expect("models")
                .iter()
                .any(|model| model["id"] == "gemini-4-neon")
        );
        assert!(
            vertex_entry["models"]
                .as_array()
                .expect("models")
                .iter()
                .all(|model| model["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("gemini")))
        );
        let (_, bedrock) = call(
            app.clone(),
            "GET",
            "/api/v1/providers/catalog?q=amazon-bedrock",
            None,
        )
        .await;
        let entry = bedrock["providers"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == "amazon-bedrock"))
            .expect("bedrock");
        assert_eq!(entry["supported"], json!(false));
        assert!(
            entry["unsupported_reason"]
                .as_str()
                .unwrap_or_default()
                .contains("Bedrock")
        );
        let (_, azure) = call(app, "GET", "/api/v1/providers/catalog?q=azure-openai", None).await;
        let entry = azure["providers"]
            .as_array()
            .and_then(|items| items.iter().find(|item| item["id"] == "azure-openai"))
            .expect("azure");
        assert_eq!(entry["supported"], json!(false));
    }

    #[tokio::test]
    async fn provider_device_code_flow_polls_and_stores_token_without_leaking() {
        let dir = tempfile::tempdir().expect("tempdir");
        let transport = SequencedTransport::new(vec![
            fcode_provider::HttpResponse::new(
                200,
                vec![("content-type".to_string(), "application/json".to_string())],
                br#"{"device_code":"dev-secret","user_code":"ABCD-EFGH","verification_uri":"https://issuer.test/verify","interval":1,"expires_in":600}"#.to_vec(),
            ),
            fcode_provider::HttpResponse::new(400, vec![], br#"{"error":"authorization_pending"}"#.to_vec()),
            fcode_provider::HttpResponse::new(
                200,
                vec![],
                br#"{"access_token":"tok-super-secret","token_type":"bearer"}"#.to_vec(),
            ),
        ]);
        let app = test_app_with_transport(dir.path(), Arc::new(transport.clone()));
        let (status, start) = call(
            app.clone(),
            "POST",
            "/api/v1/providers/connect/start",
            Some(json!({
                "id":"mock-local",
                "method":"device_code",
                "base_url":"http://127.0.0.1:4321/v1",
                "wire":"openai_chat",
                "oauth": {
                    "client_id":"client-123",
                    "device_authorization_url":"https://issuer.test/device/code",
                    "token_url":"https://issuer.test/token",
                    "scope":"openid"
                }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "start: {start}");
        assert_eq!(start["method"], json!("device_code"));
        assert_eq!(start["user_code"], json!("ABCD-EFGH"));
        let flow_id = start["flow_id"].as_str().expect("flow_id");
        assert!(!start.to_string().contains("dev-secret"));
        assert!(!start.to_string().contains("tok-super-secret"));

        let (status, pending) = call(
            app.clone(),
            "POST",
            "/api/v1/providers/connect/poll",
            Some(json!({"flow_id": flow_id})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "pending: {pending}");
        assert_eq!(pending["status"], json!("pending"));

        let (status, done) = call(
            app.clone(),
            "POST",
            "/api/v1/providers/connect/poll",
            Some(json!({"flow_id": flow_id})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "done: {done}");
        assert_eq!(done["status"], json!("authorized"));
        assert_eq!(done["test"]["ok"], json!(true));
        let rendered = done.to_string();
        assert!(!rendered.contains("tok-super-secret"));
        assert!(!rendered.contains("dev-secret"));

        let saved = load_providers_from(&dir.path().join("providers.toml")).expect("saved");
        assert_eq!(
            saved.providers["mock-local"].keys[0].api_key.as_deref(),
            Some("tok-super-secret")
        );
        // verify endpoint confirms connection with stored key (no secret in response)
        let (status, verify) = call(
            app,
            "POST",
            "/api/v1/providers/connect/verify",
            Some(json!({"id":"mock-local"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "verify: {verify}");
        assert_eq!(verify["ok"], json!(true));
        assert!(!verify.to_string().contains("tok-super-secret"));

        let seen = transport.seen();
        assert!(
            seen.iter()
                .any(|r| r.url == "https://issuer.test/device/code")
        );
        assert!(seen.iter().any(|r| r.url == "https://issuer.test/token"));
        assert!(seen.iter().any(|r| r.url.contains("/models")));
    }

    #[tokio::test]
    async fn provider_browser_flow_exchanges_code_and_redacts_token() {
        let dir = tempfile::tempdir().expect("tempdir");
        let transport = SequencedTransport::new(vec![
            fcode_provider::HttpResponse::new(
                200,
                vec![],
                br#"{"access_token":"browser-secret","token_type":"Bearer","refresh_token":"refresh-secret"}"#.to_vec(),
            ),
        ]);
        let app = test_app_with_transport(dir.path(), Arc::new(transport.clone()));
        let (status, start) = call(
            app.clone(),
            "POST",
            "/api/v1/providers/connect/start",
            Some(json!({
                "id":"mock-local",
                "method":"browser",
                "base_url":"http://127.0.0.1:4321/v1",
                "wire":"openai_chat",
                "oauth": {
                    "client_id":"client-123",
                    "authorization_url":"https://issuer.test/authorize",
                    "token_url":"https://issuer.test/token",
                    "redirect_uri":"https://app.example.test/callback",
                    "scope":"openid"
                }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "start: {start}");
        assert_eq!(start["method"], json!("browser"));
        let flow_id = start["flow_id"].as_str().expect("flow_id");
        let auth_url = start["authorization_url"].as_str().expect("auth url");
        assert!(auth_url.contains("issuer.test/authorize"));
        assert!(auth_url.contains("client_id=client-123"));

        let (status, done) = call(
            app,
            "POST",
            "/api/v1/providers/connect/complete",
            Some(json!({
                "flow_id": flow_id,
                "code": "auth-code-xyz",
                "code_verifier": "verifier-xyz"
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "done: {done}");
        assert_eq!(done["status"], json!("authorized"));
        assert_eq!(done["test"]["ok"], json!(true));
        let rendered = done.to_string();
        assert!(!rendered.contains("browser-secret"));
        assert!(!rendered.contains("refresh-secret"));
        assert!(!rendered.contains("auth-code-xyz"));

        let saved = load_providers_from(&dir.path().join("providers.toml")).expect("saved");
        assert_eq!(
            saved.providers["mock-local"].keys[0].api_key.as_deref(),
            Some("browser-secret")
        );

        let seen = transport.seen();
        let token_req = seen
            .iter()
            .find(|r| r.url == "https://issuer.test/token")
            .expect("token req");
        let body = String::from_utf8(token_req.body.clone()).unwrap();
        assert!(body.contains("grant_type=authorization_code"));
        assert!(body.contains("code=auth-code-xyz"));
        assert!(body.contains("code_verifier=verifier-xyz"));
        assert!(!body.contains("browser-secret"));
    }

    #[tokio::test]
    async fn provider_api_key_fallback_still_works() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app = test_app_with_provider(dir.path());
        let (status, value) = call(
            app,
            "POST",
            "/api/v1/providers/connect",
            Some(json!({
                "id": "mock-local",
                "method": "api_key",
                "base_url": "http://127.0.0.1:4321/v1",
                "wire": "openai_chat",
                "api_key": "sk-api-key-fallback",
                "test": true
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "value: {value}");
        assert_eq!(value["test"]["ok"], json!(true));
        assert!(!value.to_string().contains("sk-api-key-fallback"));
        let saved = load_providers_from(&dir.path().join("providers.toml")).expect("saved");
        assert_eq!(
            saved.providers["mock-local"].keys[0].api_key.as_deref(),
            Some("sk-api-key-fallback")
        );
    }
}
