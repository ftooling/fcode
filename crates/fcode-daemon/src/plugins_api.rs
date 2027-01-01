// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! HTTP API for discovering, inspecting and managing Cordis plugins.

use std::path::{Path as FsPath, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use fcode_plugin::manifest::{PluginSettingDef, PluginStatusPillDef};

use tokio::io::AsyncReadExt;

use crate::config_raw::ConfigRoots;
use crate::state::DaemonState;

type ApiResult = Result<Json<Value>, ApiError>;

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn internal(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({ "ok": false, "error": self.message })),
        )
            .into_response()
    }
}

fn plugins_root() -> PathBuf {
    fcode_provider::config_store::config_dir().join("plugins")
}

/// The on-disk `<repo-or-exe>/examples/plugins` directory, when it exists.
fn examples_plugins_dir() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        let candidate = parent.join("examples").join("plugins");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    let candidate = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("examples")
        .join("plugins");
    if candidate.is_dir() {
        return Some(candidate);
    }
    None
}

/// One plugin manifest that passed the shared reader and file validation,
/// waiting to be registered.
struct DiscoveredRecord {
    manifest: fcode_plugin::PluginManifest,
    root: PathBuf,
    scope: &'static str,
}

/// Discover plugins from built-in examples and the user config scope, then
/// start everything that was registered.
///
/// Enabled state comes from the single `plugins-enabled.json` file shared with
/// the CLI. Built-in example plugins are always enabled; user plugins are
/// enabled exactly when the file lists their name. Workspace plugins under
/// `<workspace>/.fcode/plugins/` are listed by discovery with the reason that
/// they are not started yet, and are never loaded here.
pub fn discover_and_load_runtime() -> fcode_plugin::CordisRuntime {
    discover_and_load_runtime_in(&plugins_root(), &crate::extensions::plugin_state_path())
}

/// Runtime-loading variant with explicit plugin root and enabled-state file,
/// so tests and embedded hosts never touch the real config directory.
fn discover_and_load_runtime_in(
    user_root: &FsPath,
    state_path: &FsPath,
) -> fcode_plugin::CordisRuntime {
    let enable_state = crate::extensions::load_plugin_enable_state(state_path);
    let plugins_json = plugins_json_path_for_state(state_path);
    let mut runtime = fcode_plugin::CordisRuntime::new();

    // (root, scope). Later entries override earlier ones by manifest name.
    let mut sources: Vec<(PathBuf, &'static str)> = Vec::new();
    if let Some(dir) = examples_plugins_dir() {
        sources.push((dir, "builtin"));
    }
    sources.push((user_root.to_path_buf(), "user"));

    // Collect every manifest, keeping the LAST registration of a given name.
    // The scan order ends with the user root, so a user plugin always wins a
    // name clash with a bundled example.
    let mut records: Vec<DiscoveredRecord> = Vec::new();
    for (root, scope) in sources {
        if !root.is_dir() {
            continue;
        }
        let entries = match std::fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(err) => {
                tracing::warn!(%err, path = %root.display(), "cannot read plugin directory");
                continue;
            }
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let dir = entry.path();
            let manifest_path = dir.join("fcode-plugin.toml");
            let raw = match fcode_plugin::read_plugin_manifest(&manifest_path) {
                Ok(raw) => raw,
                Err(fcode_plugin::PluginError::Io(err))
                    if err.kind() == std::io::ErrorKind::NotFound =>
                {
                    continue;
                }
                Err(err) => {
                    tracing::warn!(%err, path = %manifest_path.display(), "cannot read plugin manifest");
                    continue;
                }
            };
            let manifest = match fcode_plugin::parse_manifest(&raw) {
                Ok(manifest) => manifest,
                Err(err) => {
                    tracing::warn!(%err, path = %manifest_path.display(), "invalid plugin manifest");
                    continue;
                }
            };
            if let Err(err) = fcode_plugin::validate_plugin_files(&manifest, &dir) {
                tracing::warn!(%err, path = %manifest_path.display(), "plugin file validation failed");
                continue;
            }
            let name = manifest.name.clone();
            records.retain(|record| record.manifest.name != name);
            records.push(DiscoveredRecord {
                manifest,
                root: dir,
                scope,
            });
        }
    }

    for record in records {
        // Bundled examples use the built-in toggle file (`plugins.json`),
        // where a missing entry means enabled. User plugins are enabled
        // exactly when the single state file shared with the CLI lists their
        // name. Workspace plugins are never loaded here.
        let enabled = if record.scope == "builtin" {
            crate::extensions::builtin_feature_enabled(&plugins_json, &record.manifest.name)
        } else {
            enable_state.enables(record.scope, &record.manifest.name)
        };
        runtime.register(record.manifest, record.root, record.scope, enabled);
    }

    if let Err(err) = runtime.start_all() {
        tracing::warn!(%err, "one or more plugins failed to start");
    }

    runtime
}

/// A single JSON object describing everything the runtime currently exposes.
fn overview(runtime: &fcode_plugin::CordisRuntime, plugins_json: &FsPath) -> Value {
    json!({
        "snapshot": runtime.snapshot(),
        "builtin_plugins": [
            crate::extensions::builtin_swarm_plugin(plugins_json),
            crate::extensions::builtin_workspace_instructions_plugin(plugins_json),
        ],
        "commands": runtime.registered_commands_detailed().into_iter()
            .map(|(plugin, definition)| json!({
                "name": format!("/{}", definition.name.trim_start_matches('/')),
                "plugin": plugin,
                "description": definition.description,
                "args": definition.args,
                "definition": definition,
            }))
            .collect::<Vec<_>>(),
        "tools": runtime.registered_tools().into_iter()
            .map(|(name, definition)| json!({ "name": name, "definition": definition }))
            .collect::<Vec<_>>(),
        "triggers": runtime.registered_triggers().into_iter()
            .map(|(name, definition)| json!({ "name": name, "definition": definition }))
            .collect::<Vec<_>>(),
        "mcp_bridges": runtime.registered_mcp_bridges().into_iter()
            .map(|(name, definition)| json!({ "name": name, "definition": definition }))
            .collect::<Vec<_>>(),
        "ui_schemas": runtime.registered_ui_schemas().into_iter()
            .map(|(name, schema)| json!({ "name": name, "schema": schema }))
            .collect::<Vec<_>>(),
        "vertical_packs": runtime.vertical_packs(),
        "services": format!("{:?}", runtime.service_registry()),
    })
}

fn root_path_of(runtime: &fcode_plugin::CordisRuntime, name: &str) -> Option<PathBuf> {
    runtime
        .snapshot()
        .plugins
        .into_iter()
        .find(|plugin| plugin.name == name)
        .map(|plugin| PathBuf::from(plugin.path))
}

/// Maximum bytes accepted from one status pill source command.
const MAX_STATUS_PILL_OUTPUT_BYTES: usize = 4 * 1024;
/// Maximum bytes accepted for one rendered status pill value.
const MAX_STATUS_PILL_TEXT_BYTES: usize = 64;
/// Maximum UTF-8 bytes kept in a fail-closed status pill error detail.
const MAX_STATUS_PILL_ERROR_BYTES: usize = 160;
/// Maximum serialized bytes accepted for a pack settings response.
const MAX_PACK_SETTINGS_PAYLOAD_BYTES: usize = 64 * 1024;
/// Status pill source commands are bounded in time as well as output size.
const STATUS_PILL_TIMEOUT: Duration = Duration::from_secs(5);

/// The persisted pack-scoped settings store, stored next to the shared
/// `plugins-enabled.json` file so tests and embedded hosts never touch the real
/// user config directory.
fn plugin_settings_path_for(root: &FsPath) -> PathBuf {
    root.parent()
        .map(|parent| parent.join("plugins-settings.json"))
        .unwrap_or_else(|| fcode_provider::config_store::config_dir().join("plugins-settings.json"))
}

fn settings_lock_path(path: &FsPath) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".lock");
    PathBuf::from(name)
}

fn is_control_char(ch: char) -> bool {
    let code = ch as u32;
    code <= 0x1f || (0x7f..=0x9f).contains(&code)
}

fn read_settings_document(path: &FsPath) -> Result<Value, String> {
    let mut value = match std::fs::read_to_string(path) {
        Ok(text) => {
            let parsed: Value = serde_json::from_str(&text)
                .map_err(|error| format!("{} must be valid JSON: {error}", path.display()))?;
            if !parsed.is_object() {
                return Err(format!("{} must be a JSON object", path.display()));
            }
            parsed
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            json!({ "version": 1, "settings": {} })
        }
        Err(error) => return Err(format!("cannot read {}: {error}", path.display())),
    };
    match value.get("settings") {
        None => {
            value["settings"] = json!({});
        }
        Some(Value::Object(_)) => {}
        Some(_) => {
            return Err(format!(
                "{} field `settings` must be an object",
                path.display()
            ));
        }
    }
    Ok(value)
}

fn persisted_settings_map(document: &Value, plugin: &str) -> Map<String, Value> {
    document
        .get("settings")
        .and_then(|settings| settings.get(plugin))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn pack_settings_response(
    plugin: &str,
    vertical: &str,
    definitions: &[PluginSettingDef],
    persisted: &Map<String, Value>,
) -> Value {
    let (settings, values) = enriched_settings(definitions, persisted);
    json!({
        "ok": true,
        "plugin": plugin,
        "vertical": vertical,
        "settings": settings,
        "values": values,
    })
}

fn update_pack_settings(
    path: &FsPath,
    plugin: &str,
    vertical: &str,
    definitions: &[PluginSettingDef],
    submitted: &Map<String, Value>,
    merge: bool,
) -> Result<Value, ApiError> {
    use fs2::FileExt;

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| ApiError::internal(error.to_string()))?;
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(settings_lock_path(path))
        .map_err(|error| {
            ApiError::internal(format!("cannot open plugin settings lock: {error}"))
        })?;
    lock.lock_exclusive()
        .map_err(|error| ApiError::internal(format!("cannot lock plugin settings: {error}")))?;
    let result = (|| -> Result<Value, ApiError> {
        validate_setting_values(definitions, submitted).map_err(ApiError::bad_request)?;
        let mut document = read_settings_document(path).map_err(ApiError::internal)?;
        let mut final_values = Map::new();
        if merge {
            let persisted = persisted_settings_map(&document, plugin);
            for definition in definitions {
                if let Some(value) = persisted.get(&definition.key)
                    && validate_typed_value(
                        &definition.kind,
                        &definition.options,
                        definition.min,
                        definition.max,
                        definition.min_length,
                        definition.max_length,
                        value,
                    )
                    .is_ok()
                {
                    final_values.insert(definition.key.clone(), value.clone());
                }
            }
        }
        for (key, value) in submitted {
            final_values.insert(key.clone(), value.clone());
        }
        let response = pack_settings_response(plugin, vertical, definitions, &final_values);
        let response_bytes =
            serde_json::to_vec(&response).map_err(|error| ApiError::internal(error.to_string()))?;
        if response_bytes.len() > MAX_PACK_SETTINGS_PAYLOAD_BYTES {
            return Err(ApiError::bad_request(format!(
                "pack settings response exceeds {MAX_PACK_SETTINGS_PAYLOAD_BYTES} bytes"
            )));
        }
        let settings = document
            .get_mut("settings")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| {
                ApiError::internal(format!(
                    "{} field `settings` must be an object",
                    path.display()
                ))
            })?;
        if final_values.is_empty() {
            settings.remove(plugin);
        } else {
            settings.insert(plugin.to_string(), Value::Object(final_values));
        }
        let text = serde_json::to_string_pretty(&document)
            .map_err(|error| ApiError::internal(error.to_string()))?;
        crate::config_raw::atomic_write(path, &text).map_err(ApiError::internal)?;
        Ok(response)
    })();
    let _ = FileExt::unlock(&lock);
    result
}

fn validate_typed_value(
    kind: &str,
    options: &[String],
    min: Option<f64>,
    max: Option<f64>,
    min_length: Option<usize>,
    max_length: Option<usize>,
    value: &Value,
) -> Result<(), String> {
    match kind {
        "bool" => {
            if value.is_boolean() {
                Ok(())
            } else {
                Err("must be a boolean".to_string())
            }
        }
        "string" => {
            let Some(text) = value.as_str() else {
                return Err("must be a string".to_string());
            };
            if text.chars().any(is_control_char) {
                return Err("must not contain control characters".to_string());
            }
            let chars = text.chars().count();
            if let Some(min_length) = min_length
                && chars < min_length
            {
                return Err(format!("must be at least {min_length} characters"));
            }
            if let Some(max_length) = max_length
                && (chars > max_length || text.len() > max_length)
            {
                return Err(format!("must be at most {max_length} characters"));
            }
            if text.len() > fcode_plugin::MAX_PANEL_STRING_CHARS {
                return Err(format!(
                    "must be at most {} bytes",
                    fcode_plugin::MAX_PANEL_STRING_CHARS
                ));
            }
            Ok(())
        }
        "enum" => {
            let Some(text) = value.as_str() else {
                return Err("must be a string".to_string());
            };
            if options.iter().any(|option| option == text) {
                Ok(())
            } else {
                Err("must match one of the declared options".to_string())
            }
        }
        "number" => {
            let Some(number) = value.as_f64() else {
                return Err("must be a number".to_string());
            };
            if !number.is_finite() {
                return Err("must be a finite number".to_string());
            }
            if let Some(min) = min
                && number < min
            {
                return Err(format!("must be at least {min}"));
            }
            if let Some(max) = max
                && number > max
            {
                return Err(format!("must be at most {max}"));
            }
            Ok(())
        }
        other => Err(format!("unsupported type `{other}`")),
    }
}

fn validate_setting_values(
    definitions: &[PluginSettingDef],
    values: &Map<String, Value>,
) -> Result<(), String> {
    for (key, value) in values {
        let Some(definition) = definitions.iter().find(|entry| entry.key == *key) else {
            return Err(format!("unknown setting `{key}`"));
        };
        validate_typed_value(
            &definition.kind,
            &definition.options,
            definition.min,
            definition.max,
            definition.min_length,
            definition.max_length,
            value,
        )
        .map_err(|error| format!("invalid setting `{key}`: {error}"))?;
    }
    Ok(())
}

fn effective_setting_value(
    definition: &PluginSettingDef,
    persisted: &Map<String, Value>,
) -> (Value, bool) {
    if let Some(value) = persisted.get(&definition.key)
        && validate_typed_value(
            &definition.kind,
            &definition.options,
            definition.min,
            definition.max,
            definition.min_length,
            definition.max_length,
            value,
        )
        .is_ok()
    {
        return (value.clone(), true);
    }
    (definition.default.clone().unwrap_or(Value::Null), false)
}

fn enriched_settings(
    definitions: &[PluginSettingDef],
    persisted: &Map<String, Value>,
) -> (Vec<Value>, Map<String, Value>) {
    let mut settings = Vec::with_capacity(definitions.len());
    let mut values = Map::new();
    for definition in definitions {
        let (value, is_persisted) = effective_setting_value(definition, persisted);
        values.insert(definition.key.clone(), value.clone());
        let mut entry = serde_json::to_value(definition).unwrap_or_else(|_| json!({}));
        if let Some(object) = entry.as_object_mut() {
            object.insert("value".to_string(), value);
            object.insert("persisted".to_string(), json!(is_persisted));
        }
        settings.push(entry);
    }
    (settings, values)
}

fn parse_settings_submission(body: &Value) -> Result<Map<String, Value>, ApiError> {
    let object = body
        .as_object()
        .ok_or_else(|| ApiError::bad_request("settings body must be a JSON object"))?;
    if object.len() == 1
        && let Some(values) = object.get("values").and_then(Value::as_object)
    {
        return Ok(values.clone());
    }
    Ok(object.clone())
}

fn sanitize_status_error(message: &str) -> String {
    let mut cleaned = String::new();
    for ch in message.chars().filter(|ch| !is_control_char(*ch)) {
        if cleaned.len() + ch.len_utf8() > MAX_STATUS_PILL_ERROR_BYTES {
            break;
        }
        cleaned.push(ch);
    }
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "status pill evaluation failed".to_string()
    } else {
        trimmed.to_string()
    }
}

fn validate_status_pill_text(text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("status text is empty".to_string());
    }
    if text.len() > MAX_STATUS_PILL_TEXT_BYTES {
        return Err(format!(
            "status text exceeds {MAX_STATUS_PILL_TEXT_BYTES} bytes"
        ));
    }
    if text.chars().any(is_control_char) {
        return Err("status text contains control characters".to_string());
    }
    Ok(())
}

fn parse_status_pill_output(output: &str) -> Result<String, String> {
    let parsed: Value = serde_json::from_str(output)
        .map_err(|_| "status command returned invalid JSON".to_string())?;
    let text = match &parsed {
        Value::String(text) => text.clone(),
        Value::Object(object) => {
            if let Some(text) = object.get("text").and_then(Value::as_str) {
                text.to_string()
            } else if let Some(value) = object.get("value").and_then(Value::as_str) {
                value.to_string()
            } else {
                return Err("status JSON must contain string text or value".to_string());
            }
        }
        _ => return Err("status JSON must be a string or object".to_string()),
    };
    validate_status_pill_text(&text)?;
    Ok(text)
}

#[derive(Debug, Clone)]
struct PillEvaluation {
    text: Option<String>,
    error: Option<String>,
}

impl PillEvaluation {
    fn ok(text: String) -> Self {
        Self {
            text: Some(text),
            error: None,
        }
    }

    fn failed(error: String) -> Self {
        Self {
            text: None,
            error: Some(error),
        }
    }
}

#[derive(Debug, Clone)]
struct PillJob {
    plugin: String,
    index: usize,
    definition: PluginStatusPillDef,
    command: Option<Result<fcode_plugin::PluginCommand, String>>,
}

fn resolve_pill_command(
    runtime: &fcode_plugin::CordisRuntime,
    plugin: &str,
    source: &str,
) -> Result<fcode_plugin::PluginCommand, String> {
    resolve_declared_command(runtime, plugin, source)
}

fn collect_pill_jobs(
    runtime: &fcode_plugin::CordisRuntime,
    packs: &[fcode_plugin::VerticalPackView],
) -> Vec<PillJob> {
    let mut jobs = Vec::new();
    for pack in packs {
        for (index, definition) in pack.status_pills.iter().enumerate() {
            let command = definition
                .source_command
                .as_deref()
                .map(|source| resolve_pill_command(runtime, &pack.plugin, source));
            jobs.push(PillJob {
                plugin: pack.plugin.clone(),
                index,
                definition: definition.clone(),
                command,
            });
        }
    }
    jobs
}

async fn evaluate_pill(
    definition: &PluginStatusPillDef,
    command: Option<&Result<fcode_plugin::PluginCommand, String>>,
    workspace: &Result<PathBuf, String>,
) -> PillEvaluation {
    if let Some(text) = &definition.static_text {
        return match validate_status_pill_text(text) {
            Ok(()) => PillEvaluation::ok(text.clone()),
            Err(error) => PillEvaluation::failed(error),
        };
    }
    let Some(source) = definition.source_command.as_deref() else {
        return PillEvaluation::failed("status pill has no source".to_string());
    };
    let command = match command {
        Some(Ok(command)) => command.clone(),
        Some(Err(error)) => return PillEvaluation::failed(sanitize_status_error(error)),
        None => {
            return PillEvaluation::failed(format!("declared command `{source}` not found"));
        }
    };
    let workspace = match workspace {
        Ok(workspace) => workspace.clone(),
        Err(error) => return PillEvaluation::failed(sanitize_status_error(error)),
    };
    let output = match run_plugin_command_bounded(
        command,
        workspace,
        Vec::new(),
        MAX_STATUS_PILL_OUTPUT_BYTES,
        STATUS_PILL_TIMEOUT,
    )
    .await
    {
        Ok(output) => output,
        Err(error) => return PillEvaluation::failed(sanitize_status_error(&error)),
    };
    match parse_status_pill_output(&output) {
        Ok(text) => PillEvaluation::ok(text),
        Err(error) => PillEvaluation::failed(error),
    }
}

fn status_pill_json(definition: &PluginStatusPillDef, evaluation: &PillEvaluation) -> Value {
    let mut entry = serde_json::to_value(definition).unwrap_or_else(|_| json!({}));
    if let Some(object) = entry.as_object_mut() {
        let text = evaluation.text.clone().map_or(Value::Null, Value::String);
        let ok = evaluation.text.is_some() && evaluation.error.is_none();
        object.insert("text".to_string(), text.clone());
        object.insert("value".to_string(), text);
        object.insert("ok".to_string(), json!(ok));
        object.insert(
            "error".to_string(),
            evaluation.error.clone().map_or(Value::Null, Value::String),
        );
    }
    entry
}

async fn evaluate_pill_jobs(
    jobs: Vec<PillJob>,
    workspace: Result<PathBuf, String>,
) -> std::collections::BTreeMap<String, Vec<PillEvaluation>> {
    let futures = jobs.into_iter().map(|job| {
        let workspace = workspace.clone();
        async move {
            let evaluation = evaluate_pill(&job.definition, job.command.as_ref(), &workspace).await;
            (job.plugin, job.index, evaluation)
        }
    });
    let results = futures::future::join_all(futures).await;
    let mut grouped: std::collections::BTreeMap<String, Vec<Option<PillEvaluation>>> =
        std::collections::BTreeMap::new();
    for (plugin, index, evaluation) in results {
        let slots = grouped.entry(plugin).or_default();
        if slots.len() <= index {
            slots.resize(index + 1, None);
        }
        slots[index] = Some(evaluation);
    }
    grouped
        .into_iter()
        .map(|(plugin, slots)| {
            let evaluations = slots
                .into_iter()
                .map(|slot| {
                    slot.unwrap_or_else(|| {
                        PillEvaluation::failed("status pill evaluation failed".to_string())
                    })
                })
                .collect();
            (plugin, evaluations)
        })
        .collect()
}

fn pack_overview_json(pack: &fcode_plugin::VerticalPackView, settings_document: &Value) -> Value {
    let mut value = serde_json::to_value(pack).unwrap_or_else(|_| json!({}));
    let persisted = persisted_settings_map(settings_document, &pack.plugin);
    let (settings, _) = enriched_settings(&pack.settings, &persisted);
    if let Some(object) = value.as_object_mut() {
        object.insert("settings".to_string(), Value::Array(settings));
    }
    value
}

async fn list_plugins(
    State(state): State<Arc<DaemonState>>,
    roots: Option<Extension<ConfigRoots>>,
    Extension(root): Extension<PathBuf>,
) -> ApiResult {
    let roots = ConfigRoots::resolve(roots);
    list_plugins_response(&state, &roots, &root).await
}

async fn list_plugins_response(
    state: &DaemonState,
    roots: &ConfigRoots,
    root: &FsPath,
) -> ApiResult {
    let settings_path = plugin_settings_path_for(root);
    let settings_document = read_settings_document(&settings_path).unwrap_or_else(|error| {
        tracing::warn!(%error, path = %settings_path.display(), "cannot read plugin settings; using defaults");
        json!({ "version": 1, "settings": {} })
    });
    let (mut body, packs, off) = {
        let runtime = lock_plugins_read(state);
        let packs = runtime.vertical_packs();
        let mut body = overview(&runtime, &roots.plugins_file);
        body["vertical_packs"] = json!([]);
        // An installed user plugin stays off until it is enabled (on earlier
        // releases the daemon started every user-root plugin regardless of this
        // state). Tell the caller how to turn one on.
        let off: Vec<String> = runtime
            .snapshot()
            .plugins
            .iter()
            .filter(|plugin| plugin.scope == "user" && !plugin.enabled)
            .map(|plugin| plugin.name.clone())
            .collect();
        (body, packs, off)
    };
    // Status pill declarations are metadata. Command-backed pills are evaluated
    // only by `/api/v1/verticals/{target}/status-pills` in a user workspace.
    let enriched_packs: Vec<Value> = packs
        .iter()
        .map(|pack| pack_overview_json(pack, &settings_document))
        .collect();
    body["vertical_packs"] = Value::Array(enriched_packs);
    if !off.is_empty() {
        body["how_to_enable"] = json!({
            "plugins": off,
            "hint": "run `fcode plugins enable <name>` or POST /api/v1/plugins/<name>/enable",
        });
    }
    Ok(Json(body))
}

fn pack_for_target(
    state: &DaemonState,
    target: &str,
) -> Result<fcode_plugin::VerticalPackView, ApiError> {
    let runtime = lock_plugins_read(state);
    runtime
        .find_vertical(target)
        .ok_or_else(|| ApiError::not_found(format!("vertical pack not found: {target}")))
}

async fn get_pack_settings(
    State(state): State<Arc<DaemonState>>,
    Path(target): Path<String>,
    Extension(root): Extension<PathBuf>,
) -> ApiResult {
    let pack = pack_for_target(&state, &target)?;
    let settings_path = plugin_settings_path_for(&root);
    let document = read_settings_document(&settings_path).map_err(ApiError::internal)?;
    let persisted = persisted_settings_map(&document, &pack.plugin);
    let (settings, values) = enriched_settings(&pack.settings, &persisted);
    Ok(Json(json!({
        "ok": true,
        "plugin": pack.plugin,
        "vertical": pack.id,
        "settings": settings,
        "values": values,
    })))
}

fn save_pack_settings(
    state: &DaemonState,
    target: &str,
    root: &FsPath,
    body: &Value,
    merge: bool,
) -> Result<Json<Value>, ApiError> {
    let pack = pack_for_target(state, target)?;
    let submitted = parse_settings_submission(body)?;
    let settings_path = plugin_settings_path_for(root);
    let response = update_pack_settings(
        &settings_path,
        &pack.plugin,
        &pack.id,
        &pack.settings,
        &submitted,
        merge,
    )?;
    Ok(Json(response))
}

async fn put_pack_settings(
    State(state): State<Arc<DaemonState>>,
    Path(target): Path<String>,
    Extension(root): Extension<PathBuf>,
    Json(body): Json<Value>,
) -> ApiResult {
    save_pack_settings(&state, &target, &root, &body, false)
}

async fn patch_pack_settings(
    State(state): State<Arc<DaemonState>>,
    Path(target): Path<String>,
    Extension(root): Extension<PathBuf>,
    Json(body): Json<Value>,
) -> ApiResult {
    save_pack_settings(&state, &target, &root, &body, true)
}

#[derive(Debug, Deserialize)]
struct StatusPillsQuery {
    #[serde(default)]
    cwd: Option<String>,
}

async fn get_pack_status_pills(
    State(state): State<Arc<DaemonState>>,
    Path(target): Path<String>,
    Query(query): Query<StatusPillsQuery>,
) -> ApiResult {
    let raw_cwd = query
        .cwd
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let workspace = validate_command_workspace(raw_cwd)?;
    let (pack, jobs) = {
        let runtime = lock_plugins_read(&state);
        let pack = runtime
            .find_vertical(&target)
            .ok_or_else(|| ApiError::not_found(format!("vertical pack not found: {target}")))?;
        let jobs = collect_pill_jobs(&runtime, std::slice::from_ref(&pack));
        (pack, jobs)
    };
    let evaluations = evaluate_pill_jobs(jobs, Ok(workspace)).await;
    let pack_evaluations = evaluations.get(&pack.plugin).cloned().unwrap_or_default();
    let pills: Vec<Value> = pack
        .status_pills
        .iter()
        .enumerate()
        .map(|(index, definition)| {
            let evaluation = pack_evaluations.get(index).cloned().unwrap_or_else(|| {
                PillEvaluation::failed("status pill evaluation failed".to_string())
            });
            status_pill_json(definition, &evaluation)
        })
        .collect();
    Ok(Json(json!({
        "ok": true,
        "plugin": pack.plugin,
        "vertical": pack.id,
        "status_pills": pills,
    })))
}

#[derive(Debug, Deserialize)]
struct CreateBody {
    name: String,
    #[serde(default = "default_template")]
    template: String,
}

fn default_template() -> String {
    "statusline".to_string()
}

fn lock_plugins_read(
    state: &DaemonState,
) -> std::sync::RwLockReadGuard<'_, fcode_plugin::CordisRuntime> {
    state
        .plugins
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The one `plugins-enabled.json` shared with the CLI: it lives next to the
/// plugins root the router was built with.
fn plugin_state_path_for(root: &FsPath) -> PathBuf {
    root.parent()
        .map(|parent| parent.join("plugins-enabled.json"))
        .unwrap_or_else(crate::extensions::plugin_state_path)
}

/// The `plugins.json` built-in toggle file next to an enabled-state file.
fn plugins_json_path_for_state(state_path: &FsPath) -> PathBuf {
    state_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(|parent| parent.join("plugins.json"))
        .unwrap_or_else(crate::extensions::plugins_json_path)
}

/// The `plugins.json` built-in toggle file next to the plugins root.
fn plugins_json_path_for(root: &FsPath) -> PathBuf {
    plugins_json_path_for_state(&plugin_state_path_for(root))
}

fn lock_plugins_write(
    state: &DaemonState,
) -> std::sync::RwLockWriteGuard<'_, fcode_plugin::CordisRuntime> {
    state
        .plugins
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

async fn create_plugin(
    State(state): State<Arc<DaemonState>>,
    Extension(root): Extension<PathBuf>,
    Json(body): Json<CreateBody>,
) -> ApiResult {
    let template = match body.template.trim().to_ascii_lowercase().as_str() {
        "command" | "statusline" => "statusline",
        "middleware" => "middleware",
        _ => "tool",
    };
    let path = fcode_plugin::scaffold_plugin(&root, &body.name, template)
        .map_err(|err| ApiError::bad_request(err.to_string()))?;

    let raw = std::fs::read_to_string(path.join("fcode-plugin.toml"))
        .map_err(|err| ApiError::internal(err.to_string()))?;
    let manifest =
        fcode_plugin::parse_manifest(&raw).map_err(|err| ApiError::bad_request(err.to_string()))?;

    let snapshot = {
        let mut runtime = lock_plugins_write(&state);
        // `docs/PLUGIN_SDK.md` documents `plugins create` as loading the plugin
        // immediately, so creation of a user-scope plugin enables it at once.
        // Save first while holding the runtime lock, so a failed save leaves
        // the runtime untouched and concurrent transitions stay serialized.
        crate::extensions::persist_plugin_enabled(&plugin_state_path_for(&root), &body.name, true)
            .map_err(|err| ApiError::internal(err.to_string()))?;
        runtime.register(manifest, path.clone(), "user", true);
        if let Err(err) = runtime.start_all() {
            tracing::warn!(%err, "scaffolded plugin failed to start");
        }
        runtime.snapshot()
    };

    Ok(Json(json!({
        "ok": true,
        "path": path,
        "snapshot": snapshot,
    })))
}

/// Refuse a request for a workspace-scoped plugin with the same reason the
/// CLI and discovery list surfaces use, before touching enabled state.
/// Returns the plugin root, current enabled flag and scope.
fn ensure_toggleable_plugin(
    runtime: &fcode_plugin::CordisRuntime,
    name: &str,
) -> Result<(PathBuf, bool, String), ApiError> {
    let Some(plugin) = runtime
        .snapshot()
        .plugins
        .into_iter()
        .find(|plugin| plugin.name == name)
    else {
        return Err(ApiError::not_found(format!(
            "plugin resource not found: {name}"
        )));
    };
    if plugin.scope == "workspace" {
        return Err(ApiError::bad_request(
            crate::extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON,
        ));
    }
    Ok((PathBuf::from(plugin.path), plugin.enabled, plugin.scope))
}

/// Read, parse and file-validate the plugin manifest on disk with the same
/// reader and message the CLI discovery path uses.
fn read_validated_manifest(
    name: &str,
    plugin_root: &FsPath,
) -> Result<fcode_plugin::PluginManifest, ApiError> {
    let manifest_path = plugin_root.join("fcode-plugin.toml");
    let invalid = |error: fcode_plugin::PluginError| {
        ApiError::bad_request(format!(
            "plugin `{name}` has an invalid manifest at {}: {error}",
            crate::extensions::display_path(&manifest_path)
        ))
    };
    let raw = fcode_plugin::read_plugin_manifest(&manifest_path).map_err(invalid)?;
    let manifest = fcode_plugin::parse_manifest(&raw).map_err(invalid)?;
    fcode_plugin::validate_plugin_files(&manifest, plugin_root).map_err(invalid)?;
    Ok(manifest)
}

/// Persist a toggle in the file that owns its scope: `plugins.json` for
/// built-ins and `plugins-enabled.json` for user plugins.
fn persist_plugin_toggle(
    root: &FsPath,
    name: &str,
    enabled: bool,
    scope: &str,
) -> Result<(), String> {
    if scope == "builtin" {
        crate::extensions::persist_builtin_plugin_enabled(
            &plugins_json_path_for(root),
            name,
            enabled,
        )
    } else {
        crate::extensions::persist_plugin_enabled(&plugin_state_path_for(root), name, enabled)
    }
}

async fn enable_plugin(
    State(state): State<Arc<DaemonState>>,
    Path(name): Path<String>,
    Extension(root): Extension<PathBuf>,
) -> ApiResult {
    let mut runtime = lock_plugins_write(&state);
    let (plugin_root, was_enabled, scope) = ensure_toggleable_plugin(&runtime, &name)?;
    let manifest = read_validated_manifest(&name, &plugin_root)?;
    let registered = runtime
        .registered_manifest(&name)
        .cloned()
        .ok_or_else(|| ApiError::not_found(format!("plugin resource not found: {name}")))?;
    if manifest.name != name {
        return Err(ApiError::bad_request(format!(
            "plugin `{name}` manifest now declares name `{}`; reload or reinstall it before enabling",
            manifest.name
        )));
    }
    if manifest != registered {
        return Err(ApiError::bad_request(format!(
            "plugin `{name}` manifest changed since the daemon loaded it; reload it before enabling"
        )));
    }
    runtime
        .check_enable(&name)
        .map_err(|err| ApiError::internal(err.to_string()))?;
    // Persist first under the runtime lock so a failed save leaves the
    // runtime unchanged and concurrent transitions stay serialized.
    persist_plugin_toggle(&root, &name, true, &scope)
        .map_err(|err| ApiError::internal(err.to_string()))?;
    if let Err(err) = runtime.enable(&name) {
        persist_plugin_toggle(&root, &name, was_enabled, &scope).map_err(|rollback| {
            ApiError::internal(format!("{err}; restoring plugin state failed: {rollback}"))
        })?;
        return Err(ApiError::internal(err.to_string()));
    }
    let snapshot = runtime.snapshot();
    Ok(Json(json!({ "ok": true, "snapshot": snapshot })))
}

/// Whether the user plugin root still holds a directory or manifest for
/// `name`, including a broken manifest or a repository-named directory whose
/// manifest declares `name`.
fn user_plugin_entry_present(root: &FsPath, name: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(root) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let file_name = entry.file_name();
        if file_name.to_string_lossy().starts_with('.') {
            return false;
        }
        let dir = entry.path();
        if !dir.is_dir() {
            return false;
        }
        if file_name.to_string_lossy().as_ref() == name {
            return true;
        }
        let manifest_path = dir.join("fcode-plugin.toml");
        fcode_plugin::read_plugin_manifest(&manifest_path)
            .ok()
            .and_then(|text| crate::extensions::declared_manifest_name(&text))
            .is_some_and(|declared| declared == name)
    })
}

async fn disable_plugin(
    State(state): State<Arc<DaemonState>>,
    Path(name): Path<String>,
    Extension(root): Extension<PathBuf>,
) -> ApiResult {
    let mut runtime = lock_plugins_write(&state);
    let state_path = plugin_state_path_for(&root);
    let stored_user_name = crate::extensions::load_plugin_enable_state(&state_path)
        .enabled_names
        .iter()
        .any(|entry| entry == &name);
    let target = runtime
        .snapshot()
        .plugins
        .into_iter()
        .find(|plugin| plugin.name == name);
    match target {
        Some(plugin) if plugin.scope == "user" => {
            persist_plugin_toggle(&root, &name, false, &plugin.scope)
                .map_err(|err| ApiError::internal(err.to_string()))?;
            runtime
                .disable(&name)
                .map_err(|err| ApiError::internal(err.to_string()))?;
            let snapshot = runtime.snapshot();
            Ok(Json(json!({ "ok": true, "snapshot": snapshot })))
        }
        Some(plugin) if plugin.scope == "workspace" => {
            // A stored user name must be cleared before the workspace-only
            // refusal, so removing or breaking a user plugin never leaves a
            // stale name behind.
            if stored_user_name {
                crate::extensions::persist_plugin_enabled(&state_path, &name, false)
                    .map_err(|err| ApiError::internal(err.to_string()))?;
                let snapshot = runtime.snapshot();
                return Ok(Json(json!({ "ok": true, "snapshot": snapshot })));
            }
            let _ = plugin;
            Err(ApiError::bad_request(
                crate::extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON,
            ))
        }
        Some(plugin) => {
            // Older enable handlers stored built-in names in
            // plugins-enabled.json. Clear any stored user name, but only treat
            // it as a stale user-plugin request when a same-named user plugin
            // is still present in the user root; otherwise the built-in itself
            // must still be disabled.
            let stale_user_entry = stored_user_name && user_plugin_entry_present(&root, &name);
            if stored_user_name {
                crate::extensions::persist_plugin_enabled(&state_path, &name, false)
                    .map_err(|err| ApiError::internal(err.to_string()))?;
            }
            if stale_user_entry {
                let snapshot = runtime.snapshot();
                return Ok(Json(json!({ "ok": true, "snapshot": snapshot })));
            }
            persist_plugin_toggle(&root, &name, false, &plugin.scope)
                .map_err(|err| ApiError::internal(err.to_string()))?;
            runtime
                .disable(&name)
                .map_err(|err| ApiError::internal(err.to_string()))?;
            let snapshot = runtime.snapshot();
            Ok(Json(json!({ "ok": true, "snapshot": snapshot })))
        }
        None => {
            // A user plugin whose manifest broke before daemon discovery is
            // not registered in the runtime, but its stored name must still be
            // removable instead of staying stuck in the enabled-state file.
            if stored_user_name {
                crate::extensions::persist_plugin_enabled(&state_path, &name, false)
                    .map_err(|err| ApiError::internal(err.to_string()))?;
                let snapshot = runtime.snapshot();
                return Ok(Json(json!({ "ok": true, "snapshot": snapshot })));
            }
            Err(ApiError::not_found(format!(
                "plugin resource not found: {name}"
            )))
        }
    }
}

async fn reload_plugin(
    State(state): State<Arc<DaemonState>>,
    Path(name): Path<String>,
) -> ApiResult {
    let root_path = {
        let runtime = lock_plugins_read(&state);
        root_path_of(&runtime, &name).ok_or_else(|| ApiError::not_found("unknown plugin"))?
    };
    let manifest = read_validated_manifest(&name, &root_path)?;
    if manifest.name != name {
        return Err(ApiError::bad_request(format!(
            "plugin `{name}` manifest now declares name `{}`; reload cannot rename a plugin",
            manifest.name
        )));
    }

    {
        let mut runtime = lock_plugins_write(&state);
        runtime
            .reload(&name, manifest)
            .map_err(|err| ApiError::internal(err.to_string()))?;
    }
    let runtime = lock_plugins_read(&state);
    Ok(Json(json!({ "ok": true, "snapshot": runtime.snapshot() })))
}

const MAX_PLUGIN_COMMAND_OUTPUT: usize = 1024 * 1024;

async fn read_plugin_stream<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    cap: usize,
) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    let mut exceeded = false;
    let mut buffer = [0u8; 4096];
    loop {
        let read = reader
            .read(&mut buffer)
            .await
            .map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        if output.len().saturating_add(read) > cap {
            exceeded = true;
            continue;
        }
        output.extend_from_slice(&buffer[..read]);
    }
    if exceeded {
        return Err(format!("plugin command output exceeded {cap} bytes"));
    }
    Ok(output)
}

#[cfg(unix)]
async fn stop_plugin_child(child: &mut tokio::process::Child) {
    if let Some(pid) = child.id() {
        let _ = fcode_winjob::kill_process_group(pid);
        let _ = child.start_kill();
        let _ = child.wait().await;
    }
}

async fn run_plugin_command(
    definition: fcode_plugin::PluginCommand,
    workspace: PathBuf,
    args: Vec<String>,
) -> Result<String, ApiError> {
    run_plugin_command_bounded(
        definition,
        workspace,
        args,
        MAX_PLUGIN_COMMAND_OUTPUT,
        Duration::from_secs(30),
    )
    .await
    .map_err(ApiError::internal)
}

pub(crate) async fn run_plugin_command_bounded(
    definition: fcode_plugin::PluginCommand,
    workspace: PathBuf,
    args: Vec<String>,
    output_cap: usize,
    timeout: Duration,
) -> Result<String, String> {
    let executable = &definition.executable;
    if executable.is_empty()
        || executable.contains('/')
        || executable.contains('\\')
        || executable == "."
        || executable == ".."
    {
        return Err(format!("invalid bare executable name '{executable}'"));
    }
    let mut command = tokio::process::Command::new(executable);
    command
        .current_dir(&workspace)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    if let Some(home) = std::env::var_os("HOME") {
        command.env("HOME", home);
    }
    #[cfg(windows)]
    for key in [
        "SYSTEMROOT",
        "WINDIR",
        "SYSTEMDRIVE",
        "PATHEXT",
        "COMSPEC",
        "PSMODULEPATH",
        "TEMP",
        "TMP",
        "APPDATA",
        "LOCALAPPDATA",
        "USERPROFILE",
        "PROGRAMDATA",
        "PROGRAMFILES",
        "PROGRAMFILES(X86)",
        "COMMONPROGRAMFILES",
        "OS",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
        "USERNAME",
        "COMPUTERNAME",
    ] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command.args(&definition.args).args(&args);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .spawn()
        .map_err(|error| format!("plugin command failed to start: {error}"))?;
    #[cfg(windows)]
    let job = {
        let job = fcode_winjob::JobObject::create()
            .map_err(|error| format!("create Windows job object: {error}"))?;
        if let Some(handle) = child.raw_handle() {
            job.assign(handle)
                .map_err(|error| format!("assign plugin child to job object: {error}"))?;
        }
        Some(job)
    };
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "plugin command stdout unavailable".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "plugin command stderr unavailable".to_string())?;
    let stdout_task = tokio::spawn(read_plugin_stream(stdout, output_cap));
    let stderr_task = tokio::spawn(read_plugin_stream(stderr, output_cap));
    let wait = async {
        #[cfg(windows)]
        let _job = &job;
        let stdout = stdout_task
            .await
            .map_err(|error| format!("plugin stdout task failed: {error}"))?
            .map_err(|error| format!("plugin stdout: {error}"))?;
        let stderr = stderr_task
            .await
            .map_err(|error| format!("plugin stderr task failed: {error}"))?
            .map_err(|error| format!("plugin stderr: {error}"))?;
        let status = child
            .wait()
            .await
            .map_err(|error| format!("plugin command wait failed: {error}"))?;
        Ok::<_, String>((status, stdout, stderr))
    };
    match tokio::time::timeout(timeout, wait).await {
        Ok(Ok((status, stdout, stderr))) => {
            if status.success() {
                Ok(String::from_utf8_lossy(&stdout).into_owned())
            } else {
                Err(format!(
                    "command '{}' failed: {}",
                    definition.name,
                    String::from_utf8_lossy(&stderr)
                ))
            }
        }
        Ok(Err(error)) => {
            #[cfg(unix)]
            stop_plugin_child(&mut child).await;
            Err(error)
        }
        Err(_) => {
            #[cfg(unix)]
            stop_plugin_child(&mut child).await;
            #[cfg(windows)]
            if let Some(job) = &job {
                let _ = job.terminate();
            }
            Err(format!(
                "plugin command timed out after {}s",
                timeout.as_secs()
            ))
        }
    }
}

fn validate_command_workspace(raw_cwd: PathBuf) -> Result<PathBuf, ApiError> {
    let config_root = fcode_provider::config_store::config_dir();
    let data_root = crate::schedule::data_dir();
    validate_command_workspace_against(raw_cwd, &config_root, &data_root)
}

fn validate_command_workspace_against(
    raw_cwd: PathBuf,
    config_root: &FsPath,
    data_root: &FsPath,
) -> Result<PathBuf, ApiError> {
    let workspace = dunce::canonicalize(&raw_cwd)
        .map_err(|err| ApiError::bad_request(format!("invalid workspace cwd: {err}")))?;
    if !workspace.is_dir() {
        return Err(ApiError::bad_request("workspace cwd is not a directory"));
    }
    if let Ok(config_root) = dunce::canonicalize(config_root)
        && workspace.starts_with(config_root)
    {
        return Err(ApiError::bad_request(
            "workspace_not_allowed: plugin commands cannot run inside the fcode config directory",
        ));
    }
    if let Ok(data_root) = dunce::canonicalize(data_root)
        && workspace.starts_with(data_root)
    {
        return Err(ApiError::bad_request(
            "workspace_not_allowed: plugin commands cannot run inside the fcode data directory",
        ));
    }
    Ok(workspace)
}

fn normalize_command_name(value: &str) -> String {
    value.trim().trim_start_matches('/').to_ascii_lowercase()
}

fn resolve_declared_command(
    runtime: &fcode_plugin::CordisRuntime,
    plugin: &str,
    reference: &str,
) -> Result<fcode_plugin::PluginCommand, String> {
    let names = runtime.declared_command_names_for_plugin(plugin);
    let trimmed = reference.trim().trim_start_matches('/');
    let declared_name = if let Some(exact) = names
        .iter()
        .find(|name| name.trim().trim_start_matches('/') == trimmed)
    {
        exact.clone()
    } else {
        let normalized = normalize_command_name(reference);
        let mut matches = names
            .into_iter()
            .filter(|name| normalize_command_name(name) == normalized);
        let Some(first) = matches.next() else {
            return Err(format!("declared command `{reference}` not found"));
        };
        if matches.next().is_some() {
            return Err(format!(
                "ambiguous declared command `{reference}`; specify the exact declared name"
            ));
        }
        first
    };
    runtime
        .declared_command(plugin, &declared_name)
        .map_err(|error| error.to_string())
}

#[derive(Debug, Clone)]
struct ResolvedAction {
    vertical: String,
    panel: String,
    action: fcode_plugin::PluginPanelActionDef,
}

struct ActionSelector<'a> {
    plugin: Option<&'a str>,
    vertical: Option<&'a str>,
    panel: Option<&'a str>,
    action: Option<&'a str>,
    fields: &'a Map<String, Value>,
    command: &'a str,
}

fn resolve_action(
    runtime: &fcode_plugin::CordisRuntime,
    selector: &ActionSelector<'_>,
) -> Result<Option<ResolvedAction>, ApiError> {
    if selector.action.is_none() && selector.fields.is_empty() {
        return Ok(None);
    }
    let mut candidates = Vec::new();
    for pack in runtime.vertical_packs() {
        if let Some(plugin) = selector.plugin
            && pack.plugin != plugin
        {
            continue;
        }
        if let Some(vertical) = selector.vertical
            && pack.id != vertical
            && pack.plugin != vertical
        {
            continue;
        }
        for panel in &pack.panels {
            if let Some(panel_id) = selector.panel
                && panel.id != panel_id
            {
                continue;
            }
            for action in &panel.actions {
                if let Some(action_id) = selector.action
                    && !action.id.eq_ignore_ascii_case(action_id)
                {
                    continue;
                }
                let command_matches = selector.command.is_empty()
                    || normalize_command_name(&action.command) == selector.command;
                if selector.action.is_some() {
                    if !selector.command.is_empty() && !command_matches {
                        continue;
                    }
                } else if !command_matches {
                    continue;
                }
                candidates.push(ResolvedAction {
                    vertical: pack.id.clone(),
                    panel: panel.id.clone(),
                    action: action.clone(),
                });
            }
        }
    }
    if candidates.is_empty() {
        if let Some(action_id) = selector.action {
            return Err(ApiError::bad_request(format!(
                "unknown guided action `{action_id}`"
            )));
        }
        return Err(ApiError::bad_request(
            "no declared guided action matches this command",
        ));
    }
    if candidates.len() > 1 {
        let matching: Vec<ResolvedAction> = candidates
            .into_iter()
            .filter(|candidate| {
                selector.fields.keys().all(|key| {
                    candidate
                        .action
                        .fields
                        .iter()
                        .any(|field| field.key == *key)
                })
            })
            .collect();
        if matching.len() != 1 {
            return Err(ApiError::bad_request(
                "ambiguous guided action; specify the action id",
            ));
        }
        return Ok(matching.into_iter().next());
    }
    Ok(candidates.into_iter().next())
}

fn render_field_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(value) => value.to_string(),
        Value::Number(number) => number.to_string(),
        other => other.to_string(),
    }
}

fn validate_action_fields(
    action: &fcode_plugin::PluginPanelActionDef,
    provided: &Map<String, Value>,
) -> Result<Vec<String>, String> {
    for key in provided.keys() {
        if !action.fields.iter().any(|field| field.key == *key) {
            return Err(format!("unknown field `{key}` for action `{}`", action.id));
        }
    }
    let mut args = Vec::new();
    for field in &action.fields {
        let value = provided.get(&field.key).or(field.default.as_ref());
        let Some(value) = value else {
            if field.required {
                return Err(format!("missing required field `{}`", field.key));
            }
            continue;
        };
        validate_typed_value(
            &field.kind,
            &field.options,
            field.min,
            field.max,
            field.min_length,
            field.max_length,
            value,
        )
        .map_err(|error| format!("invalid field `{}`: {error}", field.key))?;
        args.push(format!("--{}={}", field.key, render_field_value(value)));
    }
    Ok(args)
}

fn guided_action_details(action: &ResolvedAction) -> Value {
    json!({
        "id": action.action.id,
        "panel": action.panel,
        "vertical": action.vertical,
    })
}

#[derive(Debug, Deserialize)]
struct ExecuteBody {
    #[serde(default)]
    command: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default, alias = "action_fields")]
    fields: Map<String, Value>,
    #[serde(default, alias = "action_id")]
    action: Option<String>,
    #[serde(default, alias = "panel_id")]
    panel: Option<String>,
    #[serde(default, alias = "vertical_id")]
    vertical: Option<String>,
}

async fn execute_command(
    State(state): State<Arc<DaemonState>>,
    Path(name): Path<String>,
    Json(body): Json<ExecuteBody>,
) -> ApiResult {
    let raw_cwd = body
        .cwd
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let workspace = validate_command_workspace(raw_cwd)?;
    let normalized = normalize_command_name(&body.command);
    let (definition, resolved_action, guided_args) = {
        let runtime = lock_plugins_read(&state);
        let selector = ActionSelector {
            plugin: Some(&name),
            vertical: body.vertical.as_deref(),
            panel: body.panel.as_deref(),
            action: body.action.as_deref(),
            fields: &body.fields,
            command: &normalized,
        };
        let resolved = resolve_action(&runtime, &selector)?;
        let command = if body.command.trim().is_empty() {
            resolved
                .as_ref()
                .map(|action| action.action.command.clone())
                .unwrap_or_default()
        } else {
            body.command.clone()
        };
        let command = command.trim();
        let definition = if command.is_empty() {
            let first = runtime
                .snapshot()
                .plugins
                .into_iter()
                .find(|p| p.name == name)
                .and_then(|p| p.commands.into_iter().next())
                .ok_or_else(|| {
                    ApiError::internal(format!("plugin `{name}` declares no commands"))
                })?;
            resolve_declared_command(&runtime, &name, &first).map_err(ApiError::internal)?
        } else {
            resolve_declared_command(&runtime, &name, command).map_err(ApiError::internal)?
        };
        let guided_args = match &resolved {
            Some(action) => validate_action_fields(&action.action, &body.fields)
                .map_err(ApiError::bad_request)?,
            None => Vec::new(),
        };
        (definition, resolved, guided_args)
    };
    let mut args = Vec::new();
    if let Some(action) = &resolved_action {
        args.extend(action.action.args.iter().cloned());
        args.extend(guided_args);
    }
    args.extend(body.args);
    let output = run_plugin_command(definition, workspace, args).await?;
    let mut response = json!({ "ok": true, "output": output });
    if let Some(action) = &resolved_action {
        response["guided_action"] = guided_action_details(action);
    }
    Ok(Json(response))
}

#[derive(Debug, Deserialize)]
struct DeleteQuery {
    #[serde(default)]
    delete_files: bool,
}

async fn delete_plugin(
    State(state): State<Arc<DaemonState>>,
    Path(name): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> ApiResult {
    let root_path = {
        let runtime = lock_plugins_read(&state);
        root_path_of(&runtime, &name).ok_or_else(|| ApiError::not_found("unknown plugin"))?
    };

    {
        let mut runtime = lock_plugins_write(&state);
        runtime
            .unload(&name)
            .map_err(|err| ApiError::internal(err.to_string()))?;
    }

    // Only remove canonical user-scoped plugin directories, and only on
    // explicit request. Reject symlinked roots and anything outside the
    // canonical plugins root.
    if query.delete_files {
        let canonical_root = dunce::canonicalize(&root_path)
            .map_err(|err| ApiError::bad_request(format!("invalid plugin root: {err}")))?;
        let plugins_canonical =
            dunce::canonicalize(plugins_root()).unwrap_or_else(|_| plugins_root());
        let is_symlink = std::fs::symlink_metadata(&root_path)
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(true);
        let is_child =
            canonical_root != plugins_canonical && canonical_root.starts_with(&plugins_canonical);
        if is_symlink || !is_child {
            return Err(ApiError::bad_request(
                "plugin root is not a safe user-scoped plugin directory",
            ));
        }
        std::fs::remove_dir_all(&canonical_root)
            .map_err(|err| ApiError::internal(format!("remove plugin directory: {err}")))?;
    }

    Ok(Json(json!({ "ok": true, "unloaded": name })))
}

async fn list_commands(State(state): State<Arc<DaemonState>>) -> Json<Value> {
    let runtime = lock_plugins_read(&state);
    let commands: Vec<Value> = runtime
        .registered_commands_detailed()
        .into_iter()
        .map(|(plugin, definition)| {
            json!({
                "name": format!("/{}", definition.name.trim_start_matches('/')),
                "plugin": plugin,
                "description": definition.description,
                "args": definition.args,
            })
        })
        .collect();
    Json(json!({ "commands": commands }))
}

#[derive(Debug, Deserialize)]
struct RunCommandBody {
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    cwd: Option<String>,
}

async fn run_command(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<RunCommandBody>,
) -> ApiResult {
    let raw_cwd = body
        .cwd
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let workspace = validate_command_workspace(raw_cwd)?;
    let (plugin, label, definition) = {
        let runtime = lock_plugins_read(&state);
        let (plugin, found) = runtime
            .find_command(&body.command)
            .ok_or_else(|| ApiError::not_found(format!("unknown command `{}`", body.command)))?;
        let definition = runtime
            .declared_command(&plugin, &found.name)
            .map_err(|err| ApiError::internal(err.to_string()))?;
        (
            plugin,
            format!("/{}", found.name.trim_start_matches('/')),
            definition,
        )
    };
    let output = run_plugin_command(definition, workspace, body.args).await?;
    Ok(Json(json!({
        "ok": true,
        "command": label,
        "plugin": plugin,
        "output": output,
    })))
}

/// Build the plugin management router.
pub fn router() -> Router<Arc<DaemonState>> {
    router_with_root(plugins_root())
}

/// Testable variant that lets callers scope where new plugins are scaffolded.
fn router_with_root(root: PathBuf) -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/api/v1/plugins", get(list_plugins))
        .route("/api/v1/commands", get(list_commands))
        .route("/api/v1/commands/run", post(run_command))
        .route("/api/v1/plugins/create", post(create_plugin))
        .route("/api/v1/plugins/{name}/enable", post(enable_plugin))
        .route("/api/v1/plugins/{name}/disable", post(disable_plugin))
        .route("/api/v1/plugins/{name}/reload", post(reload_plugin))
        .route("/api/v1/plugins/{name}/execute", post(execute_command))
        .route("/api/v1/plugins/{name}", delete(delete_plugin))
        .route(
            "/api/v1/verticals/{target}/settings",
            get(get_pack_settings)
                .put(put_pack_settings)
                .patch(patch_pack_settings),
        )
        .route(
            "/api/v1/verticals/{target}/status-pills",
            get(get_pack_status_pills),
        )
        .layer(Extension(root))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    struct DummyBackend;

    #[async_trait::async_trait]
    impl fcode_core::ModelBackend for DummyBackend {
        async fn complete(
            &self,
            _request: fcode_core::ModelRequest,
        ) -> Result<fcode_core::ModelReply, fcode_core::CoreError> {
            Ok(fcode_core::ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                attempts: 1,
            })
        }

        async fn step(
            &self,
            _request: fcode_core::ModelRequest,
        ) -> Result<fcode_core::ModelStep, fcode_core::CoreError> {
            Ok(fcode_core::ModelStep {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                calls: Vec::new(),
                attempts: 1,
            })
        }
    }

    fn test_state(dir: &FsPath) -> Arc<DaemonState> {
        use std::sync::atomic::{AtomicU64, Ordering};

        // Every engine gets its own journal path so a test can build a fresh
        // router over the same settings directory (and parallel tests never
        // contend for one SQLite owner lock).
        static NEXT_TEST_JOURNAL: AtomicU64 = AtomicU64::new(0);
        let sequence = NEXT_TEST_JOURNAL.fetch_add(1, Ordering::Relaxed);
        let journal = dir.join(format!(
            "plugins-test-{}-{sequence}.sqlite3",
            std::process::id()
        ));
        let engine = fcode_core::SessionEngine::open(journal, Arc::new(DummyBackend))
            .expect("open test engine");
        Arc::new(DaemonState::new(engine))
    }

    async fn json_response(response: Response) -> (StatusCode, Value) {
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn get_plugins_returns_full_overview() {
        let tmp = tempfile::tempdir().unwrap();
        let app = router().with_state(test_state(tmp.path()));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/plugins")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK);
        for key in [
            "snapshot",
            "commands",
            "tools",
            "triggers",
            "mcp_bridges",
            "ui_schemas",
            "services",
        ] {
            assert!(body.get(key).is_some(), "missing key: {key}");
        }
        assert!(body["snapshot"]["plugins"].as_array().is_some());
    }

    #[tokio::test]
    async fn bundle_manifest_registers_slash_commands_tools_and_mcp_declarations() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = r#"
name = "bundle-math"
version = "0.1.0"
description = "Generic extension bundle"
capabilities = ["commands.register", "tools.register", "mcp.bridge", "process"]

[[commands]]
name = "/math"
description = "Evaluate math"
executable = "echo"
args = ["math"]

[[commands]]
name = "prove"
description = "Prove theorem"
executable = "echo"
args = ["prove"]

[[commands]]
name = "hack"
description = "Security workflow"
executable = "echo"
args = ["hack"]

[[commands]]
name = "bounty"
description = "Bounty workflow"
executable = "echo"
args = ["bounty"]

[[tools]]
name = "math_solve"
description = "Solve expression"
parameters = { type = "object", properties = {} }
executable = "echo"

[[mcp_bridges]]
name = "bundle-mcp"
command = "echo"
"#;
        let parsed = fcode_plugin::parse_manifest(manifest).expect("manifest");
        let mut runtime = fcode_plugin::CordisRuntime::new();
        runtime.register(parsed, tmp.path().to_path_buf(), "user", true);
        runtime.start_all().expect("start");
        let state = Arc::new(
            DaemonState::new(test_state(tmp.path()).engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(tmp.path().to_path_buf()).with_state(Arc::clone(&state));
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/v1/commands")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK);
        let names: Vec<&str> = body["commands"]
            .as_array()
            .expect("commands")
            .iter()
            .filter_map(|command| command["name"].as_str())
            .collect();
        for wanted in ["/math", "/prove", "/hack", "/bounty"] {
            assert!(names.contains(&wanted), "missing {wanted}: {names:?}");
        }
        let plugins = router_with_root(tmp.path().to_path_buf()).with_state(Arc::clone(&state));
        let response = plugins
            .oneshot(
                Request::builder()
                    .uri("/api/v1/plugins")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (_, overview) = json_response(response).await;
        assert_eq!(overview["tools"][0]["name"], json!("math_solve"));
        assert_eq!(overview["mcp_bridges"][0]["name"], json!("bundle-mcp"));

        let cwd = tmp.path().to_path_buf();
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/commands/run")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        json!({"command": "/math", "args": ["2+2"], "cwd": cwd}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, output) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "output: {output}");
        assert_eq!(output["ok"], json!(true));
        assert!(
            output["output"]
                .as_str()
                .unwrap_or_default()
                .contains("2+2")
        );
    }

    #[tokio::test]
    async fn create_then_enable_disable_lifecycle() {
        let tmp = tempfile::tempdir().unwrap();
        let plugins_root = tmp.path().join("plugins");
        std::fs::create_dir_all(&plugins_root).expect("mkdir");
        let app = router_with_root(plugins_root).with_state(test_state(tmp.path()));

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/create")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"name":"demo","template":"statusline"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(body["ok"], json!(true));
        assert!(body.get("path").is_some());
        assert!(tmp.path().join("plugins").join("demo").exists());

        for action in ["enable", "disable"] {
            let uri = format!("/api/v1/plugins/demo/{action}");
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let (status, body) = json_response(response).await;
            assert_eq!(status, StatusCode::OK, "body: {body}");
            assert_eq!(body["ok"], json!(true));
            assert!(body.get("snapshot").is_some());
            // Every toggle persists to the one enabled-state file the CLI reads.
            let persisted =
                std::fs::read_to_string(tmp.path().join("plugins-enabled.json")).expect("state");
            let value: Value = serde_json::from_str(&persisted).expect("state json");
            let names: Vec<&str> = value["enabled"]
                .as_array()
                .expect("enabled list")
                .iter()
                .filter_map(Value::as_str)
                .collect();
            assert_eq!(
                names.contains(&"demo"),
                action == "enable",
                "state after {action}: {persisted}"
            );
        }

        // The scaffolded manifest must remain on disk after the lifecycle.
        assert!(
            tmp.path()
                .join("plugins")
                .join("demo")
                .join("fcode-plugin.toml")
                .is_file()
        );
    }

    #[tokio::test]
    async fn failed_persistence_leaves_the_runtime_unchanged() {
        let tmp = tempfile::tempdir().unwrap();
        let plugins_root = tmp.path().join("plugins");
        std::fs::create_dir_all(&plugins_root).expect("mkdir");
        let state_path = tmp.path().join("plugins-enabled.json");
        // A directory at the state-file path makes every save fail.
        std::fs::create_dir_all(&state_path).expect("state path directory");
        let engine = test_state(tmp.path());
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone()).with_plugins(Arc::new(
                std::sync::RwLock::new(discover_and_load_runtime_in(&plugins_root, &state_path)),
            )),
        );
        let app = router_with_root(plugins_root.clone()).with_state(Arc::clone(&state));

        // Creation must fail before registering the scaffolded plugin.
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/create")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"name":"demo","template":"statusline"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
        assert!(
            snapshot_plugin(&state.plugins.read().unwrap(), "demo").is_none(),
            "a failed save must not register the created plugin"
        );

        // Enablement of an installed disabled plugin must fail before
        // changing the runtime.
        std::fs::write(
            plugins_root.join("demo").join("fcode-plugin.toml"),
            trust_manifest("installed", "1.0.0"),
        )
        .expect("rewrite manifest");
        let runtime = discover_and_load_runtime_in(&plugins_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(plugins_root).with_state(Arc::clone(&state));
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/installed/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
        assert!(
            !snapshot_plugin(&state.plugins.read().unwrap(), "installed")
                .expect("plugin registered")
                .enabled,
            "a failed save must leave the plugin disabled in the runtime"
        );
    }

    #[tokio::test]
    async fn v2_plugin_reports_the_same_state_to_the_cli_and_the_api() {
        // Issue 111 acceptance: one v2 plugin declaring `ui.panels` and
        // `vertical.mode` must give the same answer from the CLI discovery
        // path and from `GET /api/v1/plugins`, including the enabled state
        // from the single shared state file.
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        std::fs::create_dir_all(user_root.join("freverse")).expect("mkdir");
        std::fs::write(
            user_root.join("freverse").join("fcode-plugin.toml"),
            r##"
name = "freverse"
version = "1.0.0"
description = "Reverse engineering vertical"
capabilities = ["commands.register", "process", "ui.panels", "vertical.mode"]

[[commands]]
name = "status_json"
description = "Return status"
executable = "echo"
args = ["{}"]

[vertical]
id = "freverse"
display_name = "Freverse"
accent_hex = "#E5484D"
default_mode = "focus"

[[modes]]
id = "focus"
slash_command = "/freverse"
label = "Freverse"

[[ui_panels]]
id = "status"
title = "Status"
slot = "inspector"
kind = "status_ledger"
source_command = "status_json"
"##,
        )
        .expect("write manifest");
        let state_path = tmp.path().join("plugins-enabled.json");
        let workspace = tmp.path().join("workspace");
        let engine = fcode_core::SessionEngine::open(
            tmp.path().join("v2-parity.sqlite3"),
            Arc::new(DummyBackend),
        )
        .expect("open test engine");

        type View = (String, String, bool, Vec<String>);
        let cli_view = || -> View {
            let discovery =
                crate::extensions::discover_plugins_in(&workspace, &user_root, &state_path);
            assert!(discovery.broken.is_empty(), "{:?}", discovery.broken);
            discovery
                .plugins
                .iter()
                .find(|plugin| plugin.manifest.name == "freverse")
                .map(|plugin| {
                    (
                        plugin.manifest.name.clone(),
                        plugin.scope.clone(),
                        plugin.enabled,
                        plugin.manifest.capabilities.clone(),
                    )
                })
                .expect("the CLI must discover the v2 plugin")
        };
        let api_view = || async {
            let runtime = discover_and_load_runtime_in(&user_root, &state_path);
            let state = Arc::new(
                DaemonState::new(engine.clone())
                    .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
            );
            let app = router_with_root(user_root.clone()).with_state(state);
            let response = app
                .oneshot(
                    Request::builder()
                        .uri("/api/v1/plugins")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let (status, body) = json_response(response).await;
            assert_eq!(status, StatusCode::OK);
            body["snapshot"]["plugins"]
                .as_array()
                .expect("plugins")
                .iter()
                .find(|plugin| plugin["name"] == json!("freverse"))
                .map(|plugin| {
                    (
                        plugin["name"].as_str().unwrap_or_default().to_string(),
                        plugin["scope"].as_str().unwrap_or_default().to_string(),
                        plugin["enabled"].as_bool().unwrap_or(false),
                        plugin["capabilities"]
                            .as_array()
                            .expect("capabilities")
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect(),
                    )
                })
                .expect("the API must show the v2 plugin")
        };

        // Discovered but not enabled: both views say `off`.
        assert_eq!(cli_view(), api_view().await);
        assert!(!cli_view().2);

        // Enabled from the CLI: both views say `on`.
        crate::extensions::set_plugin_enabled_in(
            &workspace,
            &user_root,
            &state_path,
            "freverse",
            true,
        )
        .expect("enable");
        assert!(cli_view().2);
        assert_eq!(cli_view(), api_view().await);

        // Disabled through the API: persisted to the same file, and the CLI
        // sees the change.
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(state);
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/freverse/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert!(!cli_view().2, "the API disable must reach the shared file");
        assert_eq!(cli_view(), api_view().await);
    }

    /// A valid trust-fixture manifest named `name`.
    fn trust_manifest(name: &str, version: &str) -> String {
        format!(
            "name = \"{name}\"\nversion = \"{version}\"\ndescription = \"Trust fixture\"\ncapabilities = [\"commands.register\"]\n\n[[commands]]\nname = \"hello\"\ndescription = \"Hello\"\nexecutable = \"echo\"\n"
        )
    }

    fn snapshot_plugin(
        runtime: &fcode_plugin::CordisRuntime,
        name: &str,
    ) -> Option<fcode_plugin::PluginRecordView> {
        runtime
            .snapshot()
            .plugins
            .into_iter()
            .find(|plugin| plugin.name == name)
    }

    async fn plugins_overview(state: Arc<DaemonState>, root: PathBuf) -> (StatusCode, Value) {
        let app = router_with_root(root).with_state(state);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/plugins")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        json_response(response).await
    }

    #[tokio::test]
    async fn workspace_plugin_daemon_routes_refuse_with_the_listing_reason() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        std::fs::create_dir_all(&user_root).expect("mkdir");
        let manifest =
            fcode_plugin::parse_manifest(&trust_manifest("repo-only", "1.0.0")).expect("manifest");
        let mut runtime = fcode_plugin::CordisRuntime::new();
        runtime.register(
            manifest,
            tmp.path()
                .join("repo")
                .join(".fcode")
                .join("plugins")
                .join("repo-only"),
            "workspace",
            false,
        );
        let state = Arc::new(
            DaemonState::new(test_state(tmp.path()).engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root).with_state(state);
        let state_path = tmp.path().join("plugins-enabled.json");

        for action in ["enable", "disable"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/v1/plugins/repo-only/{action}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let (status, body) = json_response(response).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
            assert_eq!(
                body["error"],
                json!(crate::extensions::WORKSPACE_PLUGIN_NOT_STARTED_REASON)
            );
            assert!(
                !state_path.exists(),
                "a refused workspace route must not write state"
            );
        }
    }

    #[tokio::test]
    async fn list_shows_how_to_enable_an_installed_off_plugin() {
        // An installed user plugin stays off until enabled; the list must say
        // how to enable it.
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        std::fs::create_dir_all(user_root.join("quiet")).expect("mkdir");
        std::fs::write(
            user_root.join("quiet").join("fcode-plugin.toml"),
            trust_manifest("quiet", "1.0.0"),
        )
        .expect("write manifest");
        let state_path = tmp.path().join("plugins-enabled.json");
        let engine = fcode_core::SessionEngine::open(
            tmp.path().join("enable-hint.sqlite3"),
            Arc::new(DummyBackend),
        )
        .expect("open test engine");

        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let (status, body) = plugins_overview(state, user_root.clone()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["how_to_enable"]["plugins"], json!(["quiet"]));
        assert!(
            body["how_to_enable"]["hint"]
                .as_str()
                .is_some_and(|hint| hint.contains("fcode plugins enable quiet")
                    || hint.contains("fcode plugins enable <name>")),
            "hint must name the command: {}",
            body["how_to_enable"]
        );

        // After enabling, a fresh load starts it and the hint is gone.
        crate::extensions::set_plugin_enabled_in(
            &tmp.path().join("empty-workspace"),
            &user_root,
            &state_path,
            "quiet",
            true,
        )
        .expect("enable");
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "quiet")
                .expect("registered")
                .enabled
        );
        let state = Arc::new(
            DaemonState::new(engine).with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let (status, body) = plugins_overview(state, user_root.clone()).await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body.get("how_to_enable").is_none(),
            "no hint once everything is enabled: {body}"
        );
    }

    #[tokio::test]
    async fn enable_rejects_broken_manifest_with_the_cli_message_and_disable_ignores_it() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        std::fs::create_dir_all(user_root.join("blocked")).unwrap();
        std::fs::create_dir_all(user_root.join("running")).unwrap();
        std::fs::write(
            user_root.join("blocked").join("fcode-plugin.toml"),
            trust_manifest("blocked", "1.0.0"),
        )
        .unwrap();
        std::fs::write(
            user_root.join("running").join("fcode-plugin.toml"),
            trust_manifest("running", "1.0.0"),
        )
        .unwrap();
        std::fs::write(&state_path, r#"{"enabled":["running"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        // Break both manifests after daemon discovery.
        for name in ["blocked", "running"] {
            std::fs::write(
                user_root.join(name).join("fcode-plugin.toml"),
                "not = [valid",
            )
            .unwrap();
        }

        let cli_error = crate::extensions::set_plugin_enabled_in(
            &tmp.path().join("empty-workspace"),
            &user_root,
            &state_path,
            "blocked",
            true,
        )
        .expect_err("the CLI refuses a broken manifest");
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/blocked/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert_eq!(body["error"], json!(cli_error));
        assert_eq!(
            std::fs::read_to_string(&state_path).unwrap(),
            r#"{"enabled":["running"]}"#,
            "the broken enable must not touch the enabled-state file"
        );
        assert!(
            !snapshot_plugin(&state.plugins.read().unwrap(), "blocked")
                .expect("blocked registered")
                .enabled
        );

        // Disable needs no valid manifest.
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/running/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(
            crate::extensions::load_plugin_state_from(&state_path),
            Vec::<String>::new()
        );
        assert!(
            !snapshot_plugin(&state.plugins.read().unwrap(), "running")
                .expect("running registered")
                .enabled
        );
    }

    #[tokio::test]
    async fn reload_keeps_plugins_that_are_off_in_the_state_file_off() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        std::fs::create_dir_all(user_root.join("quiet")).unwrap();
        std::fs::write(
            user_root.join("quiet").join("fcode-plugin.toml"),
            trust_manifest("quiet", "1.0.0"),
        )
        .unwrap();
        std::fs::create_dir_all(user_root.join("loud")).unwrap();
        std::fs::write(
            user_root.join("loud").join("fcode-plugin.toml"),
            trust_manifest("loud", "1.0.0"),
        )
        .unwrap();
        std::fs::write(&state_path, r#"{"enabled":["loud"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        std::fs::write(
            user_root.join("quiet").join("fcode-plugin.toml"),
            trust_manifest("quiet", "1.0.1"),
        )
        .unwrap();
        std::fs::write(
            user_root.join("loud").join("fcode-plugin.toml"),
            trust_manifest("loud", "1.0.1"),
        )
        .unwrap();

        for name in ["quiet", "loud"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/v1/plugins/{name}/reload"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let (status, body) = json_response(response).await;
            assert_eq!(status, StatusCode::OK, "reload {name}: {body}");
        }

        let runtime = state.plugins.read().unwrap();
        let quiet = snapshot_plugin(&runtime, "quiet").expect("quiet registered");
        assert!(!quiet.enabled, "a plugin off in the state file stays off");
        assert_eq!(quiet.version, "1.0.1");
        assert_eq!(
            quiet.lifecycle,
            fcode_plugin::PluginLifecycleState::Disposed
        );
        let loud = snapshot_plugin(&runtime, "loud").expect("loud registered");
        assert!(loud.enabled);
        assert_eq!(loud.version, "1.0.1");
        assert_eq!(loud.lifecycle, fcode_plugin::PluginLifecycleState::Ready);
        drop(runtime);

        let discovery = crate::extensions::discover_plugins_in(
            &tmp.path().join("empty-workspace"),
            &user_root,
            &state_path,
        );
        let quiet = discovery
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.name == "quiet")
            .expect("quiet discovered");
        assert!(
            !quiet.enabled,
            "the state file and discovery still report the plugin off"
        );
        assert_eq!(
            crate::extensions::load_plugin_state_from(&state_path),
            vec!["loud".to_string()]
        );
    }

    #[tokio::test]
    async fn rejected_enable_restores_state_and_runtime() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        std::fs::create_dir_all(user_root.join("alpha")).unwrap();
        std::fs::write(
            user_root.join("alpha").join("fcode-plugin.toml"),
            "name = \"alpha\"\nversion = \"1.0.0\"\ndescription = \"Cycle\"\ninject = [\"svc_b\"]\nprovide = [\"svc_a\"]\n",
        )
        .unwrap();
        std::fs::create_dir_all(user_root.join("beta")).unwrap();
        std::fs::write(
            user_root.join("beta").join("fcode-plugin.toml"),
            "name = \"beta\"\nversion = \"1.0.0\"\ndescription = \"Cycle\"\ninject = [\"svc_a\"]\nprovide = [\"svc_b\"]\n",
        )
        .unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "enable alpha: {body}");
        let state_before = std::fs::read_to_string(&state_path).expect("state after alpha");
        let alpha_before =
            snapshot_plugin(&state.plugins.read().unwrap(), "alpha").expect("alpha registered");
        assert!(alpha_before.enabled);
        assert_eq!(
            alpha_before.lifecycle,
            fcode_plugin::PluginLifecycleState::PendingDeps(vec!["svc_b".to_string()])
        );

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/beta/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("cyclic")),
            "body: {body}"
        );

        assert_eq!(
            std::fs::read_to_string(&state_path).expect("state after rejected beta"),
            state_before,
            "a rejected enable must restore the enabled-state file"
        );
        let runtime = state.plugins.read().unwrap();
        let alpha_after = snapshot_plugin(&runtime, "alpha").expect("alpha registered");
        assert!(alpha_after.enabled);
        assert_eq!(alpha_after.lifecycle, alpha_before.lifecycle);
        let beta_after = snapshot_plugin(&runtime, "beta").expect("beta registered");
        assert!(!beta_after.enabled, "beta stays disabled after rejection");
        assert_eq!(
            beta_after.lifecycle,
            fcode_plugin::PluginLifecycleState::Disposed
        );
        assert!(!runtime.service_registry().has("svc_a"));
        assert!(!runtime.service_registry().has("svc_b"));
    }

    // `echo` is a standalone binary on Unix but a `cmd.exe` builtin on Windows.
    #[cfg(not(windows))]
    const PACK_COMMANDS: &str = r##"
[[commands]]
name = "status_json"
description = "Status"
executable = "echo"
args = ["{\"text\":\"healthy\"}"]

[[commands]]
name = "run"
description = "Run guided"
executable = "echo"
args = ["guided"]

[[commands]]
name = "broken_status"
description = "Broken status"
executable = "echo"
args = ["not-json"]
"##;

    #[cfg(windows)]
    const PACK_COMMANDS: &str = r##"
[[commands]]
name = "status_json"
description = "Status"
executable = "cmd"
args = ["/D", "/C", "status.cmd"]

[[commands]]
name = "run"
description = "Run guided"
executable = "cmd"
args = ["/D", "/C", "echo", "guided"]

[[commands]]
name = "broken_status"
description = "Broken status"
executable = "cmd"
args = ["/D", "/C", "echo", "not-json"]
"##;

    const PACK_MANIFEST_HEADER: &str = r##"
name = "demo"
version = "0.2.0"
description = "Demo vertical"
capabilities = ["commands.register", "process", "ui.panels", "ui.settings", "vertical.mode"]

[vertical]
id = "demo"
display_name = "Demo Vertical"
accent_hex = "#E5484D"
default_mode = "focus"

[[modes]]
id = "focus"
slash_command = "/demo"
label = "Demo"
"##;

    const PACK_MANIFEST_FOOTER: &str = r##"
[[status_pills]]
id = "static"
label = "Static"
tone = "neutral"
static_text = "ready"

[[status_pills]]
id = "health"
label = "Health"
tone = "ok"
source_command = "status_json"

[[status_pills]]
id = "broken"
label = "Broken"
tone = "danger"
source_command = "broken_status"

[[settings]]
key = "endpoint"
label = "Endpoint"
kind = "string"
default = "https://example.test"
min_length = 3
max_length = 64

[[settings]]
key = "retries"
label = "Retries"
kind = "number"
default = 2
min = 0
max = 5

[[settings]]
key = "enabled"
label = "Enabled"
kind = "bool"
default = false

[[settings]]
key = "mode"
label = "Mode"
kind = "enum"
options = ["fast", "safe"]
default = "safe"

[[settings]]
key = "values"
label = "Values"
kind = "string"
default = "safe"

[[ui_panels]]
id = "actions"
title = "Actions"
slot = "inspector"
kind = "action_bar"
actions = [
  { id = "run", label = "Run", command = "/run", args = [], fields = [
    { key = "target", label = "Target", kind = "string", required = true, min_length = 1, max_length = 32 },
    { key = "mode", label = "Mode", kind = "enum", options = ["fast", "safe"], default = "safe" },
    { key = "count", label = "Count", kind = "number", default = 2, min = 0, max = 5 }
  ] }
]
"##;

    fn pack_manifest() -> String {
        format!("{PACK_MANIFEST_HEADER}{PACK_COMMANDS}{PACK_MANIFEST_FOOTER}")
    }

    fn pack_state(tmp: &FsPath, manifest: &str) -> (Router, Arc<DaemonState>, PathBuf) {
        let plugins_root = tmp.join("plugins");
        let plugin_dir = plugins_root.join("demo");
        std::fs::create_dir_all(&plugin_dir).expect("mkdir plugin");
        std::fs::write(plugin_dir.join("fcode-plugin.toml"), manifest).expect("write manifest");
        // The Windows status-pill command fixture is a local .cmd file. Writing it in the
        // plugin directory (the command CWD for this API) keeps the command fast and avoids
        // cmd.exe's \" quoting pitfalls.
        std::fs::write(
            plugin_dir.join("status.cmd"),
            "@echo {\"text\":\"healthy\"}\r\n",
        )
        .expect("write status fixture");
        let parsed = fcode_plugin::parse_manifest(manifest).expect("manifest");
        let mut runtime = fcode_plugin::CordisRuntime::new();
        runtime.register(parsed, plugin_dir, "user", true);
        runtime.start_all().expect("start plugin");
        let base = test_state(tmp);
        let state = Arc::new(
            DaemonState::new(base.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let router = router_with_root(plugins_root.clone()).with_state(Arc::clone(&state));
        (router, state, plugins_root)
    }

    fn pack_app(tmp: &FsPath, manifest: &str) -> Router {
        pack_state(tmp, manifest).0
    }

    async fn send_json(
        app: Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        let request_body = match body {
            Some(value) => {
                builder = builder.header("content-type", "application/json");
                Body::from(value.to_string())
            }
            None => Body::empty(),
        };
        let response = app
            .oneshot(builder.body(request_body).unwrap())
            .await
            .unwrap();
        json_response(response).await
    }

    #[tokio::test]
    async fn status_pills_evaluate_static_and_command_sources_fail_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let (app, _state, plugins_root) = pack_state(tmp.path(), &pack_manifest());
        let plugin_dir = plugins_root.join("demo");
        let cwd = plugin_dir.to_string_lossy().replace('\\', "/");
        let (status, body) = send_json(
            app.clone(),
            "GET",
            &format!("/api/v1/verticals/demo/status-pills?cwd={cwd}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        let pills = body["status_pills"].as_array().expect("status pills");
        assert_eq!(pills.len(), 3);
        let find = |id: &str| {
            pills
                .iter()
                .find(|pill| pill["id"] == json!(id))
                .unwrap_or_else(|| panic!("missing pill {id}"))
        };
        assert_eq!(find("static")["text"], json!("ready"));
        assert_eq!(find("static")["ok"], json!(true));
        assert_eq!(find("health")["text"], json!("healthy"));
        assert_eq!(find("health")["ok"], json!(true));
        assert_eq!(find("broken")["ok"], json!(false));
        assert_eq!(find("broken")["text"], Value::Null);
        assert!(
            find("broken")["error"]
                .as_str()
                .is_some_and(|error| error.contains("invalid JSON")),
            "broken pill must surface a bounded error: {body}"
        );

        // The overview lists pill declarations and enriched settings without
        // evaluating command-backed pills.
        let (status, overview) = send_json(app, "GET", "/api/v1/plugins", None).await;
        assert_eq!(status, StatusCode::OK, "body: {overview}");
        let pack = &overview["vertical_packs"][0];
        assert_eq!(pack["id"], json!("demo"));
        assert_eq!(pack["status_pills"][0]["static_text"], json!("ready"));
        assert_eq!(
            pack["status_pills"][1]["source_command"],
            json!("status_json")
        );
        assert!(pack["status_pills"][1].get("text").is_none(), "{overview}");
        assert!(pack["status_pills"][1].get("ok").is_none(), "{overview}");
        assert_eq!(pack["settings"][0]["value"], json!("https://example.test"));
        assert_eq!(pack["settings"][0]["persisted"], json!(false));
    }

    #[tokio::test]
    async fn pack_settings_read_write_validate_and_persist() {
        let tmp = tempfile::tempdir().unwrap();
        let app = pack_app(tmp.path(), &pack_manifest());

        let (status, initial) =
            send_json(app.clone(), "GET", "/api/v1/verticals/demo/settings", None).await;
        assert_eq!(status, StatusCode::OK, "body: {initial}");
        assert_eq!(initial["values"]["endpoint"], json!("https://example.test"));
        assert_eq!(initial["values"]["retries"], json!(2));
        assert_eq!(initial["values"]["enabled"], json!(false));
        assert_eq!(initial["values"]["mode"], json!("safe"));
        assert_eq!(initial["settings"][1]["persisted"], json!(false));

        for (body, expected) in [
            (json!({"retries": 9}), "invalid setting `retries`"),
            (json!({"retries": -1}), "invalid setting `retries`"),
            (json!({"unknown": 1}), "unknown setting `unknown`"),
            (json!({"endpoint": 5}), "invalid setting `endpoint`"),
            (json!({"endpoint": "ab"}), "invalid setting `endpoint`"),
            (
                json!({"endpoint": "x".repeat(65)}),
                "invalid setting `endpoint`",
            ),
            (json!({"mode": "turbo"}), "invalid setting `mode`"),
            (json!({"enabled": "yes"}), "invalid setting `enabled`"),
        ] {
            let (status, rejected) = send_json(
                app.clone(),
                "PUT",
                "/api/v1/verticals/demo/settings",
                Some(body),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "body: {rejected}");
            assert!(
                rejected["error"]
                    .as_str()
                    .unwrap_or_default()
                    .contains(expected),
                "expected {expected:?} in {rejected}"
            );
        }

        let (status, saved) = send_json(
            app.clone(),
            "PUT",
            "/api/v1/verticals/demo/settings",
            Some(json!({
                "values": {
                    "endpoint": "https://saved.test",
                    "retries": 4,
                    "enabled": true,
                    "mode": "fast"
                }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "body: {saved}");
        assert_eq!(saved["values"]["endpoint"], json!("https://saved.test"));
        assert_eq!(saved["values"]["retries"], json!(4));
        assert_eq!(saved["values"]["enabled"], json!(true));
        assert_eq!(saved["values"]["mode"], json!("fast"));
        assert_eq!(saved["settings"][0]["persisted"], json!(true));

        let persisted_path = tmp.path().join("plugins-settings.json");
        let persisted: Value =
            serde_json::from_str(&std::fs::read_to_string(&persisted_path).expect("settings file"))
                .expect("settings json");
        assert_eq!(persisted["version"], json!(1));
        assert_eq!(
            persisted["settings"]["demo"]["endpoint"],
            json!("https://saved.test")
        );
        assert_eq!(persisted["settings"]["demo"]["retries"], json!(4));

        // PATCH merges only the submitted keys and keeps the rest persisted.
        let (status, patched) = send_json(
            app.clone(),
            "PATCH",
            "/api/v1/verticals/demo/settings",
            Some(json!({"retries": 3})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "body: {patched}");
        assert_eq!(patched["values"]["endpoint"], json!("https://saved.test"));
        assert_eq!(patched["values"]["retries"], json!(3));

        // A fresh router sees the same values from disk.
        let restarted = pack_app(tmp.path(), &pack_manifest());
        let (status, reloaded) =
            send_json(restarted, "GET", "/api/v1/verticals/demo/settings", None).await;
        assert_eq!(status, StatusCode::OK, "body: {reloaded}");
        assert_eq!(reloaded["values"]["endpoint"], json!("https://saved.test"));
        assert_eq!(reloaded["values"]["retries"], json!(3));
        assert_eq!(reloaded["values"]["enabled"], json!(true));
    }

    #[tokio::test]
    async fn guided_action_fields_validate_and_build_named_arguments() {
        let tmp = tempfile::tempdir().unwrap();
        let app = pack_app(tmp.path(), &pack_manifest());
        let cwd = tmp.path().to_string_lossy().into_owned();

        let (status, rejected) = send_json(
            app.clone(),
            "POST",
            "/api/v1/plugins/demo/execute",
            Some(json!({
                "command": "run",
                "action": "run",
                "fields": {},
                "cwd": cwd
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {rejected}");
        assert!(
            rejected["error"]
                .as_str()
                .unwrap_or_default()
                .contains("missing required field `target`"),
            "body: {rejected}"
        );

        for (fields, expected) in [
            (
                json!({"target": "abc", "extra": "x"}),
                "unknown field `extra`",
            ),
            (
                json!({"target": "abc", "mode": "turbo"}),
                "invalid field `mode`",
            ),
            (
                json!({"target": "abc", "count": 9}),
                "invalid field `count`",
            ),
            (
                json!({"target": "abc", "count": -1}),
                "invalid field `count`",
            ),
            (
                json!({"target": "abc", "target_extra": "x"}),
                "unknown field `target_extra`",
            ),
            (json!({"target": "x".repeat(33)}), "invalid field `target`"),
        ] {
            let (status, rejected) = send_json(
                app.clone(),
                "POST",
                "/api/v1/plugins/demo/execute",
                Some(json!({
                    "command": "run",
                    "action": "run",
                    "fields": fields,
                    "cwd": cwd
                })),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "body: {rejected}");
            assert!(
                rejected["error"]
                    .as_str()
                    .unwrap_or_default()
                    .contains(expected),
                "expected {expected:?} in {rejected}"
            );
        }

        let (status, executed) = send_json(
            app.clone(),
            "POST",
            "/api/v1/plugins/demo/execute",
            Some(json!({
                "command": "run",
                "action": "run",
                "fields": {"target": "abc"},
                "cwd": cwd
            })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "body: {executed}");
        assert_eq!(executed["ok"], json!(true));
        let output = executed["output"].as_str().unwrap_or_default();
        assert!(output.contains("--target=abc"), "output: {output}");
        assert!(output.contains("--mode=safe"), "output: {output}");
        assert!(output.contains("--count=2"), "output: {output}");
        assert_eq!(executed["guided_action"]["id"], json!("run"));
        assert_eq!(executed["guided_action"]["panel"], json!("actions"));
        assert_eq!(executed["guided_action"]["vertical"], json!("demo"));

        // The action's declared command is `/run`; callers may omit the
        // command or pass a differently cased/unprefixed reference.
        for body in [
            json!({"action": "run", "fields": {"target": "abc"}, "cwd": cwd}),
            json!({"command": "RUN", "action": "run", "fields": {"target": "abc"}, "cwd": cwd}),
        ] {
            let (status, executed) = send_json(
                app.clone(),
                "POST",
                "/api/v1/plugins/demo/execute",
                Some(body),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "body: {executed}");
            let output = executed["output"].as_str().unwrap_or_default();
            assert!(output.contains("--target=abc"), "output: {output}");
        }
    }

    #[tokio::test]
    async fn pack_settings_values_key_accepts_direct_and_wrapped_submissions() {
        let tmp = tempfile::tempdir().unwrap();
        let app = pack_app(tmp.path(), &pack_manifest());

        let (status, direct) = send_json(
            app.clone(),
            "PUT",
            "/api/v1/verticals/demo/settings",
            Some(json!({"values": "direct"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "body: {direct}");
        assert_eq!(direct["values"]["values"], json!("direct"));

        let (status, wrapped) = send_json(
            app.clone(),
            "PUT",
            "/api/v1/verticals/demo/settings",
            Some(json!({"values": {"values": "wrapped"}})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "body: {wrapped}");
        assert_eq!(wrapped["values"]["values"], json!("wrapped"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_patches_merge_under_the_settings_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let app = pack_app(tmp.path(), &pack_manifest());
        let updates = [
            ("endpoint", json!("https://concurrent.test")),
            ("retries", json!(5)),
            ("enabled", json!(true)),
            ("mode", json!("fast")),
            ("values", json!("lock-safe")),
        ];
        let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(updates.len()));
        let mut tasks = Vec::new();
        for (key, value) in updates {
            let app = app.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            tasks.push(tokio::spawn(async move {
                barrier.wait().await;
                send_json(
                    app,
                    "PATCH",
                    "/api/v1/verticals/demo/settings",
                    Some(json!({ key: value })),
                )
                .await
            }));
        }
        for task in tasks {
            let (status, body) = task.await.expect("patch task");
            assert_eq!(status, StatusCode::OK, "body: {body}");
        }
        let (status, final_settings) =
            send_json(app.clone(), "GET", "/api/v1/verticals/demo/settings", None).await;
        assert_eq!(status, StatusCode::OK, "body: {final_settings}");
        assert_eq!(
            final_settings["values"]["endpoint"],
            json!("https://concurrent.test")
        );
        assert_eq!(final_settings["values"]["retries"], json!(5));
        assert_eq!(final_settings["values"]["enabled"], json!(true));
        assert_eq!(final_settings["values"]["mode"], json!("fast"));
        assert_eq!(final_settings["values"]["values"], json!("lock-safe"));
    }

    #[tokio::test]
    async fn pack_settings_response_size_is_bounded_before_persisting() {
        let tmp = tempfile::tempdir().unwrap();
        let footer = r##"
[[settings]]
key = "one"
label = "One"
kind = "string"
default = "safe"

[[settings]]
key = "two"
label = "Two"
kind = "string"
default = "safe"

[[settings]]
key = "three"
label = "Three"
kind = "string"
default = "safe"

[[settings]]
key = "four"
label = "Four"
kind = "string"
default = "safe"

[[settings]]
key = "five"
label = "Five"
kind = "string"
default = "safe"
"##;
        let manifest = format!("{PACK_MANIFEST_HEADER}{PACK_COMMANDS}{footer}");
        let app = pack_app(tmp.path(), &manifest);
        let large = "x".repeat(8192);
        let (status, rejected) = send_json(
            app.clone(),
            "PUT",
            "/api/v1/verticals/demo/settings",
            Some(json!({
                "one": large,
                "two": large,
                "three": large,
                "four": large,
                "five": large,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {rejected}");
        assert!(
            rejected["error"]
                .as_str()
                .unwrap_or_default()
                .contains("exceeds"),
            "body: {rejected}"
        );
        let persisted_path = tmp.path().join("plugins-settings.json");
        assert!(
            !persisted_path.exists(),
            "oversized settings must not be committed"
        );
        let (status, reloaded) =
            send_json(app, "GET", "/api/v1/verticals/demo/settings", None).await;
        assert_eq!(status, StatusCode::OK, "body: {reloaded}");
        for key in ["one", "two", "three", "four", "five"] {
            assert_eq!(reloaded["values"][key], json!("safe"));
        }
    }

    #[test]
    fn sanitize_status_error_bounds_utf8_bytes() {
        let multibyte = "é".repeat(115);
        let sanitized = sanitize_status_error(&multibyte);
        assert_eq!(sanitized.len(), MAX_STATUS_PILL_ERROR_BYTES);
        assert_eq!(sanitized.chars().count(), 80);
        assert_eq!(sanitized, "é".repeat(80));
        assert!(
            sanitized.is_char_boundary(sanitized.len()),
            "truncation must stay on a char boundary"
        );
        let ascii = sanitize_status_error(&"a".repeat(200));
        assert_eq!(ascii.len(), MAX_STATUS_PILL_ERROR_BYTES);
        let euro = sanitize_status_error(&format!("{}tail", "€".repeat(60)));
        assert!(euro.len() <= MAX_STATUS_PILL_ERROR_BYTES);
        assert_eq!(euro.chars().count(), 53);
    }

    #[tokio::test]
    async fn list_plugins_returns_pill_declarations_without_running_commands() {
        let tmp = tempfile::tempdir().unwrap();
        let (router, state, plugins_root) = pack_state(tmp.path(), &pack_manifest());
        let roots = ConfigRoots {
            mcp_file: tmp.path().join("mcp.json"),
            plugins_file: plugins_root.join("plugins-enabled.json"),
            providers_file: tmp.path().join("providers.toml"),
        };
        let Json(body) = list_plugins_response(&state, &roots, &plugins_root)
            .await
            .expect("plugin metadata must remain available");
        let pack = &body["vertical_packs"][0];
        assert_eq!(pack["id"], json!("demo"));
        assert_eq!(pack["settings"][0]["value"], json!("https://example.test"));
        let pills = pack["status_pills"].as_array().expect("status pills");
        assert_eq!(pills.len(), 3);
        assert_eq!(pills[0]["id"], json!("static"));
        assert_eq!(pills[0]["static_text"], json!("ready"));
        assert_eq!(pills[1]["id"], json!("health"));
        assert_eq!(pills[1]["source_command"], json!("status_json"));
        assert_eq!(pills[2]["id"], json!("broken"));
        for pill in pills {
            assert!(pill.get("text").is_none(), "listing evaluated pill: {body}");
            assert!(pill.get("ok").is_none(), "listing evaluated pill: {body}");
            assert!(
                pill.get("error").is_none(),
                "listing evaluated pill: {body}"
            );
        }

        let (status, listed) = send_json(router, "GET", "/api/v1/plugins", None).await;
        assert_eq!(status, StatusCode::OK, "body: {listed}");
        assert_eq!(listed["vertical_packs"][0]["id"], json!("demo"));
    }

    #[test]
    fn resolve_declared_command_prefers_exact_and_rejects_ambiguous_fallback() {
        let tmp = tempfile::tempdir().unwrap();
        let manifest = r##"
name = "case"
version = "0.1.0"
description = "Case-sensitive command fixture"
capabilities = ["commands.register", "process"]

[[commands]]
name = "run"
description = "Lower"
executable = "echo"
args = ["lower"]

[[commands]]
name = "RUN"
description = "Upper"
executable = "echo"
args = ["upper"]

[[commands]]
name = "solo"
description = "Solo"
executable = "echo"
args = ["solo"]
"##;
        let parsed = fcode_plugin::parse_manifest(manifest).expect("manifest");
        let plugin_dir = tmp.path().join("case");
        std::fs::create_dir_all(&plugin_dir).expect("mkdir plugin");
        let mut runtime = fcode_plugin::CordisRuntime::new();
        runtime.register(parsed, plugin_dir, "user", true);
        runtime.start_all().expect("start plugin");
        let resolve = |reference: &str| resolve_declared_command(&runtime, "case", reference);

        assert_eq!(resolve("RUN").expect("exact upper").args, vec!["upper"]);
        assert_eq!(resolve("run").expect("exact lower").args, vec!["lower"]);
        assert_eq!(
            resolve("/run").expect("exact slash lower").args,
            vec!["lower"]
        );
        assert_eq!(
            resolve("SOLO").expect("unambiguous fallback").args,
            vec!["solo"]
        );
        let ambiguous = resolve("Run").expect_err("ambiguous fallback");
        assert!(
            ambiguous.contains("ambiguous declared command"),
            "{ambiguous}"
        );
    }

    #[test]
    fn workspace_validation_rejects_config_and_data_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let config_root = tmp.path().join("config");
        let data_root = tmp.path().join("data");
        let workspace = tmp.path().join("workspace");
        let config_child = config_root.join("nested");
        let data_child = data_root.join("nested");
        for dir in [&config_child, &data_child, &workspace] {
            std::fs::create_dir_all(dir).expect("mkdir");
        }
        assert!(
            validate_command_workspace_against(config_child.clone(), &config_root, &data_root)
                .is_err()
        );
        assert!(
            validate_command_workspace_against(data_child.clone(), &config_root, &data_root)
                .is_err()
        );
        assert_eq!(
            validate_command_workspace_against(workspace.clone(), &config_root, &data_root).ok(),
            Some(dunce::canonicalize(workspace).expect("canonical workspace"))
        );
    }

    #[tokio::test]
    async fn reload_rejects_a_manifest_that_fails_file_validation() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugin_dir = user_root.join("prompter");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        let manifest = |version: &str| {
            format!(
                "name = \"prompter\"\nversion = \"{version}\"\ndescription = \"Prompt parity\"\ncapabilities = [\"vertical.mode\"]\n\n[vertical]\nid = \"prompter\"\ndisplay_name = \"Prompter\"\naccent_hex = \"#E5484D\"\nsystem_prompt_file = \"prompt.md\"\n\n[[modes]]\nid = \"focus\"\nslash_command = \"/prompter\"\nlabel = \"Prompter\"\n"
            )
        };
        std::fs::write(plugin_dir.join("fcode-plugin.toml"), manifest("1.0.0")).unwrap();
        std::fs::write(plugin_dir.join("prompt.md"), "You are Prompter.\n").unwrap();
        std::fs::write(&state_path, r#"{"enabled":["prompter"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        std::fs::write(plugin_dir.join("fcode-plugin.toml"), manifest("1.0.1")).unwrap();
        std::fs::remove_file(plugin_dir.join("prompt.md")).unwrap();
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/prompter/reload")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("invalid manifest")),
            "body: {body}"
        );
        let runtime = state.plugins.read().unwrap();
        let prompter = snapshot_plugin(&runtime, "prompter").expect("prompter registered");
        assert_eq!(
            prompter.version, "1.0.0",
            "the failed reload must not apply"
        );
        assert!(prompter.enabled);
    }

    #[tokio::test]
    async fn builtin_toggle_uses_plugins_json_and_never_leaks_into_user_state() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        std::fs::create_dir_all(&user_root).unwrap();
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugins_json = tmp.path().join("plugins.json");
        std::fs::write(&state_path, r#"{"enabled":["kept"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "custom-statusline-plugin")
                .expect("bundled plugin discovered")
                .enabled
        );
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        for (action, expected) in [("disable", false), ("enable", true), ("disable", false)] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(format!("/api/v1/plugins/custom-statusline-plugin/{action}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let (status, body) = json_response(response).await;
            assert_eq!(status, StatusCode::OK, "{action}: {body}");
            assert_eq!(
                snapshot_plugin(&state.plugins.read().unwrap(), "custom-statusline-plugin")
                    .expect("builtin registered")
                    .enabled,
                expected
            );
            assert_eq!(
                crate::extensions::load_plugin_state_from(&state_path),
                vec!["kept".to_string()],
                "built-in toggles must not touch the user enabled-state file"
            );
            let value: Value = serde_json::from_str(
                &std::fs::read_to_string(&plugins_json).expect("plugins.json"),
            )
            .expect("plugins.json json");
            assert_eq!(
                value["plugins"]["custom-statusline-plugin"],
                json!(expected)
            );
        }

        let fresh = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            !snapshot_plugin(&fresh, "custom-statusline-plugin")
                .expect("bundled plugin discovered")
                .enabled,
            "a disabled built-in stays off on the next start"
        );

        let shadow_dir = user_root.join("custom-statusline-plugin");
        std::fs::create_dir_all(&shadow_dir).unwrap();
        std::fs::write(
            shadow_dir.join("fcode-plugin.toml"),
            trust_manifest("custom-statusline-plugin", "1.0.0"),
        )
        .unwrap();
        let shadow = discover_and_load_runtime_in(&user_root, &state_path);
        let user_plugin = snapshot_plugin(&shadow, "custom-statusline-plugin")
            .expect("same-name user plugin discovered");
        assert_eq!(user_plugin.scope, "user");
        assert!(
            !user_plugin.enabled,
            "turning a built-in off must not enable a same-name user plugin later"
        );
    }

    #[tokio::test]
    async fn disable_of_legacy_builtin_stored_name_also_disables_the_builtin() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        std::fs::create_dir_all(&user_root).unwrap();
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugins_json = tmp.path().join("plugins.json");
        std::fs::write(&state_path, r#"{"enabled":["custom-statusline-plugin"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "custom-statusline-plugin")
                .expect("bundled plugin discovered")
                .enabled
        );
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root).with_state(Arc::clone(&state));

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/custom-statusline-plugin/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(body["ok"], json!(true));
        assert!(
            crate::extensions::load_plugin_state_from(&state_path).is_empty(),
            "the legacy stored name must be cleared"
        );
        assert!(
            !snapshot_plugin(&state.plugins.read().unwrap(), "custom-statusline-plugin")
                .expect("builtin registered")
                .enabled,
            "the built-in must still be disabled in the runtime"
        );
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&plugins_json).expect("plugins.json"))
                .expect("plugins.json json");
        assert_eq!(
            value["plugins"]["custom-statusline-plugin"],
            json!(false),
            "the built-in disable must be persisted in plugins.json"
        );
    }

    #[tokio::test]
    async fn disable_of_stale_user_entry_does_not_toggle_same_named_builtin() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let shadow_dir = user_root.join("custom-statusline-plugin");
        std::fs::create_dir_all(&shadow_dir).unwrap();
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugins_json = tmp.path().join("plugins.json");
        std::fs::write(&state_path, r#"{"enabled":["custom-statusline-plugin"]}"#).unwrap();
        std::fs::write(shadow_dir.join("fcode-plugin.toml"), "not = [valid").unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "custom-statusline-plugin")
                .expect("bundled fallback discovered")
                .enabled
        );
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root).with_state(Arc::clone(&state));

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/custom-statusline-plugin/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert!(
            crate::extensions::load_plugin_state_from(&state_path).is_empty(),
            "the stale user name must be cleared"
        );
        assert!(
            snapshot_plugin(&state.plugins.read().unwrap(), "custom-statusline-plugin")
                .expect("builtin registered")
                .enabled,
            "clearing a stale user entry must not disable the same-named built-in"
        );
        assert!(
            !plugins_json.exists(),
            "clearing a stale user entry must not write built-in state"
        );
    }

    #[tokio::test]
    async fn disable_of_stale_user_entry_in_repo_named_dir_does_not_toggle_builtin() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let shadow_dir = user_root.join("statusline-pack");
        std::fs::create_dir_all(&shadow_dir).unwrap();
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugins_json = tmp.path().join("plugins.json");
        std::fs::write(&state_path, r#"{"enabled":["custom-statusline-plugin"]}"#).unwrap();
        std::fs::write(
            shadow_dir.join("fcode-plugin.toml"),
            "name = \"custom-statusline-plugin\"\nversion = \"1.0.0\"\ndescription = \"Broken user plugin\"\ncapabilities = [\"unknown.capability\"]\n",
        )
        .unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "custom-statusline-plugin")
                .expect("bundled fallback discovered")
                .enabled
        );
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root).with_state(Arc::clone(&state));

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/custom-statusline-plugin/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert!(
            crate::extensions::load_plugin_state_from(&state_path).is_empty(),
            "the stale user name must be cleared"
        );
        assert!(
            snapshot_plugin(&state.plugins.read().unwrap(), "custom-statusline-plugin")
                .expect("builtin registered")
                .enabled,
            "clearing a stale user entry must not disable the same-named built-in"
        );
        assert!(
            !plugins_json.exists(),
            "clearing a stale user entry must not write built-in state"
        );
    }

    #[tokio::test]
    async fn disable_clears_a_stored_name_whose_manifest_broke_before_startup() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugin_dir = user_root.join("broken");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("fcode-plugin.toml"),
            trust_manifest("broken", "1.0.0"),
        )
        .unwrap();
        std::fs::write(&state_path, r#"{"enabled":["broken"]}"#).unwrap();
        std::fs::write(plugin_dir.join("fcode-plugin.toml"), "not = [valid").unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        assert!(
            snapshot_plugin(&runtime, "broken").is_none(),
            "the broken manifest is not registered in the runtime"
        );
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root).with_state(state);

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/broken/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "body: {body}");
        assert_eq!(body["ok"], json!(true));
        assert!(crate::extensions::load_plugin_state_from(&state_path).is_empty());

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/missing/disable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "body: {body}");
    }

    #[tokio::test]
    async fn enable_asks_for_a_reload_when_the_manifest_content_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugin_dir = user_root.join("alpha");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("fcode-plugin.toml"),
            trust_manifest("alpha", "1.0.0"),
        )
        .unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        std::fs::write(
            plugin_dir.join("fcode-plugin.toml"),
            trust_manifest("alpha", "1.0.1"),
        )
        .unwrap();
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("reload")),
            "body: {body}"
        );
        assert!(crate::extensions::load_plugin_state_from(&state_path).is_empty());
        assert_eq!(
            snapshot_plugin(&state.plugins.read().unwrap(), "alpha")
                .expect("alpha registered")
                .version,
            "1.0.0"
        );

        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/reload")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "reload: {body}");

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::OK, "enable after reload: {body}");
        let alpha =
            snapshot_plugin(&state.plugins.read().unwrap(), "alpha").expect("alpha registered");
        assert!(alpha.enabled);
        assert_eq!(alpha.version, "1.0.1");
        assert_eq!(
            crate::extensions::load_plugin_state_from(&state_path),
            vec!["alpha".to_string()]
        );
    }

    #[tokio::test]
    async fn enable_refuses_a_manifest_whose_name_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        let plugin_dir = user_root.join("alpha");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("fcode-plugin.toml"),
            trust_manifest("alpha", "1.0.0"),
        )
        .unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        std::fs::write(
            plugin_dir.join("fcode-plugin.toml"),
            trust_manifest("renamed", "1.0.0"),
        )
        .unwrap();
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/enable")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("declares name `renamed`")),
            "body: {body}"
        );
        assert!(crate::extensions::load_plugin_state_from(&state_path).is_empty());
        assert!(
            !snapshot_plugin(&state.plugins.read().unwrap(), "alpha")
                .expect("alpha registered")
                .enabled
        );

        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/alpha/reload")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("declares name `renamed`")),
            "body: {body}"
        );
    }

    #[tokio::test]
    async fn reload_rejects_a_dependency_cycle_before_changing_runtime_state() {
        let tmp = tempfile::tempdir().unwrap();
        let user_root = tmp.path().join("plugins");
        let state_path = tmp.path().join("plugins-enabled.json");
        let cycle_manifest = |name: &str, inject: &str, provide: &str| {
            format!(
                "name = \"{name}\"\nversion = \"1.0.0\"\ndescription = \"Cycle\"\ninject = [\"{inject}\"]\nprovide = [\"{provide}\"]\n"
            )
        };
        let alpha_dir = user_root.join("alpha");
        let beta_dir = user_root.join("beta");
        std::fs::create_dir_all(&alpha_dir).unwrap();
        std::fs::create_dir_all(&beta_dir).unwrap();
        std::fs::write(
            alpha_dir.join("fcode-plugin.toml"),
            cycle_manifest("alpha", "svc_b", "svc_a"),
        )
        .unwrap();
        std::fs::write(
            beta_dir.join("fcode-plugin.toml"),
            "name = \"beta\"\nversion = \"1.0.0\"\ndescription = \"Cycle\"\nprovide = [\"svc_b\"]\n",
        )
        .unwrap();
        std::fs::write(&state_path, r#"{"enabled":["alpha","beta"]}"#).unwrap();

        let engine = test_state(tmp.path());
        let runtime = discover_and_load_runtime_in(&user_root, &state_path);
        let baseline_ready_count = {
            let snapshot = runtime.snapshot();
            let ready_user_plugins = snapshot
                .plugins
                .iter()
                .filter(|plugin| plugin.scope == "user")
                .collect::<Vec<_>>();
            assert_eq!(ready_user_plugins.len(), 2, "{:?}", snapshot.plugins);
            assert!(
                ready_user_plugins
                    .iter()
                    .all(|plugin| plugin.lifecycle == fcode_plugin::PluginLifecycleState::Ready),
                "{:?}",
                snapshot.plugins
            );
            assert!(runtime.service_registry().has("svc_a"));
            assert!(runtime.service_registry().has("svc_b"));
            snapshot.ready_count
        };
        let state = Arc::new(
            DaemonState::new(engine.engine.as_ref().clone())
                .with_plugins(Arc::new(std::sync::RwLock::new(runtime))),
        );
        let app = router_with_root(user_root.clone()).with_state(Arc::clone(&state));

        std::fs::write(
            beta_dir.join("fcode-plugin.toml"),
            cycle_manifest("beta", "svc_a", "svc_b"),
        )
        .unwrap();
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/plugins/beta/reload")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let (status, body) = json_response(response).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "body: {body}");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("cyclic")),
            "body: {body}"
        );
        let runtime = state.plugins.read().unwrap();
        let beta = snapshot_plugin(&runtime, "beta").expect("beta registered");
        assert_eq!(beta.lifecycle, fcode_plugin::PluginLifecycleState::Ready);
        assert!(runtime.service_registry().has("svc_a"));
        assert!(
            runtime.service_registry().has("svc_b"),
            "a rejected reload must not withdraw services before cycle validation"
        );
        assert_eq!(runtime.snapshot().ready_count, baseline_ready_count);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn plugin_timeout_stops_grandchild_that_keeps_stdout_open() {
        let tmp = tempfile::tempdir().unwrap();
        let pid_path = tmp.path().join("grandchild.pid");
        let heartbeat_path = tmp.path().join("heartbeat");
        let script = r#"(i=0; while [ "$i" -lt 80 ]; do printf 'tick\n' >> "$2"; i=$((i + 1)); sleep 0.05; done) &
printf '%s\n' "$!" > "$1"
exit 0"#;
        let command = fcode_plugin::PluginCommand {
            name: "grandchild-timeout".to_string(),
            description: String::new(),
            executable: "sh".to_string(),
            args: vec!["-c".to_string(), script.to_string(), "sh".to_string()],
        };
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            run_plugin_command_bounded(
                command,
                tmp.path().to_path_buf(),
                vec![
                    pid_path.to_string_lossy().into_owned(),
                    heartbeat_path.to_string_lossy().into_owned(),
                ],
                64 * 1024,
                Duration::from_secs(1),
            ),
        )
        .await
        .expect("plugin command must return within the outer bound");
        assert_eq!(
            result.expect_err("plugin command should time out"),
            "plugin command timed out after 1s"
        );

        let pid_text = std::fs::read_to_string(&pid_path).expect("grandchild pid file");
        let grandchild_pid: u32 = pid_text.trim().parse().expect("grandchild pid");
        assert!(grandchild_pid > 1);
        let first_len = std::fs::metadata(&heartbeat_path)
            .expect("heartbeat file")
            .len();
        assert!(first_len > 0, "grandchild never started");
        tokio::time::sleep(Duration::from_millis(150)).await;
        let settled_len = std::fs::metadata(&heartbeat_path)
            .expect("heartbeat file")
            .len();
        tokio::time::sleep(Duration::from_millis(300)).await;
        let after_len = std::fs::metadata(&heartbeat_path)
            .expect("heartbeat file")
            .len();
        assert_eq!(
            settled_len, after_len,
            "grandchild pid {grandchild_pid} is still running after timeout"
        );
    }
}
