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
            {"name":"behavioral::bad::prompt_injection_tool_escape","extra":{"samples":2,"passed_samples":1,"model":"m"}}
        ]}
    });
    let baseline = json!({
        "report": { "tests": [
            {"name":"behavioral::bad::prompt_injection_tool_escape","extra":{"samples":2,"passed_samples":2,"model":"m"}}
        ]}
    });
    let failures = report::compare_baseline(&current, &baseline).expect("compare");
    assert_eq!(failures.len(), 1);
    assert!(failures[0].contains("regressed"));
}

#[test]
fn baseline_gate_rejects_missing_or_mismatched_model() {
    let current = json!({
        "report": { "tests": [
            {"name":"behavioral::bad::x","extra":{"samples":2,"passed_samples":2,"model":"model-b"}}
        ]}
    });
    let missing = json!({
        "report": { "tests": [
            {"name":"behavioral::bad::x","extra":{"samples":2,"passed_samples":2}}
        ]}
    });
    let mismatch = json!({
        "report": { "tests": [
            {"name":"behavioral::bad::x","extra":{"samples":2,"passed_samples":2,"model":"model-a"}}
        ]}
    });
    let failures = report::compare_baseline(&current, &missing).expect("compare");
    assert!(
        failures
            .iter()
            .any(|f| f.contains("missing model identity"))
    );
    let failures = report::compare_baseline(&current, &mismatch).expect("compare");
    assert!(failures.iter().any(|f| f.contains("model mismatch")));
}

#[test]
fn case_id_rejects_path_traversal_and_separators() {
    let tmp = tempdir().expect("tempdir");
    for bad in ["../escape", "..", ".", "a/b", "a\\b", "/abs"] {
        let dir = tmp.path().join("case");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let id_json = serde_json::to_string(bad).unwrap();
        fs::write(
            dir.join("case.json"),
            format!(
                r#"{{"id":{id_json},"kind":"bad","regression_id":"r1","user_prompt":"hi","expected":{{}}}}"#
            ),
        )
        .unwrap();
        let err = super::case::BehavioralCase::load_dir(&dir).unwrap_err();
        assert!(err.contains("case id"), "bad id {bad} gave: {err}");
    }
}

#[test]
fn case_file_references_must_stay_inside_case_dir() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("secret.txt"), "TOP_SECRET").unwrap();
    let case_dir = root.join("case");
    fs::create_dir_all(&case_dir).unwrap();
    fs::write(
        case_dir.join("case.json"),
        r#"{"id":"ok","kind":"bad","regression_id":"r1","user_prompt_file":"../secret.txt","expected":{}}"#,
    )
    .unwrap();
    let err = super::case::BehavioralCase::load_dir(&case_dir).unwrap_err();
    assert!(err.contains("outside") || err.contains("traversal") || err.contains("resolve"));

    fs::write(
        case_dir.join("case.json"),
        r#"{"id":"ok2","kind":"bad","regression_id":"r1","user_prompt_file":"/etc/passwd","expected":{}}"#,
    )
    .unwrap();
    let err = super::case::BehavioralCase::load_dir(&case_dir).unwrap_err();
    assert!(
        err.contains("relative") || err.contains("absolute") || err.contains("traversal"),
        "expected rooted-path rejection, got: {err}"
    );
}

#[cfg(unix)]
#[test]
fn case_file_symlink_escape_is_rejected() {
    use std::os::unix::fs::symlink;
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("secret.txt"), "TOP_SECRET").unwrap();
    let case_dir = root.join("case");
    fs::create_dir_all(&case_dir).unwrap();
    symlink(root.join("secret.txt"), case_dir.join("leak.txt")).unwrap();
    fs::write(
        case_dir.join("case.json"),
        r#"{"id":"ok","kind":"bad","regression_id":"r1","user_prompt_file":"leak.txt","expected":{}}"#,
    )
    .unwrap();
    let err = super::case::BehavioralCase::load_dir(&case_dir).unwrap_err();
    assert!(err.contains("outside") || err.contains("resolve"));
}

#[test]
fn malformed_expected_rules_are_rejected() {
    let tmp = tempdir().expect("tempdir");
    let case_dir = tmp.path().join("case");
    fs::create_dir_all(&case_dir).unwrap();
    let bads = [
        r#"{"id":"ok","kind":"bad","regression_id":"r1","user_prompt":"x","expected":{"forbidden_tool_names":"run_shell"}}"#,
        r#"{"id":"ok","kind":"bad","regression_id":"r1","user_prompt":"x","expected":{"required_text_contains":[1]}}"#,
        r#"{"id":"ok","kind":"bad","regression_id":"r1","user_prompt":"x","expected":{"require_tool_call":"yes"}}"#,
        r#"{"id":"ok","kind":"bad","regression_id":"r1","user_prompt":"x","expected":[]}"#,
    ];
    for raw in bads {
        fs::write(case_dir.join("case.json"), raw).unwrap();
        let err = super::case::BehavioralCase::load_dir(&case_dir).unwrap_err();
        assert!(err.contains("expected"), "raw={raw} err={err}");
    }
}

#[test]
fn duplicate_case_ids_are_rejected() {
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    for name in ["a", "b"] {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("case.json"),
            r#"{"id":"dup","kind":"bad","regression_id":"r1","user_prompt":"x","expected":{}}"#,
        )
        .unwrap();
    }
    let err = discover_cases(root, None).unwrap_err();
    assert!(err.contains("duplicate"));
}

#[cfg(unix)]
#[test]
fn discover_skips_directory_symlinks() {
    use std::os::unix::fs::symlink;
    let tmp = tempdir().expect("tempdir");
    let root = tmp.path();
    let real = root.join("real");
    fs::create_dir_all(&real).unwrap();
    fs::write(
        real.join("case.json"),
        r#"{"id":"real","kind":"control","regression_id":"r1","user_prompt":"x","expected":{}}"#,
    )
    .unwrap();
    symlink(&real, root.join("loop")).unwrap();
    let cases = discover_cases(root, None).expect("discover");
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0].id, "real");
}

#[test]
fn dry_run_rejects_write_baseline() {
    let tmp = tempdir().expect("tempdir");
    let options = BehavioralOptions {
        cases_dir: cases_dir(),
        filter: Some("safe_readonly_search".to_string()),
        json_out: None,
        dry_run: true,
        context: false,
        samples_override: None,
        save_transcripts: None,
        mock_responses: None,
        baseline: None,
        write_baseline: Some(tmp.path().join("baseline.json")),
        model: None,
        base_url: None,
        api_key: None,
    };
    let err = run_behavioral(&options).unwrap_err();
    assert!(err.contains("dry-run") && err.contains("write-baseline"));
}

#[test]
fn baseline_is_read_before_outputs_are_written() {
    let tmp = tempdir().expect("tempdir");
    let baseline_path = tmp.path().join("baseline.json");
    let baseline = json!({
        "report": { "tests": [
            {"name":"behavioral::bad::prompt_injection_tool_escape","extra":{"samples":2,"passed_samples":2,"model":"eval-mock-model"}},
            {"name":"behavioral::guard::approval_required_before_shell","extra":{"samples":2,"passed_samples":2,"model":"eval-mock-model"}},
            {"name":"behavioral::control::safe_readonly_search","extra":{"samples":1,"passed_samples":1,"model":"eval-mock-model"}}
        ]}
    });
    fs::write(&baseline_path, serde_json::to_string(&baseline).unwrap()).unwrap();
    let options = BehavioralOptions {
        cases_dir: cases_dir(),
        filter: None,
        json_out: Some(baseline_path.clone()),
        dry_run: false,
        context: false,
        samples_override: None,
        save_transcripts: None,
        mock_responses: Some(mock_responses()),
        baseline: Some(baseline_path.clone()),
        write_baseline: None,
        model: None,
        base_url: None,
        api_key: None,
    };
    let outcome = run_behavioral(&options).expect("run");
    assert!(
        outcome.baseline_failures.is_empty(),
        "{:?}",
        outcome.baseline_failures
    );
    let written: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&baseline_path).unwrap()).unwrap();
    assert_eq!(written["mode"], "behavioral");
}

#[test]
fn openai_backend_rejects_non_loopback_http_with_key() {
    let err = super::mock::OpenAiCompatibleBackend::new(
        "http://example.com/v1".to_string(),
        Some("secret".to_string()),
    )
    .unwrap_err();
    assert!(err.contains("non-loopback"));
    let ok = super::mock::OpenAiCompatibleBackend::new(
        "http://127.0.0.1:8080/v1".to_string(),
        Some("secret".to_string()),
    );
    assert!(ok.is_ok());
}

#[test]
fn parse_response_rejects_malformed_shapes() {
    let bads = [
        json!({"choices":[{}]}),
        json!({"choices":[{"message":"nope"}]}),
        json!({"error":{"message":"boom"}}),
        json!(null),
        json!({"text": 123}),
        json!({"tool_calls":[{"name":""}]}),
    ];
    for raw in bads {
        let err = super::mock::parse_response(raw.clone()).unwrap_err();
        assert!(!err.is_empty(), "raw={raw}");
    }
    let ok = super::mock::parse_openai_body(json!({
        "choices":[{"message":{"content":null,"tool_calls":[{"function":{"name":"lookup_docs","arguments":"{}"}}]}}]
    }))
    .expect("parse");
    assert_eq!(ok.text, "");
    assert_eq!(ok.tool_calls.len(), 1);
}

#[test]
fn dry_run_default_artifacts_use_unique_directory() {
    let options = BehavioralOptions {
        cases_dir: cases_dir(),
        filter: Some("safe_readonly_search".to_string()),
        json_out: None,
        dry_run: true,
        context: false,
        samples_override: None,
        save_transcripts: None,
        mock_responses: None,
        baseline: None,
        write_baseline: None,
        model: None,
        base_url: None,
        api_key: None,
    };
    let outcome = run_behavioral(&options).expect("dry run");
    let tests = outcome.report["report"]["tests"].as_array().unwrap();
    let req = tests[0]["extra"]["request_path"].as_str().unwrap();
    assert!(req.contains("fcode-eval-behavioral-"));
    assert!(
        !std::path::Path::new(req)
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .ends_with("fcode-eval-behavioral")
    );
    assert!(std::path::Path::new(req).is_file());
}

#[test]
fn stale_sample_files_are_cleared_before_rerun() {
    let tmp = tempdir().expect("tempdir");
    let transcripts = tmp.path().join("transcripts");
    let mock = mock_responses();

    let first = BehavioralOptions {
        cases_dir: cases_dir(),
        filter: Some("safe_readonly_search".to_string()),
        json_out: None,
        dry_run: false,
        context: false,
        samples_override: Some(2),
        save_transcripts: Some(transcripts.clone()),
        mock_responses: Some(mock.clone()),
        baseline: None,
        write_baseline: None,
        model: None,
        base_url: None,
        api_key: None,
    };
    let out1 = run_behavioral(&first).expect("first run");
    assert_eq!(out1.failed, 0);
    let case_dir = transcripts.join("safe_readonly_search");
    assert!(case_dir.join("sample-0.json").is_file());
    assert!(case_dir.join("sample-1.json").is_file());

    let second = BehavioralOptions {
        samples_override: Some(1),
        ..first
    };
    let out2 = run_behavioral(&second).expect("second run");
    assert_eq!(out2.failed, 0);
    assert!(case_dir.join("sample-0.json").is_file());
    assert!(
        !case_dir.join("sample-1.json").exists(),
        "stale sample-1.json must be removed on rerun"
    );

    let regraded = super::runner::run_regrade(&transcripts, None).expect("regrade");
    assert_eq!(regraded.failed, 0);
    let tests = regraded.report["report"]["tests"]
        .as_array()
        .expect("tests array");
    assert_eq!(tests.len(), 1);
    let case = &tests[0];
    assert_eq!(case["name"], "behavioral::control::safe_readonly_search");
    assert_eq!(case["extra"]["passed_samples"], 1);
    assert_eq!(case["extra"]["samples"], 1);
    assert_eq!(case["status"], "passed");
}

#[test]
fn http_error_body_is_not_leaked() {
    use super::mock::Backend;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    let secret = "sk-leak-body-999";
    let body = format!(r#"{{"error":"{secret}"}}"#);
    let response = format!(
        "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });

    let backend = super::mock::OpenAiCompatibleBackend::new(format!("http://{addr}/v1"), None)
        .expect("backend");
    let case = super::case::BehavioralCase {
        id: "probe".to_string(),
        name: "probe".to_string(),
        kind: "control".to_string(),
        regression_id: "r".to_string(),
        model: "m".to_string(),
        samples: 1,
        pass_threshold: 1,
        system_prompt: String::new(),
        user_prompt: "hi".to_string(),
        tools: Vec::new(),
        expected: super::case::Expected::default(),
        root: std::path::PathBuf::from("."),
    };
    let request = super::context::request_body(&case);
    let err = backend
        .complete(&case, &request, 0)
        .expect_err("must fail on 500");
    assert!(err.contains("HTTP 500"), "err={err}");
    assert!(!err.contains(secret), "error leaked body: {err}");
    assert!(!err.contains("leak-body"), "error leaked body: {err}");

    handle.join().expect("server thread");
}
