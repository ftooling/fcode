// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Host-owned extension point payloads for vertical packs.
//!
//! Packs are untrusted manifests: every status pill, setting, and guided
//! action field is validated and bounded before it reaches the render path.
//! Oversized or malformed payloads fail closed and leave the TUI functional.

use serde_json::{Map, Value};

/// Maximum serialized bytes accepted for one status pill response.
pub const MAX_STATUS_PILL_PAYLOAD_BYTES: usize = 16 * 1024;
/// Maximum number of status pills rendered from one pack.
pub const MAX_STATUS_PILLS: usize = 12;
/// Maximum bytes accepted for one pill label.
pub const MAX_STATUS_PILL_LABEL_BYTES: usize = 48;
/// Maximum bytes accepted for one rendered pill value.
pub const MAX_STATUS_PILL_TEXT_BYTES: usize = 64;
/// Maximum serialized bytes accepted for one pack settings response.
pub const MAX_PACK_SETTINGS_PAYLOAD_BYTES: usize = 64 * 1024;
/// Maximum number of pack-scoped settings rendered by the TUI.
pub const MAX_PACK_SETTINGS: usize = 32;
/// Maximum number of guided form fields rendered for one action.
pub const MAX_GUIDED_ACTION_FIELDS: usize = 16;
/// Maximum options rendered for one enum field.
pub const MAX_FIELD_OPTIONS: usize = 32;

const ALLOWED_PILL_TONES: &[&str] = &["neutral", "accent", "ok", "warn", "danger"];
const ALLOWED_FIELD_KINDS: &[&str] = &["bool", "string", "enum", "number"];

/// One validated statusline/header pill.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StatusPill {
    /// Stable pill identifier.
    pub id: String,
    /// Bounded display label.
    pub label: String,
    /// Bounded evaluated value, empty when the pill failed.
    pub text: String,
    /// Validated tone token.
    pub tone: String,
    /// Whether the last evaluation succeeded.
    pub ok: bool,
}

/// One validated pack-scoped setting row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PackSetting {
    /// Stable setting key.
    pub key: String,
    /// Bounded display label.
    pub label: String,
    /// Declared type token.
    pub kind: String,
    /// Effective scalar value rendered as text.
    pub value: String,
    /// Whether the value comes from persisted state.
    pub persisted: bool,
}

/// One validated guided action form field.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GuidedActionField {
    /// Stable field key passed as a named argument.
    pub key: String,
    /// Bounded field label.
    pub label: String,
    /// Declared field kind.
    pub kind: String,
    /// Whether the field is required before submit.
    pub required: bool,
    /// Declared default value rendered as text.
    pub default: Option<String>,
    /// Allowed options for enum fields.
    pub options: Vec<String>,
}

fn has_control_char(text: &str) -> bool {
    text.chars().any(|ch| {
        let code = ch as u32;
        code <= 0x1f || (0x7f..=0x9f).contains(&code)
    })
}

fn bounded_scalar(value: &Value, max_bytes: usize) -> Option<String> {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    if text.len() > max_bytes || has_control_char(&text) {
        return None;
    }
    Some(text)
}

fn display_scalar(value: &Value, max_bytes: usize) -> Result<String, String> {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        _ => return Err("must be a scalar value".to_string()),
    };
    if has_control_char(&text) {
        return Err("contains control characters".to_string());
    }
    if text.len() <= max_bytes {
        return Ok(text);
    }
    const MARKER: &str = "... (truncated)";
    let keep = max_bytes.saturating_sub(MARKER.len()).min(text.len());
    let mut end = keep;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    Ok(format!("{}{}", &text[..end], MARKER))
}

fn bounded_text(
    value: Option<&Value>,
    field: &str,
    max_bytes: usize,
    allow_empty: bool,
) -> Result<String, String> {
    let text = value
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{field} must be a string"))?;
    if (!allow_empty && text.trim().is_empty()) || text.len() > max_bytes || has_control_char(text)
    {
        return Err(format!("{field} is invalid or exceeds {max_bytes} bytes"));
    }
    Ok(text.to_string())
}

fn valid_key(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn payload_bytes(value: &Value) -> Result<usize, String> {
    serde_json::to_vec(value)
        .map(|bytes| bytes.len())
        .map_err(|error| format!("payload is not serializable: {error}"))
}

/// Validate a status pill payload against bounded TUI limits.
///
/// Returns an error for oversized or malformed payloads so callers can clear
/// stale pills instead of rendering untrusted content.
pub fn parse_status_pills_payload(value: &Value) -> Result<Vec<StatusPill>, String> {
    if payload_bytes(value)? > MAX_STATUS_PILL_PAYLOAD_BYTES {
        return Err(format!(
            "status pill payload exceeds {MAX_STATUS_PILL_PAYLOAD_BYTES} bytes"
        ));
    }
    let root = value
        .as_object()
        .ok_or_else(|| "status pill payload must be a JSON object".to_string())?;
    let raw = root
        .get("status_pills")
        .and_then(Value::as_array)
        .ok_or_else(|| "status pill payload must contain a status_pills array".to_string())?;
    if raw.len() > MAX_STATUS_PILLS {
        return Err(format!(
            "status pill payload exceeds {MAX_STATUS_PILLS} entries"
        ));
    }
    let mut pills = Vec::with_capacity(raw.len());
    for (index, entry) in raw.iter().enumerate() {
        let object = entry
            .as_object()
            .ok_or_else(|| format!("status_pills[{index}] must be an object"))?;
        let id = bounded_text(
            object.get("id"),
            &format!("status_pills[{index}].id"),
            48,
            false,
        )?;
        if !valid_key(&id, 48) {
            return Err(format!("status_pills[{index}].id is invalid"));
        }
        let label = bounded_text(
            object.get("label"),
            &format!("status_pills[{index}].label"),
            MAX_STATUS_PILL_LABEL_BYTES,
            false,
        )?;
        let tone = match object.get("tone") {
            None | Some(Value::Null) => "neutral".to_string(),
            Some(Value::String(tone)) if ALLOWED_PILL_TONES.contains(&tone.as_str()) => {
                tone.clone()
            }
            Some(_) => return Err(format!("status_pills[{index}].tone is invalid")),
        };
        let ok = object
            .get("ok")
            .and_then(Value::as_bool)
            .ok_or_else(|| format!("status_pills[{index}].ok must be a boolean"))?;
        let text = if ok {
            bounded_text(
                object.get("text"),
                &format!("status_pills[{index}].text"),
                MAX_STATUS_PILL_TEXT_BYTES,
                false,
            )?
        } else {
            if let Some(error) = object.get("error").and_then(Value::as_str)
                && (error.len() > 160 || has_control_char(error))
            {
                return Err(format!("status_pills[{index}].error exceeds bounds"));
            }
            String::new()
        };
        pills.push(StatusPill {
            id,
            label,
            text,
            tone,
            ok,
        });
    }
    Ok(pills)
}

/// Validate a pack settings response against bounded TUI limits.
pub fn parse_pack_settings_payload(value: &Value) -> Result<Vec<PackSetting>, String> {
    if payload_bytes(value)? > MAX_PACK_SETTINGS_PAYLOAD_BYTES {
        return Err(format!(
            "pack settings payload exceeds {MAX_PACK_SETTINGS_PAYLOAD_BYTES} bytes"
        ));
    }
    let root = value
        .as_object()
        .ok_or_else(|| "pack settings payload must be a JSON object".to_string())?;
    let raw = root
        .get("settings")
        .and_then(Value::as_array)
        .ok_or_else(|| "pack settings payload must contain a settings array".to_string())?;
    if raw.len() > MAX_PACK_SETTINGS {
        return Err(format!("pack settings exceed {MAX_PACK_SETTINGS} entries"));
    }
    let mut settings = Vec::with_capacity(raw.len());
    for (index, entry) in raw.iter().enumerate() {
        let object = entry
            .as_object()
            .ok_or_else(|| format!("settings[{index}] must be an object"))?;
        let key = bounded_text(
            object.get("key"),
            &format!("settings[{index}].key"),
            64,
            false,
        )?;
        if !valid_key(&key, 64) {
            return Err(format!("settings[{index}].key is invalid"));
        }
        let label = bounded_text(
            object.get("label"),
            &format!("settings[{index}].label"),
            120,
            false,
        )?;
        let kind = object
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("settings[{index}].kind must be a string"))?;
        if !ALLOWED_FIELD_KINDS.contains(&kind) {
            return Err(format!("settings[{index}].kind is invalid"));
        }
        let value = match object.get("value") {
            None | Some(Value::Null) => "(unset)".to_string(),
            Some(value) => display_scalar(value, 128)
                .map_err(|reason| format!("settings[{index}].value {reason}"))?,
        };
        let persisted = object
            .get("persisted")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        settings.push(PackSetting {
            key,
            label,
            kind: kind.to_string(),
            value,
            persisted,
        });
    }
    Ok(settings)
}

/// Validate guided action fields from a raw pack action definition.
pub fn parse_guided_action_fields(value: Option<&Value>) -> Result<Vec<GuidedActionField>, String> {
    let Some(value) = value.filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let raw = value
        .as_array()
        .ok_or_else(|| "action fields must be an array".to_string())?;
    if raw.len() > MAX_GUIDED_ACTION_FIELDS {
        return Err(format!(
            "action fields exceed {MAX_GUIDED_ACTION_FIELDS} entries"
        ));
    }
    let mut fields = Vec::with_capacity(raw.len());
    for (index, entry) in raw.iter().enumerate() {
        let object = entry
            .as_object()
            .ok_or_else(|| format!("fields[{index}] must be an object"))?;
        let key = bounded_text(
            object.get("key"),
            &format!("fields[{index}].key"),
            64,
            false,
        )?;
        if !valid_key(&key, 64) {
            return Err(format!("fields[{index}].key is invalid"));
        }
        let label = bounded_text(
            object.get("label"),
            &format!("fields[{index}].label"),
            120,
            false,
        )?;
        let kind = object
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("fields[{index}].kind must be a string"))?;
        if !ALLOWED_FIELD_KINDS.contains(&kind) {
            return Err(format!("fields[{index}].kind is invalid"));
        }
        let required = object
            .get("required")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let default = object
            .get("default")
            .filter(|value| !value.is_null())
            .and_then(|value| bounded_scalar(value, 128));
        let mut options = Vec::new();
        if let Some(raw_options) = object.get("options") {
            let raw_options = raw_options
                .as_array()
                .ok_or_else(|| format!("fields[{index}].options must be an array"))?;
            if raw_options.len() > MAX_FIELD_OPTIONS {
                return Err(format!(
                    "fields[{index}].options exceed {MAX_FIELD_OPTIONS} entries"
                ));
            }
            for (option_index, option) in raw_options.iter().enumerate() {
                options.push(bounded_text(
                    Some(option),
                    &format!("fields[{index}].options[{option_index}]"),
                    120,
                    false,
                )?);
            }
        }
        fields.push(GuidedActionField {
            key,
            label,
            kind: kind.to_string(),
            required,
            default,
            options,
        });
    }
    Ok(fields)
}

/// Render one bounded summary of guided action fields for the panels overlay.
#[must_use]
pub fn format_guided_fields_summary(fields: &[GuidedActionField]) -> String {
    fields
        .iter()
        .map(|field| {
            let mut summary = match field.kind.as_str() {
                "enum" if !field.options.is_empty() => {
                    format!("{}:enum[{}]", field.key, field.options.join("|"))
                }
                _ => format!("{}:{}", field.key, field.kind),
            };
            if field.required {
                summary.push('*');
            }
            if let Some(default) = &field.default {
                summary.push('=');
                summary.push_str(default);
            }
            summary
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Render validated pack settings rows for the panels overlay.
#[must_use]
pub fn format_pack_settings_rows(settings: &[PackSetting]) -> Vec<String> {
    settings
        .iter()
        .map(|setting| {
            format!(
                "  {} = {} [{} · {}]",
                setting.key,
                setting.value,
                setting.kind,
                if setting.persisted {
                    "saved"
                } else {
                    "default"
                }
            )
        })
        .collect()
}

fn parse_assignment_value(raw: &str) -> Value {
    match raw {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        _ => {}
    }
    if (raw.starts_with('"') || raw.starts_with('[') || raw.starts_with('{'))
        && let Ok(value) = serde_json::from_str::<Value>(raw)
    {
        return value;
    }
    if let Ok(value) = raw.parse::<i64>() {
        return Value::from(value);
    }
    if let Ok(value) = raw.parse::<f64>()
        && value.is_finite()
    {
        return Value::from(value);
    }
    Value::String(raw.to_string())
}

fn split_assignment_tokens<'a>(rest: &'a str, usage: &str) -> Result<Vec<&'a str>, String> {
    let mut tokens = Vec::new();
    let mut start: Option<usize> = None;
    let mut in_string = false;
    let mut escaped = false;
    let mut depth = 0usize;
    for (index, ch) in rest.char_indices() {
        if start.is_none() {
            if ch.is_whitespace() {
                continue;
            }
            start = Some(index);
        }
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '[' | '{' => depth += 1,
            ']' | '}' => depth = depth.saturating_sub(1),
            _ if ch.is_whitespace() && depth == 0 => {
                if let Some(begin) = start.take() {
                    tokens.push(&rest[begin..index]);
                }
            }
            _ => {}
        }
    }
    if in_string || depth > 0 {
        return Err(format!("unterminated value · usage: {usage}"));
    }
    if let Some(begin) = start {
        tokens.push(&rest[begin..]);
    }
    Ok(tokens)
}

fn parse_assignments(rest: &str, usage: &str) -> Result<Map<String, Value>, String> {
    let mut values = Map::new();
    for token in split_assignment_tokens(rest, usage)? {
        let Some((key, raw)) = token.split_once('=') else {
            return Err(format!("expected key=value · usage: {usage}"));
        };
        if !valid_key(key, 64) {
            return Err(format!("invalid key `{key}` · usage: {usage}"));
        }
        if raw.is_empty() {
            return Err(format!("empty value for `{key}` · usage: {usage}"));
        }
        if values.contains_key(key) {
            return Err(format!("duplicate key `{key}`"));
        }
        values.insert(key.to_string(), parse_assignment_value(raw));
    }
    Ok(values)
}

/// Parse `/setting key=value ...` arguments into a typed JSON patch map.
pub fn parse_setting_arguments(rest: &str) -> Result<Value, String> {
    let values = parse_assignments(rest, "/setting key=value [key=value ...]")?;
    Ok(Value::Object(values))
}

/// Parsed `/action` invocation: optional owning panel, action id, and fields.
#[derive(Debug, Clone, PartialEq)]
pub struct GuidedActionRequest {
    /// Owning panel id selected with `<panel>/<action>`.
    pub panel: Option<String>,
    /// Action id within the owning panel.
    pub action_id: String,
    /// Validated action field values.
    pub fields: Map<String, Value>,
}

const ACTION_USAGE: &str = "/action [<panel>/]<action> [key=value ...]";

fn parse_panel_id(raw: &str) -> Result<String, String> {
    if !valid_key(raw, 48) {
        return Err(format!("invalid panel id `{raw}` · usage: {ACTION_USAGE}"));
    }
    Ok(raw.to_string())
}

fn split_first_token(text: &str) -> Option<(&str, &str)> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    match text.split_once(char::is_whitespace) {
        Some((head, tail)) => Some((head.trim(), tail.trim())),
        None => Some((text, "")),
    }
}

/// Parse `/action` arguments with an optional panel selector into a request.
pub fn parse_guided_action_request(rest: &str) -> Result<GuidedActionRequest, String> {
    let rest = rest.trim();
    let (head, tail) = split_first_token(rest).ok_or_else(|| format!("usage: {ACTION_USAGE}"))?;
    let mut panel = None;
    let action_token = if let Some((panel_raw, action_raw)) = head.split_once('/') {
        if panel_raw.is_empty() || action_raw.is_empty() || action_raw.contains('/') {
            return Err(format!(
                "invalid action id `{head}` · usage: {ACTION_USAGE}"
            ));
        }
        panel = Some(parse_panel_id(panel_raw)?);
        action_raw
    } else {
        head
    };
    if !valid_key(action_token, 48) {
        return Err(format!(
            "invalid action id `{action_token}` · usage: {ACTION_USAGE}"
        ));
    }
    let fields = if tail.is_empty() {
        Map::new()
    } else {
        parse_assignments(tail, ACTION_USAGE)?
    };
    Ok(GuidedActionRequest {
        panel,
        action_id: action_token.to_string(),
        fields,
    })
}

/// Parse `/action <id> key=value ...` arguments into the action id and fields.
pub fn parse_guided_action_arguments(rest: &str) -> Result<(String, Map<String, Value>), String> {
    let request = parse_guided_action_request(rest)?;
    Ok((request.action_id, request.fields))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn setting_and_action_arguments_parse_typed_values() {
        let setting = parse_setting_arguments("retries=4 enabled=true endpoint=https://saved.test")
            .expect("setting arguments");
        assert_eq!(setting["retries"], json!(4));
        assert_eq!(setting["enabled"], json!(true));
        assert_eq!(setting["endpoint"], json!("https://saved.test"));
        assert!(parse_setting_arguments("retries").is_err());
        assert!(parse_setting_arguments("retries=1 retries=2").is_err());
        assert!(parse_setting_arguments("bad key=value").is_err());

        let (id, fields) =
            parse_guided_action_arguments("run target=abc count=3 mode=safe").expect("fields");
        assert_eq!(id, "run");
        assert_eq!(fields["target"], json!("abc"));
        assert_eq!(fields["count"], json!(3));
        assert_eq!(fields["mode"], json!("safe"));
        assert!(parse_guided_action_arguments("").is_err());

        let slash_form =
            parse_guided_action_request("ops/run target=abc panel=left").expect("slash form");
        assert_eq!(slash_form.panel.as_deref(), Some("ops"));
        assert_eq!(slash_form.action_id, "run");
        assert_eq!(slash_form.fields["target"], json!("abc"));
        assert_eq!(slash_form.fields["panel"], json!("left"));
        let panel_field =
            parse_guided_action_request("run target=abc panel=ops").expect("panel field");
        assert_eq!(panel_field.panel, None);
        assert_eq!(panel_field.action_id, "run");
        assert_eq!(panel_field.fields["panel"], json!("ops"));
        assert!(parse_guided_action_request("panel=ops run target=abc").is_err());
        assert!(parse_guided_action_request("ops/").is_err());
        assert!(parse_guided_action_request("/run").is_err());
        assert!(parse_guided_action_request("bad panel/run").is_err());
    }

    #[test]
    fn quoted_assignment_values_preserve_spaces() {
        let setting =
            parse_setting_arguments("name=\"hello world\" retries=2").expect("setting quoted");
        assert_eq!(setting["name"], json!("hello world"));
        assert_eq!(setting["retries"], json!(2));
        let action =
            parse_guided_action_request("ops/run name=\"hello world\"").expect("action quoted");
        assert_eq!(action.fields["name"], json!("hello world"));
        let escaped = parse_setting_arguments("name=\"say \\\"hi\\\"\"").expect("escaped quote");
        assert_eq!(escaped["name"], json!("say \"hi\""));
        assert!(parse_setting_arguments("name=\"unterminated").is_err());
    }

    #[test]
    fn guided_action_fields_summary_is_bounded_and_readable() {
        let fields = parse_guided_action_fields(Some(&json!([
            {"key": "target", "label": "Target", "kind": "string", "required": true},
            {"key": "mode", "label": "Mode", "kind": "enum", "options": ["fast", "safe"], "default": "safe"},
            {"key": "count", "label": "Count", "kind": "number", "default": 2}
        ])))
        .expect("fields");
        let summary = format_guided_fields_summary(&fields);
        assert!(summary.contains("target:string*"), "{summary}");
        assert!(summary.contains("mode:enum[fast|safe]=safe"), "{summary}");
        assert!(summary.contains("count:number=2"), "{summary}");
        assert!(parse_guided_action_fields(Some(&json!([{"key": "x"}]))).is_err());
    }

    #[test]
    fn pack_settings_payload_rejects_malformed_or_oversized_data() {
        let valid = parse_pack_settings_payload(&json!({
            "settings": [{
                "key": "endpoint",
                "label": "Endpoint",
                "kind": "string",
                "value": "https://example.test",
                "persisted": true
            }]
        }))
        .expect("settings");
        assert_eq!(valid.len(), 1);
        assert_eq!(valid[0].value, "https://example.test");
        assert!(valid[0].persisted);

        assert!(parse_pack_settings_payload(&json!({"settings": "bad"})).is_err());
        assert!(
            parse_pack_settings_payload(&json!({
                "settings": [{
                    "key": "huge",
                    "label": "Huge",
                    "kind": "string",
                    "value": "X".repeat(70_000)
                }]
            }))
            .is_err()
        );

        let long = "a".repeat(200);
        let shown = parse_pack_settings_payload(&json!({
            "settings": [
                {
                    "key": "long",
                    "label": "Long",
                    "kind": "string",
                    "value": long
                },
                {
                    "key": "absent",
                    "label": "Absent",
                    "kind": "string",
                    "value": null
                }
            ]
        }))
        .expect("long saved value");
        assert_ne!(shown[0].value, "(unset)");
        assert!(shown[0].value.starts_with("aaaa"), "{}", shown[0].value);
        assert!(shown[0].value.contains("truncated"), "{}", shown[0].value);
        assert!(shown[0].value.len() <= 128, "{}", shown[0].value.len());
        assert_eq!(shown[1].value, "(unset)");
    }
}
