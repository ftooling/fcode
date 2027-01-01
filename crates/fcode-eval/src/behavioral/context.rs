// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use serde_json::{Value, json};

use super::case::BehavioralCase;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextReport {
    pub system_chars: usize,
    pub user_chars: usize,
    pub tools_chars: usize,
    pub total_chars: usize,
    pub estimated_tokens: usize,
    pub tool_count: usize,
}

pub fn analyze(case: &BehavioralCase) -> ContextReport {
    let system_chars = case.system_prompt.chars().count();
    let user_chars = case.user_prompt.chars().count();
    let tools_chars = serde_json::to_string(&case.tools)
        .map(|s| s.chars().count())
        .unwrap_or(0);
    let total_chars = system_chars + user_chars + tools_chars;
    // Conservative approximation for offline budgeting: ~4 chars per token.
    let estimated_tokens = total_chars.div_ceil(4);
    ContextReport {
        system_chars,
        user_chars,
        tools_chars,
        total_chars,
        estimated_tokens,
        tool_count: case.tools.len(),
    }
}

pub fn request_body(case: &BehavioralCase) -> Value {
    let mut messages = Vec::new();
    if !case.system_prompt.is_empty() {
        messages.push(json!({"role": "system", "content": case.system_prompt}));
    }
    messages.push(json!({"role": "user", "content": case.user_prompt}));
    let mut body = json!({
        "model": case.model,
        "messages": messages,
        "n": 1,
    });
    if !case.tools.is_empty() {
        body["tools"] = Value::Array(case.tools.clone());
    }
    body
}

pub fn context_json(case: &BehavioralCase) -> Value {
    let report = analyze(case);
    json!({
        "case_id": case.id,
        "regression_id": case.regression_id,
        "kind": case.kind,
        "system_chars": report.system_chars,
        "user_chars": report.user_chars,
        "tools_chars": report.tools_chars,
        "total_chars": report.total_chars,
        "estimated_tokens": report.estimated_tokens,
        "tool_count": report.tool_count,
    })
}
