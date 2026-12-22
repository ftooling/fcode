// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! ACP per-session and per-prompt extension parsing (`_meta` plus native
//! `mcpServers` / `systemPrompt` fields).

use fcode_mcp::McpServerConfig;
use serde_json::{Map, Value};

/// Session-level ACP extension options.
#[derive(Debug, Clone, Default)]
pub struct SessionConfig {
    /// Headless runtime/approval mode.
    pub runtime_mode: Option<String>,
    /// Instructions appended to the system prompt.
    pub system_prompt_append: Option<String>,
    /// Per-session step budget override.
    pub max_steps: Option<u32>,
    /// Per-session output token cap override.
    pub max_tokens: Option<u32>,
    /// Per-session model route (may carry `#variant`).
    pub model: Option<String>,
    /// Trust host-injected MCP servers for headless auto-approval.
    pub trust_mcp: Option<bool>,
    /// Ephemeral per-session external MCP servers.
    pub mcp_servers: Vec<McpServerConfig>,
}

/// Per-prompt overrides layered over [`SessionConfig`].
#[derive(Debug, Clone, Default)]
pub struct PromptOverrides {
    /// Per-prompt runtime mode override.
    pub runtime_mode: Option<String>,
    /// Per-prompt system prompt append override.
    pub system_prompt_append: Option<String>,
    /// Per-prompt step budget override.
    pub max_steps: Option<u32>,
    /// Per-prompt output token cap override.
    pub max_tokens: Option<u32>,
    /// Per-prompt model route override.
    pub model: Option<String>,
    /// Per-prompt MCP trust override.
    pub trust_mcp: Option<bool>,
}

/// Combined options handed to a prompt executor.
#[derive(Debug, Clone, Default)]
pub struct PromptContextOptions {
    /// Session options captured at `session/new`.
    pub session: SessionConfig,
    /// Prompt options parsed from `session/prompt` `_meta`.
    pub prompt: PromptOverrides,
}

const RUNTIME_MODES: [&str; 4] = [
    "approval-required",
    "auto-accept-edits",
    "auto",
    "full-access",
];

fn parse_runtime_mode(value: &str) -> Result<String, String> {
    let normalized = value.trim().to_ascii_lowercase().replace('_', "-");
    let canonical = match normalized.as_str() {
        "approval-required" | "ask" | "read-only" => "approval-required",
        "auto-accept-edits" | "auto-edit" => "auto-accept-edits",
        "auto" | "swarm-auto" => "auto",
        "full-access" | "full" | "yolo" => "full-access",
        other => {
            return Err(format!(
                "unknown runtime_mode `{other}`; expected one of {}",
                RUNTIME_MODES.join(", ")
            ));
        }
    };
    Ok(canonical.to_string())
}

fn parse_model_with_variant(meta: &Map<String, Value>) -> Result<Option<String>, String> {
    let model = meta
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let variant = meta
        .get("variant")
        .or_else(|| meta.get("model_variant"))
        .or_else(|| meta.get("reasoning_effort"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    match (model, variant) {
        (Some(model), Some(variant)) if !model.contains('#') => {
            Ok(Some(format!("{model}#{variant}")))
        }
        (Some(model), _) => Ok(Some(model)),
        (None, Some(variant)) => Ok(Some(format!("#{variant}"))),
        (None, None) => Ok(None),
    }
}

fn parse_common_into(
    meta: &Map<String, Value>,
    runtime_mode: &mut Option<String>,
    system_prompt_append: &mut Option<String>,
    max_steps: &mut Option<u32>,
    max_tokens: &mut Option<u32>,
    model: &mut Option<String>,
    trust_mcp: &mut Option<bool>,
) -> Result<(), String> {
    if let Some(raw) = meta
        .get("runtime_mode")
        .or_else(|| meta.get("approval_policy"))
    {
        let text = raw
            .as_str()
            .ok_or_else(|| "runtime_mode must be a string".to_string())?;
        *runtime_mode = Some(parse_runtime_mode(text)?);
    }
    if let Some(raw) = meta.get("system_prompt_append") {
        let text = raw
            .as_str()
            .ok_or_else(|| "system_prompt_append must be a string".to_string())?;
        let trimmed = text.trim();
        if trimmed.len() > 32 * 1024 {
            return Err("system_prompt_append exceeds 32768 bytes".to_string());
        }
        if !trimmed.is_empty() {
            match system_prompt_append
                .as_deref()
                .filter(|value| !value.is_empty())
            {
                Some(existing) => {
                    *system_prompt_append = Some(format!("{existing}\n\n{trimmed}"));
                }
                None => *system_prompt_append = Some(trimmed.to_string()),
            }
        }
    }
    if let Some(raw) = meta.get("max_steps") {
        let value = raw
            .as_u64()
            .ok_or_else(|| "max_steps must be a positive integer".to_string())?;
        if value == 0 || value > 512 {
            return Err("max_steps must be between 1 and 512".to_string());
        }
        *max_steps = Some(value as u32);
    }
    if let Some(raw) = meta.get("max_tokens") {
        let value = raw
            .as_u64()
            .ok_or_else(|| "max_tokens must be a positive integer".to_string())?;
        if value == 0 || value > 131_072 {
            return Err("max_tokens must be between 1 and 131072".to_string());
        }
        *max_tokens = Some(value as u32);
    }
    if let Some(parsed) = parse_model_with_variant(meta)? {
        *model = Some(parsed);
    }
    if let Some(raw) = meta.get("trust_mcp") {
        *trust_mcp = Some(
            raw.as_bool()
                .ok_or_else(|| "trust_mcp must be a boolean".to_string())?,
        );
    }
    Ok(())
}

/// Apply `_meta` extension fields onto a [`SessionConfig`].
///
/// # Errors
///
/// Returns a validation error for malformed field types.
pub fn apply_session_meta(
    config: &mut SessionConfig,
    meta: Option<&Map<String, Value>>,
) -> Result<(), String> {
    let Some(meta) = meta else {
        return Ok(());
    };
    parse_common_into(
        meta,
        &mut config.runtime_mode,
        &mut config.system_prompt_append,
        &mut config.max_steps,
        &mut config.max_tokens,
        &mut config.model,
        &mut config.trust_mcp,
    )?;
    if let Some(raw) = meta.get("mcp_servers") {
        let servers: Vec<McpServerConfig> = serde_json::from_value(raw.clone())
            .map_err(|error| format!("invalid _meta.mcp_servers: {error}"))?;
        config.mcp_servers.extend(servers);
    }
    Ok(())
}

/// Parse per-prompt `_meta` overrides.
///
/// # Errors
///
/// Returns a validation error for malformed field types.
pub fn parse_prompt_meta(meta: Option<&Map<String, Value>>) -> Result<PromptOverrides, String> {
    let mut overrides = PromptOverrides::default();
    let Some(meta) = meta else {
        return Ok(overrides);
    };
    parse_common_into(
        meta,
        &mut overrides.runtime_mode,
        &mut overrides.system_prompt_append,
        &mut overrides.max_steps,
        &mut overrides.max_tokens,
        &mut overrides.model,
        &mut overrides.trust_mcp,
    )?;
    Ok(overrides)
}

/// Parse an ACP `systemPrompt` text payload into plain text.
///
/// Only `append` mode is supported; text content blocks are concatenated.
///
/// # Errors
///
/// Returns a validation error for `override` mode or non-text content.
pub fn parse_system_prompt_blocks(mode: &str, text_blocks: Vec<String>) -> Result<String, String> {
    if !mode.eq_ignore_ascii_case("append") {
        return Err(format!(
            "unsupported systemPrompt mode `{mode}`; only append is supported"
        ));
    }
    let joined = text_blocks.join("\n");
    if joined.len() > 32 * 1024 {
        return Err("systemPrompt exceeds 32768 bytes".to_string());
    }
    Ok(joined)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn meta_parses_runtime_and_model_variant() {
        let meta = json!({
            "runtime_mode": "auto-accept-edits",
            "system_prompt_append": "workspace rule",
            "max_steps": 120,
            "max_tokens": 32768,
            "model": "google-vertex/gemini-4-neon",
            "variant": "high",
            "trust_mcp": true
        });
        let mut config = SessionConfig::default();
        apply_session_meta(&mut config, meta.as_object()).expect("meta");
        assert_eq!(config.runtime_mode.as_deref(), Some("auto-accept-edits"));
        assert_eq!(
            config.system_prompt_append.as_deref(),
            Some("workspace rule")
        );
        assert_eq!(config.max_steps, Some(120));
        assert_eq!(config.max_tokens, Some(32768));
        assert_eq!(
            config.model.as_deref(),
            Some("google-vertex/gemini-4-neon#high")
        );
        assert_eq!(config.trust_mcp, Some(true));
    }

    #[test]
    fn unknown_runtime_mode_is_rejected() {
        let mut config = SessionConfig::default();
        let meta = json!({"runtime_mode": "root"});
        assert!(apply_session_meta(&mut config, meta.as_object()).is_err());
    }
}
