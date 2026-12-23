// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! One-click raw configuration editor: `GET` / `PUT /api/v1/config/raw`.
//!
//! Exactly three kinds are exposed:
//!
//! * `mcp`: `mcp.json` (the live MCP registry the `/api/v1/mcp` routes use),
//! * `plugins`: `plugins.json` (built-in plugin and skill toggles),
//! * `providers`: `providers.toml` (the provider pool file).
//!
//! The kind is a strict allowlist ([`ConfigKind`]): user input never takes part
//! in path construction, so there is no traversal surface and unknown kinds are
//! rejected with `400 Bad Request`. A missing file is materialized with a safe
//! default on first read so the editor always opens with a valid document, and
//! every `PUT` is schema-validated (JSON shape or TOML parse) before the
//! content is committed atomically through a temporary file and rename.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;
use axum::extract::{Extension, Query};
use axum::http::StatusCode;
use axum::response::Json;
use axum::routing::get;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::extensions;
use crate::schedule;
use crate::state::DaemonState;

/// The strict allowlist of raw-editable configuration kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigKind {
    /// `mcp.json` in the daemon data directory.
    Mcp,
    /// `plugins.json` in the fcode config directory.
    Plugins,
    /// `providers.toml` in the fcode config directory.
    Providers,
}

impl ConfigKind {
    /// Parse the strict kind allowlist. Anything else is refused by callers.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "mcp" => Some(Self::Mcp),
            "plugins" => Some(Self::Plugins),
            "providers" => Some(Self::Providers),
            _ => None,
        }
    }

    /// File format label for the UI editor (`json` or `toml`).
    #[must_use]
    pub const fn format_str(self) -> &'static str {
        match self {
            Self::Mcp | Self::Plugins => "json",
            Self::Providers => "toml",
        }
    }

    /// Canonical kind label used in API payloads.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mcp => "mcp",
            Self::Plugins => "plugins",
            Self::Providers => "providers",
        }
    }

    /// Default content materialized when the file does not exist yet.
    const fn default_content(self) -> &'static str {
        match self {
            Self::Mcp => "{\n  \"servers\": []\n}\n",
            Self::Plugins => "{\n  \"plugins\": {}\n}\n",
            Self::Providers => "[providers]\n",
        }
    }

    /// Validate proposed content before it is committed to disk.
    fn validate(self, content: &str) -> Result<(), String> {
        match self {
            Self::Mcp => validate_mcp_raw(content),
            Self::Plugins => {
                let value: Value = serde_json::from_str(content)
                    .map_err(|error| format!("plugins.json must be valid JSON: {error}"))?;
                if value.is_object() {
                    Ok(())
                } else {
                    Err("plugins.json must be a JSON object".to_string())
                }
            }
            Self::Providers => {
                toml::from_str::<toml::Value>(content)
                    .map_err(|error| format!("providers.toml must be valid TOML: {error}"))?;
                Ok(())
            }
        }
    }
}

fn validate_string_map(entry: &Value, field: &str) -> Result<(), String> {
    let Some(raw) = entry.get(field) else {
        return Ok(());
    };
    let map = raw
        .as_object()
        .ok_or_else(|| format!("mcp server `{field}` must be a JSON object"))?;
    for (key, value) in map {
        if !value.is_string() {
            return Err(format!("mcp server `{field}.{key}` must be a string"));
        }
    }
    Ok(())
}

fn validate_mcp_raw(content: &str) -> Result<(), String> {
    let value: Value = serde_json::from_str(content)
        .map_err(|error| format!("mcp.json must be valid JSON: {error}"))?;
    let Some(servers) = value.get("servers") else {
        return Err("mcp.json must be a JSON object with a `servers` array".to_string());
    };
    let items = servers
        .as_array()
        .ok_or_else(|| "`servers` must be a JSON array".to_string())?;
    for item in items {
        if !item.is_object() {
            return Err("every `servers` entry must be a JSON object".to_string());
        }
        if item
            .get("name")
            .and_then(Value::as_str)
            .is_none_or(|name| name.trim().is_empty())
        {
            return Err("every `servers` entry needs a non-empty `name`".to_string());
        }
        let transport = match item.get("transport") {
            None => "stdio",
            Some(v) => v
                .as_str()
                .ok_or_else(|| "mcp server `transport` must be a string".to_string())?,
        };
        if !matches!(transport, "stdio" | "streamable_http" | "sse") {
            return Err(format!(
                "unsupported mcp server `transport` `{transport}` (expected stdio, streamable_http, or sse)"
            ));
        }
        if let Some(bearer) = item.get("bearer_token")
            && !bearer.is_string()
        {
            return Err("mcp server `bearer_token` must be a string".to_string());
        }
        validate_string_map(item, "headers")?;
        validate_string_map(item, "env")?;
        if let Some(cwd) = item.get("cwd") {
            let cwd = cwd
                .as_str()
                .ok_or_else(|| "mcp server `cwd` must be a string".to_string())?;
            if cwd.trim().is_empty() || cwd.chars().any(char::is_control) {
                return Err(
                    "mcp server `cwd` must be a non-empty path without control characters"
                        .to_string(),
                );
            }
        }

        if matches!(transport, "streamable_http" | "sse") {
            if item
                .get("command")
                .and_then(Value::as_str)
                .is_some_and(|cmd| !cmd.trim().is_empty())
            {
                return Err("`command` is only valid for stdio MCP servers".to_string());
            }
            let raw_url = item
                .get("url")
                .and_then(Value::as_str)
                .filter(|url| !url.trim().is_empty())
                .ok_or_else(|| format!("{transport} MCP server requires a non-empty `url`"))?;
            let parsed = url::Url::parse(raw_url)
                .map_err(|error| format!("invalid MCP server `url`: {error}"))?;
            fcode_mcp::ssrf::SsrfGuard::new(&parsed)
                .map_err(|error| format!("remote MCP url rejected: {error}"))?;
        } else {
            if item
                .get("url")
                .and_then(Value::as_str)
                .is_some_and(|url| !url.trim().is_empty())
            {
                return Err(
                    "`url` is only valid for streamable_http and sse MCP servers".to_string(),
                );
            }
            if let Some(cmd) = item.get("command")
                && cmd.as_str().is_none_or(|c| c.trim().is_empty())
            {
                return Err("stdio MCP server `command` must be a non-empty string".to_string());
            }
        }
    }
    Ok(())
}

/// Files backing the raw config kinds. Production builds resolve them from the
/// environment; tests and embedded hosts layer a [`ConfigRoots`] through an
/// axum `Extension` to redirect every read and write.
#[derive(Debug, Clone)]
pub struct ConfigRoots {
    /// The MCP registry file written by `/api/v1/mcp` and the raw editor.
    pub mcp_file: PathBuf,
    /// Built-in plugin/skill toggle file (`plugins.json`).
    pub plugins_file: PathBuf,
    /// Provider pool file (`providers.toml`).
    pub providers_file: PathBuf,
}

impl ConfigRoots {
    /// Canonical production locations for the three files.
    #[must_use]
    pub fn production() -> Self {
        Self {
            mcp_file: schedule::data_dir().join("mcp.json"),
            plugins_file: extensions::plugins_json_path(),
            providers_file: fcode_provider::config_store::providers_path(),
        }
    }

    /// Use the injected roots, falling back to production paths.
    #[must_use]
    pub fn resolve(roots: Option<Extension<Self>>) -> Self {
        roots.map_or_else(Self::production, |Extension(roots)| roots)
    }

    /// The file backing one kind. The mapping is enum-driven; the kind string
    /// itself is never joined onto a path.
    #[must_use]
    pub fn file_for(&self, kind: ConfigKind) -> &Path {
        match kind {
            ConfigKind::Mcp => &self.mcp_file,
            ConfigKind::Plugins => &self.plugins_file,
            ConfigKind::Providers => &self.providers_file,
        }
    }
}

/// Router fragment for the one-click raw configuration endpoints.
pub fn router() -> Router<Arc<DaemonState>> {
    Router::new().route(
        "/api/v1/config/raw",
        get(raw_get).put(raw_put).post(raw_put),
    )
}

fn api_error(
    status: StatusCode,
    code: &str,
    message: impl Into<String>,
) -> (StatusCode, Json<Value>) {
    (
        status,
        Json(json!({"code": code, "message": message.into()})),
    )
}

fn parse_kind(raw: Option<&str>) -> Result<ConfigKind, (StatusCode, Json<Value>)> {
    raw.and_then(ConfigKind::parse).ok_or_else(|| {
        api_error(
            StatusCode::BAD_REQUEST,
            "invalid_kind",
            "unknown or missing config kind; expected one of mcp, plugins, providers",
        )
    })
}

/// Write `content` atomically with restricted permissions: a sibling temporary
/// file with owner-only permissions on Unix plus rename, so a crashed writer
/// can never leave a half-written or world-readable config file behind.
pub(crate) fn atomic_write(path: &Path, content: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "config file has no parent directory".to_string())?;
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("cannot create config directory: {error}"))?;
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .ok_or_else(|| "config file has no name".to_string())?;
    let temp = parent.join(format!(".{file_name}.tmp-{}", uuid::Uuid::now_v7()));
    let write_res: std::io::Result<()> = (|| {
        use std::io::Write as _;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut file = opts.open(&temp)?;
        file.write_all(content.as_bytes())?;
        file.sync_all()
    })();
    if let Err(error) = write_res {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("cannot write temporary config file: {error}"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Err(error) = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600))
        {
            let _ = std::fs::remove_file(&temp);
            return Err(format!("cannot set permissions on config file: {error}"));
        }
    }
    if let Err(error) = std::fs::rename(&temp, path) {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("cannot replace config file: {error}"));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
struct RawQuery {
    #[serde(default)]
    kind: Option<String>,
}

async fn raw_get(
    roots: Option<Extension<ConfigRoots>>,
    Query(query): Query<RawQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let roots = ConfigRoots::resolve(roots);
    let kind = parse_kind(query.kind.as_deref())?;
    let path = roots.file_for(kind);
    let content = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let defaults = kind.default_content();
            atomic_write(path, defaults).map_err(|message| {
                api_error(StatusCode::INTERNAL_SERVER_ERROR, "config_write", message)
            })?;
            defaults.to_string()
        }
        Err(error) => {
            return Err(api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "config_read",
                error.to_string(),
            ));
        }
    };
    Ok(Json(json!({
        "kind": kind.as_str(),
        "format": kind.format_str(),
        "path": path.display().to_string(),
        "content": content,
    })))
}

#[derive(Debug, Deserialize)]
struct RawPutBody {
    kind: String,
    #[serde(default)]
    content: String,
}

async fn raw_put(
    roots: Option<Extension<ConfigRoots>>,
    Json(body): Json<RawPutBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let roots = ConfigRoots::resolve(roots);
    let kind = parse_kind(Some(&body.kind))?;
    if let Err(message) = kind.validate(&body.content) {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            "invalid_content",
            message,
        ));
    }
    let _plugins_guard = (kind == ConfigKind::Plugins).then(crate::extensions::lock_plugins_json);
    let bytes = body.content.len();
    atomic_write(roots.file_for(kind), &body.content)
        .map_err(|message| api_error(StatusCode::INTERNAL_SERVER_ERROR, "config_write", message))?;
    Ok(Json(
        json!({"kind": kind.as_str(), "saved": true, "bytes": bytes}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_allowlist_is_strict() {
        assert_eq!(ConfigKind::parse("mcp"), Some(ConfigKind::Mcp));
        assert_eq!(ConfigKind::parse("plugins"), Some(ConfigKind::Plugins));
        assert_eq!(ConfigKind::parse("providers"), Some(ConfigKind::Providers));
        for unknown in ["", "MCP", "secrets", "../../etc/passwd", "mcp.json"] {
            assert_eq!(ConfigKind::parse(unknown), None, "{unknown} rejected");
        }
    }

    #[test]
    fn content_validation_gates_every_kind() {
        assert!(
            ConfigKind::Mcp
                .validate("{\n  \"servers\": []\n}\n")
                .is_ok()
        );
        assert!(ConfigKind::Mcp.validate("{\"servers\": {}}").is_err());
        assert!(ConfigKind::Mcp.validate("{\"servers\": [\"x\"]}").is_err());
        assert!(
            ConfigKind::Mcp
                .validate("{\"servers\": [{\"command\": \"x\"}]}")
                .is_err()
        );
        assert!(ConfigKind::Mcp.validate("[1,2]").is_err());
        assert!(
            ConfigKind::Plugins
                .validate("{\n  \"plugins\": {}\n}\n")
                .is_ok()
        );
        assert!(ConfigKind::Plugins.validate("[1]").is_err());
        assert!(ConfigKind::Providers.validate("[providers]\n").is_ok());
        assert!(
            ConfigKind::Providers
                .validate("this = is = not = toml")
                .is_err()
        );
    }
}
