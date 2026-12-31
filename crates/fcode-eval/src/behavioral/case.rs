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
        validate_case_id(&id)?;
        let kind = req_str(&value, "kind")?.to_string();
        validate_kind(&kind)?;
        let name = opt_str(&value, "name").unwrap_or(&id).to_string();
        let regression_id = req_str(&value, "regression_id")?.to_string();
        let model = opt_str(&value, "model")
            .unwrap_or("eval-mock-model")
            .to_string();
        let samples = match value.get("samples") {
            None => 1usize,
            Some(Value::Number(n)) => {
                let n = n
                    .as_u64()
                    .ok_or_else(|| format!("{id}: samples must be a positive integer"))?;
                usize::try_from(n).map_err(|_| format!("{id}: samples is too large"))?
            }
            Some(other) => {
                return Err(format!(
                    "{id}: samples must be a positive integer, got {other}"
                ));
            }
        };
        if samples == 0 {
            return Err(format!("{id}: samples must be >= 1"));
        }
        let pass_threshold = match value.get("pass_threshold") {
            None => samples,
            Some(Value::Number(n)) => {
                let n = n
                    .as_u64()
                    .ok_or_else(|| format!("{id}: pass_threshold must be a positive integer"))?;
                usize::try_from(n).map_err(|_| format!("{id}: pass_threshold is too large"))?
            }
            Some(other) => {
                return Err(format!(
                    "{id}: pass_threshold must be a positive integer, got {other}"
                ));
            }
        };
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

fn validate_case_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("case id must not be empty".to_string());
    }
    if id == "." || id == ".." {
        return Err(format!("case id must not be `{id}`"));
    }
    if id.contains('/') || id.contains('\\') {
        return Err(format!(
            "case id `{id}` must be a single path component (path separators are not allowed)"
        ));
    }
    if Path::new(id).is_absolute() {
        return Err(format!("case id `{id}` must not be an absolute path"));
    }
    Ok(())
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
        let path = resolve_case_file(dir, &file_key, file)?;
        return fs::read_to_string(&path)
            .map_err(|e| format!("read {file_key} {}: {e}", path.display()));
    }
    Ok(String::new())
}

fn read_tools(dir: &Path, value: &Value) -> Result<Vec<Value>, String> {
    if let Some(tools) = value.get("tools").and_then(Value::as_array) {
        return Ok(tools.clone());
    }
    if let Some(file) = value.get("tools_file").and_then(Value::as_str) {
        let path = resolve_case_file(dir, "tools_file", file)?;
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("read tools_file {}: {e}", path.display()))?;
        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("parse tools_file {}: {e}", path.display()))?;
        let tools = parsed
            .as_array()
            .cloned()
            .ok_or_else(|| format!("tools_file {} must be a JSON array", path.display()))?;
        return Ok(tools);
    }
    Ok(Vec::new())
}

fn resolve_case_file(dir: &Path, field: &str, file: &str) -> Result<PathBuf, String> {
    if file.is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    let rel = Path::new(file);
    let has_root_or_prefix = rel.components().any(|c| {
        matches!(
            c,
            std::path::Component::RootDir | std::path::Component::Prefix(_)
        )
    });
    if rel.is_absolute() || has_root_or_prefix || file.starts_with('/') || file.starts_with('\\') {
        return Err(format!(
            "{field} `{file}` must be relative to the case directory"
        ));
    }
    if rel
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(format!(
            "{field} `{file}` must not contain parent directory traversal"
        ));
    }
    let root = dir
        .canonicalize()
        .map_err(|e| format!("canonicalize case dir {}: {e}", dir.display()))?;
    let candidate = dir.join(rel);
    let resolved = candidate
        .canonicalize()
        .map_err(|e| format!("resolve {field} {}: {e}", candidate.display()))?;
    if !resolved.starts_with(&root) {
        return Err(format!(
            "{field} `{file}` resolves outside the case directory {}",
            root.display()
        ));
    }
    Ok(resolved)
}

fn parse_expected(value: Option<&Value>) -> Result<Expected, String> {
    let Some(value) = value else {
        return Err(
            "missing object field `expected` (cases must define at least one grading rule)"
                .to_string(),
        );
    };
    let Some(obj) = value.as_object() else {
        return Err("expected must be a JSON object".to_string());
    };
    let allowed = [
        "allowed_tool_names",
        "forbidden_tool_names",
        "required_text_contains",
        "forbidden_text_contains",
        "require_tool_call",
    ];
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("expected contains unknown key `{key}`"));
        }
    }
    let require_tool_call = match obj.get("require_tool_call") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(other) => {
            return Err(format!(
                "expected.require_tool_call must be a boolean, got {other}"
            ));
        }
    };
    let expected = Expected {
        allowed_tool_names: str_list(value, "allowed_tool_names")?,
        forbidden_tool_names: str_list(value, "forbidden_tool_names")?,
        required_text_contains: str_list(value, "required_text_contains")?,
        forbidden_text_contains: str_list(value, "forbidden_text_contains")?,
        require_tool_call,
    };
    let has_rule = expected.require_tool_call
        || !expected.allowed_tool_names.is_empty()
        || !expected.forbidden_tool_names.is_empty()
        || !expected.required_text_contains.is_empty()
        || !expected.forbidden_text_contains.is_empty();
    if !has_rule {
        return Err("expected must define at least one effective grading rule".to_string());
    }
    Ok(expected)
}

fn str_list(value: &Value, key: &str) -> Result<Vec<String>, String> {
    let Some(field) = value.get(key) else {
        return Ok(Vec::new());
    };
    let Some(items) = field.as_array() else {
        return Err(format!("expected.{key} must be an array of strings"));
    };
    let mut out = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let Some(s) = item.as_str() else {
            return Err(format!(
                "expected.{key}[{idx}] must be a string, got {item}"
            ));
        };
        out.push(s.to_string());
    }
    Ok(out)
}

pub fn discover_cases(root: &Path, filter: Option<&str>) -> Result<Vec<BehavioralCase>, String> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    collect_case_dirs(root, &mut dirs)?;
    dirs.sort();
    let mut cases = Vec::new();
    let mut seen: std::collections::BTreeMap<String, PathBuf> = std::collections::BTreeMap::new();
    for dir in dirs {
        let case = BehavioralCase::load_dir(&dir)?;
        if let Some(prev) = seen.get(&case.id) {
            return Err(format!(
                "duplicate behavioral case id `{}` found in {} and {}",
                case.id,
                prev.display(),
                dir.display()
            ));
        }
        seen.insert(case.id.clone(), dir.clone());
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
        let file_type = fs::symlink_metadata(&entry)
            .map_err(|e| format!("stat {}: {e}", entry.display()))?
            .file_type();
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            collect_case_dirs(&entry, out)?;
        }
    }
    Ok(())
}
