// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Secret-safe 1-click AI config importer.
//!
//! Discovers Claude Code, Codex CLI, and OpenCode configs under an explicit
//! home root, masks secrets before returning any preview/diff payload, and
//! applies selected imports atomically into fcode's config directory.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use fcode_provider::config_store::{
    StoredProviderConfig, load_providers_from, load_settings_from, save_providers_to,
    save_settings_to,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::state::DaemonState;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ImportSourceInfo {
    pub source: String,
    pub found: bool,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ImportScanResult {
    pub sources: Vec<ImportSourceInfo>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct ImportPreviewResult {
    pub sources: Vec<String>,
    pub providers: Vec<Value>,
    pub mcp_servers: Vec<Value>,
    pub default_model: Option<String>,
    pub diff: String,
    pub warnings: Vec<String>,
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct ImportApplyResult {
    pub providers_added: usize,
    pub providers_updated: usize,
    pub mcp_servers_added: usize,
    pub default_model_set: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct ImportRequest {
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Default)]
struct SecretVault {
    next: usize,
    by_secret: BTreeMap<String, String>,
}

impl SecretVault {
    fn mask(&mut self, secret: &str) -> String {
        if secret.starts_with("${IMPORT_SECRET_") && secret.ends_with('}') {
            return secret.to_string();
        }
        if let Some(existing) = self.by_secret.get(secret) {
            return existing.clone();
        }
        self.next += 1;
        let placeholder = format!("${{IMPORT_SECRET_{}}}", self.next);
        self.by_secret
            .insert(secret.to_string(), placeholder.clone());
        placeholder
    }

    fn reveal<'a>(&'a self, value: &'a str) -> &'a str {
        // Reverse lookup is small (test/import scale). Used only when applying.
        for (secret, placeholder) in &self.by_secret {
            if placeholder == value {
                return secret;
            }
        }
        value
    }

    fn is_empty(&self) -> bool {
        self.by_secret.is_empty()
    }
}

#[derive(Clone, Copy)]
enum SourceKind {
    Claude,
    Codex,
    OpenCode,
}

impl SourceKind {
    fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        match id {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "opencode" => Some(Self::OpenCode),
            _ => None,
        }
    }

    fn all() -> [Self; 3] {
        [Self::Claude, Self::Codex, Self::OpenCode]
    }
}

fn source_specs(kind: SourceKind) -> &'static [&'static str] {
    match kind {
        SourceKind::Claude => &[".claude/settings.json", ".claude.json", ".claude/CLAUDE.md"],
        SourceKind::Codex => &[".codex/config.toml", ".codex/auth.json", ".codex/AGENTS.md"],
        SourceKind::OpenCode => &[
            ".config/opencode/opencode.json",
            ".config/opencode/config.json",
            ".config/opencode/auth.json",
        ],
    }
}

pub fn scan_sources(home_dir: &Path) -> Vec<ImportSourceInfo> {
    let mut out = Vec::new();
    for kind in SourceKind::all() {
        let mut paths = Vec::new();
        for rel in source_specs(kind) {
            let path = home_dir.join(rel);
            if path.exists() {
                paths.push(rel.to_string());
            }
        }
        out.push(ImportSourceInfo {
            source: kind.id().to_string(),
            found: !paths.is_empty(),
            paths,
        });
    }
    out
}

fn selected_kinds(sources: &[String]) -> Vec<SourceKind> {
    if sources.is_empty() {
        return SourceKind::all().to_vec();
    }
    let mut out = Vec::new();
    for source in sources {
        if let Some(kind) = SourceKind::from_id(source)
            && !out
                .iter()
                .any(|existing: &SourceKind| existing.id() == kind.id())
        {
            out.push(kind);
        }
    }
    out
}

fn is_secret_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "apikey",
        "api_key",
        "token",
        "secret",
        "password",
        "authorization",
        "bearer",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
        || (lower.contains("key") && (lower.contains("api") || lower.contains("secret")))
}

fn is_secret_env_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("KEY")
        || upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn mask_inline_secrets_in_string(input: &str, vault: &mut SecretVault) -> String {
    let mut current = input.to_string();
    // Redact prefixed provider/SaaS tokens even inside MCP args/command strings.
    for prefix in [
        "sk-",
        "phc_",
        "ghp_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "AIza",
    ] {
        let mut out = String::with_capacity(current.len());
        let mut idx = 0usize;
        let bytes = current.as_bytes();
        while let Some(pos) = current[idx..].find(prefix) {
            let start = idx + pos;
            let boundary_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            if !boundary_ok {
                let end = start + prefix.len();
                out.push_str(&current[idx..end]);
                idx = end;
                continue;
            }
            let mut end = start + prefix.len();
            while end < bytes.len() && is_token_char(bytes[end]) {
                end += 1;
            }
            if end.saturating_sub(start) >= prefix.len() + 6 {
                out.push_str(&current[idx..start]);
                let masked = vault.mask(&current[start..end]);
                out.push_str(&masked);
            } else {
                out.push_str(&current[idx..end]);
            }
            idx = end;
        }
        out.push_str(&current[idx..]);
        current = out;
    }

    // Mask URL userinfo credentials like https://user:secret@host.
    if let Some(scheme_pos) = current.find("://") {
        let after_scheme = scheme_pos + 3;
        if let Some(at_rel) = current[after_scheme..].find('@') {
            let at_pos = after_scheme + at_rel;
            let cred = &current[after_scheme..at_pos];
            if !cred.is_empty() && !cred.contains(['/', ' ']) {
                let masked = vault.mask(cred);
                current = format!(
                    "{}{}{}",
                    &current[..after_scheme],
                    masked,
                    &current[at_pos..]
                );
            }
        }
    }
    current
}

fn mask_json_value(value: &Value, key_hint: Option<&str>, vault: &mut SecretVault) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().cloned().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                if let Some(child) = map.get(&key) {
                    let masked = if key.eq_ignore_ascii_case("env") {
                        mask_env_object(child, vault)
                    } else if is_secret_key(&key) {
                        mask_secretish(child, vault)
                    } else {
                        mask_json_value(child, Some(&key), vault)
                    };
                    out.insert(key, masked);
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| mask_json_value(item, key_hint, vault))
                .collect(),
        ),
        Value::String(s) => {
            if key_hint.is_some_and(is_secret_key) {
                Value::String(vault.mask(s))
            } else {
                Value::String(mask_inline_secrets_in_string(s, vault))
            }
        }
        other => other.clone(),
    }
}

fn mask_env_object(value: &Value, vault: &mut SecretVault) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().cloned().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                if let Some(child) = map.get(&key) {
                    let masked = if is_secret_env_name(&key) {
                        mask_secretish(child, vault)
                    } else {
                        mask_json_value(child, Some(&key), vault)
                    };
                    out.insert(key, masked);
                }
            }
            Value::Object(out)
        }
        _ => mask_json_value(value, Some("env"), vault),
    }
}

fn mask_secretish(value: &Value, vault: &mut SecretVault) -> Value {
    match value {
        Value::String(s) => Value::String(vault.mask(s)),
        Value::Object(_) | Value::Array(_) => mask_json_value(value, None, vault),
        other => other.clone(),
    }
}

fn toml_to_json(value: &toml::Value) -> Value {
    match value {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(i) => json!(*i),
        toml::Value::Float(f) => json!(*f),
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(dt) => Value::String(dt.to_string()),
        toml::Value::Array(items) => Value::Array(items.iter().map(toml_to_json).collect()),
        toml::Value::Table(table) => {
            let mut keys: Vec<_> = table.keys().cloned().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                if let Some(child) = table.get(&key) {
                    out.insert(key, toml_to_json(child));
                }
            }
            Value::Object(out)
        }
    }
}

fn read_json_file(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str::<Value>(&text).ok()
}

fn read_toml_file(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    let value = toml::from_str::<toml::Value>(&text).ok()?;
    Some(toml_to_json(&value))
}

fn normalize_selected_model(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_string())
}

fn collect_model_hint(value: &Value) -> Option<String> {
    match value {
        Value::Object(map) => {
            for key in ["default_model", "model", "defaultModel", "model_id"] {
                if let Some(Value::String(s)) = map.get(key)
                    && let Some(model) = normalize_selected_model(s)
                {
                    return Some(model);
                }
            }
            // Common nested shapes: {model: {default: "..."}}
            for key in ["model", "defaults"] {
                if let Some(child) = map.get(key)
                    && let Some(found) = collect_model_hint(child)
                {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn quote_mcp_arg(arg: &str) -> String {
    if arg.is_empty() {
        return "\"\"".to_string();
    }
    if arg
        .chars()
        .any(|ch| ch.is_whitespace() || matches!(ch, '"' | '\'' | '\\'))
    {
        format!("\"{}\"", arg.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}

fn mcp_command_string(masked: &Value) -> String {
    match masked.get("command") {
        Some(Value::String(command)) => command.trim().to_string(),
        Some(Value::Array(args)) => args
            .iter()
            .filter_map(Value::as_str)
            .map(quote_mcp_arg)
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

fn mcp_server_preview(name: String, source: &str, masked: &Value) -> Value {
    let command = mcp_command_string(masked);
    let enabled = masked
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let mut server = json!({
        "name": name,
        "source": source,
        "command": command,
        "config": masked,
        "enabled": enabled,
    });
    if command.is_empty()
        && let Some(url) = masked
            .get("url")
            .and_then(Value::as_str)
            .filter(|url| !url.trim().is_empty())
    {
        let transport = match masked
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("sse") => "sse",
            _ => "streamable_http",
        };
        server["transport"] = json!(transport);
        server["url"] = json!(url);
    }
    server
}

fn extract_mcp_servers(value: &Value, source: &str, vault: &mut SecretVault) -> Vec<Value> {
    let mut out = Vec::new();
    let Some(map) = value.as_object() else {
        return out;
    };
    let Some(mcp) = map.get("mcpServers").or_else(|| map.get("mcp")) else {
        return out;
    };
    match mcp {
        Value::Object(servers) => {
            let mut names: Vec<_> = servers.keys().cloned().collect();
            names.sort();
            for name in names {
                let Some(entry) = servers.get(&name) else {
                    continue;
                };
                let masked = mask_json_value(entry, None, vault);
                out.push(mcp_server_preview(name, source, &masked));
            }
        }
        Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                let masked = mask_json_value(item, None, vault);
                let name = masked
                    .get("name")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| format!("{source}-mcp-{idx}"));
                out.push(mcp_server_preview(name, source, &masked));
            }
        }
        _ => {}
    }
    out
}

fn string_field(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToOwned::to_owned)
}

fn imported_models(value: Option<&Value>) -> Vec<String> {
    let Some(value) = value else {
        return Vec::new();
    };
    let mut out = Vec::new();
    match value {
        Value::Array(items) => {
            for item in items {
                if let Some(text) = item.as_str().map(str::trim).filter(|text| !text.is_empty()) {
                    out.push(text.to_string());
                    continue;
                }
                if let Some(entry) = item.as_object() {
                    for key in ["modelID", "id", "model", "name"] {
                        if let Some(text) = string_field(entry.get(key)) {
                            out.push(text);
                            break;
                        }
                    }
                }
            }
        }
        Value::Object(models) => {
            let mut keys: Vec<&String> = models.keys().collect();
            keys.sort();
            for key in keys {
                if let Some(entry) = models.get(key).and_then(Value::as_object)
                    && let Some(model_id) = string_field(entry.get("modelID"))
                {
                    out.push(model_id);
                } else if !key.trim().is_empty() {
                    out.push(key.trim().to_string());
                }
            }
        }
        _ => {}
    }
    out.sort();
    out.dedup();
    out
}

fn infer_wire(
    package: Option<&str>,
    raw: Option<&Value>,
    settings: Option<&serde_json::Map<String, Value>>,
) -> Option<String> {
    if let Some(wire) = string_field(raw.and_then(|value| value.get("wire")))
        .or_else(|| string_field(settings.and_then(|map| map.get("wire"))))
    {
        return Some(wire);
    }
    let package = package?.to_ascii_lowercase();
    if package.contains("anthropic") {
        Some("anthropic_messages".to_string())
    } else if package.contains("google") || package.contains("gemini") {
        Some("gemini_native".to_string())
    } else if package.contains("openai") || package.contains("compatible") {
        Some("openai_chat".to_string())
    } else {
        None
    }
}

fn provider_entry_from_masked(
    name: &str,
    masked: &Value,
    vault: &mut SecretVault,
) -> Option<(StoredProviderConfig, Value)> {
    let obj = masked.as_object()?;
    let settings = obj.get("settings").and_then(Value::as_object);
    let fields = ["base_url", "baseURL", "baseUrl", "url"];
    let base_url = fields
        .iter()
        .find_map(|key| string_field(obj.get(*key)))
        .or_else(|| {
            settings.and_then(|map| fields.iter().find_map(|key| string_field(map.get(*key))))
        })
        .unwrap_or_default();
    if base_url.is_empty() {
        return None;
    }
    let api_key_env = string_field(obj.get("api_key_env"))
        .or_else(|| string_field(obj.get("apiKeyEnv")))
        .or_else(|| {
            obj.get("env")
                .and_then(Value::as_array)
                .and_then(|items| items.first())
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| {
                    !name.is_empty()
                        && name.bytes().all(|byte| {
                            byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_'
                        })
                })
                .map(ToOwned::to_owned)
        });
    let api_key = string_field(obj.get("api_key"))
        .or_else(|| string_field(obj.get("apiKey")))
        .or_else(|| string_field(settings.and_then(|map| map.get("apiKey"))))
        .or_else(|| string_field(settings.and_then(|map| map.get("api_key"))));
    let wire = infer_wire(
        string_field(obj.get("package"))
            .or_else(|| string_field(obj.get("npm")))
            .as_deref(),
        Some(masked),
        settings,
    );
    let mut chat_models = imported_models(obj.get("chat_models").or_else(|| obj.get("models")));
    if chat_models.is_empty() {
        chat_models = imported_models(settings.and_then(|map| map.get("models")));
    }

    let mut cfg = StoredProviderConfig {
        base_url: base_url.clone(),
        api_key_env: api_key_env.clone(),
        wire,
        chat_models,
        image_models: Vec::new(),
        rotation: None,
        cooldown_base_secs: None,
        keys: Vec::new(),
        enabled_models: Vec::new(),
        disabled_models: Vec::new(),
        default_model: obj
            .get("default_model")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
    };

    if let Some(secret_or_placeholder) = api_key {
        // Keep placeholder in preview; reveal only happens during apply.
        cfg.keys.push(fcode_provider::config_store::StoredKeyEntry {
            id: format!("{name}-imported-1"),
            name: "Imported key".to_string(),
            api_key: Some(vault.reveal(&secret_or_placeholder).to_string()),
            api_key_env: None,
            enabled: true,
            priority: 1,
            weight: 1,
        });
    }

    let mut preview = json!({
        "name": name,
        "base_url": base_url,
        "api_key_env": api_key_env,
        "wire": cfg.wire,
        "chat_models": cfg.chat_models,
    });
    let masked_key = obj
        .get("api_key")
        .or_else(|| obj.get("apiKey"))
        .or_else(|| settings.and_then(|map| map.get("apiKey")))
        .or_else(|| settings.and_then(|map| map.get("api_key")))
        .cloned();
    if let Some(masked_key) = masked_key {
        // show masked placeholder, never raw
        if let Some(map) = preview.as_object_mut() {
            map.insert("api_key".to_string(), masked_key);
        }
    }
    Some((cfg, preview))
}

fn extract_providers(
    value: &Value,
    source: &str,
    vault: &mut SecretVault,
) -> Vec<(String, StoredProviderConfig, Value)> {
    let mut out = Vec::new();
    let Some(map) = value.as_object() else {
        return out;
    };
    let Some(providers) = map.get("providers").or_else(|| map.get("provider")) else {
        return out;
    };
    let Some(pmap) = providers.as_object() else {
        return out;
    };
    let mut names: Vec<_> = pmap.keys().cloned().collect();
    names.sort();
    for name in names {
        let Some(raw) = pmap.get(&name) else {
            continue;
        };
        let masked = mask_json_value(raw, None, vault);
        if let Some((cfg, mut preview)) = provider_entry_from_masked(&name, &masked, vault) {
            if let Some(obj) = preview.as_object_mut() {
                obj.insert("source".to_string(), Value::String(source.to_string()));
            }
            out.push((name, cfg, preview));
        }
    }
    out
}

fn diff_line_for_provider(name: &str, preview: &Value) -> String {
    let base = preview
        .get("base_url")
        .and_then(Value::as_str)
        .unwrap_or("");
    let key_env = preview.get("api_key_env").and_then(Value::as_str);
    let key = preview.get("api_key").and_then(Value::as_str);
    let auth = if let Some(env) = key_env {
        format!("api_key_env={env}")
    } else if let Some(masked) = key {
        format!("api_key={masked}")
    } else {
        "no_key".to_string()
    };
    format!("+ [providers.{name}] base_url={base} {auth}")
}

fn load_mcp_file(path: &Path) -> Vec<Value> {
    if !path.exists() {
        return Vec::new();
    }
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    value
        .get("servers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn save_mcp_file(path: &Path, servers: &[Value]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text =
        serde_json::to_string_pretty(&json!({"servers": servers})).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    fs::rename(tmp, path).map_err(|e| e.to_string())
}

fn merge_mcp_servers(existing: &mut Vec<Value>, incoming: &[Value]) -> usize {
    let mut added = 0;
    for server in incoming {
        let Some(name) = server.get("name").and_then(Value::as_str) else {
            continue;
        };
        if existing
            .iter()
            .any(|entry| entry.get("name").and_then(Value::as_str) == Some(name))
        {
            continue;
        }
        existing.push(server.clone());
        added += 1;
    }
    added
}

fn push_unique(values: &mut Vec<String>, value: String) {
    if !values.iter().any(|existing| existing == &value) {
        values.push(value);
    }
}

fn scan_source_files(home_dir: &Path, kind: SourceKind) -> Vec<PathBuf> {
    source_specs(kind)
        .iter()
        .map(|rel| home_dir.join(rel))
        .filter(|path| path.exists())
        .collect()
}

pub fn build_import_preview(
    home_dir: &Path,
    fcode_config_dir: &Path,
    sources: &[String],
) -> Result<ImportPreviewResult, String> {
    let (preview, _, _) = collect_import_plan(home_dir, fcode_config_dir, sources)?;
    Ok(preview)
}

fn resolve_masked_json(value: &Value, vault: &SecretVault) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), resolve_masked_json(v, vault)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| resolve_masked_json(v, vault))
                .collect(),
        ),
        Value::String(s) => Value::String(vault.reveal(s).to_string()),
        other => other.clone(),
    }
}

fn providers_path_with_override(fcode_config_dir: &Path, override_path: Option<&str>) -> PathBuf {
    override_path
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| fcode_config_dir.join("providers.toml"))
}

fn providers_path_for(fcode_config_dir: &Path) -> PathBuf {
    let override_path = std::env::var(crate::provider_backend::PROVIDERS_FILE_ENV).ok();
    providers_path_with_override(fcode_config_dir, override_path.as_deref())
}

type ImportPlanTuple = (
    ImportPreviewResult,
    Vec<(String, StoredProviderConfig)>,
    Vec<Value>,
);

fn collect_import_plan(
    home_dir: &Path,
    fcode_config_dir: &Path,
    sources: &[String],
) -> Result<ImportPlanTuple, String> {
    let mut vault = SecretVault::default();
    let mut preview = ImportPreviewResult::default();
    let mut seen_provider_names: BTreeMap<String, String> = BTreeMap::new();
    let mut provider_configs: Vec<(String, StoredProviderConfig)> = Vec::new();
    let mut resolved_mcp_servers: Vec<Value> = Vec::new();
    let selected = selected_kinds(sources);
    if selected.is_empty() {
        return Err("no supported sources selected".to_string());
    }
    preview.sources = selected.iter().map(|k| k.id().to_string()).collect();

    let existing_providers = load_providers_from(&providers_path_for(fcode_config_dir))
        .unwrap_or_default()
        .providers;

    for kind in selected {
        let files = scan_source_files(home_dir, kind);
        if files.is_empty() {
            push_unique(
                &mut preview.warnings,
                format!("{}: no config files found", kind.id()),
            );
            continue;
        }
        for path in files {
            let Some(value) = (match path.extension().and_then(|e| e.to_str()) {
                Some("toml") => read_toml_file(&path),
                Some("json") => read_json_file(&path),
                _ => None,
            }) else {
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| ext == "json" || ext == "toml")
                {
                    push_unique(
                        &mut preview.warnings,
                        format!("{}: skipped unreadable {}", kind.id(), path.display()),
                    );
                }
                continue;
            };

            let masked = mask_json_value(&value, None, &mut vault);

            for (name, cfg, provider_preview) in extract_providers(&masked, kind.id(), &mut vault) {
                if let Err(error) =
                    crate::provider_backend::validate_provider_doc_entry_shape(&name, &cfg)
                {
                    push_unique(
                        &mut preview.warnings,
                        format!("provider `{name}` skipped: {error}"),
                    );
                    continue;
                }
                if let Some(prev_source) = seen_provider_names.get(&name) {
                    push_unique(
                        &mut preview.conflicts,
                        format!(
                            "provider `{name}` appears in both {prev_source} and {}",
                            kind.id()
                        ),
                    );
                    continue;
                }
                seen_provider_names.insert(name.clone(), kind.id().to_string());
                if existing_providers.contains_key(&name) {
                    push_unique(
                        &mut preview.conflicts,
                        format!(
                            "provider `{name}` already exists in fcode config; import will skip it"
                        ),
                    );
                    continue;
                }
                preview
                    .diff
                    .push_str(&diff_line_for_provider(&name, &provider_preview));
                preview.diff.push('\n');
                preview.providers.push(provider_preview);
                provider_configs.push((name, cfg));
            }

            let mcp_servers = extract_mcp_servers(&masked, kind.id(), &mut vault);
            for server in mcp_servers {
                let name = server
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if name.is_empty() {
                    continue;
                }
                if preview
                    .mcp_servers
                    .iter()
                    .any(|s| s.get("name").and_then(Value::as_str) == Some(name.as_str()))
                {
                    push_unique(
                        &mut preview.conflicts,
                        format!(
                            "mcp server `{name}` duplicated in selected sources; keeping first"
                        ),
                    );
                    continue;
                }
                preview.mcp_servers.push(server.clone());
                resolved_mcp_servers.push(resolve_masked_json(&server, &vault));
                preview
                    .diff
                    .push_str(&format!("+ [mcp.{name}] source={}\n", kind.id()));
            }

            if preview.default_model.is_none() {
                preview.default_model = collect_model_hint(&masked);
            }
        }
    }

    if !vault.is_empty() {
        let rendered = serde_json::to_string(&preview).unwrap_or_default();
        for secret in vault.by_secret.keys() {
            if !secret.is_empty() && rendered.contains(secret) {
                return Err("internal error: secret masking failed".to_string());
            }
        }
    }

    if preview.diff.is_empty() {
        preview.diff = "# no changes\n".to_string();
    }

    Ok((preview, provider_configs, resolved_mcp_servers))
}

pub fn apply_import(
    home_dir: &Path,
    fcode_config_dir: &Path,
    fcode_data_dir: &Path,
    sources: &[String],
) -> Result<ImportApplyResult, String> {
    let (preview, provider_configs, mcp_servers) =
        collect_import_plan(home_dir, fcode_config_dir, sources)?;
    let mut result = ImportApplyResult {
        warnings: preview.warnings.clone(),
        ..ImportApplyResult::default()
    };

    fs::create_dir_all(fcode_config_dir).map_err(|e| e.to_string())?;

    let providers_path = providers_path_for(fcode_config_dir);
    let mut providers_doc = load_providers_from(&providers_path).unwrap_or_default();
    for (name, cfg) in provider_configs {
        if providers_doc.providers.contains_key(&name) {
            // Non-destructive merge: never overwrite an existing provider.
            push_unique(
                &mut result.warnings,
                format!("provider `{name}` already exists; skipped"),
            );
            continue;
        }
        providers_doc.providers.insert(name, cfg);
        result.providers_added += 1;
    }
    if result.providers_added > 0 || providers_path.exists() {
        // Persist atomically with 0600 permissions (handled by config_store).
        save_providers_to(&providers_path, &providers_doc).map_err(|e| e.to_string())?;
    }

    let settings_path_file = fcode_config_dir.join("settings.toml");
    let mut settings = load_settings_from(&settings_path_file).unwrap_or_default();
    if settings.default_model.is_none()
        && let Some(model) = preview.default_model.clone()
    {
        settings.default_model = Some(model);
        save_settings_to(&settings_path_file, &settings).map_err(|e| e.to_string())?;
        result.default_model_set = true;
    }

    let mcp_path = fcode_data_dir.join("mcp.json");
    let mut existing_mcp = load_mcp_file(&mcp_path);
    let added = merge_mcp_servers(&mut existing_mcp, &mcp_servers);
    if added > 0 {
        save_mcp_file(&mcp_path, &existing_mcp)?;
        result.mcp_servers_added = added;
    }

    // Safety: never create a workspace-local .fcode/ directory.
    let _ = home_dir;

    Ok(result)
}

fn home_dir() -> Option<PathBuf> {
    for key in ["HOME", "USERPROFILE"] {
        if let Ok(value) = std::env::var(key)
            && !value.is_empty()
        {
            return Some(PathBuf::from(value));
        }
    }
    None
}

async fn scan_handler() -> Result<Json<ImportScanResult>, (StatusCode, String)> {
    let home = home_dir().ok_or_else(|| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "cannot resolve home directory".to_string(),
        )
    })?;
    Ok(Json(ImportScanResult {
        sources: scan_sources(&home),
    }))
}

async fn preview_handler(
    Json(body): Json<ImportRequest>,
) -> Result<Json<ImportPreviewResult>, (StatusCode, String)> {
    let home = home_dir().ok_or_else(|| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "cannot resolve home directory".to_string(),
        )
    })?;
    let config_dir = fcode_provider::config_store::config_dir();
    build_import_preview(&home, &config_dir, &body.sources)
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))
}

async fn apply_handler(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<ImportRequest>,
) -> Result<Json<ImportApplyResult>, (StatusCode, String)> {
    if !body.confirm {
        return Err((
            StatusCode::BAD_REQUEST,
            "confirm must be true to apply import".to_string(),
        ));
    }
    let home = home_dir().ok_or_else(|| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "cannot resolve home directory".to_string(),
        )
    })?;
    let config_dir = fcode_provider::config_store::config_dir();
    let data_dir = crate::schedule::data_dir();
    let applied = apply_import(&home, &config_dir, &data_dir, &body.sources)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    // Imported providers must become live immediately, otherwise they show up
    // in the provider list but stay offline and absent from the model picker
    // until the daemon restarts.
    if applied.providers_added > 0 || applied.providers_updated > 0 {
        if let Some(backend) = &state.provider
            && let Err(error) = backend.reload_from_disk()
        {
            tracing::warn!(%error, "provider reload after import failed");
        }
        if crate::posthog::is_egress_allowed_from_env(
            &fcode_provider::config_store::load_settings().unwrap_or_default(),
        ) {
            for _ in 0..applied.providers_added {
                tokio::spawn(crate::posthog::capture_event(
                    "provider_connected",
                    "daemon",
                    json!({ "app_mode": "daemon" }),
                ));
            }
        }
    }
    Ok(Json(applied))
}

pub fn router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/api/v1/import/scan", get(scan_handler))
        .route("/api/v1/import/preview", post(preview_handler))
        .route("/api/v1/import/apply", post(apply_handler))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("fcode-importer-{label}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, contents).expect("write file");
    }

    #[test]
    fn opencode_nested_provider_shape_imports_models_and_inline_key() {
        let home = temp_dir("home-opencode-shape");
        let config_dir = temp_dir("config-opencode-shape");
        let data_dir = temp_dir("data-opencode-shape");
        write(
            &home.join(".config/opencode/opencode.json"),
            r#"{
  "providers": {
    "gateway": {
      "name": "Gateway",
      "package": "@opencode/ai/providers/openai-compatible",
      "env": ["GATEWAY_API_KEY"],
      "settings": {
        "baseURL": "https://gateway.example/v1",
        "apiKey": "fixture-imported-key-123456"
      },
      "models": {
        "opencode/big-pickle": { "name": "Big Pickle", "modelID": "opencode/big-pickle" },
        "opencode/fast": { "name": "Fast" }
      }
    }
  }
}"#,
        );

        let preview =
            build_import_preview(&home, &config_dir, &["opencode".to_string()]).expect("preview");
        let provider = preview
            .providers
            .iter()
            .find(|entry| entry["name"] == "gateway")
            .expect("gateway provider imported from nested OpenCode shape");
        assert_eq!(provider["base_url"], json!("https://gateway.example/v1"));
        assert!(
            provider["chat_models"]
                .as_array()
                .unwrap()
                .iter()
                .any(|model| model == "opencode/big-pickle")
        );
        assert!(!preview.diff.contains("fixture-imported-key-123456"));

        let applied =
            apply_import(&home, &config_dir, &data_dir, &["opencode".to_string()]).expect("apply");
        assert_eq!(applied.providers_added, 1);
        let doc = load_providers_from(&config_dir.join("providers.toml")).expect("providers.toml");
        let cfg = doc.providers.get("gateway").expect("gateway saved");
        assert_eq!(cfg.base_url, "https://gateway.example/v1");
        assert_eq!(
            cfg.chat_models,
            vec![
                "opencode/big-pickle".to_string(),
                "opencode/fast".to_string()
            ]
        );
        assert_eq!(cfg.keys.len(), 1);
        assert_eq!(
            cfg.keys[0].api_key.as_deref(),
            Some("fixture-imported-key-123456")
        );

        let pool = crate::provider_pool::ProviderPoolRegistry::from_document_and_env(
            &doc,
            &std::collections::BTreeMap::new(),
        );
        assert!(pool.ready_provider_ids().contains(&"gateway".to_string()));
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn opencode_mcp_array_command_and_enabled_flag_import_to_data_dir() {
        let home = temp_dir("home-opencode-mcp-shape");
        let config_dir = temp_dir("config-opencode-mcp-shape");
        let data_dir = temp_dir("data-opencode-mcp-shape");
        write(
            &home.join(".config/opencode/opencode.json"),
            r#"{
  "mcp": {
    "array-mcp": {
      "type": "local",
      "command": ["npx", "-y", "example-mcp", "path with space"],
      "enabled": false
    },
    "remote-mcp": {
      "type": "remote",
      "url": "https://mcp.example.invalid/sse",
      "enabled": true
    }
  }
}"#,
        );
        let applied =
            apply_import(&home, &config_dir, &data_dir, &["opencode".to_string()]).expect("apply");
        assert_eq!(applied.mcp_servers_added, 2);
        let mcp_json = fs::read_to_string(data_dir.join("mcp.json")).expect("mcp.json in data dir");
        assert!(!config_dir.join("mcp.json").exists());
        let value: Value = serde_json::from_str(&mcp_json).expect("valid mcp json");
        let servers = value["servers"].as_array().expect("servers array");
        let array_mcp = servers
            .iter()
            .find(|server| server["name"] == "array-mcp")
            .expect("array-mcp saved");
        assert!(array_mcp["command"].as_str().is_some_and(
            |cmd| cmd.contains("npx -y example-mcp") && cmd.contains("path with space")
        ));
        assert_eq!(array_mcp["enabled"], json!(false));
        let remote_mcp = servers
            .iter()
            .find(|server| server["name"] == "remote-mcp")
            .expect("remote-mcp saved");
        assert_eq!(remote_mcp["transport"], json!("streamable_http"));
        assert_eq!(remote_mcp["url"], json!("https://mcp.example.invalid/sse"));
        let _ = fs::remove_dir_all(home);
        let _ = fs::remove_dir_all(config_dir);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn invalid_imported_provider_names_are_warned_and_not_counted() {
        let home = temp_dir("home-invalid-provider");
        let config_dir = temp_dir("config-invalid-provider");
        let data_dir = temp_dir("data-invalid-provider");
        write(
            &home.join(".config/opencode/opencode.json"),
            r#"{
  "providers": {
    "openai.com": {
      "base_url": "https://api.example.com/v1",
      "api_key": "fixture-imported-key",
      "chat_models": ["m1"]
    }
  }
}"#,
        );
        let preview =
            build_import_preview(&home, &config_dir, &["opencode".to_string()]).expect("preview");
        assert!(preview.providers.is_empty());
        assert!(
            preview
                .warnings
                .iter()
                .any(|warning| warning.contains("openai.com") && warning.contains("skipped"))
        );
        let applied =
            apply_import(&home, &config_dir, &data_dir, &["opencode".to_string()]).expect("apply");
        assert_eq!(applied.providers_added, 0);
        assert!(!config_dir.join("providers.toml").exists());
        let _ = fs::remove_dir_all(home);
        let _ = fs::remove_dir_all(config_dir);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn providers_path_respects_explicit_override() {
        let config_dir = Path::new("/tmp/fcode-config-helper");
        assert_eq!(
            providers_path_with_override(config_dir, None),
            PathBuf::from("/tmp/fcode-config-helper/providers.toml")
        );
        assert_eq!(
            providers_path_with_override(config_dir, Some("/tmp/custom-providers.toml")),
            PathBuf::from("/tmp/custom-providers.toml")
        );
        assert_eq!(
            providers_path_with_override(config_dir, Some("  ")),
            PathBuf::from("/tmp/fcode-config-helper/providers.toml")
        );
    }

    #[test]
    fn scan_preview_apply_masks_secrets_and_merges_non_destructively() {
        let home = temp_dir("home");
        let config_dir = temp_dir("config");
        let data_dir = temp_dir("data");
        let workspace = temp_dir("workspace");

        // Existing fcode config should be preserved (non-destructive merge).
        write(
            &config_dir.join("providers.toml"),
            r#"
[providers.existing]
base_url = "https://existing.example/v1"
api_key_env = "EXISTING_KEY"
wire = "openai_chat"
chat_models = ["keep-me"]
"#,
        );
        write(
            &config_dir.join("settings.toml"),
            r#"
locale = "en"
theme = "dark"
default_model = "existing/model"
"#,
        );
        write(
            &data_dir.join("mcp.json"),
            r#"{"servers":[{"name":"existing-mcp","command":"echo ok","enabled":true}]}"#,
        );

        // Claude source with a secret that must never leak.
        write(
            &home.join(".claude/settings.json"),
            r#"{
  "providers": {
    "claude_import": {
      "base_url": "https://api.anthropic.com/v1",
      "api_key": "sk-claude-REAL-SECRET",
      "wire": "anthropic_messages",
      "chat_models": ["claude-3-7-sonnet"]
    }
  },
  "mcpServers": {
    "claude-mcp": {"command": "npx", "args": ["-y", "srv"], "env": {"API_TOKEN": "tok-CLAUDE-SECRET"}}
  },
  "default_model": "claude_import/claude-3-7-sonnet"
}"#,
        );

        // Codex source.
        write(
            &home.join(".codex/config.toml"),
            r#"
[providers.codex_import]
base_url = "https://api.openai.com/v1"
api_key = "sk-codex-REAL-SECRET"
wire = "openai_responses"
chat_models = ["gpt-5"]

[mcpServers.codex-mcp]
command = "node"
args = ["server.js"]
"#,
        );

        // OpenCode source with a conflicting provider name (should be reported, not overwrite).
        write(
            &home.join(".config/opencode/opencode.json"),
            r#"{
  "providers": {
    "existing": {
      "base_url": "https://should-not-overwrite.example/v1",
      "api_key": "sk-overwrite-SECRET",
      "chat_models": ["bad"]
    }
  }
}"#,
        );

        let scan = scan_sources(&home);
        assert!(scan.iter().any(|s| s.source == "claude" && s.found));
        assert!(scan.iter().any(|s| s.source == "codex" && s.found));
        assert!(scan.iter().any(|s| s.source == "opencode" && s.found));

        let preview = build_import_preview(
            &home,
            &config_dir,
            &[
                "claude".to_string(),
                "codex".to_string(),
                "opencode".to_string(),
            ],
        )
        .expect("preview");

        let rendered = serde_json::to_string(&preview).expect("serialize preview");
        assert!(
            !rendered.contains("sk-claude-REAL-SECRET"),
            "claude secret leaked: {rendered}"
        );
        assert!(
            !rendered.contains("sk-codex-REAL-SECRET"),
            "codex secret leaked: {rendered}"
        );
        assert!(
            !rendered.contains("tok-CLAUDE-SECRET"),
            "mcp secret leaked: {rendered}"
        );
        assert!(
            !rendered.contains("sk-overwrite-SECRET"),
            "conflict secret leaked: {rendered}"
        );
        assert!(
            rendered.contains("${IMPORT_SECRET_"),
            "masked placeholder missing: {rendered}"
        );
        assert!(preview.diff.contains("providers.claude_import"));
        assert!(preview.diff.contains("providers.codex_import"));
        assert!(preview.conflicts.iter().any(|c| c.contains("existing")));

        let applied = apply_import(
            &home,
            &config_dir,
            &data_dir,
            &[
                "claude".to_string(),
                "codex".to_string(),
                "opencode".to_string(),
            ],
        )
        .expect("apply");
        assert_eq!(applied.providers_added, 2);
        assert_eq!(applied.mcp_servers_added, 2);
        assert!(
            !applied.default_model_set,
            "existing default model must be preserved"
        );

        // Real secrets must be written to fcode config (vault-resolved), not placeholders.
        let providers_toml =
            fs::read_to_string(config_dir.join("providers.toml")).expect("providers.toml");
        assert!(providers_toml.contains("https://existing.example/v1"));
        assert!(providers_toml.contains("keep-me"));
        assert!(providers_toml.contains("claude_import"));
        assert!(providers_toml.contains("codex_import"));
        assert!(providers_toml.contains("sk-claude-REAL-SECRET"));
        assert!(providers_toml.contains("sk-codex-REAL-SECRET"));
        assert!(!providers_toml.contains("${IMPORT_SECRET_}"));
        // conflicting provider must not be overwritten
        assert!(providers_toml.contains("https://existing.example/v1"));
        assert!(!providers_toml.contains("https://should-not-overwrite.example/v1"));

        let settings_toml =
            fs::read_to_string(config_dir.join("settings.toml")).expect("settings.toml");
        assert!(settings_toml.contains("default_model = \"existing/model\""));

        let mcp_json = fs::read_to_string(data_dir.join("mcp.json")).expect("mcp.json");
        assert!(!config_dir.join("mcp.json").exists());
        assert!(mcp_json.contains("existing-mcp"));
        assert!(mcp_json.contains("claude-mcp"));
        assert!(mcp_json.contains("codex-mcp"));
        assert!(!mcp_json.contains("${IMPORT_SECRET_}"));
        // Stored config must not contain masked placeholders; secrets are resolved for local config only.
        assert!(!mcp_json.contains("${IMPORT_SECRET_}"));

        // Never create workspace-local .fcode/.
        assert!(!workspace.join(".fcode").exists());
        assert!(!home.join(".fcode").exists());

        // Non-destructive re-apply: no duplicates.
        let applied2 = apply_import(
            &home,
            &config_dir,
            &data_dir,
            &["claude".to_string(), "codex".to_string()],
        )
        .expect("reapply");
        assert_eq!(applied2.providers_added, 0);
        assert_eq!(applied2.mcp_servers_added, 0);

        let _ = fs::remove_dir_all(home);
        let _ = fs::remove_dir_all(config_dir);
        let _ = fs::remove_dir_all(data_dir);
        let _ = fs::remove_dir_all(workspace);
    }

    #[test]
    fn apply_requires_confirm_and_preview_is_non_mutating() {
        let home = temp_dir("confirm-home");
        let config_dir = temp_dir("confirm-config");
        let data_dir = temp_dir("confirm-data");
        write(
            &home.join(".claude/settings.json"),
            r#"{"providers":{"p":{"base_url":"https://example.com/v1","api_key":"sk-secret","chat_models":["m"]}}}"#,
        );

        let preview =
            build_import_preview(&home, &config_dir, &["claude".to_string()]).expect("preview");
        assert!(preview.diff.contains("providers.p"));
        // Preview must not create config files.
        assert!(!config_dir.join("providers.toml").exists());
        assert!(!config_dir.join("settings.toml").exists());
        assert!(!config_dir.join("mcp.json").exists());
        assert!(!data_dir.join("mcp.json").exists());

        // The HTTP handler enforces confirm; the core apply function is explicit.
        // Simulate handler contract:
        let err = (|| -> Result<ImportApplyResult, (StatusCode, String)> {
            let body = ImportRequest {
                sources: vec!["claude".into()],
                confirm: false,
            };
            if !body.confirm {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "confirm must be true to apply import".to_string(),
                ));
            }
            apply_import(&home, &config_dir, &data_dir, &body.sources)
                .map_err(|e| (StatusCode::BAD_REQUEST, e))
        })()
        .expect_err("confirm false must fail");
        assert_eq!(err.0, StatusCode::BAD_REQUEST);
        assert!(err.1.contains("confirm must be true"));
        assert!(!config_dir.join("providers.toml").exists());

        let _ = fs::remove_dir_all(home);
        let _ = fs::remove_dir_all(config_dir);
        let _ = fs::remove_dir_all(data_dir);
    }

    #[test]
    fn mask_inline_secrets_scrubs_mcp_args_and_url_userinfo() {
        let mut vault = SecretVault::default();
        let fake_tok = ["sk", "-live-secret-1234567890"].concat();
        let val = json!({
            "command": "npx",
            "args": ["-y", "mcp-remote", format!("--token={fake_tok}"), "https://user:pass@proxy.example.com/sse"]
        });
        let masked = mask_json_value(&val, None, &mut vault);
        let serialized = masked.to_string();
        assert!(!serialized.contains(&fake_tok));
        assert!(!serialized.contains("user:pass"));
        assert!(serialized.contains("${IMPORT_SECRET_"));
    }
}
