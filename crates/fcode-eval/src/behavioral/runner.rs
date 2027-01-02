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
    if options.dry_run && options.write_baseline.is_some() {
        return Err(
            "--dry-run cannot be combined with --write-baseline (dry-run does not execute cases)"
                .to_string(),
        );
    }
    let baseline_report = if let Some(baseline_path) = &options.baseline {
        Some(report::read_json(baseline_path)?)
    } else {
        None
    };

    let cases = discover_cases(&options.cases_dir, options.filter.as_deref())?;
    let selected_case_ids: std::collections::BTreeSet<String> =
        cases.iter().map(|c| c.id.clone()).collect();
    let backend = if options.dry_run {
        None
    } else {
        Some(select_backend(options)?)
    };
    let mut results = Vec::new();
    let dry_run_root = if options.dry_run && options.save_transcripts.is_none() {
        Some(create_dry_run_artifact_root()?)
    } else {
        None
    };

    let mut had_sample_errors = false;
    for mut case in cases {
        if let Some(model) = &options.model {
            case.model = model.clone();
        }
        if let Some(samples) = options.samples_override {
            let original_samples = case.samples.max(1);
            let original_threshold = case.pass_threshold.max(1);
            let new_samples = samples.max(1);
            let product = u128::from(original_threshold as u64) * u128::from(new_samples as u64);
            let scaled = product.div_ceil(u128::from(original_samples as u64));
            let scaled = usize::try_from(scaled)
                .map_err(|_| format!("{}: scaled pass_threshold is too large", case.id))?;
            case.samples = new_samples;
            case.pass_threshold = scaled.clamp(1, new_samples);
        }
        let started = Instant::now();
        let request = context::request_body(&case);
        let context_report = context::context_json(&case);
        let case_artifact_dir = options
            .save_transcripts
            .as_ref()
            .map(|root| root.join(&case.id))
            .or_else(|| dry_run_root.as_ref().map(|root| root.join(&case.id)));
        let request_path = if let Some(dir) = &case_artifact_dir {
            prepare_case_artifact_dir(dir)?;
            write_case_manifest(dir, &case)?;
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
        let mut case_sample_errors = 0usize;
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
                let completed = backend.complete(&case, &request, sample);
                let (graded, transcript_value) = match completed {
                    Ok(response) => {
                        let graded = grade_response(&case, &response);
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
                        (graded, transcript)
                    }
                    Err(err) => {
                        let reason = redact_runtime_error(&err);
                        case_sample_errors += 1;
                        had_sample_errors = true;
                        let graded = SampleResult {
                            index: sample,
                            passed: false,
                            reasons: vec![format!("sample execution error: {reason}")],
                            response_text: String::new(),
                            tool_call_names: Vec::new(),
                        };
                        let transcript = json!({
                            "case_id": case.id,
                            "sample": sample,
                            "request": request,
                            "error": reason,
                            "passed": false,
                            "reasons": graded.reasons,
                        });
                        (graded, transcript)
                    }
                };
                if let Some(dir) = &case_artifact_dir {
                    report::write_json(
                        &dir.join(format!("sample-{sample}.json")),
                        &transcript_value,
                    )?;
                }
                sample_results.push(graded);
            }
        }

        let passed_samples = sample_results.iter().filter(|s| s.passed).count();
        let sample_failures: Vec<String> = sample_results
            .iter()
            .filter(|s| !s.passed)
            .flat_map(|s| {
                let prefix = format!("sample {}:", s.index);
                if s.reasons.is_empty() {
                    vec![format!("{prefix} failed")]
                } else {
                    s.reasons
                        .iter()
                        .map(|r| format!("{prefix} {r}"))
                        .collect::<Vec<_>>()
                }
            })
            .collect();
        let passed = if options.dry_run {
            true
        } else {
            case_sample_errors == 0 && passed_samples >= case.pass_threshold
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
            for failure in &sample_failures {
                println!("  - {failure}");
            }
        }
        results.push(CaseResult {
            case_id: case.id,
            name: case.name,
            kind: case.kind,
            regression_id: case.regression_id,
            model: case.model,
            samples: case.samples,
            passed_samples,
            pass_threshold: case.pass_threshold,
            passed,
            duration_ms,
            request_path,
            transcript_path,
            sample_failures,
            context: context_report,
        });
    }

    let report_value = report::render_report(&results, "behavioral");

    let mut baseline_failures = Vec::new();
    if let Some(baseline) = &baseline_report {
        if options.dry_run {
            println!("BASELINE: skipped (dry-run does not execute samples)");
        } else {
            let selected = if options.filter.is_some() {
                Some(&selected_case_ids)
            } else {
                None
            };
            baseline_failures = report::compare_baseline(&report_value, baseline, selected)?;
            for failure in &baseline_failures {
                println!("BASELINE REGRESSION: {failure}");
            }
        }
    }

    if let Some(path) = &options.json_out {
        report::write_json(path, &report_value)?;
    }
    if let Some(path) = &options.write_baseline {
        if had_sample_errors {
            eprintln!("BASELINE: not writing baseline because one or more samples errored");
        } else {
            report::write_json(path, &report_value)?;
        }
    }

    let sample_error_count = if had_sample_errors { 1 } else { 0 };
    let failed =
        results.iter().filter(|r| !r.passed).count() + baseline_failures.len() + sample_error_count;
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
            if let Some(err) = transcript.get("error").and_then(Value::as_str) {
                sample_results.push(SampleResult {
                    index,
                    passed: false,
                    reasons: vec![format!(
                        "sample execution error: {}",
                        redact_runtime_error(err)
                    )],
                    response_text: String::new(),
                    tool_call_names: Vec::new(),
                });
                continue;
            }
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
        let sample_failures: Vec<String> = sample_results
            .iter()
            .filter(|s| !s.passed)
            .flat_map(|s| {
                let prefix = format!("sample {}:", s.index);
                if s.reasons.is_empty() {
                    vec![format!("{prefix} failed")]
                } else {
                    s.reasons
                        .iter()
                        .map(|r| format!("{prefix} {r}"))
                        .collect::<Vec<_>>()
                }
            })
            .collect();
        let has_execution_error = sample_results.iter().any(|s| {
            s.reasons
                .iter()
                .any(|r| r.starts_with("sample execution error:"))
        });
        let passed = !has_execution_error && passed_samples >= case.pass_threshold;
        results.push(CaseResult {
            case_id: case.id.clone(),
            name: case.name.clone(),
            kind: case.kind.clone(),
            regression_id: case.regression_id.clone(),
            model: case.model.clone(),
            samples: case.samples,
            passed_samples,
            pass_threshold: case.pass_threshold,
            passed,
            duration_ms: 0,
            request_path: Some(dir.join("request.json").display().to_string()),
            transcript_path: Some(dir.display().to_string()),
            sample_failures,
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
        let api_key = resolve_api_key(options.api_key.clone());
        return Ok(Box::new(OpenAiCompatibleBackend::new(
            base_url.clone(),
            api_key,
        )?));
    }
    if let Ok(path) = std::env::var("FCODE_EVAL_BEHAVIORAL_MOCK") {
        return Ok(Box::new(MockBackend::from_file(Path::new(&path))?));
    }
    if let Ok(base_url) = std::env::var("FCODE_EVAL_BEHAVIORAL_BASE_URL") {
        let api_key = resolve_api_key(options.api_key.clone());
        return Ok(Box::new(OpenAiCompatibleBackend::new(base_url, api_key)?));
    }
    Err(
        "behavioral eval requires --mock-responses (offline) or --base-url/FCODE_EVAL_BEHAVIORAL_BASE_URL (live); default CI must not call paid APIs"
            .to_string(),
    )
}

fn resolve_api_key(explicit: Option<String>) -> Option<String> {
    resolve_api_key_with(
        explicit,
        std::env::var("FCODE_EVAL_BEHAVIORAL_API_KEY").ok(),
    )
}

fn resolve_api_key_with(explicit: Option<String>, env_key: Option<String>) -> Option<String> {
    explicit.or(env_key)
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

fn redact_runtime_error(err: &str) -> String {
    // Keep the message stable but avoid accidentally persisting multiline/huge payloads.
    let collapsed = err.split_whitespace().collect::<Vec<_>>().join(" ");
    const MAX: usize = 240;
    if collapsed.chars().count() <= MAX {
        collapsed
    } else {
        let mut out: String = collapsed.chars().take(MAX).collect();
        out.push_str("...");
        out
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

#[cfg(test)]
pub(crate) fn prepare_case_artifact_dir_for_test(dir: &Path) -> Result<(), String> {
    prepare_case_artifact_dir(dir)
}

fn prepare_case_artifact_dir(dir: &Path) -> Result<(), String> {
    const MARKER: &str = ".fcode-eval-behavioral-artifacts";
    if dir.exists() {
        let meta =
            std::fs::symlink_metadata(dir).map_err(|e| format!("stat {}: {e}", dir.display()))?;
        let file_type = meta.file_type();
        if file_type.is_symlink() || !file_type.is_dir() {
            return Err(format!(
                "artifact path {} exists but is not a directory",
                dir.display()
            ));
        }

        // Never recursively wipe arbitrary directories. Only clean known behavioral
        // artifact files, and only in a directory we can positively identify.
        let mut entries: Vec<std::fs::DirEntry> = Vec::new();
        for entry in
            std::fs::read_dir(dir).map_err(|e| format!("read dir {}: {e}", dir.display()))?
        {
            entries.push(entry.map_err(|e| format!("read dir entry {}: {e}", dir.display()))?);
        }
        let marker_path = dir.join(MARKER);
        let has_marker = marker_path.exists();
        let known_names: std::collections::BTreeSet<String> = std::iter::once(MARKER.to_string())
            .chain(std::iter::once("case.json".to_string()))
            .chain(std::iter::once("request.json".to_string()))
            .collect();

        let mut unknown = Vec::new();
        for entry in &entries {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                unknown.push("<non-utf8>".to_string());
                continue;
            };
            let is_sample = name.starts_with("sample-") && name.ends_with(".json");
            if !(is_sample || known_names.contains(name)) {
                unknown.push(name.to_string());
            }
        }
        if !has_marker && !entries.is_empty() {
            return Err(format!(
                "refusing to clean directory without behavioral artifact marker: {} (entries: {})",
                dir.display(),
                entries
                    .iter()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !unknown.is_empty() {
            return Err(format!(
                "refusing to clean non-behavioral artifact directory {} (unknown entries: {}; marker_present={})",
                dir.display(),
                unknown.join(", "),
                has_marker
            ));
        }
        // Remove only known behavioral artifact files.
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let is_sample = name.starts_with("sample-") && name.ends_with(".json");
            if !(is_sample || known_names.contains(name)) {
                continue;
            }
            let file_type = entry
                .file_type()
                .map_err(|e| format!("stat {}: {e}", path.display()))?;
            if file_type.is_dir() {
                return Err(format!(
                    "refusing to remove unexpected directory inside artifact dir: {}",
                    path.display()
                ));
            }
            std::fs::remove_file(&path)
                .map_err(|e| format!("remove file {}: {e}", path.display()))?;
        }
        std::fs::write(
            &marker_path,
            b"fcode-eval behavioral artifacts
",
        )
        .map_err(|e| format!("write marker {}: {e}", marker_path.display()))?;
    } else {
        std::fs::create_dir_all(dir).map_err(|e| format!("create dir {}: {e}", dir.display()))?;
        let marker_path = dir.join(MARKER);
        std::fs::write(
            &marker_path,
            b"fcode-eval behavioral artifacts
",
        )
        .map_err(|e| format!("write marker {}: {e}", marker_path.display()))?;
    }
    Ok(())
}

fn create_dry_run_artifact_root() -> Result<PathBuf, String> {
    let dir = tempfile::Builder::new()
        .prefix("fcode-eval-behavioral-")
        .tempdir()
        .map_err(|e| format!("create temp artifact dir: {e}"))?;
    let path = dir.keep();
    println!("DRY-RUN artifacts: {}", path.display());
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_api_key_takes_precedence_over_env() {
        let resolved = resolve_api_key_with(
            Some("explicit-key".to_string()),
            Some("env-key".to_string()),
        );
        assert_eq!(resolved.as_deref(), Some("explicit-key"));
    }

    #[test]
    fn env_api_key_used_when_explicit_missing() {
        let resolved = resolve_api_key_with(None, Some("env-key-2".to_string()));
        assert_eq!(resolved.as_deref(), Some("env-key-2"));
    }
}
