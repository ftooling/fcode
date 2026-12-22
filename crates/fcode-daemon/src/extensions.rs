// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Extensibility surfaces shared by the CLI and Desktop bridge: skills,
//! declarative plugins, connector templates, recent workspaces, and
//! reproducible micro-benchmarks.
//!
//! Every remote install is pinned to a full 40-character commit SHA. A branch
//! or tag name is rejected so a mutable upstream cannot change what runs on the
//! next launch.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use sha2::{Digest, Sha256};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::schedule;

/// Maximum accepted manifest size (256 KiB).
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

/// `~/.config/fcode`, or `%APPDATA%\fcode` on Windows.
#[must_use]
pub fn config_dir() -> PathBuf {
    if let Ok(path) = std::env::var("FCODE_CONFIG_DIR") {
        return PathBuf::from(path);
    }
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("fcode");
        }
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("fcode")
}

/// One discovered skill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skill {
    /// Directory name.
    pub name: String,
    /// Short description from the front matter or first heading.
    pub description: String,
    /// `SKILL.md` path.
    pub path: String,
    /// `workspace`, `user`, `installed`, or `builtin`.
    pub scope: String,
    /// Built-in skills ship inside the daemon binary.
    #[serde(default)]
    pub builtin: bool,
    /// Slash command that invokes the skill, when it has one (`/swarm`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Whether the skill is enabled (built-ins toggle via `plugins.json`).
    #[serde(default = "skill_enabled")]
    pub enabled: bool,
}

fn skill_enabled() -> bool {
    true
}

/// Description shared by the built-in `/swarm` skill and plugin entries.
pub const SWARM_DESCRIPTION: &str = "Run autonomous parallel specialist subagents \
on complex multi-file tasks or invoke manually with /swarm <goal>.";

/// `plugins.json` path: the user-facing toggle file for built-in plugins and
/// skills (also editable through `PUT /api/v1/config/raw?kind=plugins`).
#[must_use]
pub fn plugins_json_path() -> PathBuf {
    config_dir().join("plugins.json")
}

/// Whether a built-in feature is enabled by the optional toggle inside
/// `plugins.json`. A missing file, missing entry, or unparsable document
/// defaults to enabled; both `{"plugins": {"x": false}}` and
/// `{"plugins": {"x": {"enabled": false}}}` forms are honored.
#[must_use]
pub fn builtin_feature_enabled(plugins_json: &Path, name: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(plugins_json) else {
        return true;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return true;
    };
    match &value["plugins"][name] {
        Value::Bool(flag) => *flag,
        Value::Object(entry) => entry
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        _ => true,
    }
}

/// The built-in `/swarm` skill entry.
#[must_use]
pub fn builtin_swarm_skill(plugins_json: &Path) -> Skill {
    Skill {
        name: "swarm".to_string(),
        description: SWARM_DESCRIPTION.to_string(),
        path: String::new(),
        scope: "builtin".to_string(),
        builtin: true,
        command: Some("/swarm".to_string()),
        enabled: builtin_feature_enabled(plugins_json, "swarm"),
    }
}

/// The built-in `/swarm` plugin entry for the plugins overview.
#[must_use]
pub fn builtin_swarm_plugin(plugins_json: &Path) -> Value {
    json!({
        "name": "swarm",
        "builtin": true,
        "scope": "builtin",
        "command": "/swarm",
        "enabled": builtin_feature_enabled(plugins_json, "swarm"),
        "description": SWARM_DESCRIPTION,
    })
}

/// One skill root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillRoot {
    /// Root directory containing `<name>/SKILL.md`.
    pub path: String,
    /// Scope label (`workspace` or `global`).
    pub scope: String,
}

/// Render a path for API/UI payloads without exposing the home directory
/// prefix (the host username never leaves the daemon in display strings).
#[must_use]
pub fn display_path(path: &Path) -> String {
    let normalized = fcode_protocol::normalize_display_path(&path.to_string_lossy());
    for home_var in ["HOME", "USERPROFILE"] {
        if let Ok(home) = std::env::var(home_var)
            && !home.is_empty()
        {
            let home = fcode_protocol::normalize_display_path(&home);
            let prefix = home.trim_end_matches(['/', '\\']);
            if normalized == prefix {
                return "~".to_string();
            }
            if let Some(rest) = normalized
                .strip_prefix(&format!("{prefix}/"))
                .or_else(|| normalized.strip_prefix(&format!("{prefix}\\")))
            {
                return format!("~/{rest}");
            }
        }
    }
    normalized
}

/// Workspace and global skill roots in precedence order.
///
/// `.fcode/skills/` is the canonical workspace root. `.agents/skills/` is kept
/// as a read-compatible legacy root, and `~/.config/fcode/skills/` holds global
/// capabilities.
#[must_use]
pub fn skill_roots(workspace: &Path) -> Vec<SkillRoot> {
    vec![
        SkillRoot {
            path: workspace
                .join(".fcode")
                .join("skills")
                .display()
                .to_string(),
            scope: "workspace".to_string(),
        },
        SkillRoot {
            path: workspace
                .join(".agents")
                .join("skills")
                .display()
                .to_string(),
            scope: "workspace".to_string(),
        },
        SkillRoot {
            path: config_dir().join("skills").display().to_string(),
            scope: "global".to_string(),
        },
    ]
}

/// Redacted skill roots safe to include in API/UI payloads.
#[must_use]
pub fn skill_roots_display(workspace: &Path) -> Vec<SkillRoot> {
    skill_roots(workspace)
        .into_iter()
        .map(|root| SkillRoot {
            path: display_path(Path::new(&root.path)),
            scope: root.scope,
        })
        .collect()
}

/// Skill discovery under workspace and global roots, plus built-in skills.
#[must_use]
pub fn discover_skills(workspace: &Path) -> Vec<Skill> {
    discover_skills_from(workspace, &plugins_json_path())
}

fn skill_toggle_enabled(plugins_json: &Path, name: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(plugins_json) else {
        return true;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return true;
    };
    match &value["skills"][name] {
        Value::Bool(flag) => *flag,
        Value::Object(entry) => entry
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        _ => true,
    }
}

/// Skill discovery with an explicit `plugins.json` so embedded hosts and tests
/// can resolve built-in and file-skill toggles from an isolated directory.
#[must_use]
pub fn discover_skills_from(workspace: &Path, plugins_json: &Path) -> Vec<Skill> {
    let mut skills = vec![builtin_swarm_skill(plugins_json)];
    for root in skill_roots(workspace) {
        let root_path = PathBuf::from(&root.path);
        let Ok(entries) = std::fs::read_dir(&root_path) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let file = entry.path().join("SKILL.md");
            if !file.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if validate_skill_name(&name).is_err() {
                continue;
            }
            let description = std::fs::read_to_string(&file)
                .ok()
                .map(|text| skill_description(&text))
                .unwrap_or_default();
            skills.push(Skill {
                name: name.clone(),
                description,
                path: display_path(&file),
                scope: root.scope.clone(),
                builtin: false,
                command: None,
                enabled: skill_toggle_enabled(plugins_json, &name),
            });
        }
    }
    skills.sort_by(|left, right| left.name.cmp(&right.name));
    // A stable sort keeps the built-in entry first among equal names, so a
    // workspace or global directory can never shadow or duplicate a built-in skill.
    skills.dedup_by(|left, right| left.name == right.name);
    skills
}

fn validate_skill_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 48
        || name == "."
        || name == ".."
        || name.starts_with('.')
        || !name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
    {
        return Err("skill name must be lowercase [a-z0-9_-], 1..=48 bytes".to_string());
    }
    Ok(())
}

/// Persist a skill enabled/disabled toggle in `plugins.json`.
///
/// Built-in `/swarm` uses the existing `plugins.swarm` key for backwards
/// compatibility; file skills use `skills.<name>`.
///
/// # Errors
///
/// Returns an error for an invalid name, unreadable/corrupt `plugins.json`, or
/// a failed atomic write.
static PLUGINS_JSON_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Serialize `plugins.json` read-modify-write operations with raw config edits.
pub(crate) fn lock_plugins_json() -> std::sync::MutexGuard<'static, ()> {
    PLUGINS_JSON_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn set_skill_enabled(
    workspace: &Path,
    plugins_json: &Path,
    name: &str,
    enabled: bool,
) -> Result<(), String> {
    validate_skill_name(name)?;
    let _guard = lock_plugins_json();
    let skills = discover_skills_from(workspace, plugins_json);
    if !skills.iter().any(|skill| skill.name == name) {
        return Err(format!("skill `{name}` is not installed"));
    }
    let mut document = if plugins_json.exists() {
        let text = std::fs::read_to_string(plugins_json).map_err(|error| error.to_string())?;
        serde_json::from_str::<Value>(&text)
            .map_err(|error| format!("plugins.json must be valid JSON: {error}"))?
    } else {
        json!({"plugins": {}})
    };
    if !document.is_object() {
        return Err("plugins.json must be a JSON object".to_string());
    }
    let root = document
        .as_object_mut()
        .ok_or_else(|| "plugins.json must be a JSON object".to_string())?;
    let section = if name == "swarm" { "plugins" } else { "skills" };
    let map = root
        .entry(section)
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| format!("plugins.json `{section}` must be an object"))?;
    map.insert(name.to_string(), Value::Bool(enabled));
    let text = serde_json::to_string_pretty(&document).map_err(|error| error.to_string())?;
    crate::config_raw::atomic_write(plugins_json, &format!("{text}\n"))
}

/// Scaffold a new `SKILL.md` under the workspace or global skills root.
///
/// # Errors
///
/// Returns an error for an invalid name, an existing directory, or a write
/// failure.
pub fn scaffold_skill(
    workspace: Option<&Path>,
    name: &str,
    description: &str,
) -> Result<PathBuf, String> {
    validate_skill_name(name)?;
    let root = workspace.map_or_else(
        || config_dir().join("skills"),
        |path| path.join(".fcode").join("skills"),
    );
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let directory = root.join(name);
    if !directory.starts_with(&root) {
        return Err("skill destination escapes the skills root".to_string());
    }
    if directory.exists() {
        return Err(format!("skill `{name}` already exists"));
    }
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let clean_description = description
        .trim()
        .chars()
        .filter(|character| !character.is_control())
        .collect::<String>();
    let escaped_description = clean_description.replace('\\', "\\\\").replace('"', "\\\"");
    let body = format!(
        "---\nname: {name}\ndescription: \"{escaped_description}\"\n---\n\n# {name}\n\n{clean_description}\n"
    );
    let file = directory.join("SKILL.md");
    std::fs::write(&file, body).map_err(|error| error.to_string())?;
    Ok(file)
}

fn skill_description(text: &str) -> String {
    let mut in_front_matter = false;
    for line in text.lines().take(40) {
        let trimmed = line.trim();
        if trimmed == "---" {
            in_front_matter = !in_front_matter;
            continue;
        }
        if in_front_matter && let Some(value) = trimmed.strip_prefix("description:") {
            return value.trim().trim_matches('"').to_string();
        }
        if !in_front_matter && let Some(value) = trimmed.strip_prefix("# ") {
            return value.trim().to_string();
        }
    }
    String::new()
}

/// Validate a remote Git URL and a full commit SHA.
///
/// # Errors
///
/// Returns a message for a non-HTTPS URL or a SHA that is not exactly 40 hex
/// characters.
pub fn validate_pinned_source(url: &str, pin: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("remote source must be an https:// Git URL".to_string());
    }
    if url.contains(char::is_whitespace) || url.contains("..") {
        return Err("remote source contains forbidden characters".to_string());
    }
    if pin.len() != 40 || !pin.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("--pin must be a full 40-character commit SHA".to_string());
    }
    Ok(())
}

fn repository_name(url: &str) -> Result<String, String> {
    let last = url
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .trim_end_matches(".git")
        .to_string();
    if last.is_empty()
        || last.len() > 64
        || matches!(last.as_str(), "." | "..")
        || last.starts_with('.')
        || !last
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err("cannot derive a safe directory name from the remote URL".to_string());
    }
    Ok(last)
}

fn reject_symlinks(root: &Path) -> Result<(), String> {
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|error| format!("cannot inspect staged repository: {error}"))?;
        if meta.file_type().is_symlink() {
            return Err("pinned repository contains a symlink; refusing to install".to_string());
        }
        if meta.is_dir() {
            for entry in std::fs::read_dir(&path)
                .map_err(|error| format!("cannot read staged repository: {error}"))?
            {
                let entry = entry.map_err(|error| error.to_string())?;
                stack.push(entry.path());
            }
        }
    }
    Ok(())
}

fn staging_destination(root: &Path, name: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    root.join(format!(".{name}.staging-{}-{nonce}", std::process::id()))
}

fn clone_pinned(url: &str, pin: &str, destination: &Path) -> Result<(), String> {
    validate_pinned_source(url, pin)?;
    if destination.exists() {
        return Err(format!("{} already exists", destination.display()));
    }
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let clone = Command::new("git")
        .arg("clone")
        .arg("--quiet")
        .arg("--no-checkout")
        .arg(url)
        .arg(destination)
        .status()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if !clone.success() {
        return Err("git clone failed".to_string());
    }
    let checkout = Command::new("git")
        .arg("-C")
        .arg(destination)
        .arg("checkout")
        .arg("--quiet")
        .arg(pin)
        .status()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if !checkout.success() {
        let _ = std::fs::remove_dir_all(destination);
        return Err("the pinned commit is not present in the remote".to_string());
    }
    let head = Command::new("git")
        .arg("-C")
        .arg(destination)
        .arg("rev-parse")
        .arg("HEAD")
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    let observed = String::from_utf8_lossy(&head.stdout).trim().to_string();
    if !head.status.success() || observed != pin {
        let _ = std::fs::remove_dir_all(destination);
        return Err("checkout did not land on the pinned commit".to_string());
    }
    // Drop remote metadata: later updates must go through a fresh pinned install.
    let _ = std::fs::remove_dir_all(destination.join(".git"));
    Ok(())
}

/// Install a skill from a pinned Git repository.
///
/// # Errors
///
/// Returns a validation or Git error.
pub fn install_skill(url: &str, pin: &str, workspace: Option<&Path>) -> Result<PathBuf, String> {
    install_skill_verified(url, pin, workspace, None, None)
}

/// Compute lowercase SHA-256 hex of one file.
///
/// # Errors
///
/// Returns an I/O error when the file cannot be read.
pub fn sha256_file_hex(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    let digest = Sha256::digest(&bytes);
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn normalized_sha256(raw: &str) -> Result<String, String> {
    let value = raw.trim().to_ascii_lowercase();
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("sha256 pin must be 64 hexadecimal characters".to_string());
    }
    Ok(value)
}

fn front_matter_value(text: &str, key: &str) -> Option<String> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    for line in lines {
        let line = line.trim();
        if line == "---" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.trim() == key
        {
            return Some(value.trim().trim_matches(['"', '\'']).to_string());
        }
    }
    None
}

fn verify_skill_pin(
    destination: &Path,
    expected_version: Option<&str>,
    expected_sha256: Option<&str>,
) -> Result<(), String> {
    let skill_file = destination.join("SKILL.md");
    if let Some(expected) = expected_sha256 {
        let expected = normalized_sha256(expected)?;
        let actual = sha256_file_hex(&skill_file)?;
        if actual != expected {
            return Err(format!(
                "SKILL.md sha256 mismatch: expected {expected}, got {actual}"
            ));
        }
    }
    if let Some(expected) = expected_version {
        let text = std::fs::read_to_string(&skill_file).map_err(|e| e.to_string())?;
        let actual = front_matter_value(&text, "version").unwrap_or_default();
        if actual != expected {
            return Err(format!(
                "SKILL.md version mismatch: expected {expected}, got {}",
                if actual.is_empty() {
                    "none"
                } else {
                    actual.as_str()
                }
            ));
        }
    }
    Ok(())
}

fn verify_plugin_pin(
    destination: &Path,
    expected_version: Option<&str>,
    expected_sha256: Option<&str>,
) -> Result<(), String> {
    let manifest_path = destination.join("fcode-plugin.toml");
    if let Some(expected) = expected_sha256 {
        let expected = normalized_sha256(expected)?;
        let actual = sha256_file_hex(&manifest_path)?;
        if actual != expected {
            return Err(format!(
                "fcode-plugin.toml sha256 mismatch: expected {expected}, got {actual}"
            ));
        }
    }
    if let Some(expected) = expected_version {
        let manifest = parse_plugin_manifest(
            &std::fs::read_to_string(&manifest_path).map_err(|e| e.to_string())?,
        )?;
        if manifest.version != expected {
            return Err(format!(
                "plugin version mismatch: expected {expected}, got {}",
                if manifest.version.is_empty() {
                    "none"
                } else {
                    manifest.version.as_str()
                }
            ));
        }
    }
    Ok(())
}

/// Install a skill with optional version and SHA-256 pin verification.
///
/// # Errors
///
/// Returns a validation or Git error.
pub fn install_skill_verified(
    url: &str,
    pin: &str,
    workspace: Option<&Path>,
    expected_version: Option<&str>,
    expected_sha256: Option<&str>,
) -> Result<PathBuf, String> {
    let name = repository_name(url)?;
    let root = workspace.map_or_else(
        || config_dir().join("skills"),
        |path| path.join(".fcode").join("skills"),
    );
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let destination = root.join(&name);
    if !destination.starts_with(&root) {
        return Err("skill destination escapes the skills root".to_string());
    }
    if destination.exists() {
        return Err(format!("{} already exists", destination.display()));
    }
    let staging = staging_destination(&root, &name);
    if let Err(error) = clone_pinned(url, pin, &staging) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    if let Err(error) = reject_symlinks(&staging) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    let skill_file = staging.join("SKILL.md");
    if !skill_file.is_file() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err("the repository does not contain SKILL.md at its root".to_string());
    }
    if let Err(error) = verify_skill_pin(&staging, expected_version, expected_sha256) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&staging, &destination) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("install finalization failed: {error}"));
    }
    Ok(destination)
}

/// A command declared by a plugin manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginCommand {
    /// Slash-style command name without the leading slash.
    pub name: String,
    /// Human-readable description.
    #[serde(default)]
    pub description: String,
    /// Executable to run.
    pub executable: String,
    /// Fixed arguments.
    #[serde(default)]
    pub args: Vec<String>,
}

/// Declarative plugin manifest (`fcode-plugin.toml`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginManifest {
    /// Stable plugin id.
    pub name: String,
    /// Semver string.
    #[serde(default)]
    pub version: String,
    /// Description.
    #[serde(default)]
    pub description: String,
    /// Capabilities the plugin requests: `process`, `files`, `network`.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Declared commands.
    #[serde(default)]
    pub commands: Vec<PluginCommand>,
    /// Declared model-callable tools (validated by `fcode-plugin`).
    #[serde(default)]
    pub tools: Vec<Value>,
    /// Declared MCP bridges (validated by `fcode-plugin`).
    #[serde(default)]
    pub mcp_bridges: Vec<Value>,
}

/// One installed plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plugin {
    /// Manifest.
    pub manifest: PluginManifest,
    /// Install directory.
    pub path: String,
    /// `workspace` or `user`.
    pub scope: String,
    /// Whether `fcode plugins enable` has enabled it.
    pub enabled: bool,
}

/// Parse and validate a plugin manifest.
///
/// # Errors
///
/// Returns a message for oversized TOML, missing names, unknown capabilities, or
/// unsafe executable names.
pub fn parse_plugin_manifest(text: &str) -> Result<PluginManifest, String> {
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err("plugin manifest is larger than 256 KiB".to_string());
    }
    let manifest: PluginManifest =
        toml::from_str(text).map_err(|error| format!("plugin manifest: {error}"))?;
    if manifest.name.is_empty()
        || manifest.name.len() > 48
        || !manifest.name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
    {
        return Err("plugin name must be lowercase [a-z0-9_-], 1..=48 bytes".to_string());
    }
    for capability in &manifest.capabilities {
        if !matches!(
            capability.as_str(),
            "process"
                | "files"
                | "network"
                | "tools.register"
                | "commands.register"
                | "middleware.tool"
                | "ui.settings"
                | "automation.trigger"
                | "mcp.bridge"
        ) {
            return Err(format!("unknown plugin capability `{capability}`"));
        }
    }
    for command in &manifest.commands {
        let name = command.name.trim().trim_start_matches('/');
        if name.is_empty()
            || !name.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
            })
        {
            return Err("plugin command names must be lowercase [a-z0-9_-]".to_string());
        }
        if command.executable.contains("..")
            || command.executable.contains('/')
            || command.executable.contains('\\')
        {
            return Err("plugin executables must be bare program names".to_string());
        }
    }
    Ok(manifest)
}

/// Discover plugin manifests under workspace and user roots.
#[must_use]
pub fn discover_plugins(workspace: &Path) -> Vec<Plugin> {
    let roots = [
        (workspace.join(".fcode").join("plugins"), "workspace"),
        (config_dir().join("plugins"), "user"),
    ];
    let enabled = load_plugin_state();
    let mut plugins = Vec::new();
    for (root, scope) in roots {
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let manifest_path = entry.path().join("fcode-plugin.toml");
            let Ok(text) = std::fs::read_to_string(&manifest_path) else {
                continue;
            };
            let Ok(manifest) = parse_plugin_manifest(&text) else {
                continue;
            };
            let name = manifest.name.clone();
            plugins.push(Plugin {
                enabled: enabled.iter().any(|item| item == &name),
                manifest,
                path: display_path(&entry.path()),
                scope: scope.to_string(),
            });
        }
    }
    plugins.sort_by(|left, right| left.manifest.name.cmp(&right.manifest.name));
    plugins
}

fn plugin_state_path() -> PathBuf {
    config_dir().join("plugins-enabled.json")
}

fn load_plugin_state() -> Vec<String> {
    std::fs::read_to_string(plugin_state_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            value["enabled"].as_array().map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn save_plugin_state(enabled: &[String]) -> Result<(), String> {
    let path = plugin_state_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(
        path,
        serde_json::to_string_pretty(&json!({"enabled": enabled}))
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}

/// Enable or disable a discovered plugin.
///
/// # Errors
///
/// Returns an error when the plugin is not installed or the state file cannot
/// be written.
pub fn set_plugin_enabled(workspace: &Path, name: &str, enabled: bool) -> Result<(), String> {
    let plugins = discover_plugins(workspace);
    if !plugins.iter().any(|plugin| plugin.manifest.name == name) {
        return Err(format!("plugin `{name}` is not installed"));
    }
    let mut state = load_plugin_state();
    state.retain(|item| item != name);
    if enabled {
        state.push(name.to_string());
    }
    save_plugin_state(&state)
}

/// Install a plugin from a pinned Git repository.
///
/// # Errors
///
/// Returns a validation or Git error.
pub fn install_plugin(url: &str, pin: &str, workspace: Option<&Path>) -> Result<PathBuf, String> {
    install_plugin_verified(url, pin, workspace, None, None)
}

/// Install a plugin with optional version and SHA-256 pin verification.
///
/// # Errors
///
/// Returns a validation or Git error.
pub fn install_plugin_verified(
    url: &str,
    pin: &str,
    workspace: Option<&Path>,
    expected_version: Option<&str>,
    expected_sha256: Option<&str>,
) -> Result<PathBuf, String> {
    let name = repository_name(url)?;
    let root = workspace.map_or_else(
        || config_dir().join("plugins"),
        |path| path.join(".fcode").join("plugins"),
    );
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    let destination = root.join(&name);
    if !destination.starts_with(&root) {
        return Err("plugin destination escapes the plugins root".to_string());
    }
    if destination.exists() {
        return Err(format!("{} already exists", destination.display()));
    }
    let staging = staging_destination(&root, &name);
    if let Err(error) = clone_pinned(url, pin, &staging) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    if let Err(error) = reject_symlinks(&staging) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    let manifest_path = staging.join("fcode-plugin.toml");
    let parsed = std::fs::read_to_string(&manifest_path)
        .map_err(|error| format!("fcode-plugin.toml: {error}"))
        .and_then(|text| {
            let manifest = parse_plugin_manifest(&text)?;
            // Full Cordis manifest validation catches tools/middleware/MCP issues.
            fcode_plugin::parse_manifest(&text).map_err(|error| error.to_string())?;
            Ok(manifest)
        });
    if let Err(error) = parsed {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    if let Err(error) = verify_plugin_pin(&staging, expected_version, expected_sha256) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    if let Err(error) = std::fs::rename(&staging, &destination) {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(format!("install finalization failed: {error}"));
    }
    Ok(destination)
}

/// One built-in connector template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connector {
    /// Template id.
    pub name: &'static str,
    /// What it connects to.
    pub description: &'static str,
    /// MCP server command.
    pub command: &'static str,
    /// Required environment variable, if any.
    pub env: &'static str,
}

/// Built-in connector templates. Credentials are read from the environment at
/// runtime; no secret is written into `mcp.json`.
pub const CONNECTORS: &[Connector] = &[
    Connector {
        name: "github",
        description: "GitHub repositories, issues and pull requests",
        command: "npx -y @modelcontextprotocol/server-github",
        env: "GITHUB_PERSONAL_ACCESS_TOKEN",
    },
    Connector {
        name: "exa",
        description: "Exa neural web search",
        command: "npx -y exa-mcp-server",
        env: "EXA_API_KEY",
    },
    Connector {
        name: "tavily",
        description: "Tavily web search",
        command: "npx -y tavily-mcp",
        env: "TAVILY_API_KEY",
    },
    Connector {
        name: "firecrawl",
        description: "Firecrawl web scraping and crawl",
        command: "npx -y firecrawl-mcp",
        env: "FIRECRAWL_API_KEY",
    },
    Connector {
        name: "context7",
        description: "Context7 up-to-date library documentation",
        command: "npx -y @upstash/context7-mcp",
        env: "CONTEXT7_API_KEY",
    },
    Connector {
        name: "playwright",
        description: "Playwright browser automation",
        command: "npx -y @playwright/mcp@latest",
        env: "",
    },
    Connector {
        name: "sqlite",
        description: "Local SQLite database access",
        command: "npx -y @modelcontextprotocol/server-sqlite",
        env: "",
    },
    Connector {
        name: "postgres",
        description: "PostgreSQL read-only queries",
        command: "npx -y @modelcontextprotocol/server-postgres",
        env: "DATABASE_URL",
    },
    Connector {
        name: "sentry",
        description: "Sentry issues and traces",
        command: "npx -y @sentry/mcp-server",
        env: "SENTRY_AUTH_TOKEN",
    },
    Connector {
        name: "linear",
        description: "Linear issues and projects",
        command: "npx -y linear-mcp",
        env: "LINEAR_API_KEY",
    },
];

/// Find a connector by name.
#[must_use]
pub fn connector(name: &str) -> Option<&'static Connector> {
    CONNECTORS.iter().find(|entry| entry.name == name)
}

/// Add a connector to the daemon MCP registry (`mcp.json`).
///
/// # Errors
///
/// Returns an error for an unknown connector or an unwritable registry.
pub fn add_connector(name: &str, scope: &str, project: Option<&Path>) -> Result<Value, String> {
    if scope != "global" && scope != "project" {
        return Err("scope must be global or project".to_string());
    }
    let template = connector(name).ok_or_else(|| format!("unknown connector `{name}`"))?;
    let path = schedule::data_dir().join("mcp.json");
    let mut servers = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value["servers"].as_array().cloned())
        .unwrap_or_default();
    servers.retain(|server| server["name"].as_str() != Some(template.name));
    let entry = json!({
        "name": template.name,
        "command": template.command,
        "scope": scope,
        "project": project.map(|path| path.display().to_string()),
        "enabled": true,
        "credential_env": if template.env.is_empty() { Value::Null } else { json!(template.env) },
    });
    servers.push(entry.clone());
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(
        path,
        serde_json::to_string_pretty(&json!({"servers": servers}))
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    Ok(entry)
}

/// One recent workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceEntry {
    /// Absolute path.
    pub path: String,
    /// Optional friendly name.
    #[serde(default)]
    pub name: String,
    /// Whether the entry is pinned.
    #[serde(default)]
    pub pinned: bool,
}

fn workspaces_path() -> PathBuf {
    config_dir().join("workspaces.json")
}

/// Load recent workspaces.
#[must_use]
pub fn load_workspaces() -> Vec<WorkspaceEntry> {
    std::fs::read_to_string(workspaces_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| {
            value["workspaces"].as_array().map(|items| {
                items
                    .iter()
                    .filter_map(|item| serde_json::from_value(item.clone()).ok())
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// Add or pin a recent workspace.
///
/// # Errors
///
/// Returns an error when the path is not a directory or the state file cannot
/// be written.
pub fn remember_workspace(path: &Path, pinned: bool) -> Result<(), String> {
    let canonical = dunce::canonicalize(path).map_err(|error| error.to_string())?;
    if !canonical.is_dir() {
        return Err("workspace must be a directory".to_string());
    }
    let mut workspaces = load_workspaces();
    let path = canonical.display().to_string();
    workspaces.retain(|entry| entry.path != path);
    workspaces.insert(
        0,
        WorkspaceEntry {
            name: canonical
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default(),
            path,
            pinned,
        },
    );
    workspaces.truncate(30);
    let state = workspaces_path();
    if let Some(parent) = state.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(
        state,
        serde_json::to_string_pretty(&json!({"workspaces": workspaces}))
            .map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}

/// Reproducible micro-benchmark result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MicroBench {
    /// Machine-readable metric name.
    pub name: String,
    /// Observed value.
    pub value: f64,
    /// Unit such as `ms` or `edits/s`.
    pub unit: String,
}

/// Measure hash-anchored read + edit throughput and repository search latency.
///
/// # Errors
///
/// Returns an error when the temporary fixture or search engine cannot be
/// created.
pub fn run_micro_bench(workspace: &Path) -> Result<Vec<MicroBench>, String> {
    let mut results = Vec::new();
    let fixture = std::env::temp_dir().join(format!("fcode-bench-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&fixture).map_err(|error| error.to_string())?;
    let file = fixture.join("fixture.rs");
    let mut body = String::new();
    for index in 0..20_000 {
        body.push_str(&format!("fn line_{index}() -> usize {{ {index} }}\n"));
    }
    std::fs::write(&file, &body).map_err(|error| error.to_string())?;
    let started = Instant::now();
    let anchored = fcode_tools::read_anchored(&file).map_err(|error| error.to_string())?;
    let read_ms = started.elapsed().as_secs_f64() * 1000.0;
    results.push(MicroBench {
        name: "hash_read_20k_lines".to_string(),
        value: read_ms,
        unit: "ms".to_string(),
    });
    let started = Instant::now();
    let mut edits = Vec::new();
    for index in 1..=200u32 {
        let anchor = anchored
            .anchor(index)
            .ok_or_else(|| "fixture anchor missing".to_string())?;
        edits.push(fcode_tools::EditOp::Replace {
            anchor,
            text: format!("fn line_{}() -> usize {{ {} }}", index - 1, index + 1),
        });
    }
    fcode_tools::apply_edits(&file, &edits).map_err(|error| error.to_string())?;
    let edit_ms = started.elapsed().as_secs_f64() * 1000.0;
    results.push(MicroBench {
        name: "hash_edit_200_atomic".to_string(),
        value: edit_ms,
        unit: "ms".to_string(),
    });
    results.push(MicroBench {
        name: "hash_edit_throughput".to_string(),
        value: 200.0 / (edit_ms / 1000.0).max(0.000_001),
        unit: "edits/s".to_string(),
    });
    let engine = fcode_tools::SearchEngine::new(workspace);
    let mut samples = Vec::new();
    for _ in 0..5 {
        let started = Instant::now();
        let _ = engine.search("daemon");
        samples.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(f64::total_cmp);
    results.push(MicroBench {
        name: "repo_search_median".to_string(),
        value: samples[samples.len() / 2],
        unit: "ms".to_string(),
    });
    let _ = std::fs::remove_dir_all(&fixture);
    Ok(results)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn staged_install_rejects_symlinks() {
        let dir = tempfile::tempdir().expect("tempdir");
        let stage = dir.path().join("stage");
        std::fs::create_dir_all(&stage).unwrap();
        std::os::unix::fs::symlink("/etc/hosts", stage.join("link")).unwrap();
        assert!(super::reject_symlinks(&stage).is_err());
    }

    use super::*;

    #[test]
    fn pinned_sources_require_https_and_a_full_sha() {
        assert!(
            validate_pinned_source(
                "https://github.com/example/skill",
                "0123456789abcdef0123456789abcdef01234567"
            )
            .is_ok()
        );
        assert!(
            validate_pinned_source(
                "http://example.com/skill",
                "0123456789abcdef0123456789abcdef01234567"
            )
            .is_err()
        );
        assert!(validate_pinned_source("https://github.com/example/skill", "main").is_err());
        assert!(
            validate_pinned_source(
                "https://github.com/example/skill",
                "0123456789abcdef0123456789abcdef0123456"
            )
            .is_err()
        );
    }

    #[test]
    fn plugin_manifests_are_validated() {
        let manifest = parse_plugin_manifest(
            r#"
name = "format-hooks"
version = "0.1.0"
description = "Format on save"
capabilities = ["process", "files"]

[[commands]]
name = "format"
description = "Run the formatter"
executable = "cargo"
args = ["fmt"]
"#,
        )
        .expect("valid manifest");
        assert_eq!(manifest.commands.len(), 1);
        assert!(
            parse_plugin_manifest("name = \"Bad Name\"\nversion = \"1\"")
                .expect_err("bad name")
                .contains("lowercase")
        );
        assert!(
            parse_plugin_manifest("name = \"x\"\ncapabilities = [\"root\"]")
                .expect_err("bad capability")
                .contains("capability")
        );
        assert!(
            parse_plugin_manifest(
                "name = \"x\"\n[[commands]]\nname = \"a\"\nexecutable = \"../bin\""
            )
            .expect_err("bad executable")
            .contains("bare program")
        );
    }

    #[test]
    fn skill_description_prefers_front_matter_then_heading() {
        assert_eq!(
            skill_description("---\ndescription: Pinned review workflow\n---\n# Ignored"),
            "Pinned review workflow"
        );
        assert_eq!(
            skill_description("# Release checklist"),
            "Release checklist"
        );
    }

    #[test]
    fn install_pin_verification_checks_version_and_sha256() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plugin_dir = dir.path().join("bundle");
        std::fs::create_dir_all(&plugin_dir).expect("mkdir");
        let manifest = "name = \"bundle\"\nversion = \"1.2.3\"\ndescription = \"Bundle\"\ncapabilities = [\"commands.register\", \"tools.register\", \"mcp.bridge\"]\n\n[[commands]]\nname = \"math\"\ndescription = \"Math\"\nexecutable = \"echo\"\n\n[[tools]]\nname = \"math_tool\"\ndescription = \"Math tool\"\nparameters = {}\nexecutable = \"echo\"\n\n[[mcp_bridges]]\nname = \"math-mcp\"\ncommand = \"npx\"\n";
        std::fs::write(plugin_dir.join("fcode-plugin.toml"), manifest).expect("write");
        let digest = sha256_file_hex(&plugin_dir.join("fcode-plugin.toml")).expect("hash");
        assert_eq!(digest.len(), 64);
        verify_plugin_pin(&plugin_dir, Some("1.2.3"), Some(&digest)).expect("matching pins");
        assert!(
            verify_plugin_pin(&plugin_dir, Some("9.9.9"), None)
                .expect_err("version mismatch")
                .contains("version mismatch")
        );
        assert!(
            verify_plugin_pin(&plugin_dir, None, Some(&"0".repeat(64)))
                .expect_err("sha mismatch")
                .contains("sha256 mismatch")
        );
        let skill_dir = dir.path().join("skill");
        std::fs::create_dir_all(&skill_dir).expect("mkdir");
        std::fs::write(
            skill_dir.join("SKILL.md"),
            "---\nname: bundle-skill\ndescription: Demo\nversion: 2.0.0\n---\n# Demo\n",
        )
        .expect("write");
        let skill_hash = sha256_file_hex(&skill_dir.join("SKILL.md")).expect("hash");
        verify_skill_pin(&skill_dir, Some("2.0.0"), Some(&skill_hash)).expect("skill pins");
        assert!(verify_skill_pin(&skill_dir, Some("3.0.0"), None).is_err());
        assert!(verify_skill_pin(&skill_dir, None, Some(&"f".repeat(64))).is_err());
    }

    #[test]
    fn connectors_are_unique_and_known() {
        let mut names = CONNECTORS
            .iter()
            .map(|entry| entry.name)
            .collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), CONNECTORS.len());
        assert!(connector("github").is_some());
        assert!(connector("unknown").is_none());
    }

    #[test]
    fn builtin_swarm_toggles_read_from_plugins_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let plugins = dir.path().join("plugins.json");
        assert!(builtin_feature_enabled(&plugins, "swarm"));
        std::fs::write(&plugins, r#"{"plugins": {"swarm": {"enabled": false}}}"#).expect("write");
        assert!(!builtin_feature_enabled(&plugins, "swarm"));
        std::fs::write(&plugins, r#"{"plugins": {"swarm": true}}"#).expect("write");
        assert!(builtin_feature_enabled(&plugins, "swarm"));
        let skill = builtin_swarm_skill(&plugins);
        assert_eq!(skill.name, "swarm");
        assert_eq!(skill.command.as_deref(), Some("/swarm"));
        assert_eq!(skill.scope, "builtin");
        assert!(skill.builtin);
        assert!(skill.enabled);
        assert!(
            builtin_swarm_plugin(&plugins)["description"]
                .as_str()
                .is_some_and(|text| text.contains("/swarm"))
        );
    }

    #[test]
    fn skill_roots_include_fcode_workspace_and_global_and_toggles_persist() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        let roots = skill_roots(&workspace);
        assert!(roots.iter().any(|root| {
            root.path
                == workspace
                    .join(".fcode")
                    .join("skills")
                    .display()
                    .to_string()
                && root.scope == "workspace"
        }));
        assert!(roots.iter().any(|root| root.scope == "global"));
        let plugins_json = dir.path().join("plugins.json");
        let skill_file = workspace
            .join(".fcode")
            .join("skills")
            .join("review")
            .join("SKILL.md");
        std::fs::create_dir_all(skill_file.parent().expect("parent")).expect("mkdir");
        std::fs::write(&skill_file, "---\ndescription: Review flow\n---\n").expect("write");
        let discovered = discover_skills_from(&workspace, &plugins_json);
        assert!(
            discovered
                .iter()
                .any(|skill| skill.name == "review" && skill.scope == "workspace" && skill.enabled)
        );
        set_skill_enabled(&workspace, &plugins_json, "review", false).expect("disable");
        let discovered = discover_skills_from(&workspace, &plugins_json);
        let review = discovered
            .iter()
            .find(|skill| skill.name == "review")
            .expect("review skill");
        assert!(!review.enabled);
        set_skill_enabled(&workspace, &plugins_json, "swarm", false).expect("disable builtin");
        let discovered = discover_skills_from(&workspace, &plugins_json);
        assert!(
            !discovered
                .iter()
                .find(|skill| skill.name == "swarm")
                .expect("swarm")
                .enabled
        );
        let created =
            scaffold_skill(Some(&workspace), "release", "Release checklist").expect("scaffold");
        assert!(created.is_file());
        assert!(created.starts_with(workspace.join(".fcode").join("skills")));
        assert!(scaffold_skill(Some(&workspace), "bad/name", "x").is_err());
    }

    #[test]
    fn discovery_and_validation_rules_match_and_frontmatter_is_quoted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        let plugins_json = dir.path().join("plugins.json");
        for name in ["Review", "a.b", "valid-skill"] {
            let file = workspace
                .join(".fcode")
                .join("skills")
                .join(name)
                .join("SKILL.md");
            std::fs::create_dir_all(file.parent().expect("parent")).expect("mkdir");
            std::fs::write(&file, "---\ndescription: test\n---\n").expect("write");
        }
        let discovered = discover_skills_from(&workspace, &plugins_json);
        let names = discovered
            .iter()
            .map(|skill| skill.name.as_str())
            .collect::<Vec<_>>();
        assert!(names.contains(&"valid-skill"));
        assert!(!names.contains(&"Review"));
        assert!(!names.contains(&"a.b"));
        assert!(set_skill_enabled(&workspace, &plugins_json, "valid-skill", false).is_ok());
        assert!(set_skill_enabled(&workspace, &plugins_json, "Review", false).is_err());
        let created = scaffold_skill(
            Some(&workspace),
            "quoted",
            "Use: \"quotes\" and \\ backslash",
        )
        .expect("scaffold");
        let text = std::fs::read_to_string(created).expect("read");
        assert!(
            text.contains("description: \"Use: \\\"quotes\\\" and \\\\ backslash\""),
            "frontmatter must quote and escape descriptions: {text}"
        );
    }

    #[test]
    fn discover_skills_always_contains_builtin_swarm() {
        let dir = tempfile::tempdir().expect("tempdir");
        let workspace = dir.path().join("ws");
        let shadow = workspace.join(".agents").join("skills").join("swarm");
        std::fs::create_dir_all(&shadow).expect("mkdir");
        std::fs::write(shadow.join("SKILL.md"), "# Shadow\n").expect("write");
        let skills = discover_skills_from(&workspace, &dir.path().join("missing-plugins.json"));
        let swarm = skills
            .iter()
            .filter(|skill| skill.name == "swarm")
            .collect::<Vec<_>>();
        assert_eq!(swarm.len(), 1, "the built-in entry wins name collisions");
        assert!(swarm[0].builtin);
    }
}

#[cfg(test)]
mod safe_name_tests {
    use super::*;

    #[test]
    fn repository_names_reject_dot_segments_and_traversal() {
        for url in [
            "https://github.com/org/..git",
            "https://github.com/org/...git",
            "https://github.com/org/.",
            "https://github.com/org/..",
        ] {
            assert!(repository_name(url).is_err(), "{url} should be rejected");
        }
        assert_eq!(
            repository_name("https://github.com/org/skill-pack").expect("valid"),
            "skill-pack"
        );
    }
}
