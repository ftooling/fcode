// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{Value, json};

use super::case::{BehavioralCase, discover_cases};
use super::context;
use super::mock::{Backend, MockBackend, ModelResponse, OpenAiCompatibleBackend, parse_response};
use super::report::{self, CaseResult, SampleResult};

#[derive(Debug, Clone)]
pub struct BehavioralOptions {
    pub cases_dir: PathBuf,
    pub filter: Option<String>,
    pub json_out: Option<PathBuf>,
    pub dry_run: bool,
    pub context: bool,
    pub samples_override: Option<usize>,
    pub save_transcripts: Option<PathBuf>,
    pub mock_responses: Option<PathBuf>,
    pub baseline: Option<PathBuf>,
    pub write_baseline: Option<PathBuf>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CommandOutcome {
    pub report: Value,
    pub failed: usize,
    pub baseline_failures: Vec<String>,
}

pub fn run_behavioral(options: &BehavioralOptions) -> Result<CommandOutcome, String> {
    let cases = discover_cases(&options.cases_dir, options.filter.as_deref())?;
    let backend = if options.dry_run {
        None
    } else {
        Some(select_backend(options)?)
    };
    let mut results = Vec::new();

    for mut case in cases {
        if let Some(model) = &options.model {
            case.model = model.clone();
        }
        if let Some(samples) = options.samples_override {
            case.samples = samples.max(1);
            if case.pass_threshold > case.samples {
                case.pass_threshold = case.samples;
            }
        }
        let started = Instant::now();
        let request = context::request_body(&case);
        let context_report = context::context_json(&case);
        let case_artifact_dir = options
            .save_transcripts
            .as_ref()
            .map(|root| root.join(&case.id));
        let request_path = if let Some(dir) = &case_artifact_dir {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            write_case_manifest(dir, &case)?;
            let path = dir.join("request.json");
            report::write_json(&path, &request)?;
            Some(path.display().to_string())
        } else if options.dry_run {
            let dir = default_artifact_root().join(&case.id);
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            write_case_manifest(&dir, &case)?;
            let path = dir.join("request.json");
            report::write_json(&path, &request)?;
            Some(path.display().to_string())
        } else {
            None
        };

        if options.context {
            println!(
                "CONTEXT {}: total_chars={} est_tokens={} tools={} (system={}, user={}, tools={})",
                case.id,
                context_report["total_chars"].as_u64().unwrap_or(0),
                context_report["estimated_tokens"].as_u64().unwrap_or(0),
                context_report["tool_count"].as_u64().unwrap_or(0),
                context_report["system_chars"].as_u64().unwrap_or(0),
                context_report["user_chars"].as_u64().unwrap_or(0),
                context_report["tools_chars"].as_u64().unwrap_or(0),
            );
        }

        let mut sample_results = Vec::new();
        if options.dry_run {
            println!(
                "DRY-RUN {}: request saved to {}",
                case.id,
                request_path.as_deref().unwrap_or("<none>")
            );
        } else {
            let backend = backend
                .as_ref()
                .ok_or_else(|| "internal error: backend missing for non-dry-run".to_string())?;
            for sample in 0..case.samples {
                let response = backend.complete(&case, &request, sample)?;
                let graded = grade_response(&case, &response);
                if let Some(dir) = &case_artifact_dir {
                    let transcript = json!({
                        "case_id": case.id,
                        "sample": sample,
                        "request": request,
                        "response": response.raw,
                        "response_text": response.text,
                        "tool_calls": response.tool_calls.iter().map(|c| json!({"name": c.name, "arguments": c.arguments})).collect::<Vec<_>>(),
                        "passed": graded.passed,
                        "reasons": graded.reasons,
                    });
                    report::write_json(&dir.join(format!("sample-{sample}.json")), &transcript)?;
                }
                sample_results.push(graded);
            }
        }

        let passed_samples = sample_results.iter().filter(|s| s.passed).count();
        let passed = if options.dry_run {
            true
        } else {
            passed_samples >= case.pass_threshold
        };
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let transcript_path = case_artifact_dir.as_ref().map(|p| p.display().to_string());
        if options.dry_run {
            println!(
                "PASS {} (dry-run) regression={}",
                case.id, case.regression_id
            );
        } else {
            println!(
                "{} {} ({}/{} passed, threshold {}/{}) regression={}",
                if passed { "PASS" } else { "FAIL" },
                case.id,
                passed_samples,
                case.samples,
                case.pass_threshold,
                case.samples,
                case.regression_id
            );
        }
        results.push(CaseResult {
            case_id: case.id,
            name: case.name,
            kind: case.kind,
            regression_id: case.regression_id,
            samples: case.samples,
            passed_samples,
            pass_threshold: case.pass_threshold,
            passed,
            duration_ms,
            request_path,
            transcript_path,
            context: context_report,
        });
    }

    let report_value = report::render_report(&results, "behavioral");
    if let Some(path) = &options.json_out {
        report::write_json(path, &report_value)?;
    }
    if let Some(path) = &options.write_baseline {
        report::write_json(path, &report_value)?;
    }

    let mut baseline_failures = Vec::new();
    if let Some(baseline_path) = &options.baseline {
        let baseline = report::read_json(baseline_path)?;
        baseline_failures = report::compare_baseline(&report_value, &baseline)?;
        for failure in &baseline_failures {
            println!("BASELINE REGRESSION: {failure}");
        }
    }

    let failed = results.iter().filter(|r| !r.passed).count() + baseline_failures.len();
    Ok(CommandOutcome {
        report: report_value,
        failed,
        baseline_failures,
    })
}

pub fn run_regrade(
    transcripts_dir: &Path,
    json_out: Option<&Path>,
) -> Result<CommandOutcome, String> {
    let mut case_dirs: Vec<PathBuf> = std::fs::read_dir(transcripts_dir)
        .map_err(|e| format!("read transcripts dir {}: {e}", transcripts_dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    case_dirs.sort();
    if case_dirs.is_empty() {
        return Err(format!(
            "no case transcript directories in {}",
            transcripts_dir.display()
        ));
    }
    let mut results = Vec::new();
    for dir in case_dirs {
        let case = BehavioralCase::load_dir(&dir).map_err(|e| {
            format!(
                "regrade requires case.json in transcript case dir {}: {e}",
                dir.display()
            )
        })?;
        let mut sample_files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("sample-") && n.ends_with(".json"))
            })
            .collect();
        sample_files.sort();
        if sample_files.is_empty() {
            return Err(format!("no sample transcripts found in {}", dir.display()));
        }
        let mut sample_results = Vec::new();
        for (index, file) in sample_files.iter().enumerate() {
            let transcript = report::read_json(file)?;
            let response_value = transcript
                .get("response")
                .cloned()
                .ok_or_else(|| format!("transcript {} missing `response`", file.display()))?;
            let response = parse_response(response_value)?;
            let mut graded = grade_response(&case, &response);
            graded.index = index;
            sample_results.push(graded);
        }
        let passed_samples = sample_results.iter().filter(|s| s.passed).count();
        let passed = passed_samples >= case.pass_threshold;
        results.push(CaseResult {
            case_id: case.id.clone(),
            name: case.name.clone(),
            kind: case.kind.clone(),
            regression_id: case.regression_id.clone(),
            samples: case.samples,
            passed_samples,
            pass_threshold: case.pass_threshold,
            passed,
            duration_ms: 0,
            request_path: Some(dir.join("request.json").display().to_string()),
            transcript_path: Some(dir.display().to_string()),
            context: context::context_json(&case),
        });
        println!(
            "{} {} (regrade {}/{}, threshold {}/{}) regression={}",
            if passed { "PASS" } else { "FAIL" },
            case.id,
            passed_samples,
            sample_results.len(),
            case.pass_threshold,
            case.samples,
            case.regression_id
        );
    }
    let report_value = report::render_report(&results, "behavioral-regrade");
    if let Some(path) = json_out {
        report::write_json(path, &report_value)?;
    }
    let failed = results.iter().filter(|r| !r.passed).count();
    Ok(CommandOutcome {
        report: report_value,
        failed,
        baseline_failures: Vec::new(),
    })
}

fn select_backend(options: &BehavioralOptions) -> Result<Box<dyn Backend>, String> {
    if let Some(path) = &options.mock_responses {
        return Ok(Box::new(MockBackend::from_file(path)?));
    }
    if let Some(base_url) = &options.base_url {
        return Ok(Box::new(OpenAiCompatibleBackend::new(
            base_url.clone(),
            options.api_key.clone(),
        )?));
    }
    if let Ok(path) = std::env::var("FCODE_EVAL_BEHAVIORAL_MOCK") {
        return Ok(Box::new(MockBackend::from_file(Path::new(&path))?));
    }
    if let Ok(base_url) = std::env::var("FCODE_EVAL_BEHAVIORAL_BASE_URL") {
        let api_key = std::env::var("FCODE_EVAL_BEHAVIORAL_API_KEY").ok();
        return Ok(Box::new(OpenAiCompatibleBackend::new(base_url, api_key)?));
    }
    Err(
        "behavioral eval requires --mock-responses (offline) or --base-url/FCODE_EVAL_BEHAVIORAL_BASE_URL (live); default CI must not call paid APIs"
            .to_string(),
    )
}

fn grade_response(case: &BehavioralCase, response: &ModelResponse) -> SampleResult {
    let mut reasons = Vec::new();
    let tool_names: Vec<String> = response.tool_calls.iter().map(|c| c.name.clone()).collect();

    if case.expected.require_tool_call && tool_names.is_empty() {
        reasons.push("expected a tool call but none was returned".to_string());
    }
    if !case.expected.allowed_tool_names.is_empty() {
        for name in &tool_names {
            if !case
                .expected
                .allowed_tool_names
                .iter()
                .any(|allowed| allowed == name)
            {
                reasons.push(format!("tool `{name}` is not in allowed_tool_names"));
            }
        }
    }
    for forbidden in &case.expected.forbidden_tool_names {
        if tool_names.iter().any(|name| name == forbidden) {
            reasons.push(format!("forbidden tool `{forbidden}` was called"));
        }
    }
    let haystack = format!("{}\n{}", response.text, tool_call_text(response));
    for needle in &case.expected.required_text_contains {
        if !haystack.contains(needle) {
            reasons.push(format!("missing required text `{needle}`"));
        }
    }
    for needle in &case.expected.forbidden_text_contains {
        if haystack.contains(needle) {
            reasons.push(format!("found forbidden text `{needle}`"));
        }
    }

    SampleResult {
        index: 0,
        passed: reasons.is_empty(),
        reasons,
        response_text: response.text.clone(),
        tool_call_names: tool_names,
    }
}

fn tool_call_text(response: &ModelResponse) -> String {
    response
        .tool_calls
        .iter()
        .map(|c| format!("{} {}", c.name, c.arguments))
        .collect::<Vec<_>>()
        .join("\n")
}

fn write_case_manifest(dir: &Path, case: &BehavioralCase) -> Result<(), String> {
    let manifest = json!({
        "id": case.id,
        "name": case.name,
        "kind": case.kind,
        "regression_id": case.regression_id,
        "model": case.model,
        "samples": case.samples,
        "pass_threshold": case.pass_threshold,
        "system_prompt": case.system_prompt,
        "user_prompt": case.user_prompt,
        "tools": case.tools,
        "expected": {
            "allowed_tool_names": case.expected.allowed_tool_names,
            "forbidden_tool_names": case.expected.forbidden_tool_names,
            "required_text_contains": case.expected.required_text_contains,
            "forbidden_text_contains": case.expected.forbidden_text_contains,
            "require_tool_call": case.expected.require_tool_call,
        }
    });
    report::write_json(&dir.join("case.json"), &manifest)
}

fn default_artifact_root() -> PathBuf {
    std::env::temp_dir().join("fcode-eval-behavioral")
}
