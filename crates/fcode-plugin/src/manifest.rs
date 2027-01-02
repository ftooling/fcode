// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Manifest model, validation, parsing, and scaffolding for fcode plugins.
//!
//! A plugin declares its identity, requested capabilities, and contributed
//! extensions in a `fcode-plugin.toml` file. [`parse_manifest`] is the single
//! entry point that turns untrusted text into a validated [`PluginManifest`].

use crate::error::PluginError;
use crate::hooks::{
    HOOK_ACTIONS, HOOK_MAX_TIMEOUT_MS, HOOK_MIN_TIMEOUT_MS, LIFECYCLE_HOOK_EVENTS,
    MAX_HOOK_ARG_BYTES, MAX_HOOK_ARGS, MAX_PLUGIN_HOOKS,
};
use crate::panel::MAX_PANEL_STRING_CHARS;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Maximum accepted size, in bytes, of a plugin manifest.
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;

/// Capabilities a plugin is allowed to declare in its manifest.
pub const ALLOWED_CAPABILITIES: &[&str] = &[
    "process",
    "files",
    "network",
    "tools.register",
    "commands.register",
    "middleware.tool",
    "ui.settings",
    "ui.panels",
    "vertical.mode",
    "automation.trigger",
    "mcp.bridge",
    "hooks.lifecycle",
];

/// Maximum number of declared commands in one manifest.
pub const MAX_PLUGIN_COMMANDS: usize = 64;
/// Maximum number of declared tools in one manifest.
pub const MAX_PLUGIN_TOOLS: usize = 64;
/// Maximum number of declared middlewares in one manifest.
pub const MAX_PLUGIN_MIDDLEWARES: usize = 64;
/// Maximum number of declared triggers in one manifest.
pub const MAX_PLUGIN_TRIGGERS: usize = 64;
/// Maximum number of declared MCP bridges in one manifest.
pub const MAX_PLUGIN_MCP_BRIDGES: usize = 32;
/// Maximum number of declared vertical modes in one manifest.
pub const MAX_VERTICAL_MODES: usize = 16;
/// Maximum number of declared declarative UI panels in one manifest.
pub const MAX_VERTICAL_PANELS: usize = 16;
/// Maximum number of actions attached to one declarative panel.
pub const MAX_PANEL_ACTIONS: usize = 16;
/// Maximum number of declarative statusline/header pills.
pub const MAX_STATUS_PILLS: usize = 12;
/// Maximum number of pack-scoped settings entries.
pub const MAX_SETTINGS_ENTRIES: usize = 32;
/// Maximum number of guided form fields attached to one action.
pub const MAX_ACTION_FIELDS: usize = 16;
/// Maximum number of options for one enum setting or field.
pub const MAX_SETTING_OPTIONS: usize = 32;
/// Maximum bytes of a vertical or mode system prompt append.
pub const MAX_VERTICAL_PROMPT_BYTES: usize = 32 * 1024;
/// Maximum bytes read from a vertical `system_prompt_file`.
pub const MAX_SYSTEM_PROMPT_FILE_BYTES: usize = 64 * 1024;

/// A shell-free command contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct PluginCommand {
    /// Unique command name.
    pub name: String,
    /// Human-readable description of the command.
    pub description: String,
    /// Bare executable name (no path separators or traversal segments).
    pub executable: String,
    /// Arguments passed verbatim to the executable.
    #[serde(default)]
    pub args: Vec<String>,
}

/// A tool contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PluginToolDef {
    /// Unique tool name.
    pub name: String,
    /// Human-readable description of the tool.
    pub description: String,
    /// JSON Schema describing the tool parameters.
    pub parameters: serde_json::Value,
    /// Bare executable name (no path separators or traversal segments).
    pub executable: String,
    /// Arguments passed verbatim to the executable.
    #[serde(default)]
    pub args: Vec<String>,
}

/// A middleware rule that observes or denies tool invocations.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct PluginMiddlewareDef {
    /// Hook point: `"pre_tool"` or `"post_tool"`.
    pub hook: String,
    /// Glob-like pattern matched against tool names.
    pub tool_pattern: String,
    /// Action to take: `"deny"` or `"annotate"`.
    pub action: String,
    /// Optional substring that must appear in the serialized arguments.
    #[serde(default)]
    pub arg_contains: Option<String>,
    /// Message attached to the middleware outcome.
    pub message: String,
}

/// An automation trigger contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct PluginTriggerDef {
    /// Unique trigger name.
    pub name: String,
    /// Kind of event that activates the trigger.
    pub event_kind: String,
    /// Prompt template rendered when the trigger fires.
    pub prompt_template: String,
}

/// An MCP server bridge contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct PluginMcpBridgeDef {
    /// Unique bridge name.
    pub name: String,
    /// Bare executable name used to launch the MCP server.
    pub command: String,
    /// Arguments passed to the MCP server executable.
    #[serde(default)]
    pub args: Vec<String>,
}

/// Optional vertical workbench metadata declared by a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct PluginVerticalDef {
    /// Stable vertical identifier (`[a-z0-9_-]`, 1..=48 bytes).
    pub id: String,
    /// Human-readable name.
    pub display_name: String,
    /// Optional playful product-style name.
    #[serde(default)]
    pub playful_name: Option<String>,
    /// Short one-line tagline.
    #[serde(default)]
    pub tagline: Option<String>,
    /// Surgical accent color as `#RRGGBB`.
    pub accent_hex: String,
    /// Ink/accent color for dark surfaces as `#RRGGBB`.
    #[serde(default)]
    pub accent_ink_dark: Option<String>,
    /// Ink/accent color for light surfaces as `#RRGGBB`.
    #[serde(default)]
    pub accent_ink_light: Option<String>,
    /// Default mode id declared in `[[modes]]`.
    #[serde(default)]
    pub default_mode: Option<String>,
    /// Optional prompt file relative to the plugin directory.
    #[serde(default)]
    pub system_prompt_file: Option<String>,
}

/// One slash-command mode contributed by a vertical plugin.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct PluginModeDef {
    /// Unique mode identifier.
    pub id: String,
    /// Slash command used to activate this mode (for example `/math`).
    pub slash_command: String,
    /// Human-readable mode label.
    pub label: String,
    /// Human-readable description.
    #[serde(default)]
    pub description: String,
    /// Permission profile applied when this mode activates.
    #[serde(default = "default_permission_profile")]
    pub permission_profile: String,
    /// Optional prompt fragment appended while this mode is active.
    #[serde(default)]
    pub system_prompt_append: String,
    /// Optional tool allow/hint list exposed to the host UI.
    #[serde(default)]
    pub default_tools: Vec<String>,
    /// Capability tokens the mode requires from the host/plugin.
    #[serde(default)]
    pub required_capabilities: Vec<String>,
}

fn default_permission_profile() -> String {
    "ask".to_string()
}

/// One declarative panel rendered safely by the host (no HTML/JS).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PluginUiPanelDef {
    /// Unique panel identifier.
    pub id: String,
    /// Panel title.
    pub title: String,
    /// Host slot: `sidebar`, `inspector`, `topbar_badge`, or `workbench_tab`.
    pub slot: String,
    /// Data shape: `status_ledger`, `key_value`, `table`, `log_stream`, or `action_bar`.
    pub kind: String,
    /// Declared plugin command that returns bounded JSON for this panel.
    #[serde(default)]
    pub source_command: Option<String>,
    /// Declared MCP tool name that returns bounded JSON for this panel.
    #[serde(default)]
    pub source_mcp_tool: Option<String>,
    /// Refresh trigger: `session_start`, `turn_end`, or `manual`.
    #[serde(default = "default_refresh_on")]
    pub refresh_on: String,
    /// Optional declarative actions rendered with the panel.
    #[serde(default)]
    pub actions: Vec<PluginPanelActionDef>,
}

fn default_refresh_on() -> String {
    "manual".to_string()
}

/// One guided form field attached to a declarative panel action.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PluginActionFieldDef {
    /// Stable field key passed as a named argument.
    pub key: String,
    /// Human-readable field label.
    pub label: String,
    /// Field type: `bool`, `string`, `enum`, or `number`.
    pub kind: String,
    /// Optional placeholder/help text.
    #[serde(default)]
    pub description: Option<String>,
    /// Whether the field must be provided before submit.
    #[serde(default)]
    pub required: bool,
    /// Default value (type must match `kind`).
    #[serde(default)]
    pub default: Option<serde_json::Value>,
    /// Allowed options for `enum` fields.
    #[serde(default)]
    pub options: Vec<String>,
    /// Minimum numeric value for `number` fields.
    #[serde(default)]
    pub min: Option<f64>,
    /// Maximum numeric value for `number` fields.
    #[serde(default)]
    pub max: Option<f64>,
    /// Minimum length for `string` fields.
    #[serde(default)]
    pub min_length: Option<usize>,
    /// Maximum length for `string` fields.
    #[serde(default)]
    pub max_length: Option<usize>,
}

/// One declarative action button attached to a panel.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PluginPanelActionDef {
    /// Unique action identifier.
    pub id: String,
    /// Button label.
    pub label: String,
    /// Plugin slash command or command name to run.
    pub command: String,
    /// Optional verbatim arguments.
    #[serde(default)]
    pub args: Vec<String>,
    /// Optional guided form fields rendered by the host before execution.
    #[serde(default)]
    pub fields: Vec<PluginActionFieldDef>,
}

/// One declarative statusline/header pill indicator.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct PluginStatusPillDef {
    /// Unique pill identifier.
    pub id: String,
    /// Bounded label rendered by the host.
    pub label: String,
    /// Optional tone: `neutral`, `accent`, `ok`, `warn`, or `danger`.
    #[serde(default)]
    pub tone: Option<String>,
    /// Declared command that returns a bounded status payload/value.
    #[serde(default)]
    pub source_command: Option<String>,
    /// Static status text when no command source is used.
    #[serde(default)]
    pub static_text: Option<String>,
    /// Refresh trigger: `session_start`, `turn_end`, or `manual`.
    #[serde(default = "default_refresh_on")]
    pub refresh_on: String,
}

/// One typed pack-scoped setting declaration.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PluginSettingDef {
    /// Stable setting key stored under the plugin namespace.
    pub key: String,
    /// Human-readable label.
    pub label: String,
    /// Optional description.
    #[serde(default)]
    pub description: Option<String>,
    /// Setting type: `bool`, `string`, `enum`, or `number`.
    pub kind: String,
    /// Optional default value (type must match `kind`).
    #[serde(default)]
    pub default: Option<serde_json::Value>,
    /// Allowed options for `enum` settings.
    #[serde(default)]
    pub options: Vec<String>,
    /// Minimum numeric value for `number` settings.
    #[serde(default)]
    pub min: Option<f64>,
    /// Maximum numeric value for `number` settings.
    #[serde(default)]
    pub max: Option<f64>,
    /// Minimum length for `string` settings.
    #[serde(default)]
    pub min_length: Option<usize>,
    /// Maximum length for `string` settings.
    #[serde(default)]
    pub max_length: Option<usize>,
}

/// A bounded, read-only lifecycle hook contributed by a plugin.
///
/// Hooks observe lifecycle points, may annotate or warn, and can only block
/// `before_compaction`. They can never widen a session permission.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct PluginHookDef {
    /// Unique hook name within the plugin.
    pub name: String,
    /// Lifecycle event: `session_start`, `prompt_sent`, `file_changed`,
    /// `before_compaction`, `after_compaction`, or `subagent_end`.
    pub event: String,
    /// Action to take: `observe`, `annotate`, `warn`, or `block`.
    pub action: String,
    /// Visible note for `annotate` and `warn`; on a blocked `block` hook it
    /// prefixes the block reason derived from stderr or exit details.
    #[serde(default)]
    pub message: String,
    /// Bare executable name; required for `block`, when omitted the hook is
    /// declarative only.
    #[serde(default)]
    pub executable: Option<String>,
    /// Arguments passed verbatim to the executable.
    #[serde(default)]
    pub args: Vec<String>,
    /// Per-hook timeout in milliseconds (`100..=15000`, default `5000`).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// The complete, validated contents of a `fcode-plugin.toml` manifest.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PluginManifest {
    /// Lowercase plugin identity (`[a-z0-9_-]`, 1..=48 bytes).
    pub name: String,
    /// Semantic version string of the plugin.
    pub version: String,
    /// Human-readable description of the plugin.
    pub description: String,
    /// Explicitly requested capabilities; each must be in [`ALLOWED_CAPABILITIES`].
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// Service keys the plugin consumes from the registry.
    #[serde(default)]
    pub inject: Vec<String>,
    /// Service keys the plugin provides to the registry.
    #[serde(default)]
    pub provide: Vec<String>,
    /// Commands contributed by the plugin.
    #[serde(default)]
    pub commands: Vec<PluginCommand>,
    /// Tools contributed by the plugin.
    #[serde(default)]
    pub tools: Vec<PluginToolDef>,
    /// Tool middleware rules contributed by the plugin.
    #[serde(default)]
    pub middlewares: Vec<PluginMiddlewareDef>,
    /// Automation triggers contributed by the plugin.
    #[serde(default)]
    pub triggers: Vec<PluginTriggerDef>,
    /// Optional JSON schema describing plugin-specific settings UI.
    #[serde(default)]
    pub ui_schema: Option<serde_json::Value>,
    /// MCP server bridges contributed by the plugin.
    #[serde(default)]
    pub mcp_bridges: Vec<PluginMcpBridgeDef>,
    /// Optional vertical workbench metadata (v2 manifests).
    #[serde(default)]
    pub vertical: Option<PluginVerticalDef>,
    /// Vertical slash-command modes (v2 manifests).
    #[serde(default)]
    pub modes: Vec<PluginModeDef>,
    /// Declarative, host-rendered UI panels (v2 manifests).
    #[serde(default)]
    pub ui_panels: Vec<PluginUiPanelDef>,
    /// Bounded lifecycle hooks for sessions, files, compaction, and sub-agents
    /// (at most [`MAX_PLUGIN_HOOKS`] per manifest).
    #[serde(default)]
    pub hooks: Vec<PluginHookDef>,
    /// Declarative statusline/header pill indicators (v2 manifests).
    #[serde(default)]
    pub status_pills: Vec<PluginStatusPillDef>,
    /// Typed pack-scoped settings declarations (v2 manifests).
    #[serde(default)]
    pub settings: Vec<PluginSettingDef>,
}

/// Returns `true` when `name` is a valid plugin identifier.
fn valid_name(name: &str) -> bool {
    let len = name.len();
    (1..=48).contains(&len)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Returns `true` when `exec` violates the bare-executable safety policy.
fn unsafe_executable(exec: &str) -> bool {
    exec.is_empty() || exec.contains('/') || exec.contains('\\') || exec.contains("..")
}

const ALLOWED_SLOTS: &[&str] = &["sidebar", "inspector", "topbar_badge", "workbench_tab"];
const ALLOWED_PANEL_KINDS: &[&str] = &[
    "status_ledger",
    "key_value",
    "table",
    "log_stream",
    "action_bar",
];
const ALLOWED_REFRESH_ON: &[&str] = &["session_start", "turn_end", "manual"];
const ALLOWED_PERMISSION_PROFILES: &[&str] = &["ask", "plan", "auto-edit", "swarm-auto"];
const ALLOWED_SETTING_KINDS: &[&str] = &["bool", "string", "enum", "number"];
const ALLOWED_PILL_TONES: &[&str] = &["neutral", "accent", "ok", "warn", "danger"];

/// Validates a `#RRGGBB` color token.
pub fn valid_hex_color(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Validates display text: non-empty when required, bounded bytes, no control
/// characters that could corrupt host terminals or markup.
fn safe_display_text(value: &str, max: usize, allow_empty: bool) -> bool {
    if (!allow_empty && value.trim().is_empty()) || value.len() > max {
        return false;
    }
    value.chars().all(|ch| {
        let code = ch as u32;
        !((code <= 0x1f) || (0x7f..=0x9f).contains(&code))
    })
}

fn validate_number_bounds(
    min: Option<f64>,
    max: Option<f64>,
    context: &str,
) -> Result<(), PluginError> {
    for (name, value) in [("min", min), ("max", max)] {
        if let Some(value) = value
            && !value.is_finite()
        {
            return Err(PluginError::Manifest(format!(
                "{context}.{name} must be a finite number"
            )));
        }
    }
    if let (Some(min), Some(max)) = (min, max)
        && min > max
    {
        return Err(PluginError::Manifest(format!(
            "{context}.min must be <= max"
        )));
    }
    Ok(())
}

fn validate_string_length_bounds(
    min_length: Option<usize>,
    max_length: Option<usize>,
    context: &str,
) -> Result<(), PluginError> {
    if let Some(max_length) = max_length
        && !(1..=MAX_PANEL_STRING_CHARS).contains(&max_length)
    {
        return Err(PluginError::Manifest(format!(
            "{context}.max_length must be between 1 and {MAX_PANEL_STRING_CHARS}"
        )));
    }
    if let Some(min_length) = min_length
        && min_length > MAX_PANEL_STRING_CHARS
    {
        return Err(PluginError::Manifest(format!(
            "{context}.min_length must be <= {MAX_PANEL_STRING_CHARS}"
        )));
    }
    if let (Some(min_length), Some(max_length)) = (min_length, max_length)
        && min_length > max_length
    {
        return Err(PluginError::Manifest(format!(
            "{context}.min_length must be <= max_length"
        )));
    }
    Ok(())
}

/// Bounds and options shared by setting/field default and spec validation.
struct TypedFieldBounds<'a> {
    kind: &'a str,
    options: &'a [String],
    min: Option<f64>,
    max: Option<f64>,
    min_length: Option<usize>,
    max_length: Option<usize>,
}

fn validate_typed_default(
    default: Option<&serde_json::Value>,
    constraints: &TypedFieldBounds<'_>,
    context: &str,
) -> Result<(), PluginError> {
    let Some(default) = default else {
        return Ok(());
    };
    let TypedFieldBounds {
        kind,
        options,
        min,
        max,
        min_length,
        max_length,
    } = *constraints;
    match kind {
        "bool" => {
            if !default.is_boolean() {
                return Err(PluginError::Manifest(format!(
                    "{context}.default must be a boolean"
                )));
            }
        }
        "string" => {
            let Some(value) = default.as_str() else {
                return Err(PluginError::Manifest(format!(
                    "{context}.default must be a string"
                )));
            };
            if !safe_display_text(value, max_length.unwrap_or(256), true) {
                return Err(PluginError::Manifest(format!(
                    "{context}.default must be safe text within bounds"
                )));
            }
            let len = value.chars().count();
            if let Some(min_length) = min_length
                && len < min_length
            {
                return Err(PluginError::Manifest(format!(
                    "{context}.default is shorter than min_length"
                )));
            }
            if let Some(max_length) = max_length
                && len > max_length
            {
                return Err(PluginError::Manifest(format!(
                    "{context}.default is longer than max_length"
                )));
            }
        }
        "enum" => {
            let Some(value) = default.as_str() else {
                return Err(PluginError::Manifest(format!(
                    "{context}.default must be a string"
                )));
            };
            if !options.iter().any(|option| option == value) {
                return Err(PluginError::Manifest(format!(
                    "{context}.default must match one of the declared options"
                )));
            }
        }
        "number" => {
            let Some(value) = default.as_f64() else {
                return Err(PluginError::Manifest(format!(
                    "{context}.default must be a number"
                )));
            };
            if !value.is_finite() {
                return Err(PluginError::Manifest(format!(
                    "{context}.default must be a finite number"
                )));
            }
            if let Some(min) = min
                && value < min
            {
                return Err(PluginError::Manifest(format!(
                    "{context}.default is below min"
                )));
            }
            if let Some(max) = max
                && value > max
            {
                return Err(PluginError::Manifest(format!(
                    "{context}.default is above max"
                )));
            }
        }
        _ => {}
    }
    Ok(())
}

fn validate_typed_spec(
    constraints: &TypedFieldBounds<'_>,
    context: &str,
) -> Result<(), PluginError> {
    let TypedFieldBounds {
        kind,
        options,
        min,
        max,
        min_length,
        max_length,
    } = *constraints;
    if !ALLOWED_SETTING_KINDS.contains(&kind) {
        return Err(PluginError::Manifest(format!(
            "{context}.kind must be bool, string, enum, or number"
        )));
    }
    validate_number_bounds(min, max, context)?;
    validate_string_length_bounds(min_length, max_length, context)?;
    match kind {
        "bool" => {
            if !options.is_empty()
                || min.is_some()
                || max.is_some()
                || min_length.is_some()
                || max_length.is_some()
            {
                return Err(PluginError::Manifest(format!(
                    "{context} (bool) must not declare options or numeric/string bounds"
                )));
            }
        }
        "string" => {
            if !options.is_empty() || min.is_some() || max.is_some() {
                return Err(PluginError::Manifest(format!(
                    "{context} (string) must not declare options or numeric bounds"
                )));
            }
        }
        "enum" => {
            if options.is_empty() || options.len() > MAX_SETTING_OPTIONS {
                return Err(PluginError::Manifest(format!(
                    "{context} (enum) must declare 1..={MAX_SETTING_OPTIONS} options"
                )));
            }
            let mut seen = std::collections::BTreeSet::new();
            for option in options {
                if !safe_display_text(option, 120, false) || !seen.insert(option.clone()) {
                    return Err(PluginError::Manifest(format!(
                        "{context} declares an invalid or duplicate enum option"
                    )));
                }
            }
            if min.is_some() || max.is_some() || min_length.is_some() || max_length.is_some() {
                return Err(PluginError::Manifest(format!(
                    "{context} (enum) must not declare numeric or string bounds"
                )));
            }
        }
        "number" if !options.is_empty() || min_length.is_some() || max_length.is_some() => {
            return Err(PluginError::Manifest(format!(
                "{context} (number) must not declare options or string bounds"
            )));
        }
        "number" => {}
        _ => {}
    }
    Ok(())
}
/// Validates a free-form symbol identifier used by modes, panels, and actions.
fn valid_symbol(value: &str, max: usize) -> bool {
    let len = value.len();
    (1..=max).contains(&len)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// Validates a relative plugin file path and rejects traversal, roots, and
/// symlinks. Used at manifest parse time; filesystem resolution repeats the
/// containment check in [`read_plugin_text_file`].
pub fn validate_relative_plugin_path(value: &str) -> bool {
    if value.is_empty() || value.len() > 256 || value.contains('\\') || value.contains('\0') {
        return false;
    }
    let path = Path::new(value);
    if path.is_absolute() {
        return false;
    }
    let mut depth = 0usize;
    for component in path.components() {
        match component {
            std::path::Component::Normal(part) => {
                if part.to_string_lossy() == ".." {
                    return false;
                }
                depth += 1;
            }
            _ => return false,
        }
    }
    depth > 0
}

/// Reads a UTF-8 text file declared by a plugin manifest while rejecting
/// traversal and symlinks inside the plugin directory.
///
/// # Errors
///
/// Returns a manifest error when the path escapes the plugin root, traverses
/// a symlink, is not a regular file, exceeds `max_bytes`, or is not UTF-8.
pub fn read_plugin_text_file(
    plugin_root: &Path,
    relative: &str,
    max_bytes: usize,
) -> Result<String, PluginError> {
    if !validate_relative_plugin_path(relative) {
        return Err(PluginError::Manifest(format!(
            "unsafe plugin file path: {relative:?}"
        )));
    }
    let canonical_root = std::fs::canonicalize(plugin_root).map_err(PluginError::Io)?;
    let mut cursor = canonical_root.clone();
    for component in Path::new(relative).components() {
        let std::path::Component::Normal(part) = component else {
            return Err(PluginError::Manifest(format!(
                "unsafe plugin file path: {relative:?}"
            )));
        };
        cursor.push(part);
        let metadata = std::fs::symlink_metadata(&cursor).map_err(PluginError::Io)?;
        if metadata.file_type().is_symlink() {
            return Err(PluginError::Manifest(format!(
                "plugin file path traverses a symlink: {relative:?}"
            )));
        }
    }
    let metadata = std::fs::metadata(&cursor).map_err(PluginError::Io)?;
    if !metadata.is_file() {
        return Err(PluginError::Manifest(format!(
            "plugin file is not a regular file: {relative:?}"
        )));
    }
    if metadata.len() > max_bytes as u64 {
        return Err(PluginError::Manifest(format!(
            "plugin file exceeds {max_bytes} bytes: {relative:?}"
        )));
    }
    let canonical = std::fs::canonicalize(&cursor).map_err(PluginError::Io)?;
    if !canonical.starts_with(&canonical_root) {
        return Err(PluginError::Manifest(format!(
            "plugin file escapes the plugin directory: {relative:?}"
        )));
    }
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&canonical)
            .map_err(PluginError::Io)?
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(&canonical).map_err(PluginError::Io)?;
    let mut bytes = Vec::new();
    use std::io::Read as _;
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(PluginError::Io)?;
    if bytes.len() > max_bytes {
        return Err(PluginError::Manifest(format!(
            "plugin file exceeds {max_bytes} bytes: {relative:?}"
        )));
    }
    String::from_utf8(bytes)
        .map_err(|_| PluginError::Manifest(format!("plugin file is not valid UTF-8: {relative:?}")))
}

/// Validates every declaration in a parsed manifest.
fn validate(manifest: &PluginManifest) -> Result<(), PluginError> {
    if !valid_name(&manifest.name) {
        return Err(PluginError::Manifest(format!(
            "invalid plugin name: {:?}",
            manifest.name
        )));
    }

    for cap in &manifest.capabilities {
        if !ALLOWED_CAPABILITIES.contains(&cap.as_str()) {
            return Err(PluginError::CapabilityDenied {
                plugin: manifest.name.clone(),
                capability: cap.clone(),
            });
        }
    }

    for cmd in &manifest.commands {
        let name = cmd.name.trim().trim_start_matches('/');
        if name.is_empty()
            || name.len() > 48
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(PluginError::Manifest(format!(
                "invalid command name {:?}",
                cmd.name
            )));
        }
        if unsafe_executable(&cmd.executable) {
            return Err(PluginError::Manifest(format!(
                "unsafe executable for command {:?}",
                cmd.name
            )));
        }
    }
    for tool in &manifest.tools {
        if unsafe_executable(&tool.executable) {
            return Err(PluginError::Manifest(format!(
                "unsafe executable for tool {:?}",
                tool.name
            )));
        }
    }
    for bridge in &manifest.mcp_bridges {
        if unsafe_executable(&bridge.command) {
            return Err(PluginError::Manifest(format!(
                "unsafe command for mcp bridge {:?}",
                bridge.name
            )));
        }
        if !valid_symbol(&bridge.name, 64) {
            return Err(PluginError::Manifest(format!(
                "invalid MCP bridge name: {:?}",
                bridge.name
            )));
        }
    }
    for tool in &manifest.tools {
        if !valid_symbol(&tool.name, 64) {
            return Err(PluginError::Manifest(format!(
                "invalid tool name: {:?}",
                tool.name
            )));
        }
        let schema_size = serde_json::to_vec(&tool.parameters)
            .map(|bytes| bytes.len())
            .unwrap_or(usize::MAX);
        if schema_size > 64 * 1024 {
            return Err(PluginError::Manifest(format!(
                "tool {:?} parameters exceed 65536 bytes",
                tool.name
            )));
        }
    }

    let has = |cap: &str| manifest.capabilities.iter().any(|c| c == cap);
    let deny = |cap: &str| PluginError::CapabilityDenied {
        plugin: manifest.name.clone(),
        capability: cap.to_string(),
    };

    if !manifest.tools.is_empty() && !has("tools.register") {
        return Err(deny("tools.register"));
    }
    if !manifest.commands.is_empty() && !has("commands.register") && !has("process") {
        return Err(deny("commands.register"));
    }
    if !manifest.middlewares.is_empty() && !has("middleware.tool") {
        return Err(deny("middleware.tool"));
    }
    if manifest.ui_schema.is_some() && !has("ui.settings") {
        return Err(deny("ui.settings"));
    }
    if !manifest.triggers.is_empty() && !has("automation.trigger") {
        return Err(deny("automation.trigger"));
    }
    if !manifest.mcp_bridges.is_empty() && !has("mcp.bridge") {
        return Err(deny("mcp.bridge"));
    }
    if !manifest.hooks.is_empty() && !has("hooks.lifecycle") {
        return Err(deny("hooks.lifecycle"));
    }
    if manifest.hooks.iter().any(|hook| hook.executable.is_some()) && !has("process") {
        return Err(deny("process"));
    }

    let mut hook_names = std::collections::BTreeSet::new();
    for hook in &manifest.hooks {
        if !valid_symbol(&hook.name, 48) || !hook_names.insert(hook.name.clone()) {
            return Err(PluginError::Manifest(format!(
                "invalid or duplicate hook name: {:?}",
                hook.name
            )));
        }
        if !LIFECYCLE_HOOK_EVENTS.contains(&hook.event.as_str()) {
            return Err(PluginError::Manifest(format!(
                "unknown lifecycle hook event for hook {:?}: {:?}",
                hook.name, hook.event
            )));
        }
        if !HOOK_ACTIONS.contains(&hook.action.as_str()) {
            return Err(PluginError::Manifest(format!(
                "unknown hook action for hook {:?}: {:?}",
                hook.name, hook.action
            )));
        }
        if hook.action == "block" && hook.event != "before_compaction" {
            return Err(PluginError::Manifest(format!(
                "hook {:?} may only block `before_compaction`, not {:?}",
                hook.name, hook.event
            )));
        }
        if hook.action == "block" && hook.executable.is_none() {
            return Err(PluginError::Manifest(format!(
                "block hook {:?} requires an executable",
                hook.name
            )));
        }
        if !safe_display_text(&hook.message, 1024, true) {
            return Err(PluginError::Manifest(format!(
                "invalid message for hook {:?}",
                hook.name
            )));
        }
        if let Some(executable) = &hook.executable
            && unsafe_executable(executable)
        {
            return Err(PluginError::Manifest(format!(
                "unsafe executable for hook {:?}",
                hook.name
            )));
        }
        if hook.args.len() > MAX_HOOK_ARGS
            || hook
                .args
                .iter()
                .any(|arg| arg.len() > MAX_HOOK_ARG_BYTES || arg.contains('\0'))
        {
            return Err(PluginError::Manifest(format!(
                "invalid args for hook {:?}",
                hook.name
            )));
        }
        if let Some(timeout_ms) = hook.timeout_ms
            && !(HOOK_MIN_TIMEOUT_MS..=HOOK_MAX_TIMEOUT_MS).contains(&timeout_ms)
        {
            return Err(PluginError::Manifest(format!(
                "hook {:?} timeout_ms must be {HOOK_MIN_TIMEOUT_MS}..={HOOK_MAX_TIMEOUT_MS}",
                hook.name
            )));
        }
    }
    if manifest.commands.len() > MAX_PLUGIN_COMMANDS
        || manifest.tools.len() > MAX_PLUGIN_TOOLS
        || manifest.middlewares.len() > MAX_PLUGIN_MIDDLEWARES
        || manifest.triggers.len() > MAX_PLUGIN_TRIGGERS
        || manifest.mcp_bridges.len() > MAX_PLUGIN_MCP_BRIDGES
        || manifest.modes.len() > MAX_VERTICAL_MODES
        || manifest.ui_panels.len() > MAX_VERTICAL_PANELS
        || manifest.hooks.len() > MAX_PLUGIN_HOOKS
        || manifest.status_pills.len() > MAX_STATUS_PILLS
        || manifest.settings.len() > MAX_SETTINGS_ENTRIES
    {
        return Err(PluginError::Manifest(
            "manifest declares too many extensions".to_string(),
        ));
    }

    if let Some(vertical) = &manifest.vertical {
        if !valid_name(&vertical.id) {
            return Err(PluginError::Manifest(format!(
                "invalid vertical id: {:?}",
                vertical.id
            )));
        }
        if !safe_display_text(&vertical.display_name, 120, false) {
            return Err(PluginError::Manifest(
                "vertical display_name must be safe text of 1..=120 bytes".to_string(),
            ));
        }
        for text in [&vertical.playful_name, &vertical.tagline]
            .into_iter()
            .flatten()
        {
            if !safe_display_text(text, 240, true) {
                return Err(PluginError::Manifest(
                    "vertical playful_name/tagline contains invalid text".to_string(),
                ));
            }
        }
        if !valid_hex_color(&vertical.accent_hex) {
            return Err(PluginError::Manifest(format!(
                "invalid vertical accent_hex: {:?}",
                vertical.accent_hex
            )));
        }
        for color in [&vertical.accent_ink_dark, &vertical.accent_ink_light]
            .into_iter()
            .flatten()
        {
            if !valid_hex_color(color) {
                return Err(PluginError::Manifest(format!(
                    "invalid vertical accent ink color: {color:?}"
                )));
            }
        }
        if let Some(file) = &vertical.system_prompt_file
            && !validate_relative_plugin_path(file)
        {
            return Err(PluginError::Manifest(format!(
                "unsafe vertical system_prompt_file: {file:?}"
            )));
        }
    }

    let mut mode_ids = std::collections::BTreeSet::new();
    let mut slash_commands = std::collections::BTreeSet::new();
    for mode in &manifest.modes {
        if !valid_name(&mode.id) || !mode_ids.insert(mode.id.clone()) {
            return Err(PluginError::Manifest(format!(
                "invalid or duplicate mode id: {:?}",
                mode.id
            )));
        }
        let slash = mode.slash_command.trim();
        let command_body = slash.strip_prefix('/').unwrap_or("");
        if slash != mode.slash_command
            || !valid_symbol(command_body, 48)
            || !slash_commands.insert(slash.to_ascii_lowercase())
        {
            return Err(PluginError::Manifest(format!(
                "invalid or duplicate mode slash_command: {:?}",
                mode.slash_command
            )));
        }
        if !safe_display_text(&mode.label, 120, false)
            || !safe_display_text(&mode.description, 1024, true)
        {
            return Err(PluginError::Manifest(format!(
                "invalid label or description for mode {:?}",
                mode.id
            )));
        }
        if !ALLOWED_PERMISSION_PROFILES.contains(&mode.permission_profile.as_str()) {
            return Err(PluginError::Manifest(format!(
                "invalid permission_profile for mode {:?}",
                mode.id
            )));
        }
        if mode.system_prompt_append.len() > MAX_VERTICAL_PROMPT_BYTES {
            return Err(PluginError::Manifest(format!(
                "system_prompt_append for mode {:?} exceeds {MAX_VERTICAL_PROMPT_BYTES} bytes",
                mode.id
            )));
        }
        if mode.system_prompt_append.chars().any(|ch| {
            let code = ch as u32;
            (code <= 0x1f && ch != '\n' && ch != '\t' && ch != '\r')
                || (0x7f..=0x9f).contains(&code)
        }) {
            return Err(PluginError::Manifest(format!(
                "system_prompt_append for mode {:?} contains control characters",
                mode.id
            )));
        }
        if mode.default_tools.len() > 64 {
            return Err(PluginError::Manifest(format!(
                "too many default_tools for mode {:?}",
                mode.id
            )));
        }
        for tool in &mode.default_tools {
            if tool.trim().is_empty() || tool.len() > 128 || tool.contains('\0') {
                return Err(PluginError::Manifest(format!(
                    "invalid default tool name in mode {:?}",
                    mode.id
                )));
            }
        }
        for capability in &mode.required_capabilities {
            if !ALLOWED_CAPABILITIES.contains(&capability.as_str()) {
                return Err(PluginError::Manifest(format!(
                    "unknown required capability {capability:?} in mode {:?}",
                    mode.id
                )));
            }
        }
    }
    if let Some(vertical) = &manifest.vertical
        && let Some(default_mode) = &vertical.default_mode
        && !mode_ids.contains(default_mode)
    {
        return Err(PluginError::Manifest(format!(
            "vertical default_mode {:?} is not a declared mode",
            default_mode
        )));
    }

    let command_names: std::collections::BTreeSet<&str> = manifest
        .commands
        .iter()
        .map(|command| command.name.trim().trim_start_matches('/'))
        .collect();

    let mut pill_ids = std::collections::BTreeSet::new();
    for pill in &manifest.status_pills {
        let context = format!("status_pill {:?}", pill.id);
        if !valid_symbol(&pill.id, 48) || !pill_ids.insert(pill.id.clone()) {
            return Err(PluginError::Manifest(format!(
                "invalid or duplicate status pill id: {:?}",
                pill.id
            )));
        }
        if !safe_display_text(&pill.label, 48, false) {
            return Err(PluginError::Manifest(format!(
                "invalid label for {context}"
            )));
        }
        if let Some(tone) = pill.tone.as_deref()
            && !ALLOWED_PILL_TONES.contains(&tone)
        {
            return Err(PluginError::Manifest(format!(
                "invalid tone for {context}: {tone:?}"
            )));
        }
        if !ALLOWED_REFRESH_ON.contains(&pill.refresh_on.as_str()) {
            return Err(PluginError::Manifest(format!(
                "invalid refresh_on for {context}: {:?}",
                pill.refresh_on
            )));
        }
        match (&pill.source_command, &pill.static_text) {
            (Some(command), None) => {
                let name = command.trim().trim_start_matches('/');
                if !command_names.contains(name) {
                    return Err(PluginError::Manifest(format!(
                        "{context} references undeclared command {command:?}"
                    )));
                }
            }
            (None, Some(text)) => {
                if !safe_display_text(text, 64, false) {
                    return Err(PluginError::Manifest(format!(
                        "invalid static_text for {context}"
                    )));
                }
            }
            (Some(_), Some(_)) => {
                return Err(PluginError::Manifest(format!(
                    "{context} must declare only one of source_command or static_text"
                )));
            }
            (None, None) => {
                return Err(PluginError::Manifest(format!(
                    "{context} must declare source_command or static_text"
                )));
            }
        }
    }

    let mut setting_keys = std::collections::BTreeSet::new();
    for setting in &manifest.settings {
        let context = format!("setting {:?}", setting.key);
        if !valid_symbol(&setting.key, 64) || !setting_keys.insert(setting.key.clone()) {
            return Err(PluginError::Manifest(format!(
                "invalid or duplicate setting key: {:?}",
                setting.key
            )));
        }
        if !safe_display_text(&setting.label, 120, false) {
            return Err(PluginError::Manifest(format!(
                "invalid label for {context}"
            )));
        }
        if let Some(description) = &setting.description
            && !safe_display_text(description, 240, true)
        {
            return Err(PluginError::Manifest(format!(
                "invalid description for {context}"
            )));
        }
        let constraints = TypedFieldBounds {
            kind: &setting.kind,
            options: &setting.options,
            min: setting.min,
            max: setting.max,
            min_length: setting.min_length,
            max_length: setting.max_length,
        };
        validate_typed_spec(&constraints, &context)?;
        validate_typed_default(setting.default.as_ref(), &constraints, &context)?;
    }
    let mut panel_ids = std::collections::BTreeSet::new();
    for panel in &manifest.ui_panels {
        if !valid_symbol(&panel.id, 48) || !panel_ids.insert(panel.id.clone()) {
            return Err(PluginError::Manifest(format!(
                "invalid or duplicate panel id: {:?}",
                panel.id
            )));
        }
        if !safe_display_text(&panel.title, 120, false) {
            return Err(PluginError::Manifest(format!(
                "invalid title for panel {:?}",
                panel.id
            )));
        }
        if !ALLOWED_SLOTS.contains(&panel.slot.as_str()) {
            return Err(PluginError::Manifest(format!(
                "invalid slot {:?} for panel {:?}",
                panel.slot, panel.id
            )));
        }
        if !ALLOWED_PANEL_KINDS.contains(&panel.kind.as_str()) {
            return Err(PluginError::Manifest(format!(
                "invalid kind {:?} for panel {:?}",
                panel.kind, panel.id
            )));
        }
        if !ALLOWED_REFRESH_ON.contains(&panel.refresh_on.as_str()) {
            return Err(PluginError::Manifest(format!(
                "invalid refresh_on {:?} for panel {:?}",
                panel.refresh_on, panel.id
            )));
        }
        if panel.source_command.is_some() && panel.source_mcp_tool.is_some() {
            return Err(PluginError::Manifest(format!(
                "panel {:?} must declare only one source",
                panel.id
            )));
        }
        if let Some(command) = &panel.source_command {
            let name = command.trim().trim_start_matches('/');
            if !command_names.contains(name) {
                return Err(PluginError::Manifest(format!(
                    "panel {:?} references undeclared command {:?}",
                    panel.id, command
                )));
            }
            if !manifest
                .capabilities
                .iter()
                .any(|capability| capability == "process")
            {
                return Err(PluginError::CapabilityDenied {
                    plugin: manifest.name.clone(),
                    capability: "process".to_string(),
                });
            }
        }
        if let Some(tool) = &panel.source_mcp_tool
            && (tool.is_empty()
                || tool.len() > 128
                || !tool
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':')))
        {
            return Err(PluginError::Manifest(format!(
                "panel {:?} has invalid source_mcp_tool",
                panel.id
            )));
        }
        if panel.kind == "action_bar"
            && panel.source_command.is_none()
            && panel.source_mcp_tool.is_none()
            && panel.actions.is_empty()
        {
            return Err(PluginError::Manifest(format!(
                "action_bar panel {:?} must declare actions or a source",
                panel.id
            )));
        }
        if panel.actions.len() > MAX_PANEL_ACTIONS {
            return Err(PluginError::Manifest(format!(
                "panel {:?} declares too many actions",
                panel.id
            )));
        }
        let mut action_ids = std::collections::BTreeSet::new();
        for action in &panel.actions {
            if !valid_symbol(&action.id, 48) || !action_ids.insert(action.id.clone()) {
                return Err(PluginError::Manifest(format!(
                    "invalid or duplicate action id in panel {:?}",
                    panel.id
                )));
            }
            if !safe_display_text(&action.label, 120, false) {
                return Err(PluginError::Manifest(format!(
                    "invalid action label in panel {:?}",
                    panel.id
                )));
            }
            let command = action.command.trim().trim_start_matches('/');
            if command.is_empty()
                || command.len() > 64
                || !command
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            {
                return Err(PluginError::Manifest(format!(
                    "invalid action command in panel {:?}",
                    panel.id
                )));
            }
            let normalized = command.to_ascii_lowercase();
            let is_mode_command = manifest.modes.iter().any(|mode| {
                mode.slash_command
                    .trim_start_matches('/')
                    .eq_ignore_ascii_case(&normalized)
            });
            if !command_names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&normalized))
                && !is_mode_command
            {
                return Err(PluginError::Manifest(format!(
                    "panel {:?} action references undeclared command {:?}",
                    panel.id, action.command
                )));
            }
            if action.args.len() > 32
                || action
                    .args
                    .iter()
                    .any(|arg| arg.len() > 1024 || !safe_display_text(arg, 1024, true))
            {
                return Err(PluginError::Manifest(format!(
                    "invalid action args in panel {:?}",
                    panel.id
                )));
            }
            if action.fields.len() > MAX_ACTION_FIELDS {
                return Err(PluginError::Manifest(format!(
                    "panel {:?} action {:?} declares too many fields",
                    panel.id, action.id
                )));
            }
            let mut field_keys = std::collections::BTreeSet::new();
            for field in &action.fields {
                let context = format!(
                    "panel {:?} action {:?} field {:?}",
                    panel.id, action.id, field.key
                );
                if !valid_symbol(&field.key, 64) || !field_keys.insert(field.key.clone()) {
                    return Err(PluginError::Manifest(format!(
                        "invalid or duplicate field key in {context}"
                    )));
                }
                if !safe_display_text(&field.label, 120, false) {
                    return Err(PluginError::Manifest(format!(
                        "invalid label for {context}"
                    )));
                }
                if let Some(description) = &field.description
                    && !safe_display_text(description, 240, true)
                {
                    return Err(PluginError::Manifest(format!(
                        "invalid description for {context}"
                    )));
                }
                let constraints = TypedFieldBounds {
                    kind: &field.kind,
                    options: &field.options,
                    min: field.min,
                    max: field.max,
                    min_length: field.min_length,
                    max_length: field.max_length,
                };
                validate_typed_spec(&constraints, &context)?;
                validate_typed_default(field.default.as_ref(), &constraints, &context)?;
            }
        }
    }

    let has = |cap: &str| manifest.capabilities.iter().any(|c| c == cap);
    let deny = |cap: &str| PluginError::CapabilityDenied {
        plugin: manifest.name.clone(),
        capability: cap.to_string(),
    };

    if !manifest.modes.is_empty() && !has("vertical.mode") {
        return Err(deny("vertical.mode"));
    }
    if !manifest.ui_panels.is_empty() && !has("ui.panels") {
        return Err(deny("ui.panels"));
    }
    if !manifest.status_pills.is_empty() && !has("ui.panels") {
        return Err(deny("ui.panels"));
    }
    if !manifest.settings.is_empty() && !has("ui.settings") {
        return Err(deny("ui.settings"));
    }
    if manifest
        .status_pills
        .iter()
        .any(|pill| pill.source_command.is_some())
        && !has("process")
    {
        return Err(deny("process"));
    }
    if manifest
        .ui_panels
        .iter()
        .any(|panel| panel.source_mcp_tool.is_some())
        && !has("mcp.bridge")
    {
        return Err(deny("mcp.bridge"));
    }

    Ok(())
}

/// Parses and fully validates a plugin manifest from TOML text.
///
/// # Errors
///
/// Returns [`PluginError::Manifest`] when the text is oversized, malformed,
/// names an invalid plugin, or declares an unsafe executable. Returns
/// [`PluginError::CapabilityDenied`] for unknown or missing required
/// capabilities.
pub fn parse_manifest(text: &str) -> Result<PluginManifest, PluginError> {
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(PluginError::Manifest(
            "manifest exceeds MAX_MANIFEST_BYTES".to_string(),
        ));
    }

    let manifest: PluginManifest = toml::from_str(text)
        .map_err(|err| PluginError::Manifest(format!("invalid TOML: {err}")))?;
    validate(&manifest)?;
    Ok(manifest)
}

/// Reads and bounds-checks a plugin manifest from disk.
///
/// Both the CLI discovery path and the daemon manifest loader call this
/// helper, so a symlink, special file, oversized manifest or non-UTF-8 file is
/// rejected before the content is loaded.
///
/// # Errors
///
/// Returns [`PluginError::Manifest`] when the path is not a regular file,
/// exceeds [`MAX_MANIFEST_BYTES`], or is not UTF-8; returns
/// [`PluginError::Io`] for filesystem errors.
pub fn read_plugin_manifest(path: &Path) -> Result<String, PluginError> {
    let metadata = std::fs::symlink_metadata(path).map_err(PluginError::Io)?;
    if !metadata.file_type().is_file() {
        return Err(PluginError::Manifest(
            "manifest is not a regular file".to_string(),
        ));
    }
    if metadata.len() > MAX_MANIFEST_BYTES {
        return Err(PluginError::Manifest(
            "manifest exceeds MAX_MANIFEST_BYTES".to_string(),
        ));
    }
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .map_err(PluginError::Io)?
    };
    #[cfg(not(unix))]
    let file = std::fs::File::open(path).map_err(PluginError::Io)?;
    let mut bytes = Vec::new();
    use std::io::Read as _;
    file.take(MAX_MANIFEST_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(PluginError::Io)?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(PluginError::Manifest(
            "manifest exceeds MAX_MANIFEST_BYTES".to_string(),
        ));
    }
    String::from_utf8(bytes)
        .map_err(|_| PluginError::Manifest("manifest is not valid UTF-8".to_string()))
}

/// Validates files referenced by a manifest against its plugin directory.
///
/// # Errors
///
/// Returns [`PluginError::Manifest`] or [`PluginError::Io`] when a referenced
/// prompt file is missing, traverses a symlink, escapes the plugin directory,
/// or exceeds its bound.
pub fn validate_plugin_files(
    manifest: &PluginManifest,
    plugin_root: &Path,
) -> Result<(), PluginError> {
    if let Some(vertical) = &manifest.vertical
        && let Some(file) = &vertical.system_prompt_file
    {
        read_plugin_text_file(plugin_root, file, MAX_SYSTEM_PROMPT_FILE_BYTES)?;
    }
    Ok(())
}

/// Generates the manifest and README text for a scaffold template.
fn template_files(template: &str, name: &str) -> Option<(String, String)> {
    let manifest = match template {
        "tool" => format!(
            "name = \"{name}\"\n\
             version = \"0.1.0\"\n\
             description = \"A tool plugin generated by fcode.\"\n\
             capabilities = [\"tools.register\"]\n\
             \n\
             [[tools]]\n\
             name = \"hello\"\n\
             description = \"Echo a greeting.\"\n\
             parameters = {{}}\n\
             executable = \"echo\"\n\
             args = [\"hello\"]\n"
        ),
        "middleware" => format!(
            "name = \"{name}\"\n\
             version = \"0.1.0\"\n\
             description = \"A middleware plugin generated by fcode.\"\n\
             capabilities = [\"middleware.tool\"]\n\
             \n\
             [[middlewares]]\n\
             hook = \"pre_tool\"\n\
             tool_pattern = \"*\"\n\
             action = \"annotate\"\n\
             message = \"middleware active\"\n"
        ),
        "statusline" => format!(
            "name = \"{name}\"\n\
             version = \"0.1.0\"\n\
             description = \"A statusline plugin generated by fcode.\"\n\
             capabilities = [\"ui.settings\"]\n\
             \n\
             [ui_schema]\n\
             statusline = true\n"
        ),
        _ => return None,
    };

    let readme = format!(
        "# {name}\n\n\
         Generated by `fcode plugin init --template {template}`.\n\n\
         Edit `fcode-plugin.toml` to describe your plugin, then run\n\
         `fcode plugin validate` to check it.\n"
    );

    Some((manifest, readme))
}

/// Creates a new plugin directory containing a manifest and README.
///
/// Supported templates are `"tool"`, `"middleware"`, and `"statusline"`.
/// The returned path is the newly created plugin directory.
///
/// # Errors
///
/// Returns [`PluginError::Manifest`] for an invalid name or unknown template,
/// and [`PluginError::Io`] when filesystem creation fails.
pub fn scaffold_plugin(
    parent_dir: &Path,
    name: &str,
    template: &str,
) -> Result<PathBuf, PluginError> {
    if !valid_name(name) {
        return Err(PluginError::Manifest(format!(
            "invalid plugin name: {name:?}"
        )));
    }

    let (manifest, readme) = template_files(template, name)
        .ok_or_else(|| PluginError::Manifest(format!("unknown scaffold template: {template:?}")))?;

    let dir = parent_dir.join(name);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join("fcode-plugin.toml"), manifest)?;
    std::fs::write(dir.join("README.md"), readme)?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_manifest() {
        let text = r#"
name = "demo-plugin"
version = "0.1.0"
description = "Demo plugin"
capabilities = ["tools.register", "commands.register"]

[[commands]]
name = "greet"
description = "Greet the user"
executable = "echo"
args = ["hi"]

[[tools]]
name = "demo.tool"
description = "A demo tool"
parameters = {}
executable = "echo"
"#;
        let manifest = parse_manifest(text).expect("manifest should parse");
        assert_eq!(manifest.name, "demo-plugin");
        assert_eq!(manifest.commands.len(), 1);
        assert_eq!(manifest.tools.len(), 1);
        assert!(manifest.ui_schema.is_none());
    }

    #[test]
    fn denies_unknown_and_missing_capabilities() {
        let unknown = r#"
name = "demo"
version = "0.1.0"
description = "Demo"
capabilities = ["not.a.capability"]
"#;
        assert!(matches!(
            parse_manifest(unknown),
            Err(PluginError::CapabilityDenied { .. })
        ));

        let missing = r#"
name = "demo"
version = "0.1.0"
description = "Demo"
capabilities = []

[[tools]]
name = "tool"
description = "Tool"
parameters = {}
executable = "echo"
"#;
        assert!(matches!(
            parse_manifest(missing),
            Err(PluginError::CapabilityDenied { capability, .. })
                if capability == "tools.register"
        ));
    }

    #[test]
    fn rejects_unsafe_executable() {
        for executable in ["../evil", "bin/evil", "bin\\evil", "..", ""] {
            let text = format!(
                "name = \"demo\"\n\
                 version = \"0.1.0\"\n\
                 description = \"Demo\"\n\
                 capabilities = [\"commands.register\"]\n\
                 \n\
                 [[commands]]\n\
                 name = \"bad\"\n\
                 description = \"Bad\"\n\
                 executable = '{executable}'\n"
            );
            assert!(
                matches!(parse_manifest(&text), Err(PluginError::Manifest(_))),
                "executable {executable:?} should be rejected"
            );
        }
    }

    #[test]
    fn parses_valid_v2_vertical_manifest() {
        let text = r##"
name = "demo-vertical"
version = "0.2.0"
description = "Demo vertical"
capabilities = ["commands.register", "process", "ui.panels", "vertical.mode"]

[vertical]
id = "demo"
display_name = "Demo Vertical"
playful_name = "Demo Lab"
tagline = "Focused work"
accent_hex = "#E5484D"
accent_ink_dark = "#FF6B70"
accent_ink_light = "#090D12"
default_mode = "focus"
system_prompt_file = "prompts/vertical.md"

[[commands]]
name = "status_json"
description = "Return demo status"
executable = "echo"
args = ["{}"]

[[modes]]
id = "focus"
slash_command = "/demo"
label = "Demo"
description = "Focused demo mode"
permission_profile = "plan"
system_prompt_append = "Stay in demo mode."
default_tools = ["read_file"]
required_capabilities = ["commands.register"]

[[ui_panels]]
id = "status"
title = "Demo Status"
slot = "inspector"
kind = "status_ledger"
source_command = "status_json"
refresh_on = "turn_end"
actions = [{ id = "refresh", label = "Refresh", command = "status_json", args = [] }]
"##;
        let manifest = parse_manifest(text).expect("v2 manifest should parse");
        assert_eq!(manifest.vertical.as_ref().expect("vertical").id, "demo");
        assert_eq!(manifest.modes.len(), 1);
        assert_eq!(manifest.ui_panels.len(), 1);
        assert_eq!(manifest.ui_panels[0].kind, "status_ledger");
    }

    #[test]
    fn rejects_v2_vertical_security_and_capability_violations() {
        let base = |extra: &str| {
            format!(
                "name = \"demo\"\nversion = \"0.1.0\"\ndescription = \"Demo\"\ncapabilities = [\"commands.register\", \"process\", \"ui.panels\", \"vertical.mode\"]\n{extra}"
            )
        };
        for bad in ["#BADAC", "E5484D", "#E5484DD", "#GGGGGG"] {
            let text = base(&format!(
                "[vertical]\nid = \"demo\"\ndisplay_name = \"Demo\"\naccent_hex = \"{bad}\"\n"
            ));
            assert!(
                matches!(parse_manifest(&text), Err(PluginError::Manifest(_))),
                "accent {bad:?} should fail"
            );
        }
        for path in [
            "../escape.md",
            "/abs.md",
            "a/../../b.md",
            "dir\\file.md",
            "",
        ] {
            let text = base(&format!(
                "[vertical]\nid = \"demo\"\ndisplay_name = \"Demo\"\naccent_hex = \"#E5484D\"\nsystem_prompt_file = '{path}'\n"
            ));
            assert!(
                matches!(parse_manifest(&text), Err(PluginError::Manifest(_))),
                "path {path:?} should fail"
            );
        }
        let bad_slash = base(
            "[[modes]]\nid = \"m1\"\nslash_command = \"math\"\nlabel = \"Math\"\npermission_profile = \"ask\"\n",
        );
        assert!(matches!(
            parse_manifest(&bad_slash),
            Err(PluginError::Manifest(_))
        ));
        let bad_profile = base(
            "[[modes]]\nid = \"m1\"\nslash_command = \"/math\"\nlabel = \"Math\"\npermission_profile = \"yolo\"\n",
        );
        assert!(matches!(
            parse_manifest(&bad_profile),
            Err(PluginError::Manifest(_))
        ));
        let bad_kind = base(
            "[[commands]]\nname = \"status_json\"\ndescription = \"Status\"\nexecutable = \"echo\"\n[[ui_panels]]\nid = \"p1\"\ntitle = \"P\"\nslot = \"inspector\"\nkind = \"html\"\nsource_command = \"status_json\"\n",
        );
        assert!(matches!(
            parse_manifest(&bad_kind),
            Err(PluginError::Manifest(_))
        ));
        let missing_cmd = base(
            "[[ui_panels]]\nid = \"p1\"\ntitle = \"P\"\nslot = \"inspector\"\nkind = \"table\"\nsource_command = \"missing\"\n",
        );
        assert!(matches!(
            parse_manifest(&missing_cmd),
            Err(PluginError::Manifest(_))
        ));
        let missing_cap = r##"
name = "demo"
version = "0.1.0"
description = "Demo"
capabilities = ["commands.register", "process"]
[[commands]]
name = "echo"
description = "Echo"
executable = "echo"
[vertical]
id = "demo"
display_name = "Demo"
accent_hex = "#E5484D"
[[ui_panels]]
id = "p1"
title = "P"
slot = "inspector"
kind = "action_bar"
actions = [{ id = "a", label = "A", command = "echo", args = [] }]
"##;
        assert!(matches!(
            parse_manifest(missing_cap),
            Err(PluginError::CapabilityDenied { capability, .. }) if capability == "ui.panels"
        ));
        let vertical_only = r##"
name = "demo"
version = "0.1.0"
description = "Demo"
capabilities = []
[vertical]
id = "demo"
display_name = "Demo"
accent_hex = "#E5484D"
"##;
        assert!(parse_manifest(vertical_only).is_ok());
        let mode_only = r##"
name = "demo"
version = "0.1.0"
description = "Demo"
capabilities = ["vertical.mode"]
[vertical]
id = "demo"
display_name = "Demo"
accent_hex = "#E5484D"
default_mode = "m"
[[modes]]
id = "m"
slash_command = "/demo"
label = "Demo"
permission_profile = "ask"
"##;
        assert!(parse_manifest(mode_only).is_ok());
        let undeclared_action = base(
            "[[ui_panels]]\nid = \"p1\"\ntitle = \"P\"\nslot = \"inspector\"\nkind = \"action_bar\"\nactions = [{ id = \"a\", label = \"A\", command = \"missing\", args = [] }]\n",
        );
        assert!(matches!(
            parse_manifest(&undeclared_action),
            Err(PluginError::Manifest(_))
        ));
        let bad_refresh = base(
            "[[commands]]\nname = \"status_json\"\ndescription = \"Status\"\nexecutable = \"echo\"\n[[ui_panels]]\nid = \"p1\"\ntitle = \"P\"\nslot = \"inspector\"\nkind = \"key_value\"\nsource_command = \"status_json\"\nrefresh_on = \"always\"\n",
        );
        assert!(matches!(
            parse_manifest(&bad_refresh),
            Err(PluginError::Manifest(_))
        ));
    }

    #[test]
    fn lifecycle_hooks_require_capabilities_and_valid_fields() {
        let base = |capabilities: &str, extra: &str| {
            format!(
                r#"
name = "hook-demo"
version = "0.1.0"
description = "Hook demo"
capabilities = [{capabilities}]
{extra}
"#
            )
        };
        let valid = base(
            r#""hooks.lifecycle", "process""#,
            r#"
[[hooks]]
name = "session-note"
event = "session_start"
action = "annotate"
message = "hello"

[[hooks]]
name = "compaction-guard"
event = "before_compaction"
action = "block"
executable = "sh"
args = ["-c", "exit 1"]
timeout_ms = 100
"#,
        );
        let manifest = parse_manifest(&valid).expect("valid hooks manifest");
        assert_eq!(manifest.hooks.len(), 2);
        assert_eq!(manifest.hooks[0].event, "session_start");
        assert_eq!(manifest.hooks[1].action, "block");
        assert_eq!(manifest.hooks[1].timeout_ms, Some(100));
        assert!(
            parse_manifest(&base(
                r#""hooks.lifecycle""#,
                r#"
[[hooks]]
name = "observe-only"
event = "after_compaction"
action = "observe"
"#,
            ))
            .is_ok(),
            "declarative hooks need no process capability"
        );

        let cases = [
            (
                r#""process""#,
                r#"
[[hooks]]
name = "no-lifecycle"
event = "session_start"
action = "observe"
"#,
                "hooks.lifecycle",
            ),
            (
                r#""hooks.lifecycle""#,
                r#"
[[hooks]]
name = "needs-process"
event = "session_start"
action = "observe"
executable = "echo"
"#,
                "process",
            ),
        ];
        for (capabilities, extra, wanted) in cases {
            match parse_manifest(&base(capabilities, extra)) {
                Err(PluginError::CapabilityDenied { capability, .. }) => {
                    assert_eq!(capability, wanted);
                }
                other => panic!("expected capability denial for {wanted}, got {other:?}"),
            }
        }

        let hook = |name: &str, event: &str, action: &str, extra: &str| {
            format!(
                r#"
[[hooks]]
name = "{name}"
event = "{event}"
action = "{action}"
{extra}
"#
            )
        };
        let hook_cap = r#""hooks.lifecycle", "process""#;
        let long_name = format!("a{}", "b".repeat(48));
        let long_message = format!("message = \"{}\"", "m".repeat(1025));
        let too_many_args = format!(
            "args = [{}]",
            (0..=MAX_HOOK_ARGS)
                .map(|index| format!("\"a{index}\""))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let long_arg = format!("args = [\"{}\"]", "a".repeat(MAX_HOOK_ARG_BYTES + 1));
        let invalid: Vec<(String, &str)> = vec![
            (
                hook("bad-event", "turn_end", "observe", ""),
                "unknown lifecycle hook event",
            ),
            (
                hook("bad-action", "session_start", "mutate", ""),
                "unknown hook action",
            ),
            (
                hook(
                    "block-unsafe",
                    "file_changed",
                    "block",
                    r#"executable = "sh""#,
                ),
                "may only block",
            ),
            (
                hook("block-no-exec", "before_compaction", "block", ""),
                "requires an executable",
            ),
            (
                hook(
                    "unsafe-exec",
                    "session_start",
                    "observe",
                    r#"executable = "../sh""#,
                ),
                "unsafe executable",
            ),
            (
                hook("too-fast", "session_start", "observe", "timeout_ms = 99"),
                "timeout_ms must be",
            ),
            (
                hook("too-slow", "session_start", "observe", "timeout_ms = 15001"),
                "timeout_ms must be",
            ),
            (
                hook("bad name", "session_start", "observe", ""),
                "invalid or duplicate hook name",
            ),
            (
                hook(&long_name, "session_start", "observe", ""),
                "invalid or duplicate hook name",
            ),
            (
                hook(
                    "control-message",
                    "session_start",
                    "observe",
                    r#"message = "bad\u001bvalue""#,
                ),
                "invalid message for hook",
            ),
            (
                hook("long-message", "session_start", "observe", &long_message),
                "invalid message for hook",
            ),
            (
                hook("many-args", "session_start", "observe", &too_many_args),
                "invalid args for hook",
            ),
            (
                hook("long-arg", "session_start", "observe", &long_arg),
                "invalid args for hook",
            ),
            (
                hook(
                    "nul-arg",
                    "session_start",
                    "observe",
                    r#"args = ["bad\u0000arg"]"#,
                ),
                "invalid args for hook",
            ),
        ];
        for (extra, wanted) in invalid {
            match parse_manifest(&base(hook_cap, &extra)) {
                Err(PluginError::Manifest(message)) => {
                    assert!(
                        message.contains(wanted),
                        "expected reason containing {wanted:?}, got {message:?} for:\n{extra}"
                    );
                }
                other => panic!("expected manifest rejection for:\n{extra}, got {other:?}"),
            }
        }
        let duplicate = format!(
            "{}{}",
            hook("duplicate", "session_start", "observe", ""),
            hook("duplicate", "prompt_sent", "observe", "")
        );
        match parse_manifest(&base(hook_cap, &duplicate)) {
            Err(PluginError::Manifest(message)) => {
                assert!(
                    message.contains("invalid or duplicate hook name"),
                    "{message}"
                );
            }
            other => panic!("duplicate hook names must be rejected, got {other:?}"),
        }

        let mut many = String::new();
        for index in 0..=MAX_PLUGIN_HOOKS {
            many.push_str(&format!(
                "[[hooks]]\nname = \"h{index}\"\nevent = \"session_start\"\naction = \"observe\"\n"
            ));
        }
        match parse_manifest(&base(hook_cap, &many)) {
            Err(PluginError::Manifest(message)) => {
                assert!(message.contains("too many extensions"), "{message}");
            }
            other => panic!("too many hooks must be rejected, got {other:?}"),
        }
    }

    #[test]
    fn read_plugin_text_file_rejects_traversal_and_symlinks() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("prompts")).expect("mkdir");
        std::fs::write(dir.path().join("prompts/vertical.md"), "prompt body").expect("write");
        let text = read_plugin_text_file(dir.path(), "prompts/vertical.md", 1024)
            .expect("safe prompt should read");
        assert_eq!(text, "prompt body");
        assert!(matches!(
            read_plugin_text_file(dir.path(), "../outside.md", 1024),
            Err(PluginError::Manifest(_))
        ));
        let outside = tempfile::NamedTempFile::new().expect("outside");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), dir.path().join("prompts/link.md"))
                .expect("symlink");
            assert!(matches!(
                read_plugin_text_file(dir.path(), "prompts/link.md", 1024),
                Err(PluginError::Manifest(_))
            ));
        }
        let _ = outside;
    }

    #[test]
    fn parses_status_pills_settings_and_action_fields() {
        let text = r##"
name = "demo-vertical"
version = "0.2.0"
description = "Demo vertical"
capabilities = ["commands.register", "process", "ui.panels", "ui.settings", "vertical.mode"]

[vertical]
id = "demo"
display_name = "Demo Vertical"
accent_hex = "#E5484D"

[[commands]]
name = "status_json"
description = "Return demo status"
executable = "echo"
args = ["{}"]

[[status_pills]]
id = "health"
label = "Health"
tone = "ok"
source_command = "status_json"
refresh_on = "turn_end"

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

[[ui_panels]]
id = "actions"
title = "Actions"
slot = "inspector"
kind = "action_bar"
actions = [{ id = "run", label = "Run", command = "status_json", args = [], fields = [
  { key = "target", label = "Target", kind = "string", required = true, min_length = 1, max_length = 32 },
  { key = "mode", label = "Mode", kind = "enum", options = ["fast", "safe"], default = "safe" }
] }]
"##;
        let manifest = parse_manifest(text).expect("manifest should parse");
        assert_eq!(manifest.status_pills.len(), 1);
        assert_eq!(manifest.settings.len(), 2);
        assert_eq!(manifest.ui_panels[0].actions[0].fields.len(), 2);
    }

    #[test]
    fn rejects_invalid_status_pills_settings_and_fields() {
        let bad_pill = r##"
name = "demo"
version = "0.1.0"
description = "Demo"
capabilities = ["commands.register", "process", "ui.panels"]
[[commands]]
name = "status_json"
description = "S"
executable = "echo"
[[status_pills]]
id = "health"
label = "Health"
tone = "loud"
source_command = "status_json"
"##;
        assert!(matches!(
            parse_manifest(bad_pill),
            Err(PluginError::Manifest(_))
        ));

        let bad_setting = r##"
name = "demo"
version = "0.1.0"
description = "Demo"
capabilities = ["ui.settings"]
[[settings]]
key = "mode"
label = "Mode"
kind = "enum"
options = []
"##;
        assert!(matches!(
            parse_manifest(bad_setting),
            Err(PluginError::Manifest(_))
        ));

        let bad_field = r##"
name = "demo"
version = "0.1.0"
description = "Demo"
capabilities = ["commands.register", "process", "ui.panels"]
[[commands]]
name = "run"
description = "Run"
executable = "echo"
[[ui_panels]]
id = "actions"
title = "Actions"
slot = "inspector"
kind = "action_bar"
actions = [{ id = "run", label = "Run", command = "run", fields = [
  { key = "count", label = "Count", kind = "number", min = 5, max = 1 }
] }]
"##;
        assert!(matches!(
            parse_manifest(bad_field),
            Err(PluginError::Manifest(_))
        ));

        let missing_cap = r##"
name = "demo"
version = "0.1.0"
description = "Demo"
capabilities = ["commands.register", "ui.panels"]
[[commands]]
name = "health"
description = "Health"
executable = "echo"
[[status_pills]]
id = "x"
label = "X"
source_command = "health"
"##;
        assert!(
            matches!(parse_manifest(missing_cap), Err(PluginError::CapabilityDenied { capability, .. }) if capability == "process")
        );
    }

    #[test]
    fn scaffolds_all_templates() {
        let base = std::env::temp_dir().join(format!("fcode-plugin-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);

        for template in ["tool", "middleware", "statusline"] {
            let name = format!("scaffold-{template}");
            let dir = scaffold_plugin(&base, &name, template).expect("scaffold should succeed");
            assert!(dir.join("fcode-plugin.toml").is_file());
            assert!(dir.join("README.md").is_file());

            let text = std::fs::read_to_string(dir.join("fcode-plugin.toml")).unwrap();
            let manifest = parse_manifest(&text).expect("scaffolded manifest should be valid");
            assert_eq!(manifest.name, name);
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}
