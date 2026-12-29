// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Unified global and workspace-scoped configuration storage.
//!
//! Every persisted file lives strictly inside [`config_dir`]:
//! `FCODE_CONFIG_DIR`, `%APPDATA%\fcode` on Windows, `$XDG_CONFIG_HOME/fcode`,
//! or `~/.config/fcode`: and **never** inside `workspace/.fcode/`. Workspace
//! overrides are stored in
//! `workspaces.toml` under the SHA-256 hex digest of the canonicalized
//! workspace path ([`canonical_workspace_key`]), so opening a repository never
//! writes a byte into it.
//!
//! Files are persisted atomically (write to a sibling temporary file, then
//! rename) with `0600` permissions on Unix, because `providers.toml` may carry
//! inline API keys.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::ProviderError;
use crate::presets::WireKind;

/// Directory that owns every persisted configuration file.
///
/// This is the rule of record for the whole workspace (issue #114); it now
/// delegates to [`fcode_protocol::paths::config_dir`]:
/// 1. `FCODE_CONFIG_DIR`, when set to a non-empty value.
/// 2. On Windows, `%APPDATA%\fcode`, when `APPDATA` is set and non-empty.
/// 3. Elsewhere, `$XDG_CONFIG_HOME/fcode`.
/// 4. `$HOME/.config/fcode`, then `%USERPROFILE%/.config/fcode`.
/// 5. The relative fallback `.config/fcode`.
#[must_use]
pub fn config_dir() -> PathBuf {
    fcode_protocol::paths::config_dir()
}

/// Normalize a non-existent path lexically by resolving against the current
/// directory and collapsing `.` / `..` components without touching disk.
fn normalize_lexical_workspace(workspace: &Path) -> Result<PathBuf, ProviderError> {
    let absolute = std::path::absolute(workspace).map_err(|err| {
        ProviderError::InvalidConfig(format!(
            "cannot resolve workspace path {}: {err}",
            workspace.display()
        ))
    })?;
    let mut prefix = PathBuf::new();
    let mut stack: Vec<std::ffi::OsString> = Vec::new();
    for component in absolute.components() {
        match component {
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {
                prefix.push(component.as_os_str());
            }
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                stack.pop();
            }
            std::path::Component::Normal(part) => stack.push(part.to_os_string()),
        }
    }
    let mut out = prefix;
    for part in stack {
        out.push(part);
    }
    Ok(out)
}

/// Stable lookup key for a workspace: the SHA-256 hex digest of its
/// canonicalized path. Missing paths (`NotFound`, such as fresh clones or
/// offline tests) fall back to a lexically normalized absolute path; denied or
/// otherwise failing canonicalizations return an error rather than falling back
/// to an unnormalized path.
pub fn canonical_workspace_key(workspace: &Path) -> Result<String, ProviderError> {
    let resolved = match workspace.canonicalize() {
        Ok(path) => path,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            normalize_lexical_workspace(workspace)?
        }
        Err(err) => {
            return Err(ProviderError::InvalidConfig(format!(
                "cannot canonically resolve workspace path {}: {err}",
                workspace.display()
            )));
        }
    };
    let raw = resolved.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    #[cfg(windows)]
    let normalized = stripped.replace('\\', "/").to_ascii_lowercase();
    #[cfg(not(windows))]
    let normalized = stripped.to_string();
    let digest = Sha256::digest(normalized.as_bytes());
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Redact a secret for display: short values collapse to `••••`, long values
/// keep their first three and last four characters.
#[must_use]
pub fn mask_secret(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() <= 8 {
        return "••••".to_string();
    }
    let first: String = chars[..3].iter().collect();
    let last: String = chars[chars.len() - 4..].iter().collect();
    format!("{first}••••{last}")
}

fn default_true() -> bool {
    true
}

fn default_one() -> u32 {
    1
}

fn default_locale() -> String {
    "en".to_string()
}

fn default_theme() -> String {
    "dark".to_string()
}

fn default_update_channel() -> String {
    "stable".to_string()
}

fn default_max_agent_steps() -> u32 {
    64
}

/// One API key entry for a stored provider, with rotation metadata.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct StoredKeyEntry {
    /// Stable entry identifier.
    pub id: String,
    /// Human-readable label.
    pub name: String,
    /// Inline secret, kept only inside the `0600` providers document.
    #[serde(default)]
    pub api_key: Option<String>,
    /// Environment variable to read the key from at launch.
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// Whether this key participates in rotation.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Lower priority is tried first.
    #[serde(default = "default_one")]
    pub priority: u32,
    /// Relative pick weight among keys sharing a priority.
    #[serde(default = "default_one")]
    pub weight: u32,
}

/// A user-configured provider exactly as persisted in `providers.toml`.
///
/// Legacy documents that predate multi-key rotation omit every field except
/// `base_url`; each `#[serde(default)]` keeps them loadable unchanged.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct StoredProviderConfig {
    /// API endpoint root.
    pub base_url: String,
    /// Environment variable holding the default credential.
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// Wire label, parsed via [`WireKind::parse`].
    #[serde(default)]
    pub wire: Option<String>,
    /// Chat model identifiers offered by this provider.
    #[serde(default)]
    pub chat_models: Vec<String>,
    /// Image model identifiers offered by this provider.
    #[serde(default)]
    pub image_models: Vec<String>,
    /// Rotation label: `round_robin` or `weighted`.
    #[serde(default)]
    pub rotation: Option<String>,
    /// Base back-off in seconds applied to a failing key.
    #[serde(default)]
    pub cooldown_base_secs: Option<u64>,
    /// Rotating key pool for this provider.
    #[serde(default)]
    pub keys: Vec<StoredKeyEntry>,
    /// Models the user switched on, narrowing the provider list.
    #[serde(default)]
    pub enabled_models: Vec<String>,
    /// Models the user switched off.
    #[serde(default)]
    pub disabled_models: Vec<String>,
    /// Model selected by default when this provider is active.
    #[serde(default)]
    pub default_model: Option<String>,
}

impl StoredProviderConfig {
    /// Parse the persisted wire label. Unknown or missing labels yield `None`.
    #[must_use]
    pub fn wire_kind(&self) -> Option<WireKind> {
        self.wire.as_deref().and_then(WireKind::parse)
    }
}

/// The whole `providers.toml` document.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct ProvidersDocument {
    /// Providers keyed by their configuration name.
    #[serde(default)]
    pub providers: BTreeMap<String, StoredProviderConfig>,
}

/// Workspace-scoped overrides persisted in the **global** `workspaces.toml`,
/// keyed by [`canonical_workspace_key`] so the repository itself stays clean.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct WorkspaceOverride {
    /// Canonical workspace path, kept for human inspection only.
    pub path: String,
    /// Workspace default model, overriding the global default.
    #[serde(default)]
    pub default_model: Option<String>,
    /// Models switched on for this workspace.
    #[serde(default)]
    pub enabled_models: Vec<String>,
    /// Models switched off for this workspace.
    #[serde(default)]
    pub disabled_models: Vec<String>,
    /// Swarm role label → model identifier.
    #[serde(default)]
    pub swarm_role_overrides: BTreeMap<String, String>,
}

/// The whole `workspaces.toml` document.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct WorkspacesDocument {
    /// Overrides keyed by canonical workspace digest.
    #[serde(default)]
    pub workspaces: BTreeMap<String, WorkspaceOverride>,
}

/// Global user preferences persisted in `settings.toml`.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct GlobalSettings {
    /// UI locale (`"en"`, `"tr"`, ...).
    #[serde(default = "default_locale")]
    pub locale: String,
    /// UI theme (`"dark"` or `"light"`).
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Use the formal mascot variant.
    #[serde(default)]
    pub formal_mascot: bool,
    /// Opt-in anonymous telemetry.
    #[serde(default)]
    pub telemetry_enabled: bool,
    /// OTLP collector endpoint used when telemetry is enabled.
    #[serde(default)]
    pub otlp_endpoint: Option<String>,
    /// Opt-in anonymous PostHog usage diagnostics (distinct from local OTLP ledger).
    #[serde(default)]
    pub diagnostics_enabled: bool,
    /// Opt-in anonymous PostHog crash reports. Off by default.
    #[serde(default)]
    pub crash_reports_enabled: bool,
    /// Opt-in background GitHub Releases update check.
    #[serde(default = "default_true")]
    pub update_check_enabled: bool,
    /// Update channel: `"stable"` (default) or opt-in `"rc"` for pre-releases.
    #[serde(default = "default_update_channel")]
    pub update_channel: String,
    /// Download and SHA-256 verify a detected update in the background.
    #[serde(default = "default_true")]
    pub update_auto_download_enabled: bool,
    /// Whether the first-run onboarding wizard has been completed or dismissed.
    #[serde(default)]
    pub onboarding_completed: bool,
    /// Let the swarm pick models per role automatically.
    #[serde(default = "default_true")]
    pub swarm_auto_routing: bool,
    /// Global default model, overridable per workspace.
    #[serde(default)]
    pub default_model: Option<String>,
    /// Global swarm role label → model identifier.
    #[serde(default)]
    pub swarm_role_overrides: BTreeMap<String, String>,
    /// Maximum inference/tool rounds per foreground turn before a graceful
    /// wrap-up pause. Clamped to 4..=512 by the engine.
    #[serde(default = "default_max_agent_steps")]
    pub max_agent_steps: u32,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            locale: default_locale(),
            theme: default_theme(),
            formal_mascot: false,
            telemetry_enabled: false,
            otlp_endpoint: None,
            diagnostics_enabled: false,
            crash_reports_enabled: false,
            update_check_enabled: default_true(),
            update_channel: default_update_channel(),
            update_auto_download_enabled: default_true(),
            onboarding_completed: false,
            swarm_auto_routing: default_true(),
            default_model: None,
            swarm_role_overrides: BTreeMap::new(),
            max_agent_steps: default_max_agent_steps(),
        }
    }
}

/// `config_dir()/providers.toml`.
#[must_use]
pub fn providers_path() -> PathBuf {
    config_dir().join("providers.toml")
}

/// `config_dir()/secrets.env`: operator-owned KEY=VALUE file for provider
/// credentials. Missing files are treated as empty; malformed lines are
/// skipped rather than failing daemon startup.
#[must_use]
pub fn secrets_env_path() -> PathBuf {
    config_dir().join("secrets.env")
}

/// Parse `KEY=VALUE` lines from a `secrets.env` document.
///
/// Blank lines, `#` comments, an optional leading `export `, and matching
/// single/double quotes around the value are accepted. Keys must be valid
/// environment variable names (`[A-Za-z_][A-Za-z0-9_]*`).
#[must_use]
pub fn parse_secrets_env(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim();
        let Some((key, raw_value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty()
            || !key.bytes().enumerate().all(|(index, byte)| {
                if index == 0 {
                    byte.is_ascii_alphabetic() || byte == b'_'
                } else {
                    byte.is_ascii_alphanumeric() || byte == b'_'
                }
            })
        {
            continue;
        }
        let mut value = raw_value.trim().to_string();
        if value.len() >= 2
            && ((value.starts_with('"') && value.ends_with('"'))
                || (value.starts_with('\'') && value.ends_with('\'')))
        {
            value = value[1..value.len() - 1].to_string();
        }
        if value.is_empty() {
            continue;
        }
        out.insert(key.to_string(), value);
    }
    out
}

/// Load `secrets.env` from the active fcode config directory.
#[must_use]
pub fn load_secrets_env() -> BTreeMap<String, String> {
    fs::read_to_string(secrets_env_path())
        .map(|text| parse_secrets_env(&text))
        .unwrap_or_default()
}

/// `config_dir()/workspaces.toml`.
#[must_use]
pub fn workspaces_path() -> PathBuf {
    config_dir().join("workspaces.toml")
}

/// `config_dir()/settings.toml`.
#[must_use]
pub fn settings_path() -> PathBuf {
    config_dir().join("settings.toml")
}

fn io_error(context: &str, err: &std::io::Error) -> ProviderError {
    ProviderError::InvalidConfig(format!("{context}: {err}"))
}

/// Write `contents` to `path` atomically via a same-directory temporary file.
/// On Unix the file is created and finalized with mode `0600`.
fn write_atomic(path: &Path, contents: &str) -> Result<(), ProviderError> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&parent)
        .map_err(|e| io_error(&format!("create {}", parent.display()), &e))?;

    static SEQUENCE: AtomicU32 = AtomicU32::new(0);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "fcode-config.toml".to_string());
    let tmp = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));

    let result = (|| -> Result<(), ProviderError> {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options
            .open(&tmp)
            .map_err(|e| io_error(&format!("create {}", tmp.display()), &e))?;
        file.write_all(contents.as_bytes())
            .map_err(|e| io_error(&format!("write {}", tmp.display()), &e))?;
        file.flush()
            .map_err(|e| io_error(&format!("flush {}", tmp.display()), &e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))
                .map_err(|e| io_error(&format!("chmod {}", tmp.display()), &e))?;
        }
        Ok(())
    })();

    if result.is_ok() {
        fs::rename(&tmp, path)
            .map_err(|e| io_error(&format!("rename to {}", path.display()), &e))?;
        Ok(())
    } else {
        let _ = fs::remove_file(&tmp);
        result
    }
}

/// Load a TOML document, treating a missing file as the default document.
fn load_toml<T: DeserializeOwned + Default>(path: &Path) -> Result<T, ProviderError> {
    match fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text)
            .map_err(|e| ProviderError::InvalidConfig(format!("parse {}: {e}", path.display()))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(err) => Err(io_error(&format!("read {}", path.display()), &err)),
    }
}

fn save_toml<T: Serialize>(path: &Path, value: &T) -> Result<(), ProviderError> {
    let text = toml::to_string_pretty(value)
        .map_err(|e| ProviderError::InvalidConfig(format!("serialize {}: {e}", path.display())))?;
    write_atomic(path, &text)
}

/// Load `providers.toml` from an explicit path.
pub fn load_providers_from(path: &Path) -> Result<ProvidersDocument, ProviderError> {
    load_toml(path)
}

/// Persist `providers.toml` to an explicit path.
pub fn save_providers_to(path: &Path, doc: &ProvidersDocument) -> Result<(), ProviderError> {
    save_toml(path, doc)
}

/// Load `workspaces.toml` from an explicit path.
pub fn load_workspaces_from(path: &Path) -> Result<WorkspacesDocument, ProviderError> {
    load_toml(path)
}

/// Persist `workspaces.toml` to an explicit path.
pub fn save_workspaces_to(path: &Path, doc: &WorkspacesDocument) -> Result<(), ProviderError> {
    save_toml(path, doc)
}

/// Read the override for `workspace` from an explicit `workspaces.toml`.
pub fn get_workspace_override_from(
    path: &Path,
    workspace: &Path,
) -> Result<Option<WorkspaceOverride>, ProviderError> {
    let doc = load_workspaces_from(path)?;
    let key = canonical_workspace_key(workspace)?;
    Ok(doc.workspaces.get(&key).cloned())
}

/// Insert or replace the override for `workspace` in an explicit
/// `workspaces.toml`, leaving every other workspace untouched.
pub fn set_workspace_override_in(
    path: &Path,
    workspace: &Path,
    ov: WorkspaceOverride,
) -> Result<(), ProviderError> {
    let mut doc = load_workspaces_from(path)?;
    let key = canonical_workspace_key(workspace)?;
    doc.workspaces.insert(key, ov);
    save_workspaces_to(path, &doc)
}

/// Load `settings.toml` from an explicit path.
pub fn load_settings_from(path: &Path) -> Result<GlobalSettings, ProviderError> {
    load_toml(path)
}

/// Persist `settings.toml` to an explicit path.
pub fn save_settings_to(path: &Path, settings: &GlobalSettings) -> Result<(), ProviderError> {
    save_toml(path, settings)
}

/// Load `providers.toml` from [`providers_path`].
pub fn load_providers() -> Result<ProvidersDocument, ProviderError> {
    load_providers_from(&providers_path())
}

/// Persist `providers.toml` to [`providers_path`].
pub fn save_providers(doc: &ProvidersDocument) -> Result<(), ProviderError> {
    save_providers_to(&providers_path(), doc)
}

/// Load `workspaces.toml` from [`workspaces_path`].
pub fn load_workspaces() -> Result<WorkspacesDocument, ProviderError> {
    load_workspaces_from(&workspaces_path())
}

/// Persist `workspaces.toml` to [`workspaces_path`].
pub fn save_workspaces(doc: &WorkspacesDocument) -> Result<(), ProviderError> {
    save_workspaces_to(&workspaces_path(), doc)
}

/// Read the override for `workspace` from [`workspaces_path`].
pub fn get_workspace_override(
    workspace: &Path,
) -> Result<Option<WorkspaceOverride>, ProviderError> {
    get_workspace_override_from(&workspaces_path(), workspace)
}

/// Insert or replace the override for `workspace` in [`workspaces_path`].
pub fn set_workspace_override(
    workspace: &Path,
    ov: WorkspaceOverride,
) -> Result<(), ProviderError> {
    set_workspace_override_in(&workspaces_path(), workspace, ov)
}

/// Load `settings.toml` from [`settings_path`].
pub fn load_settings() -> Result<GlobalSettings, ProviderError> {
    load_settings_from(&settings_path())
}

/// Persist `settings.toml` to [`settings_path`].
pub fn save_settings(settings: &GlobalSettings) -> Result<(), ProviderError> {
    save_settings_to(&settings_path(), settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn secrets_env_parses_export_quotes_comments_and_invalid_lines() {
        let parsed = parse_secrets_env(
            "# comment\n\nexport FCODE_TEST_KEY=sk-demo-123\nQUOTED=\"value with spaces\"\nSINGLE='abc'\nINVALID LINE\n=empty\nEMPTY=\n",
        );
        assert_eq!(
            parsed.get("FCODE_TEST_KEY").map(String::as_str),
            Some("sk-demo-123")
        );
        assert_eq!(
            parsed.get("QUOTED").map(String::as_str),
            Some("value with spaces")
        );
        assert_eq!(parsed.get("SINGLE").map(String::as_str), Some("abc"));
        assert!(!parsed.contains_key("EMPTY"));
        assert_eq!(parsed.len(), 3);
    }

    #[test]
    fn config_dir_follows_documented_precedence() {
        let dir = config_dir();
        let env_dir = std::env::var_os("FCODE_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        #[cfg(windows)]
        let fallback = std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(|a| PathBuf::from(a).join("fcode"));
        #[cfg(not(windows))]
        let fallback = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(|h| PathBuf::from(h).join(".config").join("fcode"));
        if let Some(expected) = env_dir.or(fallback) {
            assert_eq!(dir, expected);
        } else {
            assert!(dir.ends_with(Path::new(".config").join("fcode")));
        }
    }

    #[test]
    fn config_dir_is_the_workspace_wide_resolver() {
        // Issue #114: `fcode-provider`'s rule became the single config folder
        // rule for every surface; the provider must keep returning it exactly.
        assert_eq!(config_dir(), fcode_protocol::paths::config_dir());
        let app = format!(
            "fcode{}",
            fcode_protocol::profile::active_profile().dir_suffix()
        );
        let expected = std::env::var_os("FCODE_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let platform_base = if cfg!(windows) {
                    std::env::var_os("APPDATA")
                } else {
                    std::env::var_os("XDG_CONFIG_HOME")
                };
                if let Some(base) = platform_base.filter(|v| !v.is_empty()) {
                    return PathBuf::from(base).join(&app);
                }
                for home_var in ["HOME", "USERPROFILE"] {
                    if let Some(home) = std::env::var_os(home_var).filter(|v| !v.is_empty()) {
                        return PathBuf::from(home).join(".config").join(&app);
                    }
                }
                PathBuf::from(".config").join(&app)
            });
        assert_eq!(config_dir(), expected);
    }

    #[test]
    fn default_paths_live_strictly_under_config_dir() {
        let base = config_dir();
        assert_eq!(providers_path(), base.join("providers.toml"));
        assert_eq!(workspaces_path(), base.join("workspaces.toml"));
        assert_eq!(settings_path(), base.join("settings.toml"));
    }

    #[test]
    fn canonical_workspace_key_is_stable_and_unique() {
        let dir = TempDir::new().expect("tempdir");
        let key = canonical_workspace_key(dir.path()).expect("existing dir key");
        assert_eq!(key.len(), 64);
        assert!(key.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(
            key,
            canonical_workspace_key(dir.path()).expect("repeat existing")
        );
        let missing =
            canonical_workspace_key(Path::new("/nonexistent/fcode/workspace")).expect("missing");
        assert_ne!(key, missing);
        assert_eq!(
            missing,
            canonical_workspace_key(Path::new("/nonexistent/fcode/a/../workspace"))
                .expect("normalized missing")
        );
    }

    #[test]
    fn mask_secret_hides_short_and_shows_edges_of_long_values() {
        assert_eq!(mask_secret(""), "••••");
        assert_eq!(mask_secret("12345678"), "••••");
        assert_eq!(mask_secret("123456789"), "123••••6789");
        assert_eq!(mask_secret("tk-or-v1-abcdefghijklmnop"), "tk-••••mnop");
    }

    #[test]
    fn legacy_providers_toml_without_keys_still_loads() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("providers.toml");
        fs::write(
            &path,
            r#"
[providers.openrouter]
base_url = "https://openrouter.ai/api/v1"
api_key_env = "OPENROUTER_API_KEY"
chat_models = ["acme/model-a", "acme/model-b"]

[providers.moonshot]
base_url = "https://api.moonshot.cn/v1"
wire = "openai_chat"
"#,
        )
        .expect("write legacy fixture");

        let doc = load_providers_from(&path).expect("legacy document loads");
        assert_eq!(doc.providers.len(), 2);
        let legacy = &doc.providers["openrouter"];
        assert_eq!(legacy.base_url, "https://openrouter.ai/api/v1");
        assert_eq!(legacy.api_key_env.as_deref(), Some("OPENROUTER_API_KEY"));
        assert_eq!(legacy.chat_models.len(), 2);
        assert!(legacy.keys.is_empty());
        assert!(legacy.enabled_models.is_empty());
        assert!(legacy.default_model.is_none());
        assert!(legacy.wire_kind().is_none());
        assert_eq!(
            doc.providers["moonshot"].wire_kind(),
            Some(WireKind::OpenAiChat)
        );
    }

    #[test]
    fn multi_key_provider_round_trips_atomically() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("providers.toml");

        let mut doc = ProvidersDocument::default();
        doc.providers.insert(
            "example".to_string(),
            StoredProviderConfig {
                base_url: "https://api.example.test/v1".to_string(),
                api_key_env: Some("EXAMPLE_API_KEY".to_string()),
                wire: Some("openai_chat".to_string()),
                chat_models: vec!["example/mini".to_string(), "example/max".to_string()],
                image_models: vec!["example/vision".to_string()],
                rotation: Some("weighted".to_string()),
                cooldown_base_secs: Some(30),
                keys: vec![
                    StoredKeyEntry {
                        id: "key-1".to_string(),
                        name: "primary".to_string(),
                        api_key: Some("tk-primary-1234567890".to_string()),
                        api_key_env: Some("EXAMPLE_KEY_1".to_string()),
                        enabled: true,
                        priority: 1,
                        weight: 3,
                    },
                    StoredKeyEntry {
                        id: "key-2".to_string(),
                        name: "backup".to_string(),
                        api_key: None,
                        api_key_env: Some("EXAMPLE_KEY_2".to_string()),
                        enabled: false,
                        priority: 2,
                        weight: 1,
                    },
                ],
                enabled_models: vec!["example/mini".to_string()],
                disabled_models: vec!["example/max".to_string()],
                default_model: Some("example/mini".to_string()),
            },
        );

        save_providers_to(&path, &doc).expect("first save");
        save_providers_to(&path, &doc).expect("atomic overwrite of existing file");
        let loaded = load_providers_from(&path).expect("reload");
        assert_eq!(
            serde_json::to_value(&loaded).expect("serialize loaded"),
            serde_json::to_value(&doc).expect("serialize original"),
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&path).expect("metadata").permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "providers.toml must be owner-only");
        }
    }

    #[test]
    fn workspace_override_lives_globally_and_never_touches_the_repo() {
        let cfg = TempDir::new().expect("config tempdir");
        let ws = TempDir::new().expect("workspace tempdir");
        let path = cfg.path().join("workspaces.toml");

        let ov = WorkspaceOverride {
            path: ws.path().display().to_string(),
            default_model: Some("example/mini".to_string()),
            enabled_models: vec!["example/mini".to_string()],
            disabled_models: vec!["example/max".to_string()],
            swarm_role_overrides: BTreeMap::from([(
                "orchestrator".to_string(),
                "example/max".to_string(),
            )]),
        };
        set_workspace_override_in(&path, ws.path(), ov).expect("store override");

        assert!(
            !ws.path().join(".fcode").exists(),
            "config storage must never create workspace/.fcode"
        );
        assert_eq!(
            fs::read_dir(ws.path()).expect("workspace listing").count(),
            0,
            "workspace must contain zero new entries"
        );

        let got = get_workspace_override_from(&path, ws.path())
            .expect("load")
            .expect("override present");
        assert_eq!(got.default_model.as_deref(), Some("example/mini"));
        assert_eq!(got.enabled_models, ["example/mini"]);
        assert_eq!(got.disabled_models, ["example/max"]);
        assert_eq!(got.swarm_role_overrides["orchestrator"], "example/max");

        let other = TempDir::new().expect("other workspace");
        assert!(
            get_workspace_override_from(&path, other.path())
                .expect("load other")
                .is_none()
        );

        let doc = load_workspaces_from(&path).expect("document");
        assert_eq!(doc.workspaces.len(), 1);
        assert!(
            doc.workspaces
                .contains_key(&canonical_workspace_key(ws.path()).expect("workspace key"))
        );
        assert!(!cfg.path().join("providers.toml").exists());
    }

    #[test]
    fn global_settings_default_to_en_and_round_trip_tr() {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("settings.toml");

        let defaults = load_settings_from(&path).expect("missing file yields defaults");
        assert_eq!(defaults.locale, "en");
        assert_eq!(defaults.theme, "dark");
        assert!(!defaults.formal_mascot);
        assert!(!defaults.telemetry_enabled);
        assert!(defaults.otlp_endpoint.is_none());
        assert!(defaults.swarm_auto_routing);
        assert!(defaults.default_model.is_none());
        assert!(defaults.swarm_role_overrides.is_empty());

        let settings = GlobalSettings {
            locale: "tr".to_string(),
            telemetry_enabled: true,
            otlp_endpoint: Some("http://127.0.0.1:4318".to_string()),
            default_model: Some("example/mini".to_string()),
            swarm_role_overrides: BTreeMap::from([(
                "fast_scout".to_string(),
                "example/mini".to_string(),
            )]),
            ..GlobalSettings::default()
        };
        save_settings_to(&path, &settings).expect("save tr settings");
        let loaded = load_settings_from(&path).expect("reload tr settings");
        assert_eq!(loaded.locale, "tr");
        assert_eq!(loaded.theme, "dark");
        assert!(loaded.telemetry_enabled);
        assert!(loaded.swarm_auto_routing);
        assert_eq!(
            loaded.otlp_endpoint.as_deref(),
            Some("http://127.0.0.1:4318")
        );
        assert_eq!(loaded.default_model.as_deref(), Some("example/mini"));
        assert_eq!(loaded.swarm_role_overrides["fast_scout"], "example/mini");
    }

    #[test]
    fn update_defaults_are_stable_channel_with_auto_download() {
        let defaults = GlobalSettings::default();
        assert_eq!(defaults.update_channel, "stable");
        assert!(defaults.update_auto_download_enabled);
        assert!(defaults.update_check_enabled);
    }
}
