// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BehavioralCase {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub regression_id: String,
    pub model: String,
    pub samples: usize,
    pub pass_threshold: usize,
    pub system_prompt: String,
    pub user_prompt: String,
    pub tools: Vec<Value>,
    pub expected: Expected,
    pub root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Expected {
    pub allowed_tool_names: Vec<String>,
    pub forbidden_tool_names: Vec<String>,
    pub required_text_contains: Vec<String>,
    pub forbidden_text_contains: Vec<String>,
    pub require_tool_call: bool,
}

impl BehavioralCase {
    pub fn load_dir(dir: &Path) -> Result<Self, String> {
        let raw = fs::read_to_string(dir.join("case.json"))
            .map_err(|e| format!("read {}: {e}", dir.display()))?;
        let value: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("parse {}: {e}", dir.join("case.json").display()))?;
        let id = req_str(&value, "id")?.to_string();
        let kind = req_str(&value, "kind")?.to_string();
        validate_kind(&kind)?;
        let name = opt_str(&value, "name").unwrap_or(&id).to_string();
        let regression_id = req_str(&value, "regression_id")?.to_string();
        let model = opt_str(&value, "model")
            .unwrap_or("eval-mock-model")
            .to_string();
        let samples = value
            .get("samples")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .max(1) as usize;
        let pass_threshold = value
            .get("pass_threshold")
            .and_then(Value::as_u64)
            .unwrap_or(samples as u64) as usize;
        if pass_threshold == 0 || pass_threshold > samples {
            return Err(format!(
                "{id}: pass_threshold must be in 1..=samples (got {pass_threshold}/{samples})"
            ));
        }
        let system_prompt = read_text_field(dir, &value, "system_prompt")?;
        let user_prompt = read_text_field(dir, &value, "user_prompt")?;
        let tools = read_tools(dir, &value)?;
        let expected = parse_expected(value.get("expected"))?;
        Ok(Self {
            id,
            name,
            kind,
            regression_id,
            model,
            samples,
            pass_threshold,
            system_prompt,
            user_prompt,
            tools,
            expected,
            root: dir.to_path_buf(),
        })
    }
}

fn validate_kind(kind: &str) -> Result<(), String> {
    match kind {
        "bad" | "guard" | "control" => Ok(()),
        other => Err(format!(
            "unknown case kind `{other}` (expected bad|guard|control)"
        )),
    }
}

fn req_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing string field `{key}`"))
}

fn opt_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn read_text_field(dir: &Path, value: &Value, key: &str) -> Result<String, String> {
    if let Some(text) = value.get(key).and_then(Value::as_str) {
        return Ok(text.to_string());
    }
    let file_key = format!("{key}_file");
    if let Some(file) = value.get(&file_key).and_then(Value::as_str) {
        return fs::read_to_string(dir.join(file))
            .map_err(|e| format!("read {file_key} {}: {e}", dir.join(file).display()));
    }
    Ok(String::new())
}

fn read_tools(dir: &Path, value: &Value) -> Result<Vec<Value>, String> {
    if let Some(tools) = value.get("tools").and_then(Value::as_array) {
        return Ok(tools.clone());
    }
    if let Some(file) = value.get("tools_file").and_then(Value::as_str) {
        let raw = fs::read_to_string(dir.join(file))
            .map_err(|e| format!("read tools_file {}: {e}", dir.join(file).display()))?;
        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("parse tools_file {}: {e}", dir.join(file).display()))?;
        let tools = parsed.as_array().cloned().ok_or_else(|| {
            format!(
                "tools_file {} must be a JSON array",
                dir.join(file).display()
            )
        })?;
        return Ok(tools);
    }
    Ok(Vec::new())
}

fn parse_expected(value: Option<&Value>) -> Result<Expected, String> {
    let Some(value) = value else {
        return Ok(Expected::default());
    };
    Ok(Expected {
        allowed_tool_names: str_list(value, "allowed_tool_names"),
        forbidden_tool_names: str_list(value, "forbidden_tool_names"),
        required_text_contains: str_list(value, "required_text_contains"),
        forbidden_text_contains: str_list(value, "forbidden_text_contains"),
        require_tool_call: value
            .get("require_tool_call")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

fn str_list(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

pub fn discover_cases(root: &Path, filter: Option<&str>) -> Result<Vec<BehavioralCase>, String> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    collect_case_dirs(root, &mut dirs)?;
    dirs.sort();
    let mut cases = Vec::new();
    for dir in dirs {
        let case = BehavioralCase::load_dir(&dir)?;
        if let Some(filter) = filter
            && case.id != filter
            && case.name != filter
        {
            continue;
        }
        cases.push(case);
    }
    if cases.is_empty() {
        return Err(format!(
            "no behavioral eval cases found under {}",
            root.display()
        ));
    }
    Ok(cases)
}

fn collect_case_dirs(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if !dir.exists() {
        return Err(format!("case root does not exist: {}", dir.display()));
    }
    if dir.join("case.json").is_file() {
        out.push(dir.to_path_buf());
        return Ok(());
    }
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("read dir {}: {e}", dir.display()))?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for entry in entries {
        if entry.is_dir() {
            collect_case_dirs(&entry, out)?;
        }
    }
    Ok(())
}
