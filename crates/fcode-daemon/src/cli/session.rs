// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use super::*;

/// Structured failure with a process exit code for `fcode run`.
pub(super) struct RunFailure {
    pub(super) message: String,
    pub(super) code: u8,
}

impl RunFailure {
    fn new(message: impl Into<String>, code: u8) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
}

impl From<String> for RunFailure {
    fn from(message: String) -> Self {
        Self::new(message, 1)
    }
}

impl From<&str> for RunFailure {
    fn from(message: &str) -> Self {
        Self::new(message, 1)
    }
}

fn run_error(error: String) -> RunFailure {
    let lower = error.to_ascii_lowercase();
    let code = if lower.contains("model backend")
        || lower.contains("backend")
        || lower.contains("provider")
        || lower.contains("rate")
        || lower.contains("timed out")
    {
        4
    } else {
        1
    };
    RunFailure::new(error, code)
}

/// Localize a spend-cap failure through the shared brand-copy table using the
/// stored locale. Returns `None` for every other failure so callers keep the
/// original message.
fn spend_cap_message(locale: &str, message: &str) -> Option<String> {
    let key = if message.contains("session spend cap reached") {
        "error.sessionCapReached"
    } else if message.contains("turn spend cap reached") {
        "error.turnCapReached"
    } else {
        return None;
    };
    let template = fcode_brand::copy::copy_for(locale, key)
        .or_else(|| fcode_brand::copy::copy_for("en", key))?;
    let rest = message.get(message.find("($")? + 1..)?;
    let close = rest.find(" >= ")?;
    let spent = rest.get(1..close)?;
    let after = rest.get(close + 4..)?;
    let cap = after.get(..after.find(')')?)?;
    if spent.is_empty() || cap.is_empty() {
        return None;
    }
    Some(
        template
            .replace("{spent}", &format!("${spent}"))
            .replace("{cap}", &format!("${cap}")),
    )
}

/// The stored UI locale (`"en"`, `"tr"`), defaulting to the core message when
/// settings cannot be read.
fn stored_locale() -> String {
    fcode_provider::config_store::load_settings()
        .map(|settings| settings.locale)
        .unwrap_or_default()
}

/// Localize a spend-cap run failure for display; every other message is
/// returned unchanged.
pub(super) fn localized_failure(message: &str) -> String {
    spend_cap_message(&stored_locale(), message).unwrap_or_else(|| message.to_string())
}

fn exit_code_for_stop(stop: &str) -> u8 {
    match stop {
        "completed" => 0,
        "cancelled" => 130,
        "paused" => 3,
        _ => 4,
    }
}

fn verification_status_label(status: &str) -> &str {
    match status {
        "not_checked" | "not checked" => "not checked",
        "passed" => "passed",
        "failed" => "failed",
        other => other,
    }
}

fn verification_lines(status: &str, checks: &[Value]) -> Vec<String> {
    let mut lines = vec![format!(
        "verification · {}",
        verification_status_label(status)
    )];
    for check in checks {
        let passed = check["passed"].as_bool().unwrap_or(false);
        let name = check["name"].as_str().unwrap_or("check");
        let program = check["program"].as_str().unwrap_or("");
        let args = check["args"]
            .as_array()
            .map(|args| {
                args.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let duration = check["duration_ms"].as_u64().unwrap_or(0);
        lines.push(format!(
            "  {} {} · {} {} ({} ms)",
            if passed { "✓" } else { "✗" },
            name,
            program,
            args,
            duration
        ));
        let output = check["output"].as_str().unwrap_or("").trim();
        if !passed && !output.is_empty() {
            for line in output.lines().take(3) {
                lines.push(format!("    {}", truncate(line.trim(), 160)));
            }
        }
    }
    lines
}

fn outcome_verification_lines(outcome: &Value, snapshot: &Value) -> Vec<String> {
    let status = outcome["verificationStatus"]
        .as_str()
        .or_else(|| snapshot["summary"]["verification_status"].as_str())
        .unwrap_or("not_checked");
    let checks = outcome["verificationChecks"]
        .as_array()
        .or_else(|| snapshot["summary"]["verification_checks"].as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    verification_lines(status, checks)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunOutput {
    Text,
    Json,
    StreamJson,
}

struct RunOptions {
    prompt: String,
    cwd: PathBuf,
    model: String,
    output: RunOutput,
    max_steps: Option<u32>,
    runtime_mode: String,
    worktree: Option<Option<String>>,
}

fn is_worktree_name_candidate(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('-')
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn shell_quote(value: &str) -> String {
    if cfg!(windows) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

fn review_hint(name: &str, cwd: &Path) -> String {
    format!(
        "\nreview worktree {} with `fcode worktree diff {} --cwd {}`; changes are not auto-merged",
        name,
        name,
        shell_quote(&cwd.display().to_string())
    )
}

fn has_following_prompt(args: &[String], start: usize) -> bool {
    let mut index = start;
    while index < args.len() {
        let arg = args[index].as_str();
        if matches!(
            arg,
            "--cwd" | "--model" | "--max-steps" | "--runtime-mode" | "--output-format"
        ) {
            index += 2;
            continue;
        }
        if arg.starts_with("--") {
            index += 1;
            continue;
        }
        return true;
    }
    false
}

fn parse_run(args: Vec<String>) -> Result<RunOptions, String> {
    let mut cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut model = std::env::var("FCODE_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_string());
    let mut output = RunOutput::Text;
    let mut max_steps = None;
    let mut runtime_mode = "auto-accept-edits".to_string();
    let mut worktree = None;
    let mut prompt = Vec::new();
    let mut index = 0usize;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--cwd" => {
                index += 1;
                cwd = PathBuf::from(args.get(index).ok_or("--cwd requires a path")?.as_str());
            }
            "--model" => {
                index += 1;
                model = args.get(index).ok_or("--model requires a route")?.clone();
            }
            "--max-steps" => {
                index += 1;
                max_steps = Some(
                    args.get(index)
                        .ok_or("--max-steps requires a number")?
                        .parse::<u32>()
                        .map_err(|_| "--max-steps must be a number")?,
                );
            }
            "--runtime-mode" => {
                index += 1;
                let value = args.get(index).ok_or("--runtime-mode requires a mode")?;
                let mode = value
                    .parse::<crate::session_policy::RuntimeMode>()
                    .map_err(|error| error.to_string())?;
                if mode == crate::session_policy::RuntimeMode::ApprovalRequired {
                    return Err(
                        "--runtime-mode approval-required requires an interactive approval surface; use auto-accept-edits, auto, or full-access"
                            .to_string(),
                    );
                }
                runtime_mode = mode.as_str().to_string();
            }
            "--worktree" => {
                let next = args.get(index + 1);
                let name = next
                    .filter(|value| {
                        is_worktree_name_candidate(value)
                            && (!prompt.is_empty() || has_following_prompt(&args, index + 2))
                    })
                    .cloned();
                if name.is_some() {
                    index += 1;
                }
                worktree = Some(name);
            }
            "--json" => output = RunOutput::Json,
            "--output-format" => {
                index += 1;
                let value = args.get(index).ok_or("--output-format requires a value")?;
                output = match value.as_str() {
                    "text" => RunOutput::Text,
                    "json" => RunOutput::Json,
                    "stream-json" | "ndjson" | "jsonl" => RunOutput::StreamJson,
                    other => {
                        return Err(format!(
                            "unknown output format `{other}` (expected text, json, or stream-json)"
                        ));
                    }
                };
            }
            other if other.starts_with("--worktree=") => {
                let value = &other["--worktree=".len()..];
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    worktree = Some(None);
                } else if is_worktree_name_candidate(trimmed) {
                    worktree = Some(Some(trimmed.to_string()));
                } else {
                    return Err(
                        "worktree names use 1..=64 ASCII alphanumerics, `-`, or `_`".to_string()
                    );
                }
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown run option `{other}`"));
            }
            other => prompt.push(other.to_string()),
        }
        index += 1;
    }
    if prompt.is_empty() {
        return Err("run requires a prompt".to_string());
    }
    let cwd = dunce::canonicalize(&cwd).map_err(|error| format!("cwd: {error}"))?;
    Ok(RunOptions {
        prompt: prompt.join(" "),
        cwd,
        model,
        output,
        max_steps,
        runtime_mode,
        worktree,
    })
}

pub(super) async fn cmd_run(args: Vec<String>) -> Result<(), RunFailure> {
    let options = parse_run(args)?;
    let api = ensure_daemon().await.map_err(run_error)?;
    let model = resolve_model(&api, &options.model)
        .await
        .map_err(run_error)?;
    let mut create_body = json!({
        "cwd": options.cwd.display().to_string(),
        "model": model,
        "title": truncate(&options.prompt, 60),
        "prompt": null,
        "runtime_mode": options.runtime_mode,
        "surface": "cli",
    });
    if let Some(name) = &options.worktree {
        create_body["worktree"] = match name {
            Some(name) => json!(name),
            None => json!(true),
        };
    }
    let created = api
        .post("/api/v1/sessions", create_body)
        .await
        .map_err(run_error)?;
    let session = created["session"]["id"]
        .as_str()
        .ok_or_else(|| RunFailure::new("daemon did not return a session id", 2))?
        .to_string();
    let worktree = created["worktree"].clone();
    let display_cwd = worktree["path"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| options.cwd.display().to_string());
    match options.output {
        RunOutput::Text => {
            println!("fcode · {display_cwd} · {model}");
            println!("session {session}");
            if !worktree.is_null() {
                println!(
                    "worktree {} · {} · {}",
                    worktree["name"].as_str().unwrap_or(""),
                    worktree["branch"].as_str().unwrap_or(""),
                    worktree["path"].as_str().unwrap_or("")
                );
            }
        }
        RunOutput::Json => {}
        RunOutput::StreamJson => {
            println!(
                "{}",
                json!({
                    "type": "session",
                    "sessionId": session,
                    "model": model,
                    "cwd": display_cwd,
                    "worktree": worktree,
                })
            );
        }
    }
    let mut after = 0u64;
    let session_path = format!(
        "/api/v1/sessions/{}",
        path_segment(&session).map_err(run_error)?
    );
    let prompt_path = format!("{session_path}/prompt");
    let mut prompt_body = json!({"text": options.prompt});
    if let Some(max_steps) = options.max_steps {
        prompt_body["max_steps"] = json!(max_steps);
    }
    let locale = stored_locale();
    let mut submit = Box::pin(api.post(&prompt_path, prompt_body));
    let outcome = loop {
        tokio::select! {
            result = &mut submit => break result.map_err(run_error)?,
            _ = tokio::time::sleep(Duration::from_millis(250)) => {
                print_events(&api, &session, &mut after, options.output, &locale)
                    .await
                    .map_err(run_error)?;
            }
        }
    };
    print_events(&api, &session, &mut after, options.output, &locale)
        .await
        .map_err(run_error)?;
    let snapshot = api.get(&session_path).await.map_err(run_error)?;
    // Best-effort cumulative spend readout; the same total the session cap
    // enforces, reconstructed by the daemon from the journal.
    let spend = api.get(&format!("{session_path}/spend")).await.ok();
    let (reasoning, usage) = last_assistant(&snapshot);
    let stop = outcome["stop"].as_str().unwrap_or("completed").to_string();
    match options.output {
        RunOutput::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "sessionId": session,
                    "outcome": outcome,
                    "reasoning": reasoning,
                    "usage": usage,
                    "spend": spend,
                    "worktree": worktree,
                }))
                .unwrap_or_default()
            );
        }
        RunOutput::StreamJson => {
            println!(
                "{}",
                json!({
                    "type": "outcome",
                    "sessionId": session,
                    "outcome": outcome,
                    "reasoning": reasoning,
                    "usage": usage,
                    "spend": spend,
                    "worktree": worktree,
                })
            );
        }
        RunOutput::Text => {
            if let Some(reasoning) = reasoning.as_deref()
                && !reasoning.trim().is_empty()
            {
                println!("\x1b[2mthinking: {}\x1b[0m", truncate(reasoning, 1200));
            }
            if let Some(text) = outcome["assistantText"].as_str() {
                println!("\n{text}");
            }
            println!();
            for line in outcome_verification_lines(&outcome, &snapshot) {
                println!("{line}");
            }
            if !worktree.is_null() {
                println!(
                    "{}",
                    review_hint(worktree["name"].as_str().unwrap_or(""), &options.cwd)
                );
            }
            if let Some(spend) = &spend {
                let tokens = spend["input_tokens"].as_u64().unwrap_or(0)
                    + spend["output_tokens"].as_u64().unwrap_or(0)
                    + spend["cached_input_tokens"].as_u64().unwrap_or(0);
                println!(
                    "\nsession spend · {tokens} tokens · ${:.4} estimated",
                    spend["estimated_cost_usd"].as_f64().unwrap_or(0.0)
                );
            }
        }
    }
    if stop != "completed" {
        let code = exit_code_for_stop(&stop);
        return Err(RunFailure::new(format!("turn ended: {stop}"), code));
    }
    Ok(())
}

async fn print_events(
    api: &Api,
    session: &str,
    after: &mut u64,
    output: RunOutput,
    locale: &str,
) -> Result<(), String> {
    print_events_to(api, session, after, output, &mut std::io::stdout(), locale).await
}

async fn print_events_to<W: std::io::Write>(
    api: &Api,
    session: &str,
    after: &mut u64,
    output: RunOutput,
    out: &mut W,
    locale: &str,
) -> Result<(), String> {
    const PAGE_SIZE: usize = 200;
    loop {
        let response = api
            .get(&format!(
                "/api/v1/sessions/{}/events?after_seq={after}&limit={PAGE_SIZE}",
                path_segment(session)?
            ))
            .await?;
        let Some(events) = response["events"].as_array() else {
            break;
        };
        if events.is_empty() {
            break;
        }
        let previous = *after;
        for event in events {
            let seq = event["seq"].as_u64().unwrap_or(*after);
            *after = (*after).max(seq);
            if output == RunOutput::StreamJson {
                writeln!(
                    out,
                    "{}",
                    json!({ "type": "event", "seq": seq, "event": event })
                )
                .map_err(|error| error.to_string())?;
                continue;
            }
            if output == RunOutput::Json {
                continue;
            }
            let kind = &event["kind"];
            let data = &kind["data"];
            match kind["type"].as_str() {
                Some("tool_call_requested") => {
                    writeln!(
                        out,
                        "  ⚙ {} {}",
                        data["tool"].as_str().unwrap_or("tool"),
                        tool_target(data)
                    )
                    .map_err(|error| error.to_string())?;
                }
                Some("tool_call_completed") => {
                    let ok = data["ok"].as_bool().unwrap_or(false);
                    writeln!(
                        out,
                        "  {} {} ({} ms)",
                        if ok { "✓" } else { "✗" },
                        truncate(data["output"].as_str().unwrap_or(""), 160),
                        data["duration_ms"].as_u64().unwrap_or(0)
                    )
                    .map_err(|error| error.to_string())?;
                }
                Some("notice") => {
                    if let Some(text) = data["text"]
                        .as_str()
                        .filter(|value| !value.trim().is_empty())
                    {
                        writeln!(out, "  ! {text}").map_err(|error| error.to_string())?;
                    }
                }
                Some("error") => {
                    let message = data["error"]["message"].as_str().unwrap_or("agent error");
                    eprintln!(
                        "  ! {}",
                        spend_cap_message(locale, message).unwrap_or_else(|| message.to_string())
                    );
                }
                _ => {}
            }
        }
        // A full page means more events may be waiting; a short page or a
        // non-advancing cursor ends the drain so NDJSON can never stall.
        if events.len() < PAGE_SIZE || *after <= previous {
            break;
        }
    }
    Ok(())
}

fn tool_target(data: &Value) -> String {
    data["arguments"]["path"]
        .as_str()
        .or_else(|| data["arguments"]["query"].as_str())
        .or_else(|| data["arguments"]["program"].as_str())
        .unwrap_or("")
        .to_string()
}

fn last_assistant(snapshot: &Value) -> (Option<String>, Option<Value>) {
    snapshot["events"]
        .as_array()
        .and_then(|events| {
            events.iter().rev().find_map(|event| {
                if event["kind"]["type"].as_str() == Some("assistant_message") {
                    let data = &event["kind"]["data"];
                    Some((
                        data["reasoning"].as_str().map(str::to_string),
                        (!data["usage"].is_null()).then(|| data["usage"].clone()),
                    ))
                } else {
                    None
                }
            })
        })
        .unwrap_or((None, None))
}

pub(super) async fn cmd_swarm(mut args: Vec<String>) -> Result<(), String> {
    let mut cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut plan_model = None;
    let mut critic_model = None;
    let mut worker_model = None;
    let mut parallel = 2usize;
    let mut worktrees = true;
    let mut json = false;
    let mut goal = Vec::new();
    let mut iter = args.drain(..);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--cwd" => cwd = PathBuf::from(iter.next().ok_or("--cwd requires a path")?),
            "--plan-model" => {
                plan_model = Some(iter.next().ok_or("--plan-model requires a route")?)
            }
            "--critic-model" => {
                critic_model = Some(iter.next().ok_or("--critic-model requires a route")?);
            }
            "--worker-model" => {
                worker_model = Some(iter.next().ok_or("--worker-model requires a route")?);
            }
            "--parallel" => {
                parallel = iter
                    .next()
                    .ok_or("--parallel requires a number")?
                    .parse()
                    .map_err(|_| "--parallel must be a number")?;
                if !(1..=4).contains(&parallel) {
                    return Err("--parallel must be between 1 and 4".to_string());
                }
            }
            "--no-worktrees" => worktrees = false,
            "--json" => json = true,
            other if other.starts_with("--") => {
                return Err(format!("unknown swarm option `{other}`"));
            }
            other => goal.push(other.to_string()),
        }
    }
    if goal.is_empty() {
        return Err("swarm requires a goal".to_string());
    }
    let cwd = dunce::canonicalize(&cwd).map_err(|error| format!("cwd: {error}"))?;
    let api = ensure_daemon().await?;
    let started = api
        .post(
            "/api/v1/swarms",
            json!({
                "goal": goal.join(" "),
                "cwd": cwd.display().to_string(),
                "plan_model": plan_model,
                "critic_model": critic_model,
                "worker_model": worker_model,
                "max_parallel": parallel,
                "worktrees": worktrees,
            }),
        )
        .await?;
    let swarm_id = started["swarmId"]
        .as_str()
        .ok_or("daemon did not return a swarm id")?
        .to_string();
    if !json {
        println!("fcode swarm · {swarm_id}");
    }
    let mut after = 0u64;
    loop {
        let view = api
            .get(&format!("/api/v1/swarms/{}", path_segment(&swarm_id)?))
            .await?;
        if let Some(events) = view["events"].as_array() {
            for event in events {
                let seq = event["seq"].as_u64().unwrap_or(after);
                if seq <= after {
                    continue;
                }
                after = seq;
                if !json {
                    print_swarm_event(event);
                }
            }
        }
        let status = view["status"].as_str().unwrap_or("running");
        if status != "running" {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&view).unwrap_or_default()
                );
            }
            if status == "completed" {
                return Ok(());
            }
            return Err(format!("swarm ended with status `{status}`"));
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}

fn print_swarm_event(event: &Value) {
    let kind = &event["kind"];
    let data = &kind["data"];
    let agent = data["agent_id"]
        .as_str()
        .map(|id| id.chars().take(8).collect::<String>())
        .unwrap_or_else(|| "swarm".to_string());
    match kind["type"].as_str() {
        Some("run_started") => println!("▶ {}", data["goal"].as_str().unwrap_or("")),
        Some("agent_spawned") => println!(
            "  + [{agent}] {} · {}",
            data["role"].as_str().unwrap_or("agent"),
            data["model"].as_str().unwrap_or("")
        ),
        Some("agent_state_changed") => println!(
            "  · [{agent}] {}: {}",
            data["state"].as_str().unwrap_or(""),
            truncate(data["detail"].as_str().unwrap_or(""), 140)
        ),
        Some("plan_proposed") => println!(
            "  plan: {} atomic task(s)",
            data["tasks"].as_u64().unwrap_or(0)
        ),
        Some("route_changed") => println!(
            "  ⇄ route changed: {} → {} ({})",
            data["from"].as_str().unwrap_or(""),
            data["to"].as_str().unwrap_or(""),
            truncate(data["reason"].as_str().unwrap_or(""), 120)
        ),
        Some("critic_reviewed") => println!(
            "  critic: {}: {}",
            if data["approved"].as_bool().unwrap_or(false) {
                "approved"
            } else {
                "veto"
            },
            truncate(data["notes"].as_str().unwrap_or(""), 200)
        ),
        Some("file_touched") => {
            println!("  ⚑ {}", data["path"].as_str().unwrap_or(""));
        }
        Some("conflict_detected") => {
            println!("  !! conflict on {}", data["path"].as_str().unwrap_or(""))
        }
        Some("tool_started") => println!(
            "  ⚙ [{agent}] {} {}",
            data["tool"].as_str().unwrap_or("tool"),
            truncate(data["summary"].as_str().unwrap_or(""), 120)
        ),
        Some("agent_completed") => println!(
            "  {} [{agent}] {}",
            if data["ok"].as_bool().unwrap_or(false) {
                "✓"
            } else {
                "✗"
            },
            truncate(data["summary"].as_str().unwrap_or(""), 240)
        ),
        Some("run_completed") => println!(
            "{} {}",
            if data["ok"].as_bool().unwrap_or(false) {
                "✔"
            } else {
                "✘"
            },
            data["summary"].as_str().unwrap_or("swarm completed")
        ),
        Some("run_failed") => println!("✘ {}", data["error"].as_str().unwrap_or("swarm failed")),
        _ => {}
    }
}

/// Render the `fcode sessions` list for one daemon response. An empty plain
/// text list says `no sessions` instead of printing nothing; `--json` keeps
/// its existing output untouched.
fn session_list_lines(sessions: &Value, json: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for session in sessions["sessions"].as_array().into_iter().flatten() {
        let id = session["id"].as_str().unwrap_or("");
        lines.push(format!(
            "{}  {:<10} {}  {}",
            &id[..8.min(id.len())],
            session["status"].as_str().unwrap_or(""),
            session["model"].as_str().unwrap_or(""),
            session["title"].as_str().unwrap_or("")
        ));
    }
    if lines.is_empty() && !json {
        lines.push("no sessions".to_string());
    }
    lines
}

fn session_show_lines(snapshot: &Value) -> Vec<String> {
    let summary = &snapshot["summary"];
    let status = summary["verification_status"]
        .as_str()
        .unwrap_or("not_checked");
    let checks = summary["verification_checks"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut lines = vec![
        format!("session {}", summary["id"].as_str().unwrap_or("")),
        format!("title: {}", summary["title"].as_str().unwrap_or("")),
        format!("status: {}", summary["status"].as_str().unwrap_or("")),
        format!("model: {}", summary["model"].as_str().unwrap_or("")),
        format!("workspace: {}", summary["cwd"].as_str().unwrap_or("")),
    ];
    lines.extend(verification_lines(status, checks));
    lines
}

pub(super) async fn cmd_sessions(args: Vec<String>) -> Result<(), String> {
    let json = args.iter().any(|arg| arg == "--json");
    let positional = args
        .iter()
        .filter(|arg| !arg.starts_with("--"))
        .cloned()
        .collect::<Vec<_>>();
    let api = ensure_daemon().await?;
    if positional.first().map(String::as_str) == Some("show") {
        let Some(id) = positional.get(1) else {
            return Err("sessions show requires a session id".to_string());
        };
        if positional.len() > 2 {
            return Err("sessions show accepts one session id".to_string());
        }
        let snapshot = api.get(&format!("/api/v1/sessions/{id}")).await?;
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&snapshot).unwrap_or_default()
            );
        } else {
            for line in session_show_lines(&snapshot) {
                println!("{line}");
            }
        }
        return Ok(());
    }
    if !positional.is_empty() {
        return Err(format!("unknown sessions command `{}`", positional[0]));
    }
    let sessions = api.get("/api/v1/sessions").await?;
    for line in session_list_lines(&sessions, json) {
        println!("{line}");
    }
    Ok(())
}

/// Parse the arguments of `memory prune`: an optional `--layer <NAME>`
/// (default `working`) and the mandatory `--yes` confirmation. A `--layer`
/// without a value (at the end of the arguments, or with another option
/// behind it), a repeated `--layer`, and any argument the parser does not
/// know (a positional name, the `--layer=<NAME>` form, an unknown option)
/// are rejected by name before anything is deleted: silently deleting a
/// layer the user did not name is destructive.
fn parse_memory_prune(args: &[String]) -> Result<(String, bool), String> {
    let mut layer: Option<String> = None;
    let mut confirmed = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--layer" {
            if layer.is_some() {
                return Err("memory prune takes --layer at most once".to_string());
            }
            let value = iter.next().ok_or("--layer requires a value")?;
            if value.starts_with("--") {
                return Err("--layer requires a value".to_string());
            }
            layer = Some(value.clone());
        } else if arg == "--yes" {
            confirmed = true;
        } else {
            return Err(format!("memory prune does not understand `{arg}`"));
        }
    }
    Ok((layer.unwrap_or_else(|| "working".to_string()), confirmed))
}

pub(super) async fn cmd_memory(mut args: Vec<String>) -> Result<(), String> {
    let Some(command) = args.first().cloned() else {
        return Err("memory requires remember|search|list|inspect|prune".to_string());
    };
    args.remove(0);
    let api = ensure_daemon().await?;
    match command.as_str() {
        "remember" => {
            let mut layer = "semantic".to_string();
            let mut content = Vec::new();
            let mut iter = args.into_iter();
            while let Some(arg) = iter.next() {
                if arg == "--layer" {
                    layer = iter.next().ok_or("--layer requires a value")?;
                } else {
                    content.push(arg);
                }
            }
            if content.is_empty() {
                return Err("memory remember requires content".to_string());
            }
            let item = api
                .post(
                    "/api/v1/memory",
                    json!({"layer": layer, "content": content.join(" ")}),
                )
                .await?;
            println!("remembered {}", item["item"]["id"].as_str().unwrap_or(""));
        }
        "search" => {
            let query = args.join(" ");
            if query.is_empty() {
                return Err("memory search requires a query".to_string());
            }
            let hits = api
                .get(&format!("/api/v1/memory/search?q={}", urlencode(&query)))
                .await?;
            for hit in hits["hits"].as_array().into_iter().flatten() {
                println!(
                    "{}  {}",
                    hit["event"]["session_id"].as_str().unwrap_or(""),
                    truncate(
                        hit["event"]["kind"]["data"]["text"]
                            .as_str()
                            .or_else(|| hit["event"]["kind"]["data"]["error"]["message"].as_str())
                            .unwrap_or(""),
                        200
                    )
                );
            }
        }
        "list" => {
            let layer = args
                .first()
                .cloned()
                .unwrap_or_else(|| "semantic".to_string());
            let items = api
                .get(&format!(
                    "/api/v1/memory?layer={}&limit=200",
                    urlencode(&layer)
                ))
                .await?;
            for item in items["items"].as_array().into_iter().flatten() {
                println!(
                    "{}  {}  {}",
                    &item["id"].as_str().unwrap_or("")
                        [..8.min(item["id"].as_str().unwrap_or("").len())],
                    item["layer"].as_str().unwrap_or(""),
                    truncate(item["content"].as_str().unwrap_or(""), 200)
                );
            }
        }
        "inspect" => {
            let id = args.first().ok_or("memory inspect requires an id")?;
            for layer in ["working", "episodic", "semantic", "procedural"] {
                let items = api
                    .get(&format!("/api/v1/memory?layer={layer}&limit=500"))
                    .await?;
                for item in items["items"].as_array().into_iter().flatten() {
                    if item["id"].as_str() == Some(id.as_str()) {
                        println!("{}", serde_json::to_string_pretty(item).unwrap_or_default());
                        return Ok(());
                    }
                }
            }
            return Err(format!("memory item `{id}` not found"));
        }
        "prune" => {
            let (layer, confirmed) = parse_memory_prune(&args)?;
            if !confirmed {
                return Err(format!("refusing to delete `{layer}` memory without --yes"));
            }
            // The daemon lists at most 500 items per request, so one pass
            // can miss the rest of the layer; keep deleting rounds until a
            // round removes nothing and the layer is truly empty.
            let mut removed = 0;
            loop {
                let items = api
                    .get(&format!(
                        "/api/v1/memory?layer={}&limit=500",
                        urlencode(&layer)
                    ))
                    .await?;
                let mut in_round = 0;
                for item in items["items"].as_array().into_iter().flatten() {
                    if let Some(id) = item["id"].as_str() {
                        api.delete(&format!("/api/v1/memory/{}", path_segment(id)?))
                            .await?;
                        in_round += 1;
                    }
                }
                if in_round == 0 {
                    break;
                }
                removed += in_round;
            }
            println!("pruned {removed} item(s) from {layer}");
        }
        other => return Err(format!("unknown memory command `{other}`")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_list_prints_no_sessions_when_empty_in_plain_text() {
        let empty = json!({ "sessions": [] });
        assert_eq!(session_list_lines(&empty, false), vec!["no sessions"]);
        assert!(
            session_list_lines(&empty, true).is_empty(),
            "--json output must stay untouched"
        );
    }

    #[test]
    fn verification_lines_render_not_checked_never_passed() {
        let lines = verification_lines("not_checked", &[]);
        assert_eq!(lines, vec!["verification · not checked"]);
        assert!(!lines[0].contains("passed"));
    }

    #[test]
    fn verification_lines_render_bounded_check_outcomes() {
        let checks = vec![json!({
            "name": "tests",
            "program": "cargo",
            "args": ["test"],
            "passed": false,
            "duration_ms": 42,
            "output": "first line\nsecond line\nthird line\nfourth line"
        })];
        let lines = verification_lines("failed", &checks);
        assert_eq!(lines[0], "verification · failed");
        assert_eq!(lines[1], "  ✗ tests · cargo test (42 ms)");
        assert!(lines.iter().any(|line| line.contains("first line")));
        assert!(!lines.iter().any(|line| line.contains("fourth line")));
    }

    #[test]
    fn session_show_lines_include_verification_status_and_checks() {
        let snapshot = json!({
            "summary": {
                "id": "1234567890abcdef",
                "title": "Fix the bug",
                "status": "idle",
                "model": "openai/gpt-5",
                "cwd": "/workspace",
                "verification_status": "passed",
                "verification_checks": [{
                    "name": "tests",
                    "program": "cargo",
                    "args": ["test"],
                    "passed": true,
                    "duration_ms": 9,
                    "output": "ok"
                }]
            }
        });
        let lines = session_show_lines(&snapshot);
        assert!(lines.contains(&"verification · passed".to_string()));
        assert!(lines.contains(&"  ✓ tests · cargo test (9 ms)".to_string()));
    }

    #[test]
    fn sessions_list_renders_rows_when_sessions_exist() {
        let sessions = json!({
            "sessions": [{
                "id": "1234567890abcdef",
                "status": "active",
                "model": "openai/gpt-5",
                "title": "Fix the bug"
            }]
        });
        let lines = session_list_lines(&sessions, false);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0], "12345678  active     openai/gpt-5  Fix the bug");
    }

    #[test]
    fn parse_run_accepts_stream_json_and_max_steps() {
        let options = parse_run(vec![
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--max-steps".to_string(),
            "32".to_string(),
            "fix the failing test".to_string(),
        ])
        .expect("parse");
        assert_eq!(options.output, RunOutput::StreamJson);
        assert_eq!(options.max_steps, Some(32));
        assert_eq!(options.runtime_mode, "auto-accept-edits");
        assert_eq!(options.prompt, "fix the failing test");
    }

    #[test]
    fn parse_run_accepts_optional_worktree_name_and_auto_name() {
        let auto = parse_run(vec![
            "--worktree".to_string(),
            "fix the failing test".to_string(),
            "--json".to_string(),
        ])
        .expect("auto worktree");
        assert_eq!(auto.worktree, Some(None));
        assert_eq!(auto.prompt, "fix the failing test");
        assert_eq!(auto.output, RunOutput::Json);

        let named = parse_run(vec![
            "--worktree".to_string(),
            "review-lane".to_string(),
            "fix the failing test".to_string(),
        ])
        .expect("named worktree");
        assert_eq!(named.worktree, Some(Some("review-lane".to_string())));
        assert_eq!(named.prompt, "fix the failing test");

        let inline = parse_run(vec![
            "--worktree=review-lane".to_string(),
            "ship it".to_string(),
        ])
        .expect("inline worktree");
        assert_eq!(inline.worktree, Some(Some("review-lane".to_string())));

        let empty = parse_run(vec!["--worktree=".to_string(), "ship it".to_string()])
            .expect("empty inline worktree");
        assert_eq!(empty.worktree, Some(None));

        let invalid = parse_run(vec!["--worktree=../bad".to_string(), "ship it".to_string()])
            .err()
            .expect("invalid worktree name");
        assert!(invalid.contains("worktree names"), "{invalid}");
    }

    #[test]
    fn parse_run_rejects_headless_approval_required() {
        let error = parse_run(vec![
            "--runtime-mode".to_string(),
            "approval-required".to_string(),
            "do work".to_string(),
        ])
        .err()
        .expect("error");
        assert!(error.contains("interactive approval surface"), "{error}");
    }

    #[test]
    fn parse_run_accepts_explicit_runtime_mode() {
        let options = parse_run(vec![
            "--runtime-mode".to_string(),
            "full-access".to_string(),
            "ship it".to_string(),
        ])
        .expect("parse");
        assert_eq!(options.runtime_mode, "full-access");
    }

    #[test]
    fn parse_run_rejects_unknown_output_format() {
        let error = parse_run(vec![
            "--output-format".to_string(),
            "yaml".to_string(),
            "fix".to_string(),
        ])
        .err()
        .expect("error");
        assert!(error.contains("unknown output format"), "{error}");
    }

    #[test]
    fn stop_reasons_map_to_stable_exit_codes() {
        assert_eq!(exit_code_for_stop("completed"), 0);
        assert_eq!(exit_code_for_stop("cancelled"), 130);
        assert_eq!(exit_code_for_stop("paused"), 3);
        assert_eq!(exit_code_for_stop("failed"), 4);
    }

    #[test]
    fn memory_prune_parses_layer_and_confirmation() {
        assert_eq!(
            parse_memory_prune(&["--yes".to_string()])
                .expect("bare --yes prunes the default layer"),
            ("working".to_string(), true)
        );
        assert_eq!(
            parse_memory_prune(&[
                "--layer".to_string(),
                "semantic".to_string(),
                "--yes".to_string()
            ])
            .expect("explicit layer"),
            ("semantic".to_string(), true)
        );
        assert_eq!(
            parse_memory_prune(&["--layer".to_string(), "episodic".to_string()])
                .expect("the missing --yes refusal is the caller's check"),
            ("episodic".to_string(), false)
        );
    }

    #[test]
    fn memory_prune_refuses_a_layer_without_a_value() {
        let missing = parse_memory_prune(&["--layer".to_string()])
            .expect_err("--layer at the end of the arguments has no value");
        assert!(missing.contains("--layer requires a value"), "{missing}");
        let option_value = parse_memory_prune(&["--layer".to_string(), "--yes".to_string()])
            .expect_err("another option behind --layer is not a layer value");
        assert!(
            option_value.contains("--layer requires a value"),
            "{option_value}"
        );
    }

    #[test]
    fn memory_prune_refuses_arguments_it_does_not_know() {
        // (arguments, token the refusal must name)
        let cases: &[(&[&str], &str)] = &[
            // A positional layer name used to be ignored, so `--yes`
            // deleted the default `working` layer the user did not name.
            (&["semantic", "--yes"], "semantic"),
            // The `--layer=<NAME>` form is not this parser's syntax.
            (&["--layer=semantic", "--yes"], "--layer=semantic"),
            // A misspelled option used to fall through and prune anyway.
            (
                &["--layer", "semantic", "--lyer", "episodic", "--yes"],
                "--lyer",
            ),
        ];
        for (args, named) in cases {
            let args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
            let error = parse_memory_prune(&args)
                .expect_err("an unknown argument must be refused, deleting nothing");
            assert!(error.contains(named), "`{error}` must name `{named}`");
            assert!(error.contains("memory prune"), "{error}");
        }
    }

    #[test]
    fn memory_prune_refuses_a_repeated_layer() {
        let error = parse_memory_prune(&[
            "--layer".to_string(),
            "semantic".to_string(),
            "--layer".to_string(),
            "episodic".to_string(),
            "--yes".to_string(),
        ])
        .expect_err("a second --layer is ambiguous and must be refused");
        assert!(error.contains("--layer"), "{error}");
    }

    #[test]
    fn provider_errors_map_to_backend_exit_code() {
        let failure =
            run_error("daemon HTTP 502: model backend failed: provider unavailable".into());
        assert_eq!(failure.code, 4);
        assert!(failure.message.contains("model backend failed"));
        assert_eq!(run_error("cwd does not exist".into()).code, 1);
    }

    #[test]
    fn spend_cap_failures_localize_with_amounts_and_pass_through() {
        let message = "session spend cap reached ($1.2000 >= $1.0000); raise max_session_cost_usd or start a new session";
        let en = spend_cap_message("en", message).expect("en session cap");
        assert!(en.contains("$1.2000"), "{en}");
        assert!(en.contains("$1.0000"), "{en}");
        let tr = spend_cap_message("tr", message).expect("tr session cap");
        assert_ne!(en, tr, "cap status must be localized, not copied");
        assert!(tr.contains("$1.2000"), "{tr}");

        let turn = "turn spend cap reached ($0.6000 >= $0.5000); raise max_turn_cost_usd or start a new turn";
        let en_turn = spend_cap_message("en", turn).expect("en turn cap");
        assert!(en_turn.contains("Turn spend cap reached"), "{en_turn}");
        assert!(en_turn.contains("$0.6000"), "{en_turn}");

        assert!(
            spend_cap_message("en", "provider unavailable").is_none(),
            "unrelated errors keep their original message"
        );
    }

    #[tokio::test]
    async fn stream_json_drains_every_event_page_in_order() {
        use axum::extract::Query;
        use axum::routing::get;
        use std::collections::HashMap;

        let app = axum::Router::new().route(
            "/api/v1/sessions/{session}/events",
            get(|Query(params): Query<HashMap<String, String>>| async move {
                let after = params
                    .get("after_seq")
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(0);
                let event = |seq: u64| {
                    json!({ "seq": seq, "kind": { "type": "assistant_message", "data": {} } })
                };
                let events: Vec<Value> = match after {
                    0 => (1..=200).map(event).collect(),
                    200 => (201..=203).map(event).collect(),
                    _ => Vec::new(),
                };
                axum::Json(json!({ "events": events }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        // Build a client pointed at the local mock daemon.
        let api = Api {
            base: format!("http://{address}"),
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("client"),
        };
        let mut after = 0;
        let mut buffer = Vec::new();
        print_events_to(
            &api,
            "session",
            &mut after,
            RunOutput::StreamJson,
            &mut buffer,
            "en",
        )
        .await
        .expect("drain");
        let lines = String::from_utf8(buffer).expect("utf8");
        let seqs: Vec<u64> = lines
            .lines()
            .map(|line| {
                serde_json::from_str::<Value>(line).expect("json line")["seq"]
                    .as_u64()
                    .expect("seq")
            })
            .collect();
        assert_eq!(seqs, (1..=203).collect::<Vec<_>>());
        assert_eq!(after, 203);
        server.abort();
    }

    #[tokio::test]
    async fn text_output_surfaces_notice_events() {
        use axum::extract::Query;
        use axum::routing::get;
        use std::collections::HashMap;

        let app = axum::Router::new().route(
            "/api/v1/sessions/{session}/events",
            get(|Query(params): Query<HashMap<String, String>>| async move {
                let after = params
                    .get("after_seq")
                    .and_then(|value| value.parse::<u64>().ok())
                    .unwrap_or(0);
                let events: Vec<Value> = if after == 0 {
                    vec![json!({
                        "seq": 1,
                        "kind": {
                            "type": "notice",
                            "data": {
                                "text": "workspace instruction file `AGENTS.md` was truncated"
                            }
                        }
                    })]
                } else {
                    Vec::new()
                };
                axum::Json(json!({ "events": events }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let api = Api {
            base: format!("http://{address}"),
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("client"),
        };
        let mut after = 0;
        let mut buffer = Vec::new();
        print_events_to(
            &api,
            "session",
            &mut after,
            RunOutput::Text,
            &mut buffer,
            "en",
        )
        .await
        .expect("render events");
        let output = String::from_utf8(buffer).expect("utf8");
        assert!(output.contains("AGENTS.md"), "{output}");
        assert!(output.contains("truncated"), "{output}");
        assert_eq!(after, 1);
        server.abort();
    }

    #[test]
    fn parse_run_counts_existing_prompt_before_worktree_name() {
        let options = parse_run(vec![
            "fix the tests".to_string(),
            "--worktree".to_string(),
            "review-lane".to_string(),
        ])
        .expect("parse");
        assert_eq!(options.worktree, Some(Some("review-lane".to_string())));
        assert_eq!(options.prompt, "fix the tests");
    }

    #[test]
    fn parse_run_never_consumes_another_option_as_worktree_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let options = parse_run(vec![
            "--worktree".to_string(),
            "--cwd".to_string(),
            dir.path().display().to_string(),
            "fix tests".to_string(),
        ])
        .expect("parse");
        assert_eq!(options.worktree, Some(None));
        assert_eq!(
            options.cwd,
            dunce::canonicalize(dir.path()).expect("canonical")
        );
        assert_eq!(options.prompt, "fix tests");

        let error = parse_run(vec![
            "--worktree".to_string(),
            "--runtime-mode".to_string(),
            "approval-required".to_string(),
            "fix tests".to_string(),
        ])
        .err()
        .expect("headless rejection must still fire");
        assert!(error.contains("interactive approval surface"), "{error}");
    }

    #[test]
    fn review_hint_includes_quoted_selected_workspace() {
        let cwd = if cfg!(windows) {
            Path::new(r"C:\work\my repo")
        } else {
            Path::new("/work/my repo")
        };
        let hint = review_hint("lane", cwd);
        assert!(hint.contains("fcode worktree diff lane --cwd "), "{hint}");
        assert!(
            hint.contains(&shell_quote(&cwd.display().to_string())),
            "{hint}"
        );
    }
}
