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
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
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
        let url = format!("{}/chat/completions", self.base_url);
        let mut req = self.client.post(&url).json(request);
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key);
        }
        let response = req.send().map_err(|e| format!("request failed: {e}"))?;
        let status = response.status();
        let body: Value = response
            .json()
            .map_err(|e| format!("response json parse failed: {e}"))?;
        if !status.is_success() {
            return Err(format!("backend returned HTTP {status}: {body}"));
        }
        parse_openai_body(body)
    }
}

pub fn parse_openai_body(body: Value) -> Result<ModelResponse, String> {
    let choice = body
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .ok_or_else(|| "response missing choices[0]".to_string())?;
    let message = choice.get("message").cloned().unwrap_or(Value::Null);
    let text = message
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut tool_calls = Vec::new();
    if let Some(items) = message.get("tool_calls").and_then(Value::as_array) {
        for item in items {
            let name = item
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(Value::as_str)
                .or_else(|| item.get("name").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let arguments = item
                .get("function")
                .and_then(|f| f.get("arguments"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    item.get("function")
                        .and_then(|f| f.get("arguments"))
                        .map(|v| v.to_string())
                })
                .or_else(|| {
                    item.get("arguments")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_else(|| "{}".to_string());
            if !name.is_empty() {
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

pub fn parse_response(raw: Value) -> Result<ModelResponse, String> {
    // Accept either a raw OpenAI-shaped body or a simplified shape.
    if raw.get("choices").is_some() {
        return parse_openai_body(raw);
    }
    let text = raw
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut tool_calls = Vec::new();
    if let Some(items) = raw.get("tool_calls").and_then(Value::as_array) {
        for item in items {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let arguments = match item.get("arguments") {
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => "{}".to_string(),
            };
            if !name.is_empty() {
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
