// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleResult {
    pub index: usize,
    pub passed: bool,
    pub reasons: Vec<String>,
    pub response_text: String,
    pub tool_call_names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseResult {
    pub case_id: String,
    pub name: String,
    pub kind: String,
    pub regression_id: String,
    pub model: String,
    pub samples: usize,
    pub passed_samples: usize,
    pub pass_threshold: usize,
    pub passed: bool,
    pub duration_ms: u64,
    pub request_path: Option<String>,
    pub transcript_path: Option<String>,
    pub sample_failures: Vec<String>,
    pub context: Value,
}

pub fn render_report(results: &[CaseResult], mode: &str) -> Value {
    let tests: Vec<Value> = results
        .iter()
        .map(|r| {
            let mut message = format!(
                "passed {}/{} samples (threshold {}/{}) regression={} model={}",
                r.passed_samples, r.samples, r.pass_threshold, r.samples, r.regression_id, r.model
            );
            if !r.sample_failures.is_empty() {
                message.push_str("; sample_failures=");
                message.push_str(&r.sample_failures.join(" | "));
            }
            json!({
                "name": format!("behavioral::{}::{}", r.kind, r.case_id),
                "status": if r.passed { "passed" } else { "failed" },
                "duration": r.duration_ms,
                "message": message,
                "extra": {
                    "regression_id": r.regression_id,
                    "kind": r.kind,
                    "model": r.model,
                    "pass_threshold": r.pass_threshold,
                    "passed_samples": r.passed_samples,
                    "samples": r.samples,
                    "request_path": r.request_path,
                    "transcript_path": r.transcript_path,
                    "sample_failures": r.sample_failures,
                    "context": r.context,
                }
            })
        })
        .collect();
    let passed = results.iter().filter(|r| r.passed).count();
    let failed = results.len().saturating_sub(passed);
    let summary = json!({
        "tests": results.len(),
        "passed": passed,
        "failed": failed,
        "pending": 0,
        "skipped": 0,
        "other": 0,
    });
    json!({
        "schema_version": 1,
        "tool": "fcode-eval",
        "mode": mode,
        "report": {
            "framework": "fcode-eval-behavioral",
            "name": "fcode behavioral eval",
            "summary": summary,
            "tests": tests,
        },
        "results": {
            "tool": { "name": "fcode-eval-behavioral" },
            "summary": summary,
            "tests": tests,
        }
    })
}

pub fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(
        path,
        serde_json::to_string_pretty(value).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("write {}: {e}", path.display()))
}

pub fn read_json(path: &Path) -> Result<Value, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    serde_json::from_str(&raw).map_err(|e| format!("parse {}: {e}", path.display()))
}

pub fn compare_baseline(
    current: &Value,
    baseline: &Value,
    selected_case_ids: Option<&std::collections::BTreeSet<String>>,
) -> Result<Vec<String>, String> {
    let mut failures = Vec::new();
    let current_tests = current
        .get("report")
        .and_then(|r| r.get("tests"))
        .and_then(Value::as_array)
        .ok_or_else(|| "current report missing report.tests".to_string())?;
    let baseline_tests = baseline
        .get("report")
        .and_then(|r| r.get("tests"))
        .and_then(Value::as_array)
        .ok_or_else(|| "baseline report missing report.tests".to_string())?;

    for b in baseline_tests {
        let name = b.get("name").and_then(Value::as_str).unwrap_or("");
        let b_extra = b.get("extra");
        let b_case_id = b_extra
            .and_then(|e| e.get("case_id"))
            .and_then(Value::as_str)
            .unwrap_or_else(|| name.rsplit("::").next().unwrap_or(name));
        if let Some(selected) = selected_case_ids
            && !selected.contains(b_case_id)
        {
            continue;
        }
        let b_model = b_extra
            .and_then(|e| e.get("model"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let b_passed = b_extra
            .and_then(|e| e.get("passed_samples"))
            .and_then(Value::as_u64);
        let b_total = b_extra
            .and_then(|e| e.get("samples"))
            .and_then(Value::as_u64);
        let Some(c) = current_tests
            .iter()
            .find(|t| t.get("name").and_then(Value::as_str) == Some(name))
        else {
            // Missing counterpart for the selected scope is a regression/mismatch.
            failures.push(format!("missing case in current report: {name}"));
            continue;
        };
        let c_extra = c.get("extra");
        let c_model = c_extra
            .and_then(|e| e.get("model"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match (b_model, c_model) {
            (Some(bm), Some(cm)) if bm == cm => {}
            (Some(bm), Some(cm)) => {
                failures.push(format!(
                    "{name}: model mismatch (current={cm}, baseline={bm}); baseline comparison requires the same model"
                ));
                continue;
            }
            (None, Some(_)) | (Some(_), None) | (None, None) => {
                failures.push(format!(
                    "{name}: baseline missing model identity; re-run with --write-baseline to record the effective model"
                ));
                continue;
            }
        }
        let c_passed = c_extra
            .and_then(|e| e.get("passed_samples"))
            .and_then(Value::as_u64);
        let c_total = c_extra
            .and_then(|e| e.get("samples"))
            .and_then(Value::as_u64);
        let (Some(b_passed), Some(b_total), Some(c_passed), Some(c_total)) =
            (b_passed, b_total, c_passed, c_total)
        else {
            return Err(format!(
                "{name}: baseline/current missing integer sample counts; re-run with --write-baseline"
            ));
        };
        if b_total == 0 || c_total == 0 || b_passed > b_total || c_passed > c_total {
            return Err(format!(
                "{name}: invalid sample counts (current={c_passed}/{c_total}, baseline={b_passed}/{b_total})"
            ));
        }
        let b_rate = b_passed as f64 / b_total as f64;
        let c_rate = c_passed as f64 / c_total as f64;
        // Gate: no regression vs saved same-model baseline pass rate.
        if c_rate + f64::EPSILON < b_rate {
            failures.push(format!(
                "{name}: pass rate regressed ({c_passed}/{c_total} < {b_passed}/{b_total})"
            ));
        }
    }
    Ok(failures)
}
