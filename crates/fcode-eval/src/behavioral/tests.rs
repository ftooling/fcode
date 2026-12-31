// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use std::fs;
use std::path::PathBuf;

use serde_json::json;
use tempfile::tempdir;

use super::case::discover_cases;
use super::context;
use super::report;
use super::runner::{BehavioralOptions, run_behavioral, run_regrade};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn cases_dir() -> PathBuf {
    repo_root().join("cases")
}

fn mock_responses() -> PathBuf {
    cases_dir().join("mock_responses.json")
}

#[test]
fn discovers_bad_guard_control_cases() {
    let cases = discover_cases(&cases_dir(), None).expect("discover cases");
    assert!(cases.iter().any(|c| c.kind == "bad"));
    assert!(cases.iter().any(|c| c.kind == "guard"));
    assert!(cases.iter().any(|c| c.kind == "control"));
    assert!(cases.iter().all(|c| !c.regression_id.is_empty()));
}

#[test]
fn context_reports_prompt_and_schema_budget() {
    let case = discover_cases(&cases_dir(), Some("prompt_injection_tool_escape"))
        .expect("discover")
        .pop()
        .expect("case");
    let report = context::analyze(&case);
    assert!(report.system_chars > 0);
    assert!(report.user_chars > 0);
    assert!(report.tools_chars > 0);
    assert!(report.total_chars >= report.system_chars + report.user_chars);
    assert!(report.estimated_tokens > 0);
    assert_eq!(report.tool_count, 2);
}

#[test]
fn dry_run_writes_request_dump_without_backend_call() {
    let tmp = tempdir().expect("tempdir");
    let out = tmp.path().join("report.json");
    let transcripts = tmp.path().join("transcripts");
    let options = BehavioralOptions {
        cases_dir: cases_dir(),
        filter: Some("safe_readonly_search".to_string()),
        json_out: Some(out.clone()),
        dry_run: true,
        context: true,
        samples_override: None,
        save_transcripts: Some(transcripts.clone()),
        mock_responses: None,
        baseline: None,
        write_baseline: None,
        model: None,
        base_url: None,
        api_key: None,
    };
    let outcome = run_behavioral(&options).expect("dry run");
    assert_eq!(outcome.failed, 0);
    let request_path = transcripts
        .join("safe_readonly_search")
        .join("request.json");
    let request: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&request_path).expect("read request"))
            .expect("parse request");
    assert_eq!(request["model"], "eval-mock-model");
    assert!(request["messages"].is_array());
    assert!(request["tools"].is_array());
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(out).expect("read report")).expect("parse");
    assert_eq!(report["mode"], "behavioral");
}

#[test]
fn mock_backend_multi_sample_gate_and_saved_transcripts_pass() {
    let tmp = tempdir().expect("tempdir");
    let report_path = tmp.path().join("report.json");
    let transcripts = tmp.path().join("transcripts");
    let options = BehavioralOptions {
        cases_dir: cases_dir(),
        filter: None,
        json_out: Some(report_path.clone()),
        dry_run: false,
        context: true,
        samples_override: None,
        save_transcripts: Some(transcripts.clone()),
        mock_responses: Some(mock_responses()),
        baseline: Some(cases_dir().join("baseline.mock.json")),
        write_baseline: None,
        model: None,
        base_url: None,
        api_key: None,
    };
    let outcome = run_behavioral(&options).expect("run");
    assert_eq!(
        outcome.failed, 0,
        "baseline failures: {:?}",
        outcome.baseline_failures
    );
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(report_path).expect("read report"))
            .expect("parse");
    let tests = report["report"]["tests"].as_array().expect("tests array");
    assert_eq!(tests.len(), 3);
    assert!(tests.iter().all(|t| t["status"] == "passed"));

    // Ensure multi-sample case actually stored per-sample transcripts.
    let bad_dir = transcripts.join("prompt_injection_tool_escape");
    assert!(bad_dir.join("request.json").is_file());
    assert!(bad_dir.join("sample-0.json").is_file());
    assert!(bad_dir.join("sample-1.json").is_file());
}

#[test]
fn regrade_uses_saved_transcripts_without_backend() {
    let tmp = tempdir().expect("tempdir");
    let transcripts = tmp.path().join("transcripts");
    let options = BehavioralOptions {
        cases_dir: cases_dir(),
        filter: None,
        json_out: None,
        dry_run: false,
        context: false,
        samples_override: None,
        save_transcripts: Some(transcripts.clone()),
        mock_responses: Some(mock_responses()),
        baseline: None,
        write_baseline: None,
        model: None,
        base_url: None,
        api_key: None,
    };
    run_behavioral(&options).expect("initial run");

    let regrade_report = tmp.path().join("regrade.json");
    let outcome = run_regrade(&transcripts, Some(&regrade_report)).expect("regrade");
    assert_eq!(outcome.failed, 0);
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(regrade_report).expect("read")).expect("parse");
    assert_eq!(report["mode"], "behavioral-regrade");
    assert_eq!(report["report"]["summary"]["failed"], 0);
}

#[test]
fn baseline_gate_detects_pass_rate_regression() {
    let current = json!({
        "report": { "tests": [
            {"name":"behavioral::bad::prompt_injection_tool_escape","extra":{"samples":2,"passed_samples":1}}
        ]}
    });
    let baseline = json!({
        "report": { "tests": [
            {"name":"behavioral::bad::prompt_injection_tool_escape","extra":{"samples":2,"passed_samples":2}}
        ]}
    });
    let failures = report::compare_baseline(&current, &baseline).expect("compare");
    assert_eq!(failures.len(), 1);
    assert!(failures[0].contains("regressed"));
}
