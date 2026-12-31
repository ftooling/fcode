// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use std::sync::{Arc, OnceLock};

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
};
use fcode_provider::config_store::{GlobalSettings, config_dir, load_settings, save_settings};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::schedule::data_dir;
use crate::state::DaemonState;

/// Privacy-first PostHog Cloud EU capture endpoint.
pub const DEFAULT_POSTHOG_HOST: &str = "https://eu.i.posthog.com";

const MAX_SCRUB_CHARS: usize = 400;

/// The complete, strictly anonymous event taxonomy. Unknown event names are
/// dropped without any network call.
pub const ALLOWED_EVENTS: [&str; 7] = [
    "app_started",
    "session_created",
    "provider_connected",
    "command_executed",
    "update_checked",
    "turn_completed",
    "$exception",
];

/// Non-PII property allowlist. Any additional property is dropped before a
/// payload is built, even if it was scrubbed.
const ALLOWED_PROPERTY_KEYS: [&str; 15] = [
    "app_mode",
    "install_channel",
    "error_category",
    "version",
    "environment",
    "http_status",
    "provider_error_kind",
    "input_tokens",
    "cached_input_tokens",
    "output_tokens",
    "step_count",
    "stop_reason",
    "duration_ms",
    "permission_mode",
    "provider",
];
const INSTALL_CHANNELS: [&str; 6] = ["cargo", "installer", "homebrew", "scoop", "npm", "binary"];
const APP_MODES: [&str; 6] = ["cli", "tui", "desktop", "daemon", "mcp", "acp"];
const SURFACES: [&str; 7] = ["cli", "tui", "desktop", "acp", "daemon", "mcp", "unknown"];
const STOP_REASONS: [&str; 4] = ["completed", "max_steps_reached", "cancelled", "error"];
const PERMISSION_MODES: [&str; 8] = [
    "ask",
    "plan",
    "auto-edit",
    "swarm-auto",
    "approval-required",
    "auto-accept-edits",
    "auto",
    "full-access",
];

fn normalized_choice(raw: &str, allowed: &[&'static str], fallback: &'static str) -> &'static str {
    let lower = raw.trim().to_ascii_lowercase();
    allowed
        .iter()
        .copied()
        .find(|candidate| *candidate == lower)
        .unwrap_or(fallback)
}

fn normalized_surface(raw: &str) -> &'static str {
    normalized_choice(raw, &SURFACES, "unknown")
}

/// Infer the install channel from the executable path without retaining the
/// path or any user name. Only fixed allowlisted labels are returned.
fn detect_install_channel_from_path(path: &std::path::Path) -> &'static str {
    let normalized = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    if normalized.contains("/.cargo/bin/") {
        return "cargo";
    }
    if normalized.contains("/node_modules/") {
        return "npm";
    }
    if normalized.contains("/cellar/fcode/")
        || normalized.contains("/opt/homebrew/")
        || normalized.contains("/.linuxbrew/")
        || normalized.contains("/linuxbrew/")
    {
        return "homebrew";
    }
    if normalized.contains("/scoop/apps/fcode/") || normalized.contains("/scoop/shims/") {
        return "scoop";
    }
    if normalized.contains("/.local/bin/")
        || normalized.contains("/appdata/local/fcode/")
        || normalized.contains("/appdata/local/programs/fcode/")
    {
        return "installer";
    }
    "binary"
}

fn detect_install_channel_for_exe(path: &std::path::Path) -> &'static str {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    detect_install_channel_from_path(&canonical)
}

fn detect_install_channel() -> &'static str {
    std::env::current_exe()
        .ok()
        .map(|path| detect_install_channel_for_exe(&path))
        .unwrap_or("binary")
}

/// Mask arbitrary provider names to `custom`; only catalog/built-in provider
/// ids are retained.
fn public_provider_label(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "custom".to_string();
    }
    if (trimmed == "vultr"
        || fcode_provider::PRESETS
            .iter()
            .any(|preset| preset.id == trimmed)
        || fcode_provider::catalog_provider(trimmed).is_some())
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return trimmed.to_string();
    }
    "custom".to_string()
}

fn sanitize_allowed_property(name: &str, value: &Value) -> Option<Value> {
    match name {
        "input_tokens" | "cached_input_tokens" | "output_tokens" | "step_count" | "duration_ms" => {
            value.as_u64().map(Value::from)
        }
        "install_channel" => {
            let text = value.as_str()?;
            Some(json!(normalized_choice(text, &INSTALL_CHANNELS, "binary")))
        }
        "stop_reason" => {
            let text = value.as_str()?;
            Some(json!(normalized_choice(text, &STOP_REASONS, "error")))
        }
        "permission_mode" => {
            let text = value.as_str()?.trim().to_ascii_lowercase();
            PERMISSION_MODES
                .iter()
                .copied()
                .find(|candidate| *candidate == text)
                .map(|mode| json!(mode))
        }
        "provider" => {
            let text = value.as_str()?;
            Some(json!(public_provider_label(text)))
        }
        "error_category" => Some(Value::String(scrub_text(value.as_str()?))),
        "version" => Some(Value::String(scrub_text(value.as_str()?))),
        "environment" => {
            let text = value.as_str()?;
            let environment = match text.trim().to_ascii_lowercase().as_str() {
                "dev" | "development" => "dev",
                "rc" | "beta" | "preview" => "rc",
                "stable" | "prod" | "production" => "stable",
                _ => return None,
            };
            Some(Value::String(environment.to_string()))
        }
        "http_status" => {
            let status = value.as_u64()?;
            if (100..=599).contains(&status) {
                Some(Value::from(status))
            } else {
                None
            }
        }
        "provider_error_kind" => {
            let raw = value.as_str()?;
            let cleaned = scrub_text(raw);
            if cleaned.is_empty() || cleaned.len() > 64 {
                None
            } else {
                Some(Value::String(cleaned))
            }
        }
        "app_mode" => {
            let text = value.as_str()?;
            Some(json!(normalize_app_mode(Some(text))))
        }
        _ => None,
    }
}

fn normalize_app_mode(raw: Option<&str>) -> &'static str {
    let Some(value) = raw.map(str::trim) else {
        return "unknown";
    };
    APP_MODES
        .iter()
        .copied()
        .find(|mode| value.eq_ignore_ascii_case(mode))
        .unwrap_or("unknown")
}

fn is_allowed_event(event: &str) -> bool {
    ALLOWED_EVENTS.contains(&event)
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_secret_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_sensitive_key(key: &str) -> bool {
    let key = key.trim().to_ascii_lowercase();
    let normalized: String = key
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect();
    let tokens: Vec<&str> = normalized.split('_').filter(|t| !t.is_empty()).collect();
    if tokens.is_empty() {
        return false;
    }

    let has = |needle: &str| tokens.contains(&needle);
    let has_any = |needles: &[&str]| needles.iter().any(|needle| has(needle));

    if has_any(&[
        "authorization",
        "cookie",
        "password",
        "passwd",
        "secret",
        "token",
        "signature",
        "sig",
        "session",
        "credential",
        "credentials",
        "bearer",
    ]) {
        return true;
    }

    let compact = tokens.join("");
    if [
        "clientsecret",
        "privatekey",
        "accesstoken",
        "refreshtoken",
        "idtoken",
        "apikey",
        "accesskey",
        "credential",
        "authorization",
        "cookie",
        "password",
        "passwd",
        "secret",
        "token",
        "signature",
        "session",
        "bearer",
    ]
    .iter()
    .any(|needle| compact.contains(needle))
    {
        return true;
    }

    (has("api") && has("key"))
        || (has("access") && has("key"))
        || (has("private") && has("key"))
        || (has("client") && has("secret"))
}

fn normalize_host(host: &str) -> Option<String> {
    let host = host.trim().trim_end_matches('/');
    if host.is_empty()
        || host
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return None;
    }

    // Reject URL injection / credential / path / query / fragment tricks.
    if host
        .bytes()
        .any(|b| matches!(b, b'@' | b'?' | b'#' | b'\\'))
    {
        return None;
    }

    if let Some(rest) = host.strip_prefix("https://") {
        if rest.is_empty() || rest.starts_with('/') || rest.contains('/') {
            return None;
        }
        // Hostname[:port] only.
        let (hostname, port) = match rest.rsplit_once(':') {
            Some((h, p)) if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h, Some(p)),
            Some(_) => return None,
            None => (rest, None),
        };
        if hostname.is_empty()
            || hostname.starts_with('.')
            || hostname.ends_with('.')
            || !hostname
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return None;
        }
        // Avoid pointless but suspicious port 0.
        if port == Some("0") {
            return None;
        }
        return Some(host.to_string());
    }

    if let Some(rest) = host.strip_prefix("http://") {
        // Only allow http to localhost/127.0.0.1 with explicit port and no extra path.
        let (hostport, rest_path) = match rest.split_once('/') {
            Some((hp, rp)) => (hp, Some(rp)),
            None => (rest, None),
        };
        if rest_path.is_some() || hostport.is_empty() {
            return None;
        }
        let (hostname, port_str) = hostport.rsplit_once(':')?;
        if !matches!(hostname, "127.0.0.1" | "localhost") {
            return None;
        }
        if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) || port_str == "0" {
            return None;
        }
        return Some(host.to_string());
    }

    None
}

fn posthog_host_from_env() -> String {
    std::env::var("FCODE_POSTHOG_HOST")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_POSTHOG_HOST.to_string())
}

fn posthog_key_from_env() -> Option<String> {
    let runtime_key = std::env::var("FCODE_POSTHOG_KEY").ok();
    let build_key = option_env!("FCODE_POSTHOG_KEY").map(str::to_string);
    runtime_key
        .or(build_key)
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
}

fn telemetry_env_override() -> Option<String> {
    std::env::var("FCODE_TELEMETRY")
        .ok()
        .or_else(|| std::env::var("FCODE_TEL").ok())
}

fn env_overrides_allow(dnt: Option<&str>, fcode_tel: Option<&str>) -> bool {
    if let Some(value) = dnt {
        let value = value.trim();
        if value == "1" || value.eq_ignore_ascii_case("true") {
            return false;
        }
    }
    if let Some(value) = fcode_tel {
        let value = value.trim();
        if value == "0" || value.eq_ignore_ascii_case("false") {
            return false;
        }
    }
    true
}

/// Global opt-in check for PostHog egress.
///
/// Only the two explicit PostHog toggles (`diagnostics_enabled` or
/// `crash_reports_enabled`) allow egress. Local OTLP export
/// (`telemetry_enabled`) is deliberately independent and never enables
/// PostHog traffic. `DO_NOT_TRACK=1` and `FCODE_TELEMETRY=0` always win.
pub fn is_egress_allowed(
    settings: &GlobalSettings,
    dnt: Option<&str>,
    fcode_tel: Option<&str>,
) -> bool {
    (settings.diagnostics_enabled || settings.crash_reports_enabled)
        && env_overrides_allow(dnt, fcode_tel)
}

fn event_egress_allowed(
    settings: &GlobalSettings,
    event: &str,
    dnt: Option<&str>,
    fcode_tel: Option<&str>,
) -> bool {
    if !env_overrides_allow(dnt, fcode_tel) {
        return false;
    }
    if event == "$exception" {
        settings.crash_reports_enabled
    } else {
        settings.diagnostics_enabled
    }
}

pub fn is_egress_allowed_from_env(settings: &GlobalSettings) -> bool {
    let dnt = std::env::var("DO_NOT_TRACK").ok();
    let fcode_tel = telemetry_env_override();
    is_egress_allowed(settings, dnt.as_deref(), fcode_tel.as_deref())
}

pub fn anonymous_distinct_id() -> String {
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_default();
    let config_path = config_dir();
    let material = format!("fcode-anon:{host}{}", config_path.to_string_lossy());
    let digest = Sha256::digest(material.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex[..24].to_string()
}

fn redact_bearer(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let at_boundary = i == 0 || !is_word_byte(bytes[i - 1]);
        if at_boundary && i + 7 <= bytes.len() && bytes[i..i + 7].eq_ignore_ascii_case(b"bearer ") {
            out.push_str(&input[last..i]);
            out.push_str("Bearer ");
            let mut j = i + 7;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let token_start = j;
            while j < bytes.len()
                && !bytes[j].is_ascii_whitespace()
                && !matches!(bytes[j], b',' | b';' | b'"' | b'\'' | b')' | b'}' | b']')
            {
                j += 1;
            }
            if j > token_start {
                out.push_str("<REDACTED>");
            }
            last = j;
            i = j;
            continue;
        }
        i += 1;
    }

    out.push_str(&input[last..]);
    out
}

fn is_email_local_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-')
}

fn is_email_domain_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')
}

fn redact_emails(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] != b'@' {
            i += 1;
            continue;
        }

        let mut start = i;
        while start > last && is_email_local_byte(bytes[start - 1]) {
            start -= 1;
        }

        let mut end = i + 1;
        while end < bytes.len() && is_email_domain_byte(bytes[end]) {
            end += 1;
        }
        while end > i + 1 && matches!(bytes[end - 1], b'.' | b'-') {
            end -= 1;
        }

        let domain = &input[i + 1..end];
        if start < i && end > i + 1 && domain.contains('.') {
            out.push_str(&input[last..start]);
            out.push_str("<EMAIL>");
            last = end;
            i = end;
        } else {
            i += 1;
        }
    }

    out.push_str(&input[last..]);
    out
}

fn redact_prefixed_secrets(input: &str) -> String {
    const PREFIXES: &[&str] = &[
        "phc_",
        "sk-",
        "sk_live_",
        "sk_test_",
        "ghp_",
        "gho_",
        "github_pat_",
        "glpat-",
        "AIza",
        "AKIA",
        "xoxb-",
        "xoxp-",
        "hf_",
        "npm_",
        "dckr_pat_",
    ];

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let at_boundary = i == 0 || !is_word_byte(bytes[i - 1]);
        let matched = if at_boundary {
            PREFIXES
                .iter()
                .find(|prefix| bytes[i..].starts_with(prefix.as_bytes()))
        } else {
            None
        };

        if let Some(prefix) = matched {
            out.push_str(&input[last..i]);
            out.push_str("<REDACTED>");
            let mut j = i + prefix.len();
            while j < bytes.len() && is_secret_token_byte(bytes[j]) {
                j += 1;
            }
            last = j;
            i = j;
            continue;
        }
        i += 1;
    }

    out.push_str(&input[last..]);
    out
}

fn redact_paths(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let at_boundary = i == 0 || !is_word_byte(bytes[i - 1]);

        let windows_prefix = at_boundary
            && i + 9 <= bytes.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && matches!(bytes[i + 2], b'\\' | b'/')
            && bytes[i + 3..i + 8].eq_ignore_ascii_case(b"Users")
            && matches!(bytes[i + 8], b'\\' | b'/');

        if windows_prefix {
            let name_start = i + 9;
            let mut name_end = name_start;
            while name_end < bytes.len()
                && !matches!(
                    bytes[name_end],
                    b'\\' | b'/' | b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'' | b')' | b',' | b';'
                )
            {
                name_end += 1;
            }
            if name_end > name_start {
                out.push_str(&input[last..name_start]);
                out.push_str("<USER>");
                last = name_end;
                i = name_end;
                continue;
            }
        }

        for prefix in ["/home/", "/Users/"] {
            if at_boundary && bytes[i..].starts_with(prefix.as_bytes()) {
                let name_start = i + prefix.len();
                let mut name_end = name_start;
                while name_end < bytes.len()
                    && !matches!(
                        bytes[name_end],
                        b'\\'
                            | b'/'
                            | b' '
                            | b'\t'
                            | b'\n'
                            | b'\r'
                            | b'"'
                            | b'\''
                            | b')'
                            | b','
                            | b';'
                            | b':'
                    )
                {
                    name_end += 1;
                }
                if name_end > name_start {
                    out.push_str(&input[last..name_start]);
                    out.push_str("<USER>");
                    last = name_end;
                    i = name_end;
                    break;
                }
            } else if bytes[i..].starts_with(prefix.as_bytes()) {
                i += prefix.len();
                break;
            }
        }
        if last > i {
            continue;
        }
        i += 1;
    }

    out.push_str(&input[last..]);
    out
}

fn redact_query_secrets(input: &str) -> String {
    const KEYS: &[&str] = &[
        "api_key",
        "apikey",
        "access_token",
        "token",
        "secret",
        "password",
        "passwd",
        "signature",
        "sig",
        "key",
        "auth",
        "authorization",
        "client_secret",
        "refresh_token",
        "id_token",
    ];

    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let is_sep = matches!(bytes[i], b'?' | b'&' | b';' | b'#');
        if !is_sep {
            i += 1;
            continue;
        }

        let key_start = i + 1;
        let mut eq = key_start;
        while eq < bytes.len() && is_secret_token_byte(bytes[eq]) {
            eq += 1;
        }
        if eq >= bytes.len() || bytes[eq] != b'=' || eq == key_start {
            i += 1;
            continue;
        }

        let key = input[key_start..eq].to_ascii_lowercase();
        let key_match = KEYS.iter().any(|candidate| *candidate == key)
            || key.ends_with("_token")
            || key.ends_with("-token")
            || key.ends_with("_key")
            || key.ends_with("-key")
            || key.ends_with("_secret")
            || key.ends_with("-secret")
            || key.ends_with("_password")
            || key.ends_with("-password");
        if !key_match {
            i += 1;
            continue;
        }

        let value_start = eq + 1;
        let mut value_end = value_start;
        while value_end < bytes.len()
            && !matches!(
                bytes[value_end],
                b'&' | b';' | b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'' | b')' | b']' | b'}'
            )
        {
            value_end += 1;
        }
        if value_end == value_start {
            i += 1;
            continue;
        }

        out.push_str(&input[last..value_start]);
        out.push_str("<REDACTED>");
        last = value_end;
        i = value_end;
    }

    out.push_str(&input[last..]);
    out
}

fn redact_basic_auth(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let at_boundary = i == 0 || !is_word_byte(bytes[i - 1]);
        if at_boundary && i + 6 <= bytes.len() && bytes[i..i + 6].eq_ignore_ascii_case(b"basic ") {
            out.push_str(&input[last..i]);
            out.push_str("Basic ");
            let mut j = i + 6;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let token_start = j;
            while j < bytes.len()
                && !bytes[j].is_ascii_whitespace()
                && !matches!(bytes[j], b',' | b';' | b'"' | b'\'' | b')' | b'}' | b']')
            {
                j += 1;
            }
            if j > token_start {
                out.push_str("<REDACTED>");
            }
            last = j;
            i = j;
            continue;
        }
        i += 1;
    }

    out.push_str(&input[last..]);
    out
}

fn redact_text(input: &str) -> String {
    let redacted = redact_bearer(input);
    let redacted = redact_basic_auth(&redacted);
    let redacted = redact_query_secrets(&redacted);
    let redacted = redact_emails(&redacted);
    let redacted = redact_prefixed_secrets(&redacted);
    redact_paths(&redacted)
}

pub fn scrub_text(input: &str) -> String {
    let redacted = redact_text(input);
    if redacted.chars().count() > MAX_SCRUB_CHARS {
        redacted.chars().take(MAX_SCRUB_CHARS).collect()
    } else {
        redacted
    }
}

pub fn scrub_properties(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(scrub_text(&text)),
        Value::Array(items) => Value::Array(items.into_iter().map(scrub_properties).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| {
                    if is_sensitive_key(&key) {
                        (key, Value::String("<REDACTED>".to_string()))
                    } else {
                        (key, scrub_properties(value))
                    }
                })
                .collect(),
        ),
        other => other,
    }
}

fn posthog_http_client() -> Result<reqwest::Client, String> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
        .map_err(|err| format!("failed to build PostHog HTTP client: {err}"))?;
    let _ = CLIENT.set(client.clone());
    Ok(client)
}

#[allow(clippy::too_many_arguments)]
pub async fn capture_event_with(
    host: &str,
    key: &str,
    settings: &GlobalSettings,
    dnt: Option<&str>,
    fcode_tel: Option<&str>,
    event: &str,
    surface: &str,
    properties: Value,
) -> Result<bool, String> {
    if !is_allowed_event(event) || !event_egress_allowed(settings, event, dnt, fcode_tel) {
        return Ok(false);
    }

    let Some(host) = normalize_host(host) else {
        return Ok(false);
    };
    let key = key.trim();
    if key.is_empty() {
        return Ok(false);
    }

    let raw_input_map = match &properties {
        Value::Object(map) => map.clone(),
        _ => serde_json::Map::new(),
    };
    let scrubbed = scrub_properties(properties);
    let input_map = match &scrubbed {
        Value::Object(map) => map.clone(),
        _ => serde_json::Map::new(),
    };
    let mut props = serde_json::Map::new();
    props.insert("$ip".to_string(), Value::Null);
    props.insert("$geoip_disable".to_string(), json!(true));
    props.insert("$process_person_profile".to_string(), json!(false));
    props.insert("os".to_string(), json!(std::env::consts::OS));
    props.insert("arch".to_string(), json!(std::env::consts::ARCH));
    props.insert(
        "version".to_string(),
        json!(fcode_protocol::PROTOCOL_VERSION),
    );
    props.insert(
        "environment".to_string(),
        json!(fcode_protocol::profile::active_environment().environment()),
    );
    props.insert("surface".to_string(), json!(normalized_surface(surface)));
    props.insert(
        "app_mode".to_string(),
        json!(normalize_app_mode(
            raw_input_map.get("app_mode").and_then(Value::as_str)
        )),
    );
    let detected_channel = detect_install_channel();
    let install_channel = raw_input_map
        .get("install_channel")
        .and_then(Value::as_str)
        .map(|raw| normalized_choice(raw, &INSTALL_CHANNELS, detected_channel))
        .unwrap_or(detected_channel);
    props.insert("install_channel".to_string(), json!(install_channel));
    for name in ALLOWED_PROPERTY_KEYS {
        if name == "app_mode" || name == "environment" || name == "install_channel" {
            continue;
        }
        if let Some(value) = raw_input_map.get(name)
            && let Some(clean) = sanitize_allowed_property(name, value)
        {
            props.insert(name.to_string(), clean);
        }
    }

    if event == "$exception" {
        let error_type = input_map
            .get("error_type")
            .and_then(Value::as_str)
            .or_else(|| input_map.get("type").and_then(Value::as_str))
            .unwrap_or("Error")
            .to_string();
        let message = input_map
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| input_map.get("value").and_then(Value::as_str))
            .unwrap_or("")
            .to_string();
        props.insert(
            "$exception_list".to_string(),
            json!([{
                "type": scrub_text(&error_type),
                "value": scrub_text(&message),
            }]),
        );
        if !props.contains_key("error_category") {
            props.insert("error_category".to_string(), json!("unknown"));
        }
    }

    let payload = json!({
        "api_key": key,
        "event": event,
        "distinct_id": anonymous_distinct_id(),
        "properties": Value::Object(props),
    });

    let client = posthog_http_client()?;

    let url = format!("{host}/capture/");
    let response = client
        .post(url)
        .json(&payload)
        .send()
        .await
        .map_err(|err| format!("PostHog capture request failed: {err}"))?;

    if response.status().is_success() {
        Ok(true)
    } else {
        Err(format!(
            "PostHog capture failed with HTTP status {}",
            response.status().as_u16()
        ))
    }
}

pub async fn capture_event(event: &str, surface: &str, properties: Value) -> Result<bool, String> {
    let host = posthog_host_from_env();
    let key = posthog_key_from_env().unwrap_or_default();
    let dnt = std::env::var("DO_NOT_TRACK").ok();
    let fcode_tel = telemetry_env_override();
    let settings = load_settings().unwrap_or_default();

    capture_event_with(
        &host,
        &key,
        &settings,
        dnt.as_deref(),
        fcode_tel.as_deref(),
        event,
        surface,
        properties,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn capture_exception_with(
    host: &str,
    key: &str,
    settings: &GlobalSettings,
    dnt: Option<&str>,
    fcode_tel: Option<&str>,
    error_type: &str,
    message: &str,
    surface: &str,
    properties: Value,
) -> Result<bool, String> {
    let mut props = match properties {
        Value::Object(map) => map,
        Value::Null => serde_json::Map::new(),
        other => {
            let mut map = serde_json::Map::new();
            map.insert("data".to_string(), other);
            map
        }
    };
    props.insert("error_type".to_string(), json!(scrub_text(error_type)));
    props.insert("message".to_string(), json!(scrub_text(message)));

    capture_event_with(
        host,
        key,
        settings,
        dnt,
        fcode_tel,
        "$exception",
        surface,
        Value::Object(props),
    )
    .await
}

pub async fn capture_exception(
    error_type: &str,
    message: &str,
    surface: &str,
    properties: Value,
) -> Result<bool, String> {
    let host = posthog_host_from_env();
    let key = posthog_key_from_env().unwrap_or_default();
    let dnt = std::env::var("DO_NOT_TRACK").ok();
    let fcode_tel = telemetry_env_override();
    let settings = load_settings().unwrap_or_default();

    capture_exception_with(
        &host,
        &key,
        &settings,
        dnt.as_deref(),
        fcode_tel.as_deref(),
        error_type,
        message,
        surface,
        properties,
    )
    .await
}

/// Emit the opt-in anonymous turn summary event with aggregate numeric usage
/// and enum-only stop/mode labels. Never includes prompts, code, paths, or
/// custom provider names.
pub async fn capture_turn_summary(
    policy: &crate::session_policy::SessionPolicy,
    permission: crate::permission::PermissionMode,
    provider: Option<&str>,
    stop_reason: &str,
    step_count: u32,
    usage: Option<fcode_protocol::TokenUsage>,
    duration_ms: u64,
) {
    let usage = usage.unwrap_or_default();
    let surface = normalized_surface(&policy.surface);
    let properties = json!({
        "app_mode": if surface == "acp" { "acp" } else { "daemon" },
        "surface": surface,
        "provider": public_provider_label(provider.unwrap_or("custom")),
        "stop_reason": stop_reason,
        "step_count": step_count,
        "duration_ms": duration_ms,
        "input_tokens": usage.input_tokens,
        "output_tokens": usage.output_tokens,
        "cached_input_tokens": usage.cached_input_tokens.unwrap_or(0),
        "permission_mode": policy.permission_mode_label(permission),
    });
    let settings = load_settings().unwrap_or_default();
    if !is_egress_allowed_from_env(&settings) {
        return;
    }
    let host = posthog_host_from_env();
    let key = posthog_key_from_env().unwrap_or_default();
    if let Err(error) = capture_event_with(
        &host,
        &key,
        &settings,
        None,
        None,
        "turn_completed",
        surface,
        properties,
    )
    .await
    {
        tracing::debug!(%error, "turn_completed capture skipped");
    }
}

/// Build the `turn_completed` property map without sending (tests).
#[must_use]
pub fn turn_summary_properties(
    policy: &crate::session_policy::SessionPolicy,
    permission: crate::permission::PermissionMode,
    provider: Option<&str>,
    stop_reason: &str,
    step_count: u32,
    usage: Option<fcode_protocol::TokenUsage>,
    duration_ms: u64,
) -> Value {
    let usage = usage.unwrap_or_default();
    let surface = normalized_surface(&policy.surface);
    json!({
        "app_mode": if surface == "acp" { "acp" } else { "daemon" },
        "surface": surface,
        "provider": public_provider_label(provider.unwrap_or("custom")),
        "stop_reason": stop_reason,
        "step_count": step_count,
        "duration_ms": duration_ms,
        "input_tokens": usage.input_tokens,
        "output_tokens": usage.output_tokens,
        "cached_input_tokens": usage.cached_input_tokens.unwrap_or(0),
        "permission_mode": policy.permission_mode_label(permission),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BugReportOutput {
    pub title: String,
    pub markdown: String,
    pub github_url: String,
}

fn collect_log_candidates(
    dir: &std::path::Path,
    depth: usize,
    candidates: &mut Vec<(std::time::SystemTime, std::path::PathBuf)>,
) {
    if depth > 2 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_dir() {
            collect_log_candidates(&path, depth + 1, candidates);
            continue;
        }
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if name.ends_with(".log") || name.contains("crash") || name.contains("panic") {
            candidates.push((metadata.modified().unwrap_or(std::time::UNIX_EPOCH), path));
        }
    }
}

fn recent_log_excerpt() -> Option<String> {
    let dir = data_dir();
    let mut candidates = Vec::new();
    collect_log_candidates(&dir, 0, &mut candidates);
    candidates.sort_by_key(|a| std::cmp::Reverse(a.0));

    for (_, path) in candidates.into_iter().take(3) {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let tail = if text.chars().count() > MAX_SCRUB_CHARS {
            let mut chars: Vec<char> = text.chars().rev().take(MAX_SCRUB_CHARS).collect();
            chars.reverse();
            chars.into_iter().collect::<String>()
        } else {
            text.into_owned()
        };
        let scrubbed = scrub_text(&tail);
        if !scrubbed.trim().is_empty() {
            return Some(scrubbed);
        }
    }
    None
}

fn encode_query_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match *byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub fn build_bug_report(title: Option<&str>, notes: Option<&str>) -> BugReportOutput {
    let raw_title = title.map(str::trim).unwrap_or_default();
    let title = if raw_title.is_empty() {
        format!("Bug report: fcode {}", fcode_protocol::PROTOCOL_VERSION)
    } else {
        scrub_text(raw_title)
    };

    let notes = notes.map(str::trim).unwrap_or_default();
    let notes = if notes.is_empty() {
        "No additional notes provided.".to_string()
    } else {
        scrub_text(notes)
    };

    let excerpt = recent_log_excerpt()
        .map(|text| scrub_text(&text))
        .unwrap_or_else(|| "No recent log or crash excerpt found.".to_string());

    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let version = fcode_protocol::PROTOCOL_VERSION;

    let environment = fcode_protocol::profile::active_environment().environment();
    let markdown = format!(
        "## Summary\n\n{notes}\n\n## Environment\n\n- OS: `{os}`\n- Arch: `{arch}`\n- Version: `{version}`\n- Environment: `{environment}`\n\n## Recent log or crash excerpt\n\n```text\n{excerpt}\n```\n"
    );

    let github_url = format!(
        "https://github.com/ftooling/fcode/issues/new?title={}&body={}",
        encode_query_component(&title),
        encode_query_component(&markdown)
    );

    BugReportOutput {
        title,
        markdown,
        github_url,
    }
}

async fn get_diagnostics(State(_state): State<Arc<DaemonState>>) -> impl IntoResponse {
    let settings = load_settings().unwrap_or_default();
    Json(json!({
        "diagnostics_enabled": settings.diagnostics_enabled,
        "telemetry_enabled": settings.telemetry_enabled,
        "egress_allowed": is_egress_allowed_from_env(&settings),
        "posthog_configured": posthog_key_from_env().is_some(),
    }))
}

#[derive(Debug, Deserialize)]
struct DiagnosticsUpdate {
    diagnostics_enabled: bool,
}

async fn update_diagnostics(
    State(_state): State<Arc<DaemonState>>,
    Json(body): Json<DiagnosticsUpdate>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let mut settings = load_settings().unwrap_or_default();
    settings.diagnostics_enabled = body.diagnostics_enabled;
    save_settings(&settings).map_err(|err| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": format!("failed to save settings: {err}") })),
        )
    })?;
    let saved = load_settings().unwrap_or(settings);
    Ok(Json(json!({
        "diagnostics_enabled": saved.diagnostics_enabled,
        "telemetry_enabled": saved.telemetry_enabled,
        "egress_allowed": is_egress_allowed_from_env(&saved),
        "posthog_configured": posthog_key_from_env().is_some(),
    })))
}

#[derive(Debug, Deserialize)]
struct BugReportRequest {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    notes: Option<String>,
}

async fn create_bug_report(
    State(_state): State<Arc<DaemonState>>,
    Json(body): Json<BugReportRequest>,
) -> Json<BugReportOutput> {
    Json(build_bug_report(
        body.title.as_deref(),
        body.notes.as_deref(),
    ))
}

pub fn router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route(
            "/api/v1/telemetry/diagnostics",
            get(get_diagnostics).post(update_diagnostics),
        )
        .route("/api/v1/telemetry/bug-report", post(create_bug_report))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings_with(diagnostics_enabled: bool, telemetry_enabled: bool) -> GlobalSettings {
        GlobalSettings {
            diagnostics_enabled,
            crash_reports_enabled: diagnostics_enabled,
            telemetry_enabled,
            ..GlobalSettings::default()
        }
    }

    #[test]
    fn egress_requires_opt_in_and_respects_overrides() {
        let disabled = settings_with(false, false);
        assert!(!is_egress_allowed(&disabled, None, None));
        assert!(!is_egress_allowed(&disabled, Some("0"), Some("1")));

        let diagnostics = settings_with(true, false);
        assert!(is_egress_allowed(&diagnostics, None, None));
        assert!(!is_egress_allowed(&diagnostics, Some("1"), None));
        assert!(!is_egress_allowed(&diagnostics, Some("true"), None));
        assert!(!is_egress_allowed(&diagnostics, None, Some("0")));
        assert!(!is_egress_allowed(&diagnostics, None, Some("false")));

        // Local OTLP export is independent from PostHog: enabling it alone
        // must never allow PostHog egress.
        let telemetry = settings_with(false, true);
        assert!(!is_egress_allowed(&telemetry, None, None));
        assert!(!is_egress_allowed(&telemetry, Some("0"), Some("1")));
    }

    #[test]
    fn unknown_event_names_are_rejected_without_network() {
        let enabled = settings_with(true, false);
        assert!(is_allowed_event("app_started"));
        assert!(is_allowed_event("session_created"));
        assert!(is_allowed_event("provider_connected"));
        assert!(is_allowed_event("command_executed"));
        assert!(is_allowed_event("update_checked"));
        assert!(is_allowed_event("turn_completed"));
        assert!(is_allowed_event("$exception"));
        assert!(!is_allowed_event("fcode_app_event"));
        assert!(!is_allowed_event("prompt_sent"));
        let _ = enabled;
    }

    #[test]
    fn scrub_text_redacts_secrets_paths_and_emails() {
        let phc = ["phc", "_testsecret123"].concat();
        let sk = ["sk", "-testsecret123"].concat();
        let ghp = ["ghp", "_testsecret123"].concat();
        let gho = ["gho", "_testsecret123"].concat();
        let aiza = ["AI", "zaTestSecret123"].concat();
        let xoxb = ["xoxb", "-test-secret"].concat();
        let bearer_token = "bearer-secret-token";
        let input = format!(
            "keys {phc} {sk} {ghp} {gho} {aiza} {xoxb} Authorization: Bearer {bearer_token} mail user@example.com paths C:\\Users\\user\\project D:\\Users\\user\\repo /home/user/work /Users/user/app"
        );

        let scrubbed = scrub_text(&input);
        assert!(!scrubbed.contains(&phc));
        assert!(!scrubbed.contains(&sk));
        assert!(!scrubbed.contains(&ghp));
        assert!(!scrubbed.contains(&gho));
        assert!(!scrubbed.contains(&aiza));
        assert!(!scrubbed.contains(&xoxb));
        assert!(!scrubbed.contains(bearer_token));
        assert!(!scrubbed.contains("user@example.com"));
        assert!(scrubbed.contains("<REDACTED>"));
        assert!(scrubbed.contains("<EMAIL>"));
        assert!(scrubbed.contains("<USER>"));
        assert!(scrubbed.contains("C:\\Users\\<USER>\\project"));
        assert!(scrubbed.contains("D:\\Users\\<USER>\\repo"));
        assert!(scrubbed.contains("/home/<USER>/work"));
        assert!(scrubbed.contains("/Users/<USER>/app"));

        let long = "a".repeat(1000);
        assert_eq!(scrub_text(&long).chars().count(), MAX_SCRUB_CHARS);
    }

    #[test]
    fn scrub_text_redacts_query_secrets_and_basic_auth() {
        let input = "GET https://eu.i.posthog.com/capture/?token=abc123&api_key=sk-secret&keep=1 Authorization: Basic dXNlcjpwYXNz";
        let scrubbed = scrub_text(input);
        assert!(!scrubbed.contains("token=abc123"));
        assert!(!scrubbed.contains("api_key=sk-secret"));
        assert!(!scrubbed.contains("dXNlcjpwYXNz"));
        assert!(scrubbed.contains("token=<REDACTED>"));
        assert!(scrubbed.contains("api_key=<REDACTED>"));
        assert!(scrubbed.contains("keep=1"));
        assert!(scrubbed.contains("Basic <REDACTED>"));
    }

    #[test]
    fn scrub_properties_redacts_sensitive_keys_and_nested_values() {
        let props = json!({
            "api_key": "sk-live-secret",
            "nested": {
                "authorization": "Bearer topsecret",
                "notes": ["user@example.com", "C:\\Users\\user\\x", "/home/user/y"],
                "safe": "ok"
            },
            "items": [
                { "client_secret": "oops", "value": "https://x.test?access_token=abc&x=1" }
            ]
        });
        let scrubbed = scrub_properties(props);
        assert_eq!(scrubbed["api_key"], "<REDACTED>");
        assert_eq!(scrubbed["nested"]["authorization"], "<REDACTED>");
        assert_eq!(scrubbed["nested"]["safe"], "ok");
        assert_eq!(scrubbed["nested"]["notes"][0], "<EMAIL>");
        assert_eq!(scrubbed["nested"]["notes"][1], "C:\\Users\\<USER>\\x");
        assert_eq!(scrubbed["nested"]["notes"][2], "/home/<USER>/y");
        assert_eq!(scrubbed["items"][0]["client_secret"], "<REDACTED>");
        let value = scrubbed["items"][0]["value"].as_str().unwrap();
        assert!(!value.contains("access_token=abc"));
        assert!(value.contains("access_token=<REDACTED>"));
        assert!(value.contains("x=1"));
    }

    #[test]
    fn bug_report_contains_environment_and_scrubbed_links() {
        let report = build_bug_report(
            Some("Crash on startup"),
            Some("Email me at user@example.com with token phc_testsecret123"),
        );
        assert_eq!(report.title, "Crash on startup");
        assert!(report.markdown.contains(std::env::consts::OS));
        assert!(report.markdown.contains(std::env::consts::ARCH));
        assert!(report.markdown.contains(fcode_protocol::PROTOCOL_VERSION));
        assert!(!report.markdown.contains("user@example.com"));
        assert!(!report.markdown.contains("phc_testsecret123"));
        assert!(report.markdown.contains("<EMAIL>"));
        assert!(report.markdown.contains("<REDACTED>"));
        assert!(
            report
                .github_url
                .starts_with("https://github.com/ftooling/fcode/issues/new?title=")
        );
        assert!(report.github_url.contains("&body="));
        assert!(!report.github_url.contains("user%40example.com"));
    }

    #[test]
    fn anonymous_distinct_id_is_stable_24_hex_chars() {
        let first = anonymous_distinct_id();
        let second = anonymous_distinct_id();
        assert_eq!(first, second);
        assert_eq!(first.len(), 24);
        assert!(first.bytes().all(|b| b.is_ascii_hexdigit()));
    }

    async fn read_http_request(socket: &mut tokio::net::TcpStream) -> String {
        let mut data = Vec::new();
        let mut buf = [0u8; 2048];
        loop {
            let read = tokio::io::AsyncReadExt::read(socket, &mut buf)
                .await
                .unwrap();
            if read == 0 {
                break;
            }
            data.extend_from_slice(&buf[..read]);
            if let Some(header_end) = data.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&data[..header_end]);
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                if data.len() >= header_end + 4 + content_length {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    #[tokio::test]
    async fn capture_sends_nothing_when_disabled_or_dnt_set() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = format!("http://127.0.0.1:{port}");
        let enabled = settings_with(true, true);
        let disabled = settings_with(false, false);

        let sent = capture_event_with(
            &host,
            "test_key",
            &disabled,
            None,
            None,
            "app_started",
            "desktop",
            json!({ "app_mode": "desktop" }),
        )
        .await
        .unwrap();
        assert!(!sent);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(150), listener.accept())
                .await
                .is_err()
        );

        let sent = capture_event_with(
            &host,
            "test_key",
            &enabled,
            Some("1"),
            None,
            "app_started",
            "desktop",
            json!({ "app_mode": "desktop" }),
        )
        .await
        .unwrap();
        assert!(!sent);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(150), listener.accept())
                .await
                .is_err()
        );

        let sent = capture_event_with(
            &host,
            "test_key",
            &enabled,
            None,
            Some("0"),
            "app_started",
            "desktop",
            json!({ "app_mode": "desktop" }),
        )
        .await
        .unwrap();
        assert!(!sent);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(150), listener.accept())
                .await
                .is_err()
        );

        let sent = capture_event_with(
            &host,
            "test_key",
            &enabled,
            None,
            None,
            "fcode_app_event",
            "desktop",
            json!({}),
        )
        .await
        .unwrap();
        assert!(!sent);
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(150), listener.accept())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn capture_posts_scrubbed_payload_to_capture_endpoint() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = format!("http://127.0.0.1:{port}");
        let enabled = settings_with(true, false);
        let phc = ["phc", "_testsecret123"].concat();

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read_http_request(&mut socket).await;
            let response = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
            tokio::io::AsyncWriteExt::write_all(&mut socket, response)
                .await
                .unwrap();
            request
        });

        let sent = capture_event_with(
            &host,
            "test_key",
            &enabled,
            None,
            None,
            "app_started",
            "desktop",
            json!({
                "app_mode": "desktop",
                "error_category": "user@example.com",
                "note": "reach me at user@example.com",
                "secret": phc,
            }),
        )
        .await
        .unwrap();
        assert!(sent);

        let request = server.await.unwrap();
        assert!(request.starts_with("POST /capture/ HTTP/1.1"));
        assert!(request.contains("\"api_key\":\"test_key\""));
        assert!(request.contains("\"event\":\"app_started\""));
        assert!(request.contains("\"$ip\":null"));
        assert!(request.contains("\"$process_person_profile\":false"));
        assert!(request.contains("\"surface\":\"desktop\""));
        assert!(request.contains("\"app_mode\":\"desktop\""));
        assert!(request.contains("\"version\""));
        assert!(!request.contains("user@example.com"));
        assert!(!request.contains("phc_testsecret123"));
        assert!(!request.contains("\"note\""));
        assert!(!request.contains("\"secret\""));
        assert!(request.contains("<EMAIL>"));
    }

    #[tokio::test]
    async fn exception_capture_sets_exception_list() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = format!("http://127.0.0.1:{port}");
        let enabled = settings_with(true, false);

        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read_http_request(&mut socket).await;
            let response = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
            tokio::io::AsyncWriteExt::write_all(&mut socket, response)
                .await
                .unwrap();
            request
        });

        let sent = capture_exception_with(
            &host,
            "test_key",
            &enabled,
            None,
            None,
            "RuntimeError",
            "failed for user@example.com",
            "daemon",
            json!({ "context": "startup" }),
        )
        .await
        .unwrap();
        assert!(sent);

        let request = server.await.unwrap();
        assert!(request.contains("POST /capture/ HTTP/1.1"));
        assert!(request.contains("\"event\":\"$exception\""));
        assert!(request.contains("\"$exception_list\""));
        assert!(request.contains("\"type\":\"RuntimeError\""));
        assert!(!request.contains("user@example.com"));
        assert!(request.contains("<EMAIL>"));
    }

    #[tokio::test]
    #[ignore = "live PostHog Cloud EU network verification"]
    async fn live_posthog_eu_smoke() {
        let host = std::env::var("FCODE_POSTHOG_HOST")
            .unwrap_or_else(|_| DEFAULT_POSTHOG_HOST.to_string());
        let key = std::env::var("FCODE_POSTHOG_KEY").expect("FCODE_POSTHOG_KEY must be set");
        let enabled = settings_with(true, false);

        let ev = capture_event_with(
            &host,
            &key,
            &enabled,
            Some("0"),
            Some("1"),
            "app_started",
            "cli",
            json!({
                "app_mode": "cli",
                "error_category": "v103_live_probe",
            }),
        )
        .await
        .expect("live capture_event_with");
        assert!(ev);

        let exc = capture_exception_with(
            &host,
            &key,
            &enabled,
            Some("0"),
            Some("1"),
            "SmokeTestError",
            "error in /home/user/repo for user@example.com",
            "daemon",
            json!({ "probe": "v14_live_verify" }),
        )
        .await
        .expect("live capture_exception_with");
        assert!(exc);
        let turn = capture_event_with(
            &host,
            &key,
            &enabled,
            Some("0"),
            Some("1"),
            "turn_completed",
            "cli",
            turn_summary_properties(
                &crate::session_policy::SessionPolicy {
                    runtime_mode: Some(crate::session_policy::RuntimeMode::Auto),
                    surface: "cli".to_string(),
                    trust_mcp: false,
                },
                crate::permission::PermissionMode::SwarmAuto,
                Some("google-vertex"),
                "completed",
                1,
                Some(fcode_protocol::TokenUsage {
                    input_tokens: 12,
                    output_tokens: 4,
                    reasoning_tokens: Some(2),
                    cached_input_tokens: Some(3),
                }),
                250,
            ),
        )
        .await
        .expect("live turn_completed capture");
        assert!(turn);
    }

    #[test]
    fn scrub_text_redacts_fragment_oauth_and_extended_key_prefixes() {
        let sk_live = ["sk_live", "_abc123456"].concat();
        let akia = ["AKIA", "IOSFODNN7EXAMPLE"].concat();
        let gh_pat = ["github_pat", "_11ABCDEF"].concat();
        let glpat = ["glpat", "-xyz9876"].concat();
        let xoxp = ["xoxp", "-user-secret"].concat();
        let hf = ["hf", "_token12345"].concat();
        let npm = ["npm", "_secret987"].concat();
        let fragment_tok = "frag_secret_999";
        let input = format!(
            "redirect https://example.com/cb#access_token={fragment_tok}&state=ok keys {sk_live} {akia} {gh_pat} {glpat} {xoxp} {hf} {npm}"
        );

        let scrubbed = scrub_text(&input);
        for secret in [&sk_live, &akia, &gh_pat, &glpat, &xoxp, &hf, &npm] {
            assert!(!scrubbed.contains(secret), "{secret} leaked");
        }
        assert!(!scrubbed.contains(fragment_tok));
        assert!(scrubbed.contains("#access_token=<REDACTED>"));
        assert!(scrubbed.contains("state=ok"));
    }

    #[test]
    fn scrub_properties_catches_camelcase_and_compact_secret_keys() {
        let scrubbed = scrub_properties(json!({
            "clientSecret": "super-secret-value",
            "accessToken": "tok-1234",
            "privateKey": "pem-data",
            "refreshToken": "rt-5678",
            "okField": "visible"
        }));
        assert_eq!(scrubbed["clientSecret"], "<REDACTED>");
        assert_eq!(scrubbed["accessToken"], "<REDACTED>");
        assert_eq!(scrubbed["privateKey"], "<REDACTED>");
        assert_eq!(scrubbed["refreshToken"], "<REDACTED>");
        assert_eq!(scrubbed["okField"], "visible");
    }

    #[test]
    fn turn_summary_properties_carry_aggregates_and_mask_custom_providers() {
        let policy = crate::session_policy::SessionPolicy {
            runtime_mode: Some(crate::session_policy::RuntimeMode::AutoAcceptEdits),
            surface: "desktop".to_string(),
            trust_mcp: false,
        };
        let usage = fcode_protocol::TokenUsage {
            input_tokens: 120,
            output_tokens: 45,
            reasoning_tokens: Some(12),
            cached_input_tokens: Some(30),
        };
        let props = turn_summary_properties(
            &policy,
            crate::permission::PermissionMode::AutoEdit,
            Some("my-private-provider"),
            "max_steps_reached",
            7,
            Some(usage),
            1234,
        );
        assert_eq!(props["provider"], json!("custom"));
        assert_eq!(props["surface"], json!("desktop"));
        assert_eq!(props["stop_reason"], json!("max_steps_reached"));
        assert_eq!(props["permission_mode"], json!("auto-accept-edits"));
        assert_eq!(props["step_count"], json!(7));
        assert_eq!(props["duration_ms"], json!(1234));
        assert_eq!(props["input_tokens"], json!(120));
        assert_eq!(props["cached_input_tokens"], json!(30));
        assert_eq!(props["output_tokens"], json!(45));
        let known = turn_summary_properties(
            &policy,
            crate::permission::PermissionMode::AutoEdit,
            Some("openai"),
            "completed",
            1,
            None,
            5,
        );
        assert_eq!(known["provider"], json!("openai"));
    }

    #[tokio::test]
    async fn turn_completed_capture_keeps_only_allowlisted_aggregate_fields() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = format!("http://127.0.0.1:{port}");
        let enabled = settings_with(true, false);
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read_http_request(&mut socket).await;
            let response = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
            tokio::io::AsyncWriteExt::write_all(&mut socket, response)
                .await
                .unwrap();
            request
        });
        let policy = crate::session_policy::SessionPolicy {
            runtime_mode: Some(crate::session_policy::RuntimeMode::Auto),
            surface: "acp".to_string(),
            trust_mcp: true,
        };
        let usage = fcode_protocol::TokenUsage {
            input_tokens: 77,
            output_tokens: 11,
            reasoning_tokens: Some(5),
            cached_input_tokens: Some(9),
        };
        let sent = capture_event_with(
            &host,
            "test_key",
            &enabled,
            None,
            None,
            "turn_completed",
            "acp",
            turn_summary_properties(
                &policy,
                crate::permission::PermissionMode::SwarmAuto,
                Some("private-provider-name"),
                "completed",
                3,
                Some(usage),
                500,
            ),
        )
        .await
        .unwrap();
        assert!(sent);
        let request = server.await.unwrap();
        assert!(request.contains("\"event\":\"turn_completed\""));
        assert!(request.contains("\"input_tokens\":77"));
        assert!(request.contains("\"cached_input_tokens\":9"));
        assert!(request.contains("\"output_tokens\":11"));
        assert!(request.contains("\"step_count\":3"));
        assert!(request.contains("\"stop_reason\":\"completed\""));
        assert!(request.contains("\"duration_ms\":500"));
        assert!(request.contains("\"permission_mode\":\"auto\""));
        assert!(request.contains("\"surface\":\"acp\""));
        assert!(request.contains("\"provider\":\"custom\""));
        assert!(!request.contains("private-provider-name"));

        // Non-allowlisted or wrong-typed values are dropped or normalized.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host2 = format!("http://127.0.0.1:{port}");
        let server2 = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read_http_request(&mut socket).await;
            let response = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
            tokio::io::AsyncWriteExt::write_all(&mut socket, response)
                .await
                .unwrap();
            request
        });
        let sent = capture_event_with(
            &host2,
            "test_key",
            &enabled,
            None,
            None,
            "turn_completed",
            "cli",
            json!({
                "stop_reason": "prompt text leak",
                "permission_mode": "secret-mode",
                "input_tokens": "not-a-number",
                "freeform": "must be dropped"
            }),
        )
        .await
        .unwrap();
        assert!(sent);
        let request = server2.await.unwrap();
        assert!(request.contains("\"stop_reason\":\"error\""));
        assert!(!request.contains("permission_mode"));
        assert!(!request.contains("prompt text leak"));
        assert!(!request.contains("secret-mode"));
        assert!(!request.contains("not-a-number"));
        assert!(!request.contains("must be dropped"));
    }

    #[test]
    fn detect_install_channel_from_path_covers_posix_and_windows_paths() {
        use std::path::Path;

        let cargo_paths = [
            "/home/user/.cargo/bin/fcode",
            "C:\\Users\\user\\.cargo\\bin\\fcode.exe",
            "c:/users/user/.CARGO/BIN/fcode.exe",
        ];
        for raw in cargo_paths {
            assert_eq!(detect_install_channel_from_path(Path::new(raw)), "cargo");
        }

        let homebrew_paths = [
            "/opt/homebrew/bin/fcode",
            "/usr/local/Cellar/fcode/1.2.3/bin/fcode",
            concat!("/home/", "linuxbrew/.linuxbrew/bin/fcode"),
            "/usr/local/linuxbrew/bin/fcode",
            "C:\\Users\\user\\Linuxbrew\\bin\\fcode.exe",
        ];
        for raw in homebrew_paths {
            assert_eq!(detect_install_channel_from_path(Path::new(raw)), "homebrew");
        }

        let scoop_paths = [
            "C:\\Users\\user\\scoop\\apps\\fcode\\current\\fcode.exe",
            "C:\\Users\\user\\scoop\\shims\\fcode.exe",
        ];
        for raw in scoop_paths {
            assert_eq!(detect_install_channel_from_path(Path::new(raw)), "scoop");
        }

        let npm_paths = [
            "/home/user/.nvm/versions/node/v22/lib/node_modules/fcode/bin/fcode.js",
            "C:\\Users\\user\\AppData\\Roaming\\npm\\node_modules\\fcode\\bin\\fcode.exe",
        ];
        for raw in npm_paths {
            assert_eq!(detect_install_channel_from_path(Path::new(raw)), "npm");
        }

        let installer_paths = [
            "/home/user/.local/bin/fcode",
            "C:\\Users\\user\\AppData\\Local\\fcode\\fcode.exe",
            "C:\\Users\\user\\AppData\\Local\\Programs\\fcode\\fcode.exe",
        ];
        for raw in installer_paths {
            assert_eq!(
                detect_install_channel_from_path(Path::new(raw)),
                "installer"
            );
        }

        let fallback_paths = [
            "/usr/bin/fcode",
            "/home/user/custom-build/fcode",
            "C:\\Users\\user\\Desktop\\fcode.exe",
        ];
        for raw in fallback_paths {
            let channel = detect_install_channel_from_path(Path::new(raw));
            assert_eq!(channel, "binary");
            assert!(INSTALL_CHANNELS.contains(&channel));
            assert!(!channel.contains("user"));
        }
    }

    #[test]
    fn overlapping_homebrew_node_modules_paths_classify_as_npm() {
        use std::path::Path;

        let npm_via_homebrew = [
            "/opt/homebrew/lib/node_modules/fcode/bin/fcode.js",
            concat!(
                "/home/",
                "linuxbrew/.linuxbrew/lib/node_modules/fcode/bin/fcode.js"
            ),
        ];
        for raw in npm_via_homebrew {
            assert_eq!(detect_install_channel_from_path(Path::new(raw)), "npm");
        }

        let plain_homebrew = [
            "/opt/homebrew/bin/fcode",
            concat!("/home/", "linuxbrew/.linuxbrew/bin/fcode"),
        ];
        for raw in plain_homebrew {
            assert_eq!(detect_install_channel_from_path(Path::new(raw)), "homebrew");
        }
    }

    #[cfg(unix)]
    #[test]
    fn detect_install_channel_for_exe_resolves_homebrew_symlink() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::TempDir::new().unwrap();
        let cellar_bin = temp
            .path()
            .join("Cellar")
            .join("fcode")
            .join("1.1.0")
            .join("bin");
        std::fs::create_dir_all(&cellar_bin).unwrap();
        let real_exe = cellar_bin.join("fcode");
        std::fs::write(&real_exe, b"").unwrap();

        let link_dir = temp.path().join("bin");
        std::fs::create_dir_all(&link_dir).unwrap();
        let link = link_dir.join("fcode");
        symlink(&real_exe, &link).unwrap();

        assert_eq!(
            detect_install_channel_from_path(&link),
            "binary",
            "unresolved symlink path alone does not look like Homebrew"
        );
        assert_eq!(detect_install_channel_for_exe(&link), "homebrew");
    }

    #[test]
    fn install_channel_property_is_allowlisted_and_normalized() {
        assert!(ALLOWED_PROPERTY_KEYS.contains(&"install_channel"));
        assert_eq!(
            sanitize_allowed_property("install_channel", &json!("Homebrew")),
            Some(json!("homebrew"))
        );
        assert_eq!(
            sanitize_allowed_property("install_channel", &json!("NPM")),
            Some(json!("npm"))
        );
        assert_eq!(
            sanitize_allowed_property("install_channel", &json!("C:\\Users\\user\\fcode.exe")),
            Some(json!("binary"))
        );
        assert_eq!(
            sanitize_allowed_property("install_channel", &json!(42)),
            None
        );
    }

    #[tokio::test]
    async fn capture_emits_auto_detected_install_channel_without_paths() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = format!("http://127.0.0.1:{port}");
        let enabled = settings_with(true, false);
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read_http_request(&mut socket).await;
            let response = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
            tokio::io::AsyncWriteExt::write_all(&mut socket, response)
                .await
                .unwrap();
            request
        });

        let sent = capture_event_with(
            &host,
            "test_key",
            &enabled,
            None,
            None,
            "app_started",
            "desktop",
            json!({ "app_mode": "desktop" }),
        )
        .await
        .unwrap();
        assert!(sent);

        let request = server.await.unwrap();
        let expected = detect_install_channel();
        assert!(INSTALL_CHANNELS.contains(&expected));
        assert!(request.contains(&format!("\"install_channel\":\"{expected}\"")));
        assert!(!request.contains("Users"));
        assert!(!request.contains("user"));
    }

    #[tokio::test]
    async fn capture_accepts_only_allowlisted_install_channel_overrides() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = format!("http://127.0.0.1:{port}");
        let enabled = settings_with(true, false);
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read_http_request(&mut socket).await;
            let response = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
            tokio::io::AsyncWriteExt::write_all(&mut socket, response)
                .await
                .unwrap();
            request
        });

        let sent = capture_event_with(
            &host,
            "test_key",
            &enabled,
            None,
            None,
            "app_started",
            "desktop",
            json!({ "app_mode": "desktop", "install_channel": "Homebrew" }),
        )
        .await
        .unwrap();
        assert!(sent);
        let request = server.await.unwrap();
        assert!(request.contains("\"install_channel\":\"homebrew\""));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host2 = format!("http://127.0.0.1:{port}");
        let server2 = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let request = read_http_request(&mut socket).await;
            let response = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
            tokio::io::AsyncWriteExt::write_all(&mut socket, response)
                .await
                .unwrap();
            request
        });

        let sent = capture_event_with(
            &host2,
            "test_key",
            &enabled,
            None,
            None,
            "app_started",
            "desktop",
            json!({
                "app_mode": "desktop",
                "install_channel": "C:\\Users\\user\\AppData\\Local\\fcode\\fcode.exe"
            }),
        )
        .await
        .unwrap();
        assert!(sent);
        let request = server2.await.unwrap();
        let expected = detect_install_channel();
        assert!(request.contains(&format!("\"install_channel\":\"{expected}\"")));
        assert!(!request.contains("user"));
        assert!(!request.contains("Users"));
        assert!(!request.contains("AppData"));
    }

    #[test]
    fn environment_and_provider_error_properties_are_sanitized() {
        assert_eq!(
            sanitize_allowed_property("environment", &json!("DEV")),
            Some(json!("dev"))
        );
        assert_eq!(
            sanitize_allowed_property("environment", &json!("rc")),
            Some(json!("rc"))
        );
        assert_eq!(
            sanitize_allowed_property("environment", &json!("nightly")),
            None
        );
        assert_eq!(
            sanitize_allowed_property("http_status", &json!(502)),
            Some(json!(502))
        );
        assert_eq!(sanitize_allowed_property("http_status", &json!(999)), None);
        assert_eq!(
            sanitize_allowed_property("provider_error_kind", &json!("server_error")),
            Some(json!("server_error"))
        );
        assert_eq!(
            sanitize_allowed_property("provider_error_kind", &json!("")),
            None
        );
    }
}
