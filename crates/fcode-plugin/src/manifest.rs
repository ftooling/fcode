// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Manifest model, validation, parsing, and scaffolding for fcode plugins.
//!
//! A plugin declares its identity, requested capabilities, and contributed
//! extensions in a `fcode-plugin.toml` file. [`parse_manifest`] is the single
//! entry point that turns untrusted text into a validated [`PluginManifest`].

use crate::error::PluginError;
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
    "automation.trigger",
    "mcp.bridge",
];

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
