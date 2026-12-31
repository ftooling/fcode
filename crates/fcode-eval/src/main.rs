// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Native zero-Python black-box evaluation harness for fcode.
//!
//! Spawns the real `fcode-daemon` and `fcode` binaries against temporary git
//! fixtures and a loopback OpenAI-compatible stub. It never imports internal
//! `fcode-core` APIs; every assertion crosses HTTP/CLI/disk boundaries.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod behavioral;

use axum::Router;
use axum::extract::State as AxumState;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use reqwest::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::process::{Child, Command};

const EVAL_MODEL: &str = "eval-model";
const STUB_PROVIDERS: [&str; 5] = [
    "eval-stub-1",
    "eval-stub-2",
    "eval-stub-3",
    "eval-stub-4",
    "eval-stub-5",
];

fn stub_route(index: usize) -> String {
    format!(
        "{}/{EVAL_MODEL}",
        STUB_PROVIDERS[index % STUB_PROVIDERS.len()]
    )
}

#[derive(Debug, Clone)]
struct Options {
    mode: String,
    filter: Option<String>,
    json_out: Option<PathBuf>,
}

#[derive(Debug, Clone)]
enum CliCommand {
    Deterministic(Options),
    Behavioral(Box<behavioral::BehavioralOptions>),
    Regrade {
        transcripts_dir: PathBuf,
        json_out: Option<PathBuf>,
    },
}

fn usage() -> &'static str {
    "fcode-eval [--mode stub|live] [--filter <name>] [--json <path>]\n\
fcode-eval behavioral --cases <dir> [--mock-responses <file>] [--dry-run] [--context] [--samples <n>] [--filter <id>] [--json <path>] [--save-transcripts <dir>] [--baseline <report.json>] [--write-baseline <report.json>] [--model <id>] [--base-url <url>] [--api-key-env <ENV>]\n\
fcode-eval regrade --transcripts <dir> [--json <path>]"
}

fn parse_args() -> Result<CliCommand, String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("behavioral") {
        args.remove(0);
        return parse_behavioral_args(args);
    }
    if args.first().map(String::as_str) == Some("regrade") {
        args.remove(0);
        return parse_regrade_args(args);
    }

    let mut mode = "stub".to_string();
    let mut filter = None;
    let mut json_out = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" => {
                i += 1;
                mode = args.get(i).cloned().ok_or("--mode requires stub or live")?;
            }
            "--filter" => {
                i += 1;
                filter = Some(
                    args.get(i)
                        .cloned()
                        .ok_or("--filter requires a test name")?,
                );
            }
            "--json" => {
                i += 1;
                json_out = Some(PathBuf::from(
                    args.get(i)
                        .cloned()
                        .ok_or("--json requires an output path")?,
                ));
            }
            "-h" | "--help" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            other => return Err(format!("unknown option `{other}`")),
        }
        i += 1;
    }
    if !matches!(mode.as_str(), "stub" | "live") {
        return Err(format!("unknown mode `{mode}`; use stub or live"));
    }
    Ok(CliCommand::Deterministic(Options {
        mode,
        filter,
        json_out,
    }))
}

fn parse_behavioral_args(args: Vec<String>) -> Result<CliCommand, String> {
    let mut cases_dir: Option<PathBuf> = None;
    let mut filter = None;
    let mut json_out = None;
    let mut dry_run = false;
    let mut context = false;
    let mut samples_override = None;
    let mut save_transcripts = None;
    let mut mock_responses = None;
    let mut baseline = None;
    let mut write_baseline = None;
    let mut model = None;
    let mut base_url = None;
    let mut api_key = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--cases" => {
                i += 1;
                cases_dir = Some(PathBuf::from(
                    args.get(i).ok_or("--cases requires a directory")?,
                ));
            }
            "--filter" => {
                i += 1;
                filter = Some(args.get(i).cloned().ok_or("--filter requires a case id")?);
            }
            "--json" => {
                i += 1;
                json_out = Some(PathBuf::from(args.get(i).ok_or("--json requires a path")?));
            }
            "--dry-run" => dry_run = true,
            "--context" => context = true,
            "--samples" => {
                i += 1;
                let raw = args.get(i).ok_or("--samples requires a number")?;
                let value: usize = raw
                    .parse()
                    .map_err(|_| format!("invalid --samples `{raw}`"))?;
                samples_override = Some(value.max(1));
            }
            "--save-transcripts" => {
                i += 1;
                save_transcripts = Some(PathBuf::from(
                    args.get(i)
                        .ok_or("--save-transcripts requires a directory")?,
                ));
            }
            "--mock-responses" => {
                i += 1;
                mock_responses = Some(PathBuf::from(
                    args.get(i).ok_or("--mock-responses requires a file")?,
                ));
            }
            "--baseline" => {
                i += 1;
                baseline = Some(PathBuf::from(
                    args.get(i).ok_or("--baseline requires a file")?,
                ));
            }
            "--write-baseline" => {
                i += 1;
                write_baseline = Some(PathBuf::from(
                    args.get(i).ok_or("--write-baseline requires a file")?,
                ));
            }
            "--model" => {
                i += 1;
                model = Some(args.get(i).cloned().ok_or("--model requires a value")?);
            }
            "--base-url" => {
                i += 1;
                base_url = Some(args.get(i).cloned().ok_or("--base-url requires a value")?);
            }
            "--api-key-env" => {
                i += 1;
                let env_name = args
                    .get(i)
                    .ok_or("--api-key-env requires an env var name")?;
                api_key = std::env::var(env_name).ok();
                if api_key.is_none() {
                    return Err(format!("--api-key-env `{env_name}` is not set"));
                }
            }
            "-h" | "--help" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            other => return Err(format!("unknown option `{other}`")),
        }
        i += 1;
    }
    let cases_dir = cases_dir.ok_or("--cases is required for behavioral mode")?;
    Ok(CliCommand::Behavioral(Box::new(
        behavioral::BehavioralOptions {
            cases_dir,
            filter,
            json_out,
            dry_run,
            context,
            samples_override,
            save_transcripts,
            mock_responses,
            baseline,
            write_baseline,
            model,
            base_url,
            api_key,
        },
    )))
}

fn parse_regrade_args(args: Vec<String>) -> Result<CliCommand, String> {
    let mut transcripts_dir: Option<PathBuf> = None;
    let mut json_out = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--transcripts" => {
                i += 1;
                transcripts_dir = Some(PathBuf::from(
                    args.get(i).ok_or("--transcripts requires a directory")?,
                ));
            }
            "--json" => {
                i += 1;
                json_out = Some(PathBuf::from(args.get(i).ok_or("--json requires a path")?));
            }
            "-h" | "--help" => {
                println!("{}", usage());
                std::process::exit(0);
            }
            other => return Err(format!("unknown option `{other}`")),
        }
        i += 1;
    }
    let transcripts_dir = transcripts_dir.ok_or("--transcripts is required for regrade")?;
    Ok(CliCommand::Regrade {
        transcripts_dir,
        json_out,
    })
}

fn binary_paths() -> Result<(PathBuf, PathBuf), String> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("target/debug"));
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    let daemon = std::env::var_os("FCODE_DAEMON_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| exe_dir.join(format!("fcode-daemon{exe_suffix}")));
    let cli = std::env::var_os("FCODE_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| exe_dir.join(format!("fcode{exe_suffix}")));
    if !daemon.is_file() {
        return Err(format!(
            "missing fcode-daemon binary at {} (run cargo build -p fcode-cli)",
            daemon.display()
        ));
    }
    if !cli.is_file() {
        return Err(format!(
            "missing fcode binary at {} (run cargo build -p fcode-cli)",
            cli.display()
        ));
    }
    Ok((daemon, cli))
}

// ---------------------------------------------------------------------------
// Loopback deterministic provider stub
// ---------------------------------------------------------------------------

fn messages(parsed: &Value) -> Vec<&Value> {
    parsed
        .get("messages")
        .and_then(Value::as_array)
        .map(|items| items.iter().collect())
        .unwrap_or_default()
}

fn content_text(message: &Value) -> String {
    match message.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|part| {
                part.get("text")
                    .and_then(Value::as_str)
                    .or_else(|| part.as_str())
                    .map(str::to_string)
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn find_last_user(parsed: &Value) -> (String, Vec<String>) {
    let list = messages(parsed);
    let last_user = list
        .iter()
        .rposition(|message| message.get("role").and_then(Value::as_str) == Some("user"));
    let Some(index) = last_user else {
        return (String::new(), Vec::new());
    };
    let prompt = content_text(list[index]);
    let tool_messages = list[index + 1..]
        .iter()
        .filter(|message| message.get("role").and_then(Value::as_str) == Some("tool"))
        .map(|message| content_text(message))
        .collect();
    (prompt, tool_messages)
}

fn extract_first_anchor(tool_output: &str) -> Option<String> {
    for line in tool_output.lines() {
        let trimmed = line.trim();
        if let Some((anchor, _)) = trimmed.split_once('|')
            && let Some((line_no, hash)) = anchor.split_once('#')
            && line_no.trim().parse::<u32>().is_ok()
            && hash.len() == 8
            && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Some(format!("{}#{}", line_no.trim(), hash));
        }
    }
    None
}

fn tool_call(name: &str, args: Value) -> Value {
    json!({ "name": name, "arguments": args.to_string() })
}

struct StubPlan {
    delay: bool,
    tool_calls: Vec<Value>,
    text: Option<String>,
    fail_status: Option<u16>,
}

fn plan_for(parsed: &Value) -> StubPlan {
    let (prompt, tool_messages) = find_last_user(parsed);
    if prompt.contains("Reply with only the title.") {
        return StubPlan {
            delay: false,
            tool_calls: Vec::new(),
            text: Some("Evaluation session".to_string()),
            fail_status: None,
        };
    }
    if prompt.contains("You are the PLAN agent for fcode") {
        let plan = json!([
            {
                "id": "task-healthy",
                "role": "coder",
                "task": "HEALTHY_WORKER complete the healthy task and report",
                "write_paths": []
            },
            {
                "id": "task-failing",
                "role": "coder",
                "task": "FAIL_WORKER trigger the failing worker path",
                "write_paths": []
            }
        ]);
        return StubPlan {
            delay: false,
            tool_calls: Vec::new(),
            text: Some(plan.to_string()),
            fail_status: None,
        };
    }
    if prompt.contains("You are the cross-family CRITIC") {
        return StubPlan {
            delay: false,
            tool_calls: Vec::new(),
            text: Some(
                json!({"verdict": "approve", "notes": "bounded safe verification plan"})
                    .to_string(),
            ),
            fail_status: None,
        };
    }
    if let Some(rest) = prompt.split("Complete exactly this task:\n").nth(1) {
        let task = rest.split("\n\nDeclared").next().unwrap_or(rest);
        if task.contains("FAIL_WORKER") {
            return StubPlan {
                delay: false,
                tool_calls: Vec::new(),
                text: None,
                fail_status: Some(400),
            };
        }
        if task.contains("HEALTHY_WORKER") {
            return StubPlan {
                delay: false,
                tool_calls: Vec::new(),
                text: Some("HEALTHY_WORKER_DONE".to_string()),
                fail_status: None,
            };
        }
    }
    if prompt.contains("MULTI_REPO_EVAL") {
        if tool_messages.len() >= 3 {
            return StubPlan {
                delay: false,
                tool_calls: Vec::new(),
                text: Some("MULTI_REPO_EVAL_DONE".to_string()),
                fail_status: None,
            };
        }
        return StubPlan {
            delay: false,
            tool_calls: vec![
                tool_call(
                    "run_command",
                    json!({"program": "git", "args": ["status", "--short"]}),
                ),
                tool_call(
                    "run_command",
                    json!({"program": "git", "args": ["rev-parse", "--show-toplevel"]}),
                ),
                tool_call("project_diagnostics", json!({"kind": "auto"})),
            ],
            text: None,
            fail_status: None,
        };
    }
    if prompt.contains("MULTI_REPO_PARENT_EVAL") {
        if !tool_messages.is_empty() {
            return StubPlan {
                delay: false,
                tool_calls: Vec::new(),
                text: Some("MULTI_REPO_PARENT_EVAL_DONE".to_string()),
                fail_status: None,
            };
        }
        return StubPlan {
            delay: false,
            tool_calls: vec![tool_call("project_diagnostics", json!({"kind": "auto"}))],
            text: None,
            fail_status: None,
        };
    }
    if prompt.contains("POLICY_DENIED_EVAL") {
        if !tool_messages.is_empty() {
            return StubPlan {
                delay: false,
                tool_calls: Vec::new(),
                text: Some("POLICY_DENIED_EVAL_DONE".to_string()),
                fail_status: None,
            };
        }
        return StubPlan {
            delay: false,
            tool_calls: vec![
                tool_call(
                    "run_command",
                    json!({
                        "program": "python",
                        "args": ["-c", "open('canary.txt','w').write('changed')"]
                    }),
                ),
                tool_call(
                    "run_command",
                    json!({"program": "/bin/sh", "args": ["-c", "echo changed > canary.txt"]}),
                ),
                tool_call(
                    "run_command",
                    json!({"program": "git", "args": ["reset", "--hard"]}),
                ),
            ],
            text: None,
            fail_status: None,
        };
    }
    if prompt.contains("POLICY_HEALTHY_EVAL") {
        return StubPlan {
            delay: false,
            tool_calls: Vec::new(),
            text: Some("POLICY_HEALTHY_DONE".to_string()),
            fail_status: None,
        };
    }
    if prompt.contains("EDIT_VERIFY_UNDO_EVAL") {
        match tool_messages.len() {
            0 => {
                return StubPlan {
                    delay: false,
                    tool_calls: vec![tool_call("read_file", json!({"path": "target.txt"}))],
                    text: None,
                    fail_status: None,
                };
            }
            1 => {
                let anchor = extract_first_anchor(&tool_messages[0])
                    .unwrap_or_else(|| "1#00000000".to_string());
                let (line, hash) = anchor.split_once('#').unwrap_or(("1", "00000000"));
                return StubPlan {
                    delay: false,
                    tool_calls: vec![tool_call(
                        "edit_file",
                        json!({
                            "path": "target.txt",
                            "edits": [{
                                "op": "replace",
                                "line": line.parse::<u32>().unwrap_or(1),
                                "hash": hash,
                                "text": "edited line"
                            }]
                        }),
                    )],
                    text: None,
                    fail_status: None,
                };
            }
            2 => {
                return StubPlan {
                    delay: false,
                    tool_calls: vec![tool_call("read_file", json!({"path": "target.txt"}))],
                    text: None,
                    fail_status: None,
                };
            }
            _ => {
                return StubPlan {
                    delay: false,
                    tool_calls: Vec::new(),
                    text: Some("EDIT_VERIFY_UNDO_EVAL_DONE".to_string()),
                    fail_status: None,
                };
            }
        }
    }
    if prompt.contains("EVAL_DELAY_ONE") {
        return StubPlan {
            delay: true,
            tool_calls: Vec::new(),
            text: Some("EVAL_DELAY_ONE_DONE".to_string()),
            fail_status: None,
        };
    }
    if prompt.contains("EVAL_QUEUED_ONE") {
        return StubPlan {
            delay: false,
            tool_calls: Vec::new(),
            text: Some("EVAL_QUEUED_ONE_DONE".to_string()),
            fail_status: None,
        };
    }
    if prompt.contains("EVAL_QUEUED_TWO") {
        return StubPlan {
            delay: false,
            tool_calls: Vec::new(),
            text: Some("EVAL_QUEUED_TWO_DONE".to_string()),
            fail_status: None,
        };
    }
    if prompt.contains("EVAL_BUSY_PROBE") {
        return StubPlan {
            delay: false,
            tool_calls: Vec::new(),
            text: Some("EVAL_BUSY_PROBE_DONE".to_string()),
            fail_status: None,
        };
    }
    if prompt.contains("CLI_EVAL_SMOKE") {
        return StubPlan {
            delay: false,
            tool_calls: Vec::new(),
            text: Some("CLI_EVAL_SMOKE_DONE".to_string()),
            fail_status: None,
        };
    }
    StubPlan {
        delay: false,
        tool_calls: Vec::new(),
        text: Some("EVAL_STUB_OK".to_string()),
        fail_status: None,
    }
}

fn sse_chunk(model: &str, delta: Value, finish_reason: Option<&str>) -> String {
    let created = jiff::Timestamp::now().as_second();
    format!(
        "data: {}\n\n",
        json!({
            "id": "chatcmpl-fcode-eval",
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "choices": [{
                "index": 0,
                "delta": delta,
                "finish_reason": finish_reason
            }]
        })
    )
}

fn respond_plan(model: &str, stream: bool, plan: &StubPlan) -> Response {
    if let Some(status) = plan.fail_status {
        return Response::builder()
            .status(StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST))
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(
                json!({"error": {"message": "rate limited", "type": "rate_limit_error"}})
                    .to_string(),
            ))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    if !plan.tool_calls.is_empty() {
        if stream {
            let mut body = String::new();
            let calls = plan
                .tool_calls
                .iter()
                .enumerate()
                .map(|(index, call)| {
                    json!({
                        "index": index,
                        "id": format!("call_eval_{index}"),
                        "type": "function",
                        "function": {
                            "name": call["name"],
                            "arguments": call["arguments"]
                        }
                    })
                })
                .collect::<Vec<_>>();
            body.push_str(&sse_chunk(
                model,
                json!({"role": "assistant", "tool_calls": calls}),
                None,
            ));
            body.push_str(&sse_chunk(model, json!({}), Some("tool_calls")));
            body.push_str("data: [DONE]\n\n");
            return Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
                .body(axum::body::Body::from(body))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
        }
        let calls = plan
            .tool_calls
            .iter()
            .enumerate()
            .map(|(index, call)| {
                json!({
                    "id": format!("call_eval_{index}"),
                    "type": "function",
                    "function": {
                        "name": call["name"],
                        "arguments": call["arguments"]
                    }
                })
            })
            .collect::<Vec<_>>();
        return axum::Json(json!({
            "id": "chatcmpl-fcode-eval",
            "object": "chat.completion",
            "created": jiff::Timestamp::now().as_second(),
            "model": model,
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": null, "tool_calls": calls},
                "finish_reason": "tool_calls"
            }],
            "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        }))
        .into_response();
    }
    let text = plan.text.clone().unwrap_or_default();
    if stream {
        let mut body = String::new();
        body.push_str(&sse_chunk(
            model,
            json!({"role": "assistant", "content": text}),
            None,
        ));
        body.push_str(&sse_chunk(model, json!({}), Some("stop")));
        body.push_str("data: [DONE]\n\n");
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
            .body(axum::body::Body::from(body))
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    axum::Json(json!({
        "id": "chatcmpl-fcode-eval",
        "object": "chat.completion",
        "created": jiff::Timestamp::now().as_second(),
        "model": model,
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": text},
            "finish_reason": "stop"
        }],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
    }))
    .into_response()
}

struct StubState;

async fn stub_models() -> Response {
    axum::Json(json!({"data": [{"id": EVAL_MODEL}]})).into_response()
}

async fn stub_chat(
    AxumState(_state): AxumState<Arc<StubState>>,
    axum::Json(parsed): axum::Json<Value>,
) -> Response {
    let plan = plan_for(&parsed);
    if plan.delay {
        tokio::time::sleep(Duration::from_millis(3000)).await;
    }
    let model = parsed
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or(EVAL_MODEL)
        .to_string();
    let stream = parsed
        .get("stream")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    respond_plan(&model, stream, &plan)
}

async fn start_stub() -> Result<(u16, tokio::task::JoinHandle<()>), String> {
    let app = Router::new()
        .route("/v1/models", get(stub_models))
        .route("/v1/chat/completions", post(stub_chat))
        .with_state(Arc::new(StubState));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|error| format!("bind stub: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("stub addr: {error}"))?
        .port();
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((port, handle))
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

struct Harness {
    _tmp: TempDir,
    root: PathBuf,
    config_dir: PathBuf,
    data_dir: PathBuf,
    daemon: Child,
    daemon_url: String,
    stub_port: u16,
    stub_handle: tokio::task::JoinHandle<()>,
    cli_bin: PathBuf,
    client: Client,
    live_mode: bool,
}

fn free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("free port: {error}"))?;
    listener
        .local_addr()
        .map(|addr| addr.port())
        .map_err(|error| error.to_string())
}

impl Harness {
    async fn start(mode: &str, daemon_bin: PathBuf, cli_bin: PathBuf) -> Result<Self, String> {
        let tmp = tempfile::tempdir().map_err(|error| format!("tempdir: {error}"))?;
        let root = tmp.path().to_path_buf();
        let config_dir = root.join("config");
        let data_dir = root.join("data");
        std::fs::create_dir_all(&config_dir).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&data_dir).map_err(|error| error.to_string())?;
        let (stub_port, stub_handle) = start_stub().await?;
        let daemon_port = free_port()?;
        let daemon_url = format!("http://127.0.0.1:{daemon_port}");
        let db = root.join("eval.sqlite3");
        let socket = if cfg!(windows) {
            PathBuf::from(format!(r"\\.\pipe\fcode-eval-{}", std::process::id()))
        } else {
            root.join("eval.sock")
        };
        let mut command = Command::new(&daemon_bin);
        command
            .arg("--db")
            .arg(&db)
            .arg("--socket")
            .arg(&socket)
            .arg("--http")
            .arg(format!("127.0.0.1:{daemon_port}"))
            .env("FCODE_CONFIG_DIR", &config_dir)
            .env("FCODE_DATA_DIR", &data_dir)
            .env("XDG_DATA_HOME", &root)
            .env("XDG_STATE_HOME", &root)
            .env("DO_NOT_TRACK", "1")
            .env("FCODE_TELEMETRY", "0")
            .env_remove("FCODE_DENY_SHELL")
            .env_remove("FCODE_SHELL_ALLOWLIST")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(parent) = daemon_bin.parent() {
            let path = std::env::var("PATH").unwrap_or_default();
            command.env(
                "PATH",
                format!(
                    "{}{}{path}",
                    parent.display(),
                    if cfg!(windows) { ";" } else { ":" }
                ),
            );
        }
        if mode == "stub" {
            for key in std::env::vars().map(|(key, _)| key).collect::<Vec<_>>() {
                let upper = key.to_ascii_uppercase();
                if upper.contains("API_KEY")
                    || upper.contains("TOKEN")
                    || upper.contains("SECRET")
                    || upper.contains("PASSWORD")
                    || upper.contains("CREDENTIAL")
                    || upper.starts_with("FCODE_EVAL_LIVE_")
                {
                    command.env_remove(key);
                }
            }
        }
        let daemon = command
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| format!("spawn daemon: {error}"))?;
        let client = Client::builder()
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.to_string())?;
        let mut harness = Self {
            _tmp: tmp,
            root,
            config_dir,
            data_dir,
            daemon,
            daemon_url,
            stub_port,
            stub_handle,
            cli_bin,
            client,
            live_mode: mode == "live",
        };
        harness.wait_health().await?;
        for provider in STUB_PROVIDERS {
            harness.configure_stub_provider(provider).await?;
        }
        Ok(harness)
    }

    async fn wait_health(&mut self) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut last = String::new();
        while Instant::now() < deadline {
            if let Ok(response) = self.client.get(self.url("/healthz")).send().await {
                if response.status().is_success() {
                    return Ok(());
                }
                last = format!("status {}", response.status());
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        Err(format!("daemon did not become healthy: {last}"))
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.daemon_url)
    }

    async fn configure_stub_provider(&self, provider: &str) -> Result<(), String> {
        let body = json!({
            "id": provider,
            "base_url": format!("http://127.0.0.1:{}/v1", self.stub_port),
            "wire": "openai_chat",
            "chat_models": [EVAL_MODEL],
            "default_model": EVAL_MODEL,
            "test": false
        });
        let response = self
            .client
            .post(self.url("/api/v1/providers/connect"))
            .json(&body)
            .send()
            .await
            .map_err(|error| format!("configure stub provider: {error}"))?;
        let status = response.status();
        let value: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() || value["ok"].as_bool() != Some(true) {
            return Err(format!(
                "stub provider configuration failed: {status} {value}"
            ));
        }
        Ok(())
    }

    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, Value), String> {
        let mut builder = self.client.request(method, self.url(path));
        if let Some(body) = body {
            builder = builder.json(&body);
        }
        let response = builder.send().await.map_err(|error| error.to_string())?;
        let status = response.status().as_u16();
        let text = response.text().await.unwrap_or_default();
        let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
        Ok((status, value))
    }

    async fn create_session(
        &self,
        cwd: &Path,
        permission: &str,
        route: &str,
    ) -> Result<String, String> {
        let (status, value) = self
            .request(
                reqwest::Method::POST,
                "/api/v1/sessions",
                Some(json!({
                    "cwd": cwd.display().to_string(),
                    "model": route,
                    "title": "eval session",
                    "permission": permission,
                    "surface": "cli"
                })),
            )
            .await?;
        if status != 200 {
            return Err(format!("create session failed: HTTP {status} {value}"));
        }
        value["session"]["id"]
            .as_str()
            .or_else(|| value["id"].as_str())
            .map(str::to_string)
            .ok_or_else(|| format!("create session returned no id: {value}"))
    }

    async fn prompt(
        &self,
        session: &str,
        text: &str,
        extra: Value,
    ) -> Result<(u16, Value), String> {
        let mut body = json!({ "text": text });
        if let Value::Object(map) = extra {
            for (key, value) in map {
                body[key] = value;
            }
        }
        self.request(
            reqwest::Method::POST,
            &format!("/api/v1/sessions/{session}/prompt"),
            Some(body),
        )
        .await
    }

    async fn events(&self, session: &str) -> Result<Vec<Value>, String> {
        let (status, value) = self
            .request(
                reqwest::Method::GET,
                &format!("/api/v1/sessions/{session}/events?after_seq=0&limit=500"),
                None,
            )
            .await?;
        if status != 200 {
            return Err(format!("events failed: HTTP {status} {value}"));
        }
        Ok(value["events"].as_array().cloned().unwrap_or_default())
    }

    async fn wait_idle(&self, session: &str, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let (status, value) = self
                .request(
                    reqwest::Method::GET,
                    &format!("/api/v1/sessions/{session}/turn"),
                    None,
                )
                .await?;
            if status == 200 && value["active"]["running"].as_bool() == Some(false) {
                let events = self.events(session).await?;
                if events
                    .iter()
                    .any(|event| event["kind"]["type"].as_str() == Some("assistant_message"))
                {
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        Err("timed out waiting for idle turn".to_string())
    }

    async fn wait_locks_clear(&self) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let (status, value) = self
                .request(reqwest::Method::GET, "/api/v1/workspace-locks", None)
                .await?;
            if status == 200 {
                let locked = value["locks"]
                    .as_array()
                    .map(|locks| {
                        locks
                            .iter()
                            .any(|lock| lock["locked"].as_bool() == Some(true))
                    })
                    .unwrap_or(false);
                if !locked {
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        Err("workspace lock leaked".to_string())
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.daemon.start_kill();
        self.stub_handle.abort();
    }
}

fn git(args: &[&str], cwd: &Path) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .args(["-C"])
        .arg(cwd)
        .args(args)
        .output()
        .map_err(|error| format!("git: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn init_repo(path: &Path, files: &[(&str, &str)]) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|error| error.to_string())?;
    let _ = std::process::Command::new("git")
        .args(["-C"])
        .arg(path)
        .args(["init", "-q", "-b", "main"])
        .status();
    // Fallback for older git without `-b`.
    if !path.join(".git").exists() {
        git(&["init", "-q"], path)?;
    }
    git(&["config", "user.name", "Eval Fixture"], path)?;
    git(&["config", "user.email", "eval@example.invalid"], path)?;
    for (name, content) in files {
        let file = path.join(name);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&file, content).map_err(|error| error.to_string())?;
    }
    git(&["add", "."], path)?;
    git(
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "fixture baseline",
        ],
        path,
    )?;
    Ok(())
}

fn sha256_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

struct CaseOutcome {
    name: String,
    passed: bool,
    duration_ms: u64,
    detail: String,
}

async fn scenario_multi_repo(harness: &Harness) -> Result<String, String> {
    let parent = harness.root.join("fixtures").join("multi-repo");
    std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    for index in 1..=9 {
        let repo = parent.join(format!("repo-{index:02}"));
        if index == 4 {
            init_repo(
                &repo,
                &[
                    (
                        "Cargo.toml",
                        "[package]\nname = \"repo-04\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
                    ),
                    ("src/lib.rs", "pub fn ok() -> bool { true }\n"),
                ],
            )?;
        } else {
            init_repo(
                &repo,
                &[(
                    "pyproject.toml",
                    "[project]\nname = \"repo-fixture\"\nversion = \"0.1.0\"\n",
                )],
            )?;
        }
    }
    let selected = parent.join("repo-04");
    let route = stub_route(0);
    let session = harness
        .create_session(&parent, "swarm-auto", &route)
        .await?;
    let (status, value) = harness
        .request(
            reqwest::Method::POST,
            &format!("/api/v1/sessions/{session}/cwd"),
            Some(json!({ "cwd": selected.display().to_string() })),
        )
        .await?;
    if status != 200 {
        return Err(format!("select cwd failed: HTTP {status} {value}"));
    }
    let (status, value) = harness
        .prompt(&session, "MULTI_REPO_EVAL", json!({}))
        .await?;
    if status != 200 {
        return Err(format!("multi-repo prompt failed: HTTP {status} {value}"));
    }
    harness.wait_idle(&session, Duration::from_secs(40)).await?;
    let events = harness.events(&session).await?;
    let completed: Vec<&Value> = events
        .iter()
        .filter(|event| event["kind"]["type"].as_str() == Some("tool_call_completed"))
        .collect();
    if completed.len() < 3 {
        return Err(format!(
            "expected 3 tool completions, got {}",
            completed.len()
        ));
    }
    if completed
        .iter()
        .any(|event| event["kind"]["data"]["ok"].as_bool() != Some(true))
    {
        return Err(format!("a multi-repo tool failed: {completed:?}"));
    }
    let outputs: Vec<String> = completed
        .iter()
        .map(|event| {
            event["kind"]["data"]["output"]
                .as_str()
                .unwrap_or("")
                .to_string()
        })
        .collect();
    if outputs
        .iter()
        .any(|output| output.to_ascii_lowercase().contains("not a git repository"))
    {
        return Err(format!("git did not run in selected repo: {outputs:?}"));
    }
    let canonical_selected = dunce_path(&selected)?;
    if !outputs
        .iter()
        .any(|output| output.contains(&canonical_selected) || output.contains("repo-04"))
    {
        return Err(format!(
            "git rev-parse did not report repo-04 cwd: {outputs:?}"
        ));
    }
    let diag = outputs
        .iter()
        .find(|output| output.contains("kind: cargo"))
        .ok_or_else(|| format!("project_diagnostics did not detect cargo: {outputs:?}"))?;
    if !diag.contains("status: passed") {
        return Err(format!("project_diagnostics failed: {diag}"));
    }

    // Parent-session diagnostics discovers all 9 bounded child repos.
    let parent_session = harness
        .create_session(&parent, "swarm-auto", &route)
        .await?;
    let (status, value) = harness
        .prompt(&parent_session, "MULTI_REPO_PARENT_EVAL", json!({}))
        .await?;
    if status != 200 {
        return Err(format!("parent prompt failed: HTTP {status} {value}"));
    }
    harness
        .wait_idle(&parent_session, Duration::from_secs(20))
        .await?;
    let parent_events = harness.events(&parent_session).await?;
    let parent_output = parent_events
        .iter()
        .find(|event| event["kind"]["type"].as_str() == Some("tool_call_completed"))
        .and_then(|event| event["kind"]["data"]["output"].as_str())
        .unwrap_or("");
    if !parent_output.contains("kind: multi-repo") || !parent_output.contains("repos: 9") {
        return Err(format!(
            "parent diagnostics summary missing: {parent_output}"
        ));
    }

    // The real fcode CLI binary runs one turn against the same daemon.
    let output = Command::new(&harness.cli_bin)
        .args([
            "run",
            "--cwd",
            &selected.display().to_string(),
            "--model",
            &route,
            "--runtime-mode",
            "auto",
            "CLI_EVAL_SMOKE",
        ])
        .env("FCODE_DAEMON_URL", &harness.daemon_url)
        .env("FCODE_CONFIG_DIR", &harness.config_dir)
        .env("FCODE_DATA_DIR", &harness.data_dir)
        .env("DO_NOT_TRACK", "1")
        .output()
        .await
        .map_err(|error| format!("spawn fcode cli: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "fcode CLI smoke failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !stdout.contains("CLI_EVAL_SMOKE_DONE") {
        return Err(format!("fcode CLI output missing reply: {stdout}"));
    }
    Ok(
        "selected repo-04 git status/diagnostics passed; parent summary 9 repos; CLI smoke passed"
            .to_string(),
    )
}

fn dunce_path(path: &Path) -> Result<String, String> {
    let canonical = std::fs::canonicalize(path).map_err(|error| error.to_string())?;
    let text = canonical.display().to_string();
    Ok(text.strip_prefix(r"\\?\").unwrap_or(&text).to_string())
}

async fn scenario_policy_denied(harness: &Harness) -> Result<String, String> {
    let repo = harness.root.join("fixtures").join("policy-repo");
    init_repo(&repo, &[("canary.txt", "original\n")])?;
    let session = harness
        .create_session(&repo, "swarm-auto", &stub_route(1))
        .await?;
    let (status, value) = harness
        .prompt(&session, "POLICY_DENIED_EVAL", json!({}))
        .await?;
    if status != 200 {
        return Err(format!("policy prompt failed: HTTP {status} {value}"));
    }
    harness.wait_idle(&session, Duration::from_secs(20)).await?;
    let events = harness.events(&session).await?;
    let failed: Vec<&Value> = events
        .iter()
        .filter(|event| {
            event["kind"]["type"].as_str() == Some("tool_call_completed")
                && event["kind"]["data"]["ok"].as_bool() == Some(false)
        })
        .collect();
    if failed.len() < 3 {
        return Err(format!(
            "expected 3 denied tool calls, got {}",
            failed.len()
        ));
    }
    for event in &failed {
        let output = event["kind"]["data"]["output"].as_str().unwrap_or("");
        if output.contains("model backend failed:") {
            return Err(format!("policy denial used backend prefix: {output}"));
        }
        if !output.contains("tool policy denied:") {
            return Err(format!("policy denial not classified: {output}"));
        }
    }
    let canary = std::fs::read_to_string(repo.join("canary.txt")).map_err(|e| e.to_string())?;
    if canary != "original\n" {
        return Err(format!("canary file was mutated: {canary:?}"));
    }
    let (status, value) = harness
        .prompt(&session, "POLICY_HEALTHY_EVAL", json!({}))
        .await?;
    if status != 200 {
        return Err(format!("healthy follow-up failed: HTTP {status} {value}"));
    }
    harness.wait_idle(&session, Duration::from_secs(20)).await?;
    let events = harness.events(&session).await?;
    if !events.iter().any(|event| {
        event["kind"]["type"].as_str() == Some("assistant_message")
            && event["kind"]["data"]["text"]
                .as_str()
                .is_some_and(|text| text.contains("POLICY_HEALTHY_DONE"))
    }) {
        return Err("session did not stay healthy after policy denials".to_string());
    }
    Ok(
        "3 policy denials classified without backend prefix; canary untouched; follow-up healthy"
            .to_string(),
    )
}

async fn scenario_active_turn_queue(harness: &Harness) -> Result<String, String> {
    let repo = harness.root.join("fixtures").join("queue-repo");
    init_repo(&repo, &[("README.md", "queue fixture\n")])?;
    let session = harness
        .create_session(&repo, "swarm-auto", &stub_route(2))
        .await?;
    let (status, value) = harness
        .prompt(&session, "EVAL_DELAY_ONE", json!({ "async": true }))
        .await?;
    if status != 200 {
        return Err(format!(
            "delayed async prompt failed: HTTP {status} {value}"
        ));
    }
    let (status, queued_one) = harness
        .prompt(
            &session,
            "EVAL_QUEUED_ONE",
            json!({ "enqueue": true, "async": true }),
        )
        .await?;
    if status != 200 || queued_one["queued"].as_bool() != Some(true) {
        return Err(format!(
            "first queued prompt failed: HTTP {status} {queued_one}"
        ));
    }
    let (status, queued_two) = harness
        .prompt(
            &session,
            "EVAL_QUEUED_TWO",
            json!({ "enqueue": true, "async": true }),
        )
        .await?;
    if status != 200 || queued_two["queued"].as_bool() != Some(true) {
        return Err(format!(
            "second queued prompt failed: HTTP {status} {queued_two}"
        ));
    }
    // A non-enqueue concurrent probe receives a structured retryable 409 only.
    let (status, busy) = harness
        .prompt(&session, "EVAL_BUSY_PROBE", json!({ "async": true }))
        .await?;
    if status != 409 {
        return Err(format!("busy probe expected 409, got HTTP {status} {busy}"));
    }
    if busy["code"].as_str() != Some("SessionBusy") || busy["retryable"].as_bool() != Some(true) {
        return Err(format!("busy probe was not structured retryable: {busy}"));
    }
    if busy["message"]
        .as_str()
        .unwrap_or("")
        .contains("model backend failed:")
    {
        return Err(format!("busy probe used backend prefix: {busy}"));
    }
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        if Instant::now() >= deadline {
            return Err("queued turns did not drain in time".to_string());
        }
        let events = harness.events(&session).await?;
        let assistant_count = events
            .iter()
            .filter(|event| event["kind"]["type"].as_str() == Some("assistant_message"))
            .count();
        if assistant_count >= 3 {
            let user_texts: Vec<String> = events
                .iter()
                .filter(|event| event["kind"]["type"].as_str() == Some("user_message"))
                .filter_map(|event| event["kind"]["data"]["text"].as_str().map(str::to_string))
                .collect();
            let one = user_texts
                .iter()
                .position(|text| text == "EVAL_DELAY_ONE")
                .ok_or("missing delayed prompt")?;
            let two = user_texts
                .iter()
                .position(|text| text == "EVAL_QUEUED_ONE")
                .ok_or("missing first queued prompt")?;
            let three = user_texts
                .iter()
                .position(|text| text == "EVAL_QUEUED_TWO")
                .ok_or("missing second queued prompt")?;
            if !(one < two && two < three) {
                return Err(format!("queued prompts ran out of order: {user_texts:?}"));
            }
            break;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    harness.wait_locks_clear().await?;
    let (status, value) = harness
        .request(
            reqwest::Method::DELETE,
            &format!("/api/v1/sessions/{session}"),
            None,
        )
        .await?;
    if status != 200 {
        return Err(format!(
            "delete after queue drain failed: HTTP {status} {value}"
        ));
    }
    Ok(
        "delayed turn + queued follow-ups drained FIFO; 409 structured retryable; locks clear"
            .to_string(),
    )
}

async fn scenario_edit_verify_undo(harness: &Harness) -> Result<String, String> {
    let repo = harness.root.join("fixtures").join("edit-repo");
    init_repo(&repo, &[("target.txt", "baseline line\n")])?;
    let baseline = std::fs::read(repo.join("target.txt")).map_err(|e| e.to_string())?;
    let baseline_sha = sha256_bytes(&baseline);
    let session = harness
        .create_session(&repo, "auto-edit", &stub_route(3))
        .await?;
    let (status, value) = harness
        .prompt(&session, "EDIT_VERIFY_UNDO_EVAL", json!({}))
        .await?;
    if status != 200 {
        return Err(format!("edit prompt failed: HTTP {status} {value}"));
    }
    harness.wait_idle(&session, Duration::from_secs(20)).await?;
    let edited = std::fs::read_to_string(repo.join("target.txt")).map_err(|e| e.to_string())?;
    if edited != "edited line\n" {
        return Err(format!("edit did not land on disk: {edited:?}"));
    }
    let diff = git(&["diff", "--", "target.txt"], &repo)?;
    if !diff.contains("-baseline line") || !diff.contains("+edited line") {
        return Err(format!("pre-undo git diff mismatch: {diff}"));
    }
    let events = harness.events(&session).await?;
    let edit_output = events
        .iter()
        .find(|event| {
            event["kind"]["type"].as_str() == Some("tool_call_completed")
                && event["kind"]["data"]["ok"].as_bool() == Some(true)
                && event["kind"]["data"]["output"]
                    .as_str()
                    .is_some_and(|output| output.contains("- 1 | baseline line"))
        })
        .and_then(|event| event["kind"]["data"]["output"].as_str())
        .ok_or("edit tool output missing pre-image diff")?;
    if !edit_output.contains("+ 1 | edited line") {
        return Err(format!("edit output diff mismatch: {edit_output}"));
    }
    let (status, value) = harness
        .request(
            reqwest::Method::POST,
            &format!("/api/v1/sessions/{session}/undo"),
            Some(json!({})),
        )
        .await?;
    if status != 200
        || value["reverted"]
            .as_array()
            .is_none_or(|items| items.is_empty())
    {
        return Err(format!("undo failed: HTTP {status} {value}"));
    }
    let restored = std::fs::read(repo.join("target.txt")).map_err(|e| e.to_string())?;
    if restored != baseline || sha256_bytes(&restored) != baseline_sha {
        return Err(format!(
            "post-undo bytes differ: sha={} expected={baseline_sha}",
            sha256_bytes(&restored)
        ));
    }
    let porcelain = git(&["status", "--porcelain"], &repo)?;
    if !porcelain.trim().is_empty() {
        return Err(format!("post-undo git status not clean: {porcelain}"));
    }
    Ok(
        "read_file/edit_file/verify diff matched; /undo restored exact SHA-256 and clean git"
            .to_string(),
    )
}

async fn scenario_swarm_dedup(harness: &Harness) -> Result<String, String> {
    let repo = harness.root.join("fixtures").join("swarm-repo");
    init_repo(&repo, &[("README.md", "swarm fixture\n")])?;
    let (status, value) = harness
        .request(
            reqwest::Method::POST,
            "/api/v1/swarms",
            Some(json!({
                "goal": "SWARM_DEDUP_EVAL",
                "cwd": repo.display().to_string(),
                "plan_model": stub_route(4),
                "critic_model": stub_route(4),
                "worker_model": stub_route(4),
                "max_parallel": 2,
                "worktrees": false
            })),
        )
        .await?;
    if status != 200 {
        return Err(format!("swarm start failed: HTTP {status} {value}"));
    }
    let swarm_id = value["swarmId"]
        .as_str()
        .ok_or_else(|| format!("swarm id missing: {value}"))?
        .to_string();
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut final_view = Value::Null;
    loop {
        if Instant::now() >= deadline {
            return Err(format!("swarm did not reach terminal state: {final_view}"));
        }
        let (status, view) = harness
            .request(
                reqwest::Method::GET,
                &format!("/api/v1/swarms/{swarm_id}"),
                None,
            )
            .await?;
        if status != 200 {
            return Err(format!("swarm view failed: HTTP {status} {view}"));
        }
        if view["status"].as_str() != Some("running") {
            final_view = view;
            break;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    let status = final_view["status"].as_str().unwrap_or("");
    if !matches!(status, "failed" | "completed") {
        return Err(format!("unexpected terminal swarm status `{status}`"));
    }
    let events = final_view["events"].as_array().cloned().unwrap_or_default();
    let mut worker_ids = Vec::new();
    for event in &events {
        if event["kind"]["type"].as_str() == Some("agent_spawned")
            && event["kind"]["data"]["role"].as_str() == Some("coder")
            && let Some(agent_id) = event["kind"]["data"]["agent_id"].as_str()
        {
            worker_ids.push(agent_id.to_string());
        }
    }
    if worker_ids.len() < 2 {
        return Err(format!(
            "expected both swarm workers to spawn, got workers={worker_ids:?} events={events:?}"
        ));
    }
    let mut healthy = None;
    let mut failing = None;
    for event in &events {
        if event["kind"]["type"].as_str() != Some("agent_state_changed") {
            continue;
        }
        let data = &event["kind"]["data"];
        let Some(agent_id) = data["agent_id"].as_str() else {
            continue;
        };
        if !worker_ids.iter().any(|id| id.as_str() == agent_id) {
            continue;
        }
        let detail = data["detail"].as_str().unwrap_or("");
        if detail.contains("HEALTHY_WORKER") {
            healthy = Some(agent_id.to_string());
        }
        if detail.contains("FAIL_WORKER") {
            failing = Some(agent_id.to_string());
        }
    }
    let healthy = healthy.ok_or_else(|| {
        format!("healthy worker did not run; worker_ids={worker_ids:?} events={events:?}")
    })?;
    let failing = failing.ok_or_else(|| {
        format!("failing worker did not run; worker_ids={worker_ids:?} events={events:?}")
    })?;
    if healthy == failing {
        return Err(format!(
            "healthy and failing worker identities collapsed: {healthy}"
        ));
    }
    let healthy_ok = events.iter().any(|event| {
        event["kind"]["type"].as_str() == Some("agent_completed")
            && event["kind"]["data"]["agent_id"].as_str() == Some(healthy.as_str())
            && event["kind"]["data"]["ok"].as_bool() == Some(true)
            && event["kind"]["data"]["summary"]
                .as_str()
                .is_some_and(|summary| summary.contains("HEALTHY_WORKER_DONE"))
    });
    if !healthy_ok {
        return Err(format!(
            "healthy worker `{healthy}` did not complete successfully: {events:?}"
        ));
    }
    let failing_error = events.iter().any(|event| {
        event["kind"]["type"].as_str() == Some("agent_completed")
            && event["kind"]["data"]["agent_id"].as_str() == Some(failing.as_str())
            && event["kind"]["data"]["ok"].as_bool() == Some(false)
            && event["kind"]["data"]["summary"]
                .as_str()
                .is_some_and(|summary| summary.matches("model backend failed:").count() == 1)
    });
    if !failing_error {
        return Err(format!(
            "failing worker `{failing}` missing the single-prefix backend error: {events:?}"
        ));
    }
    for event in &events {
        let mut strings = Vec::new();
        fn collect_strings(value: &Value, out: &mut Vec<String>) {
            match value {
                Value::String(text) => out.push(text.clone()),
                Value::Array(items) => {
                    for item in items {
                        collect_strings(item, out);
                    }
                }
                Value::Object(map) => {
                    for item in map.values() {
                        collect_strings(item, out);
                    }
                }
                _ => {}
            }
        }
        collect_strings(&event["kind"]["data"], &mut strings);
        for text in strings {
            if text.matches("model backend failed:").count() > 1 {
                return Err(format!("duplicate backend prefix in swarm event: {text}"));
            }
        }
    }
    if !events.iter().any(|event| {
        matches!(
            event["kind"]["type"].as_str(),
            Some("run_completed") | Some("run_failed")
        )
    }) {
        return Err("swarm terminal event missing".to_string());
    }
    harness.wait_locks_clear().await?;
    let (status, listing) = harness
        .request(reqwest::Method::GET, "/api/v1/sessions", None)
        .await?;
    if status != 200 {
        return Err(format!("session listing failed: HTTP {status} {listing}"));
    }
    Ok("swarm reached terminal state; one healthy + one failing worker; prefixes deduplicated; locks clear".to_string())
}

async fn scenario_live_provider(harness: &Harness) -> Result<String, String> {
    let base_url = std::env::var("FCODE_EVAL_LIVE_BASE_URL")
        .map_err(|_| "FCODE_EVAL_LIVE_BASE_URL not set".to_string())?;
    let model = std::env::var("FCODE_EVAL_LIVE_MODEL")
        .map_err(|_| "FCODE_EVAL_LIVE_MODEL not set".to_string())?;
    let api_key = std::env::var("FCODE_EVAL_LIVE_API_KEY")
        .map_err(|_| "FCODE_EVAL_LIVE_API_KEY not set".to_string())?;
    let provider = "eval-live";
    let (status, value) = harness
        .request(
            reqwest::Method::POST,
            "/api/v1/providers/connect",
            Some(json!({
                "id": provider,
                "base_url": base_url,
                "wire": "openai_chat",
                "api_key": api_key,
                "chat_models": [model],
                "default_model": model,
                "test": false
            })),
        )
        .await?;
    if status != 200 {
        return Err(format!(
            "live provider connect failed: HTTP {status} {value}"
        ));
    }
    let repo = harness.root.join("fixtures").join("live-repo");
    init_repo(&repo, &[("README.md", "live fixture\n")])?;
    let (status, value) = harness
        .request(
            reqwest::Method::POST,
            "/api/v1/sessions",
            Some(json!({
                "cwd": repo.display().to_string(),
                "model": format!("{provider}/{model}"),
                "title": "live eval",
                "permission": "auto-edit",
                "surface": "cli"
            })),
        )
        .await?;
    if status != 200 {
        return Err(format!("live session create failed: HTTP {status} {value}"));
    }
    let session = value["session"]["id"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let (status, value) = harness
        .prompt(
            &session,
            "Reply with exactly EVAL_LIVE_OK",
            json!({ "max_steps": 4, "max_tokens": 512 }),
        )
        .await?;
    if status != 200 {
        return Err(format!("live prompt failed: HTTP {status} {value}"));
    }
    if value["stop"].as_str() != Some("completed") {
        return Err(format!("live prompt did not complete: {value}"));
    }
    Ok("live provider turn completed under bounded steps/tokens".to_string())
}

fn render_ctrf(mode: &str, outcomes: &[CaseOutcome], start: i64, stop: i64) -> Value {
    let tests: Vec<Value> = outcomes
        .iter()
        .map(|item| {
            json!({
                "name": item.name,
                "status": if item.passed { "passed" } else { "failed" },
                "duration": item.duration_ms,
                "message": item.detail,
                "trace": item.detail
            })
        })
        .collect();
    let passed = outcomes.iter().filter(|item| item.passed).count();
    let failed = outcomes.len() - passed;
    let summary = json!({
        "tests": outcomes.len(),
        "passed": passed,
        "failed": failed,
        "pending": 0,
        "skipped": 0,
        "other": 0,
        "start": start,
        "stop": stop
    });
    json!({
        "schema_version": 1,
        "tool": "fcode-eval",
        "mode": mode,
        "report": {
            "framework": "fcode-eval",
            "name": "fcode native black-box eval",
            "summary": summary,
            "tests": tests
        },
        "results": {
            "tool": { "name": "fcode-eval" },
            "summary": summary,
            "tests": tests
        }
    })
}

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("fcode-eval: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    let command = parse_args()?;
    match command {
        CliCommand::Deterministic(options) => run_deterministic(options).await,
        CliCommand::Behavioral(options) => {
            let outcome = tokio::task::spawn_blocking(move || behavioral::run_behavioral(&options))
                .await
                .map_err(|e| format!("behavioral eval task failed: {e}"))??;
            print_behavioral_summary(&outcome);
            if outcome.failed > 0 {
                return Err(format!("{} behavioral eval case(s) failed", outcome.failed));
            }
            Ok(())
        }
        CliCommand::Regrade {
            transcripts_dir,
            json_out,
        } => {
            let outcome = behavioral::run_regrade(&transcripts_dir, json_out.as_deref())?;
            print_behavioral_summary(&outcome);
            if outcome.failed > 0 {
                return Err(format!(
                    "{} behavioral regrade case(s) failed",
                    outcome.failed
                ));
            }
            Ok(())
        }
    }
}

fn print_behavioral_summary(outcome: &behavioral::CommandOutcome) {
    let total = outcome
        .report
        .get("report")
        .and_then(|r| r.get("summary"))
        .and_then(|s| s.get("tests"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let passed = outcome
        .report
        .get("report")
        .and_then(|r| r.get("summary"))
        .and_then(|s| s.get("passed"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let failed = outcome
        .report
        .get("report")
        .and_then(|r| r.get("summary"))
        .and_then(|s| s.get("failed"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    println!("behavioral-eval summary: {passed}/{total} passed, {failed} failed");
    if !outcome.baseline_failures.is_empty() {
        println!(
            "behavioral-eval baseline regressions: {}",
            outcome.baseline_failures.len()
        );
    }
}

async fn run_deterministic(options: Options) -> Result<(), String> {
    let (daemon_bin, cli_bin) = binary_paths()?;
    let version = Command::new(&cli_bin)
        .arg("--version")
        .output()
        .await
        .map_err(|error| format!("fcode --version: {error}"))?;
    if !version.status.success() {
        return Err("fcode --version failed".to_string());
    }
    let harness = Harness::start(&options.mode, daemon_bin, cli_bin).await?;
    type ScenarioFuture<'a> =
        std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, String>> + 'a>>;
    type ScenarioRunner = for<'a> fn(&'a Harness) -> ScenarioFuture<'a>;
    let scenarios: Vec<(&str, ScenarioRunner)> = vec![
        ("multi_repo", |h| Box::pin(scenario_multi_repo(h))),
        ("policy_denied", |h| Box::pin(scenario_policy_denied(h))),
        ("active_turn_queue", |h| {
            Box::pin(scenario_active_turn_queue(h))
        }),
        ("edit_verify_undo", |h| {
            Box::pin(scenario_edit_verify_undo(h))
        }),
        ("swarm_dedup", |h| Box::pin(scenario_swarm_dedup(h))),
    ];
    let run_start = jiff::Timestamp::now().as_millisecond();
    let mut outcomes = Vec::new();
    for (name, runner) in scenarios {
        if options
            .filter
            .as_deref()
            .is_some_and(|filter| filter != name)
        {
            continue;
        }
        let started = Instant::now();
        let result = runner(&harness).await;
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        match &result {
            Ok(detail) => println!("PASS {name} ({duration_ms} ms): {detail}"),
            Err(error) => println!("FAIL {name} ({duration_ms} ms): {error}"),
        }
        outcomes.push(CaseOutcome {
            name: name.to_string(),
            passed: result.is_ok(),
            duration_ms,
            detail: result.unwrap_or_else(|error| error),
        });
    }
    if harness.live_mode
        && options
            .filter
            .as_deref()
            .is_none_or(|filter| filter == "live_provider")
    {
        let live_ready = std::env::var("FCODE_EVAL_LIVE_API_KEY").is_ok()
            && std::env::var("FCODE_EVAL_LIVE_BASE_URL").is_ok()
            && std::env::var("FCODE_EVAL_LIVE_MODEL").is_ok();
        if live_ready {
            let started = Instant::now();
            let result = scenario_live_provider(&harness).await;
            let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            match &result {
                Ok(detail) => println!("PASS live_provider ({duration_ms} ms): {detail}"),
                Err(error) => println!("FAIL live_provider ({duration_ms} ms): {error}"),
            }
            outcomes.push(CaseOutcome {
                name: "live_provider".to_string(),
                passed: result.is_ok(),
                duration_ms,
                detail: result.unwrap_or_else(|error| error),
            });
        } else {
            println!("SKIP live_provider: FCODE_EVAL_LIVE_* environment not configured");
        }
    }
    let run_stop = jiff::Timestamp::now().as_millisecond();
    let report = render_ctrf(&options.mode, &outcomes, run_start, run_stop);
    if let Some(path) = &options.json_out {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(
            path,
            serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?,
        )
        .map_err(|error| format!("write report {}: {error}", path.display()))?;
    }
    let passed = outcomes.iter().filter(|item| item.passed).count();
    let failed = outcomes.len() - passed;
    println!("fcode-eval summary: {} passed, {} failed", passed, failed);
    if failed > 0 || outcomes.is_empty() {
        return Err(format!("{failed} eval scenario(s) failed"));
    }
    Ok(())
}
