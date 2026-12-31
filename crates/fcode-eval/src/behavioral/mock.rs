// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use std::fs;
use std::path::Path;

use serde_json::Value;

use super::case::BehavioralCase;

#[derive(Debug, Clone, PartialEq)]
pub struct ModelResponse {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub raw: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    pub name: String,
    pub arguments: String,
}

pub trait Backend {
    fn complete(
        &self,
        case: &BehavioralCase,
        request: &Value,
        sample: usize,
    ) -> Result<ModelResponse, String>;
}

#[derive(Debug, Clone)]
pub struct MockBackend {
    responses: Value,
}

impl MockBackend {
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("read mock responses {}: {e}", path.display()))?;
        let responses: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("parse mock responses {}: {e}", path.display()))?;
        Ok(Self { responses })
    }

    fn response_for(&self, case: &BehavioralCase, sample: usize) -> Result<Value, String> {
        let entry = self
            .responses
            .get(&case.id)
            .or_else(|| self.responses.get(&case.kind))
            .or_else(|| self.responses.get("default"))
            .ok_or_else(|| {
                format!(
                    "mock backend has no response for case `{}` (or kind/default)",
                    case.id
                )
            })?;
        if let Some(arr) = entry.as_array() {
            let idx = if sample < arr.len() {
                sample
            } else {
                arr.len().saturating_sub(1)
            };
            return arr
                .get(idx)
                .cloned()
                .ok_or_else(|| format!("mock response array empty for case `{}`", case.id));
        }
        Ok(entry.clone())
    }
}

impl Backend for MockBackend {
    fn complete(
        &self,
        case: &BehavioralCase,
        _request: &Value,
        sample: usize,
    ) -> Result<ModelResponse, String> {
        let raw = self.response_for(case, sample)?;
        parse_response(raw)
    }
}

#[derive(Debug, Clone)]
pub struct OpenAiCompatibleBackend {
    pub base_url: String,
    pub api_key: Option<String>,
    pub client: reqwest::blocking::Client,
}

impl OpenAiCompatibleBackend {
    pub fn new(base_url: String, api_key: Option<String>) -> Result<Self, String> {
        let base_url = base_url.trim_end_matches('/').to_string();
        validate_base_url(&base_url, api_key.as_deref())?;
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            base_url,
            api_key,
            client,
        })
    }
}

impl Backend for OpenAiCompatibleBackend {
    fn complete(
        &self,
        _case: &BehavioralCase,
        request: &Value,
        _sample: usize,
    ) -> Result<ModelResponse, String> {
        validate_base_url(&self.base_url, self.api_key.as_deref())?;
        let url = format!("{}/chat/completions", self.base_url);
        let mut req = self.client.post(&url).json(request);
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key);
        }
        let response = req.send().map_err(|e| format!("request failed: {e}"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("backend returned HTTP {status}"));
        }
        let body: Value = response
            .json()
            .map_err(|e| format!("response json parse failed: {e}"))?;
        parse_openai_body(body)
    }
}

fn validate_base_url(base_url: &str, api_key: Option<&str>) -> Result<(), String> {
    let parsed =
        reqwest::Url::parse(base_url).map_err(|e| format!("invalid base URL `{base_url}`: {e}"))?;
    let scheme = parsed.scheme();
    match scheme {
        "https" => Ok(()),
        "http" => {
            let host = parsed.host_str().unwrap_or_default();
            let is_loopback = matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
                || host
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
                || host
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .and_then(|s| s.parse::<std::net::IpAddr>().ok())
                    .is_some_and(|ip| ip.is_loopback());
            if api_key.is_some() && !is_loopback {
                return Err(format!(
                    "refusing to send API key to non-loopback http:// base URL `{base_url}`; use https:// or a loopback host"
                ));
            }
            Ok(())
        }
        _ => Err(format!(
            "unsupported base URL scheme `{scheme}` for `{base_url}`; expected http:// or https://"
        )),
    }
}

pub fn parse_openai_body(body: Value) -> Result<ModelResponse, String> {
    let choices = body
        .get("choices")
        .and_then(Value::as_array)
        .ok_or_else(|| "response missing choices array".to_string())?;
    let choice = choices
        .first()
        .ok_or_else(|| "response missing choices[0]".to_string())?;
    let message = choice
        .get("message")
        .and_then(Value::as_object)
        .ok_or_else(|| "response missing choices[0].message object".to_string())?;
    let text = match message.get("content") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => {
            return Err(format!(
                "choices[0].message.content must be a string or null, got {}",
                json_type_name(other)
            ));
        }
    };
    let mut tool_calls = Vec::new();
    if let Some(items) = message.get("tool_calls") {
        if items.is_null() {
            // OpenAI-compatible servers may emit tool_calls: null.
        } else {
            let Some(items) = items.as_array() else {
                return Err(format!(
                    "choices[0].message.tool_calls must be an array or null, got {}",
                    json_type_name(items)
                ));
            };
            for (idx, item) in items.iter().enumerate() {
                let Some(obj) = item.as_object() else {
                    return Err(format!(
                        "choices[0].message.tool_calls[{idx}] must be an object"
                    ));
                };
                let name = obj
                    .get("function")
                    .and_then(|f| f.get("name"))
                    .and_then(Value::as_str)
                    .or_else(|| obj.get("name").and_then(Value::as_str))
                    .ok_or_else(|| {
                        format!("choices[0].message.tool_calls[{idx}] missing function.name")
                    })?
                    .to_string();
                if name.is_empty() {
                    return Err(format!(
                        "choices[0].message.tool_calls[{idx}] has empty function.name"
                    ));
                }
                let arguments = if let Some(func) = obj.get("function") {
                    match func.get("arguments") {
                        Some(Value::String(s)) => s.clone(),
                        Some(other) => other.to_string(),
                        None => "{}".to_string(),
                    }
                } else {
                    match obj.get("arguments") {
                        Some(Value::String(s)) => s.clone(),
                        Some(other) => other.to_string(),
                        None => "{}".to_string(),
                    }
                };
                tool_calls.push(ToolCall { name, arguments });
            }
        }
    }
    Ok(ModelResponse {
        text,
        tool_calls,
        raw: body,
    })
}

fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
pub fn parse_response(raw: Value) -> Result<ModelResponse, String> {
    // Accept either a raw OpenAI-shaped body or a simplified shape.
    if raw.get("choices").is_some() {
        return parse_openai_body(raw);
    }
    let Some(obj) = raw.as_object() else {
        return Err("mock response must be an OpenAI-shaped object or a simplified object with `text` and/or `tool_calls`".to_string());
    };
    if !obj.contains_key("text") && !obj.contains_key("tool_calls") {
        return Err("simplified mock response must contain `text` or `tool_calls`".to_string());
    }
    let text = match obj.get("text") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => {
            return Err(format!(
                "simplified mock response `text` must be a string, got {}",
                json_type_name(other)
            ));
        }
    };
    let mut tool_calls = Vec::new();
    if let Some(items) = obj.get("tool_calls") {
        if items.is_null() {
            // treat as absent
        } else {
            let Some(items) = items.as_array() else {
                return Err(format!(
                    "simplified mock response `tool_calls` must be an array or null, got {}",
                    json_type_name(items)
                ));
            };
            for (idx, item) in items.iter().enumerate() {
                let Some(item_obj) = item.as_object() else {
                    return Err(format!(
                        "simplified mock response tool_calls[{idx}] must be an object"
                    ));
                };
                let name = item_obj
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        format!("simplified mock response tool_calls[{idx}] missing string `name`")
                    })?
                    .to_string();
                if name.is_empty() {
                    return Err(format!(
                        "simplified mock response tool_calls[{idx}] has empty `name`"
                    ));
                }
                let arguments = match item_obj.get("arguments") {
                    Some(Value::String(s)) => s.clone(),
                    Some(other) => other.to_string(),
                    None => "{}".to_string(),
                };
                tool_calls.push(ToolCall { name, arguments });
            }
        }
    }
    Ok(ModelResponse {
        text,
        tool_calls,
        raw,
    })
}
