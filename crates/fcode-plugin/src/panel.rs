// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared declarative panel JSON wire contract (v2, schema_version 1).
//!
//! Plugins return data only through a plugin command or MCP tool. The host
//! validates the payload against the declared panel kind before rendering it
//! with escaped templates, so arbitrary HTML or JavaScript never enters the UI.

use serde_json::Value;

use crate::error::PluginError;

/// Maximum accepted JSON payload size for one panel fetch.
pub const MAX_PANEL_JSON_BYTES: usize = 256 * 1024;
/// Maximum accepted items/entries/rows/lines/actions in one payload.
pub const MAX_PANEL_ENTRIES: usize = 500;
/// Maximum accepted string length of one panel value.
pub const MAX_PANEL_STRING_CHARS: usize = 8192;
/// Maximum accepted table columns.
pub const MAX_TABLE_COLUMNS: usize = 16;

const TONES: &[&str] = &["neutral", "accent", "ok", "warn", "danger"];
const LOG_LEVELS: &[&str] = &["info", "warn", "error"];

fn invalid(message: impl Into<String>) -> PluginError {
    PluginError::Manifest(format!("invalid panel payload: {}", message.into()))
}

fn safe_panel_text(value: &str, context: &str, max_chars: usize) -> Result<(), PluginError> {
    if value.chars().count() > max_chars {
        return Err(invalid(format!("{context} exceeds {max_chars} characters")));
    }
    for ch in value.chars() {
        let code = ch as u32;
        let disallowed =
            (code <= 0x08) || (0x0b..=0x1f).contains(&code) || (0x7f..=0x9f).contains(&code);
        if disallowed {
            return Err(invalid(format!(
                "{context} contains a disallowed control character"
            )));
        }
    }
    Ok(())
}

fn required_string<'a>(
    object: &'a serde_json::Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<&'a str, PluginError> {
    let value = object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| invalid(format!("{context}.{key} must be a string")))?;
    safe_panel_text(value, &format!("{context}.{key}"), MAX_PANEL_STRING_CHARS)?;
    Ok(value)
}

fn optional_string<'a>(
    object: &'a serde_json::Map<String, Value>,
    key: &str,
    context: &str,
) -> Result<Option<&'a str>, PluginError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => {
            safe_panel_text(value, &format!("{context}.{key}"), MAX_PANEL_STRING_CHARS)?;
            Ok(Some(value.as_str()))
        }
        Some(_) => Err(invalid(format!("{context}.{key} must be a string"))),
    }
}

fn validate_tone(value: Option<&str>, context: &str) -> Result<(), PluginError> {
    if let Some(tone) = value
        && !TONES.contains(&tone)
    {
        return Err(invalid(format!(
            "{context}.tone must be neutral, accent, ok, warn, or danger"
        )));
    }
    Ok(())
}

fn object<'a>(
    value: &'a Value,
    context: &str,
) -> Result<&'a serde_json::Map<String, Value>, PluginError> {
    value
        .as_object()
        .ok_or_else(|| invalid(format!("{context} must be an object")))
}

fn array<'a>(value: Option<&'a Value>, context: &str) -> Result<&'a Vec<Value>, PluginError> {
    value
        .and_then(Value::as_array)
        .ok_or_else(|| invalid(format!("{context} must be an array")))
}

/// Validates a panel JSON payload against its declared kind and the shared
/// schema_version=1 wire contract.
///
/// # Errors
///
/// Returns [`PluginError::Manifest`] when the payload is not an object,
/// declares a different schema_version or kind, misses required fields, uses
/// unknown tones/levels, or exceeds bounded entry/string limits.
pub fn validate_panel_payload(declared_kind: &str, value: &Value) -> Result<(), PluginError> {
    let root = object(value, "payload")?;
    let version = root
        .get("schema_version")
        .and_then(Value::as_u64)
        .ok_or_else(|| invalid("schema_version must be 1"))?;
    if version != 1 {
        return Err(invalid(format!(
            "unsupported schema_version {version}; expected 1"
        )));
    }
    let kind = root
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("kind must be a string"))?;
    if kind != declared_kind {
        return Err(invalid(format!(
            "payload kind `{kind}` does not match panel kind `{declared_kind}`"
        )));
    }

    match kind {
        "status_ledger" => {
            if let Some(badge) = root.get("badge").filter(|badge| !badge.is_null()) {
                let badge = object(badge, "badge")?;
                required_string(badge, "label", "badge")?;
                validate_tone(optional_string(badge, "tone", "badge")?, "badge")?;
            }
            let items = array(root.get("items"), "items")?;
            if items.len() > MAX_PANEL_ENTRIES {
                return Err(invalid("items exceeds the entry limit"));
            }
            for (index, item) in items.iter().enumerate() {
                let context = format!("items[{index}]");
                let item = object(item, &context)?;
                required_string(item, "label", &context)?;
                required_string(item, "value", &context)?;
                validate_tone(optional_string(item, "tone", &context)?, &context)?;
            }
        }
        "key_value" => {
            let entries = array(root.get("entries"), "entries")?;
            if entries.len() > MAX_PANEL_ENTRIES {
                return Err(invalid("entries exceeds the entry limit"));
            }
            for (index, entry) in entries.iter().enumerate() {
                let context = format!("entries[{index}]");
                let entry = object(entry, &context)?;
                required_string(entry, "key", &context)?;
                required_string(entry, "value", &context)?;
            }
        }
        "table" => {
            let columns = array(root.get("columns"), "columns")?;
            if columns.is_empty() || columns.len() > MAX_TABLE_COLUMNS {
                return Err(invalid(format!(
                    "columns must contain 1..={MAX_TABLE_COLUMNS} entries"
                )));
            }
            for (index, column) in columns.iter().enumerate() {
                let text = column
                    .as_str()
                    .ok_or_else(|| invalid(format!("columns[{index}] must be a string")))?;
                safe_panel_text(text, &format!("columns[{index}]"), MAX_PANEL_STRING_CHARS)?;
            }
            let rows = array(root.get("rows"), "rows")?;
            if rows.len() > MAX_PANEL_ENTRIES {
                return Err(invalid("rows exceeds the entry limit"));
            }
            for (row_index, row) in rows.iter().enumerate() {
                let cells = row
                    .as_array()
                    .ok_or_else(|| invalid(format!("rows[{row_index}] must be an array")))?;
                if cells.len() != columns.len() {
                    return Err(invalid(format!(
                        "rows[{row_index}] must contain {} cells",
                        columns.len()
                    )));
                }
                for (cell_index, cell) in cells.iter().enumerate() {
                    let text = cell.as_str().ok_or_else(|| {
                        invalid(format!("rows[{row_index}][{cell_index}] must be a string"))
                    })?;
                    safe_panel_text(
                        text,
                        &format!("rows[{row_index}][{cell_index}]"),
                        MAX_PANEL_STRING_CHARS,
                    )?;
                }
            }
            let _ = optional_string(root, "empty_text", "payload")?;
        }
        "log_stream" => {
            let lines = array(root.get("lines"), "lines")?;
            if lines.len() > MAX_PANEL_ENTRIES {
                return Err(invalid("lines exceeds the entry limit"));
            }
            for (index, line) in lines.iter().enumerate() {
                let context = format!("lines[{index}]");
                let line = object(line, &context)?;
                required_string(line, "ts", &context)?;
                let level = required_string(line, "level", &context)?;
                if !LOG_LEVELS.contains(&level) {
                    return Err(invalid(format!(
                        "{context}.level must be info, warn, or error"
                    )));
                }
                required_string(line, "text", &context)?;
            }
        }
        "action_bar" => {
            let actions = array(root.get("actions"), "actions")?;
            if actions.len() > MAX_PANEL_ENTRIES {
                return Err(invalid("actions exceeds the entry limit"));
            }
            for (index, action) in actions.iter().enumerate() {
                let context = format!("actions[{index}]");
                let action = object(action, &context)?;
                required_string(action, "id", &context)?;
                required_string(action, "label", &context)?;
                required_string(action, "command", &context)?;
                let args = array(action.get("args"), &format!("{context}.args"))?;
                if args.len() > 32 {
                    return Err(invalid(format!("{context}.args exceeds 32 items")));
                }
                for (arg_index, arg) in args.iter().enumerate() {
                    let text = arg.as_str().ok_or_else(|| {
                        invalid(format!("{context}.args[{arg_index}] must be a string"))
                    })?;
                    safe_panel_text(
                        text,
                        &format!("{context}.args[{arg_index}]"),
                        MAX_PANEL_STRING_CHARS,
                    )?;
                }
            }
        }
        other => return Err(invalid(format!("unknown panel kind `{other}`"))),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_every_declared_kind() {
        let cases = [
            (
                "status_ledger",
                json!({"schema_version": 1, "kind": "status_ledger", "badge": {"label": "ok", "tone": "ok"}, "items": [{"label": "a", "value": "b", "tone": "neutral"}]}),
            ),
            (
                "key_value",
                json!({"schema_version": 1, "kind": "key_value", "entries": [{"key": "a", "value": "b"}]}),
            ),
            (
                "table",
                json!({"schema_version": 1, "kind": "table", "columns": ["a", "b"], "rows": [["1", "2"]], "empty_text": "none"}),
            ),
            (
                "log_stream",
                json!({"schema_version": 1, "kind": "log_stream", "lines": [{"ts": "t", "level": "info", "text": "hi"}]}),
            ),
            (
                "action_bar",
                json!({"schema_version": 1, "kind": "action_bar", "actions": [{"id": "run", "label": "Run", "command": "go", "args": ["x"]}]}),
            ),
        ];
        for (kind, payload) in cases {
            validate_panel_payload(kind, &payload).expect("valid payload");
        }
    }

    #[test]
    fn rejects_wrong_shape_and_unknown_values() {
        let bad = [
            (
                "table",
                json!({"schema_version": 1, "kind": "table", "columns": ["a"], "rows": [["1", "2"]]}),
            ),
            (
                "key_value",
                json!({"schema_version": 2, "kind": "key_value", "entries": []}),
            ),
            (
                "key_value",
                json!({"schema_version": 1, "kind": "table", "entries": []}),
            ),
            (
                "log_stream",
                json!({"schema_version": 1, "kind": "log_stream", "lines": [{"ts": "t", "level": "trace", "text": "x"}]}),
            ),
            (
                "status_ledger",
                json!({"schema_version": 1, "kind": "status_ledger", "items": [{"label": "a", "value": "b", "tone": "loud"}]}),
            ),
            (
                "table",
                json!({"schema_version": 1, "kind": "table", "columns": [1], "rows": []}),
            ),
        ];
        for (kind, payload) in bad {
            assert!(validate_panel_payload(kind, &payload).is_err());
        }
    }
}
