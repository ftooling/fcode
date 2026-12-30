// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Unified `fcode` CLI submodules.

mod automations;
mod extensions;
mod notes;
mod ops;
mod providers;
mod session;
mod statusline;
mod usage;
mod worktree;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use fcode_core::SessionEngine;
use fcode_provider::ProviderCatalog;
use fcode_tools::WorktreeManager;
use serde_json::{Value, json};

use crate::extensions as ext;
use crate::{EngineAcpExecutor, ProviderBackend, WorkspaceDispatcher, schedule};

/// Zero default bias: no vendor model is hard-coded. Commands resolve the
/// first ready route reported by the daemon (see [`resolve_model`]) or
/// require an explicit `--model` / `FCODE_MODEL`.
pub(super) const DEFAULT_MODEL: &str = "";

const HELP: &str = "\
fcode: native coding-agent harness

USAGE:
    fcode                        Start the interactive TUI
    fcode <directory>            Start the TUI in a workspace
    fcode tui                    Explicit TUI entry point
    fcode attach <SESSION_ID>    Attach the TUI live to a running daemon session
    fcode run <prompt>           Run one real agent turn
    fcode swarm <goal>           Orchestrate a plan/critic/worker swarm
    fcode daemon [OPTIONS]       Start the daemon
    fcode acp [--protocol 1|2] [--setup]
                                 Start the ACP server or provider setup
    fcode mcp <COMMAND>          Manage MCP servers, native presets and bridges
    fcode models                 Show the strict model allowlist
    fcode providers [COMMAND]    list, search, connect, local, keys, test, add, reload
    fcode sessions               List sessions
    fcode notes <COMMAND>        list, add, delete, export per-session notes
    fcode memory <COMMAND>       remember, search, list, inspect, prune
    fcode automations <COMMAND>  list, plan, add, run, toggle, remove
    fcode schedule <COMMAND>     Alias for automations (add, list, remove, enable, disable)
    fcode skills <COMMAND>       Discover or install pinned skills
    fcode plugins <COMMAND>      list, create, inspect, install, enable, disable, reload, run
    fcode commands <COMMAND>     list and run plugin slash commands
    fcode usage [--json|--otlp]  Show local telemetry & usage summary or export OTLP
    fcode statusline [OPTIONS]   Render compact Clawd-grade companion statusline
    fcode connectors <COMMAND>   Show one-click connector templates
    fcode workspaces <COMMAND>   Recent, pinned, and remembered workspaces
    fcode tree                   List fcode git worktrees
    fcode worktree <COMMAND>     create, list, inspect, diff, patch, apply, remove
    fcode bench [--json]         Run reproducible local micro-benchmarks
    fcode doctor [--redact]      Diagnose credentials, daemon, and data dir
    fcode bug-report [--json]    Generate a PII-scrubbed GitHub issue draft
    fcode update [--check|--yes] Check and verify GitHub Releases updates
    --profile <NAME>             Runtime profile: dev (8900), rc (8898), stable (8899)
    --version, -h, --help

RUN OPTIONS:
    --cwd <PATH>       Workspace (default: current directory)
    --model <ROUTE>    Provider/model (default: FCODE_MODEL or first ready model)
    --max-steps <N>    Agent step budget per turn (4..512, default 64)
    --runtime-mode <mode>  approval-required, auto-accept-edits, auto, or full-access
    --worktree [name]  Isolate this session in a git worktree
    --json             Machine-readable final object
    --output-format <fmt>  text, json, or stream-json (NDJSON events)

SWARM OPTIONS:
    --cwd <PATH>         Workspace (default: current directory)
    --plan-model <ROUTE>  --critic-model <ROUTE>  --worker-model <ROUTE>
    --parallel <1-4>      --no-worktrees
    --json

WORKTREE OPTIONS:
    --cwd <PATH>          Workspace (default: current directory)
    --base <REV>          Base revision for create (default: HEAD, e.g. HEAD~1 or HEAD^)
    --output, -o <PATH>   Write exact patch bytes to a file (patch)
    --digest <SHA256>     Require the reviewed patch digest before applying (apply, required with --yes)
    --yes, --approve      Confirm applying the reviewed patch named by --digest (apply)
    --force               Remove a dirty, unreadable or unreachable-detached worktree or unmerged branch (remove)
    --json                Machine-readable JSON output
";

/// Entry point invoked by the `fcode` binary.
pub fn main_entry() -> std::process::ExitCode {
    let mut raw = std::env::args().skip(1).collect::<Vec<_>>();
    match fcode_protocol::profile::take_profile_flag(&mut raw) {
        Ok(Some(profile)) => fcode_protocol::profile::set_active_profile(profile),
        Ok(None) => {}
        Err(message) => {
            eprintln!("fcode: {message}");
            return std::process::ExitCode::FAILURE;
        }
    }
    let mut args = raw.into_iter();
    let Some(command) = args.next() else {
        return exit(run_tui(Vec::new()));
    };
    let args = args.collect::<Vec<_>>();
    match command.as_str() {
        "run" => run_async_run(session::cmd_run(args)),
        "swarm" => exit(run_async(session::cmd_swarm(args))),
        "daemon" | "serve" => exit(exec_sibling("fcode-daemon", &args)),
        "acp" => exit(ops::run_acp(args)),
        "mcp" => exit(extensions::cmd_mcp(args)),
        "models" => exit(run_async(providers::cmd_models(args))),
        "providers" => exit(run_async(providers::cmd_providers(args))),
        "sessions" => exit(run_async(session::cmd_sessions(args))),
        "notes" => exit(run_async(notes::cmd_notes(args))),
        "memory" => exit(run_async(session::cmd_memory(args))),
        "automations" | "schedule" => exit(run_async(automations::cmd_automations(args))),
        "skills" => exit(extensions::cmd_skills(args)),
        "plugins" => exit(extensions::cmd_plugins(args)),
        "commands" => exit(run_async(extensions::cmd_commands(args))),
        "usage" => exit(run_async(usage::cmd_usage(args))),
        "statusline" => exit(statusline::cmd_statusline(args)),
        "connectors" => exit(extensions::cmd_connectors(args)),
        "workspaces" => exit(extensions::cmd_workspaces(args)),
        "bench" => exit(ops::cmd_bench(args)),
        "update" | "upgrade" => exit(run_async(crate::updater::run_cli_update(&args))),
        "bug-report" => exit(ops::cmd_bug_report(args)),
        "tree" => exit(ops::cmd_tree(args)),
        "worktree" | "worktrees" => exit(run_async(worktree::cmd_worktree(args))),
        other if other == "--worktree" || other.starts_with("--worktree=") => {
            let mut tui_args = vec![other.to_string()];
            tui_args.extend(args);
            exit(run_tui(tui_args))
        }
        "tui" => exit(run_tui(args)),
        "attach" => exit(cmd_attach(args)),
        "doctor" => exit(run_async(ops::cmd_doctor(args))),
        "--version" | "-V" => {
            println!(
                "fcode {} (commit {})",
                fcode_protocol::PROTOCOL_VERSION,
                fcode_protocol::BUILD_COMMIT
            );
            std::process::ExitCode::SUCCESS
        }
        "-h" | "--help" => {
            print!("{HELP}");
            std::process::ExitCode::SUCCESS
        }
        other if Path::new(other).is_dir() => {
            let mut tui_args = vec!["--cwd".to_string(), other.to_string()];
            tui_args.extend(args);
            exit(run_tui(tui_args))
        }
        other => {
            eprintln!("fcode: unknown command `{other}`; try --help");
            std::process::ExitCode::FAILURE
        }
    }
}

fn exit(result: Result<(), String>) -> std::process::ExitCode {
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fcode: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

pub(super) fn run_async<F>(future: F) -> Result<(), String>
where
    F: std::future::Future<Output = Result<(), String>>,
{
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    runtime.block_on(future)
}

fn run_async_run<F>(future: F) -> std::process::ExitCode
where
    F: std::future::Future<Output = Result<(), session::RunFailure>>,
{
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("fcode: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match runtime.block_on(future) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("fcode: {}", session::localized_failure(&failure.message));
            std::process::ExitCode::from(failure.code)
        }
    }
}

pub(super) fn data_dir() -> PathBuf {
    schedule::data_dir()
}

pub(super) fn sibling(name: &str) -> PathBuf {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|parent| parent.join(&file)))
        .unwrap_or_else(|| PathBuf::from(file))
}

fn exec_sibling(name: &str, args: &[String]) -> Result<(), String> {
    let status = Command::new(sibling(name))
        .args(args)
        .env(
            "FCODE_PROFILE",
            fcode_protocol::profile::active_profile().as_str(),
        )
        .status()
        .map_err(|error| format!("cannot start {name}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{name} exited with {status}"))
    }
}

fn extract_daemon_arg(args: &[String]) -> Option<String> {
    let mut found = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--daemon" {
            if let Some(value) = iter.next() {
                found = Some(value.clone());
            }
        } else if let Some(value) = arg.strip_prefix("--daemon=") {
            found = Some(value.to_string());
        }
    }
    found
}

fn extract_session_arg(args: &[String]) -> Option<String> {
    let mut found = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--session" || arg == "--resume" {
            if let Some(value) = iter.next() {
                found = Some(value.clone());
            }
        } else if let Some(value) = arg
            .strip_prefix("--session=")
            .or_else(|| arg.strip_prefix("--resume="))
        {
            found = Some(value.to_string());
        }
    }
    found
}

fn strip_daemon_args(args: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--daemon" {
            let _ = iter.next();
            continue;
        }
        if arg.starts_with("--daemon=") {
            continue;
        }
        out.push(arg);
    }
    out
}

fn extract_worktree_arg(args: &[String]) -> (Option<Option<String>>, Vec<String>) {
    let mut found = None;
    let mut out = Vec::with_capacity(args.len());
    let mut index = 0usize;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--worktree" {
            let name = args
                .get(index + 1)
                .filter(|next| !next.starts_with('-'))
                .cloned();
            if name.is_some() {
                index += 1;
            }
            found = Some(name);
        } else if let Some(value) = arg.strip_prefix("--worktree=") {
            let trimmed = value.trim();
            found = Some((!trimmed.is_empty()).then(|| trimmed.to_string()));
        } else {
            out.push(arg.clone());
        }
        index += 1;
    }
    (found, out)
}

fn extract_cwd_arg(args: &[String]) -> Option<PathBuf> {
    let mut found = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--cwd" {
            found = iter.next().map(PathBuf::from);
        } else if let Some(value) = arg.strip_prefix("--cwd=") {
            found = Some(PathBuf::from(value));
        }
    }
    found
}

fn strip_cwd_args(args: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--cwd" {
            let _ = iter.next();
            continue;
        }
        if arg.starts_with("--cwd=") {
            continue;
        }
        out.push(arg);
    }
    out
}

/// Whether `path` names an absolute location on a daemon host.
///
/// An explicit `--daemon` may run on a different OS than the client (a Windows
/// client against a Linux daemon and vice versa), and the client cannot
/// resolve daemon-side paths. The client's own [`Path::is_absolute()`] is
/// therefore not enough: accept POSIX-rooted paths, Windows drive paths and
/// UNC paths in addition to native absolute paths.
fn remote_cwd_is_absolute(path: &Path) -> bool {
    if path.is_absolute() {
        return true;
    }
    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    // POSIX root, e.g. `/srv/repo` (client may be Windows).
    if bytes.first() == Some(&b'/') {
        return true;
    }
    // Windows drive path, e.g. `C:\srv\repo` or `C:/srv/repo` (client may be
    // POSIX). A drive-relative path such as `C:srv` stays rejected.
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
    {
        return true;
    }
    // UNC path, e.g. `\\daemon\srv\repo` (client may be POSIX).
    text.starts_with(r"\\")
}

/// Resolve the workspace sent to the daemon for a TUI worktree request.
///
/// A local daemon shares the caller's filesystem, so canonicalizing relative
/// paths avoids creating the worktree against the daemon's own cwd. An
/// explicit remote daemon cannot inspect the caller's filesystem and therefore
/// requires an absolute daemon-side path.
fn resolve_tui_worktree_cwd(args: &[String], explicit_daemon: bool) -> Result<PathBuf, String> {
    let selected = extract_cwd_arg(args);
    if explicit_daemon {
        match selected {
            Some(path) if remote_cwd_is_absolute(&path) => Ok(path),
            _ => Err(
                "--worktree with an explicit --daemon requires an absolute --cwd on the daemon host"
                    .to_string(),
            ),
        }
    } else {
        let cwd = selected.unwrap_or(std::env::current_dir().map_err(|error| error.to_string())?);
        dunce::canonicalize(&cwd)
            .map_err(|error| format!("cannot resolve cwd `{}`: {error}", cwd.display()))
    }
}

async fn prepare_tui_worktree(
    api: &Api,
    explicit_daemon: bool,
    requested: Option<Option<String>>,
    args: &[String],
) -> Result<Vec<String>, String> {
    if extract_session_arg(args).is_some() {
        return Err(
            "--worktree cannot be combined with --session or --resume; start a new isolated session instead"
                .to_string(),
        );
    }
    if let Ok(active) = api.get("/api/v1/environments/active").await
        && active["id"].as_str().is_some_and(|id| id != "local")
    {
        return Err(
            "--worktree requires the local environment; switch to local before creating an isolated worktree"
                .to_string(),
        );
    }
    let cwd = resolve_tui_worktree_cwd(args, explicit_daemon)?;
    let mut body = json!({"cwd": cwd.display().to_string()});
    if let Some(Some(name)) = &requested {
        body["name"] = json!(name);
    }
    let created = api.post("/api/v1/worktrees", body).await?;
    let path = created["worktree"]["path"]
        .as_str()
        .ok_or("daemon did not return a worktree path")?
        .to_string();
    let name = created["worktree"]["name"].as_str().unwrap_or("worktree");
    let branch = created["worktree"]["branch"].as_str().unwrap_or("");
    eprintln!("fcode: worktree {name} ({branch}) at {path}");
    let mut forwarded = strip_cwd_args(args.to_vec());
    forwarded.push("--cwd".to_string());
    forwarded.push(path);
    Ok(forwarded)
}

fn run_tui(args: Vec<String>) -> Result<(), String> {
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    let (worktree_request, args) = extract_worktree_arg(&args);
    let explicit_daemon = extract_daemon_arg(&args);
    let has_explicit_daemon = explicit_daemon.is_some();
    let api = if let Some(explicit) = explicit_daemon {
        let api = Api::with_base(explicit.trim_end_matches('/').to_string())?;
        if !runtime.block_on(api.health()) {
            return Err(format!("daemon at `{}` is not reachable", api.base));
        }
        api
    } else {
        runtime.block_on(ensure_daemon())?
    };
    let url = api.base.clone();
    let args = if worktree_request.is_some() {
        runtime.block_on(prepare_tui_worktree(
            &api,
            has_explicit_daemon,
            worktree_request,
            &args,
        ))?
    } else {
        args
    };
    if let Some(session_id) = extract_session_arg(&args) {
        let api = Api::with_base(url.clone())?;
        runtime
            .block_on(api.get(&format!("/api/v1/sessions/{session_id}")))
            .map_err(|error| format!("cannot attach to session `{session_id}`: {error}"))?;
    }
    let forwarded = strip_daemon_args(args);
    let mut command = Command::new(sibling("fcode-tui"));
    command.env("FCODE_DAEMON_URL", &url);
    command.env(
        "FCODE_PROFILE",
        fcode_protocol::profile::active_profile().as_str(),
    );
    command.args(forwarded);
    let status = command
        .status()
        .map_err(|error| format!("cannot start fcode-tui: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("fcode-tui exited with {status}"))
    }
}

fn parse_attach_args(args: Vec<String>) -> Result<Vec<String>, String> {
    let mut session_id: Option<String> = None;
    let mut forwarded = Vec::new();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--daemon" => {
                forwarded.push(arg);
                forwarded.push(iter.next().ok_or("--daemon requires a URL")?);
            }
            "--cwd" => {
                forwarded.push(arg);
                forwarded.push(iter.next().ok_or("--cwd requires a path")?);
            }
            "--inline" => forwarded.push(arg),
            "--session" | "--resume" => {
                let id = iter
                    .next()
                    .ok_or("attach requires a session id")?
                    .trim()
                    .to_string();
                if id.is_empty() {
                    return Err("attach requires a non-empty session id".to_string());
                }
                session_id = Some(id);
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown attach option `{other}`"));
            }
            other => {
                if session_id.is_some() {
                    return Err(format!("unexpected extra argument `{other}`"));
                }
                let id = other.trim().to_string();
                if id.is_empty() {
                    return Err("attach requires a non-empty session id".to_string());
                }
                session_id = Some(id);
            }
        }
    }
    let id = session_id.ok_or("usage: fcode attach <SESSION_ID> [--cwd <PATH>] [--inline]")?;
    let mut tui_args = vec!["--session".to_string(), id];
    tui_args.extend(forwarded);
    Ok(tui_args)
}

fn cmd_attach(args: Vec<String>) -> Result<(), String> {
    let tui_args = parse_attach_args(args)?;
    run_tui(tui_args)
}

#[derive(Clone)]
pub(super) struct Api {
    pub(super) base: String,
    client: reqwest::Client,
}

impl Api {
    pub(super) fn new() -> Result<Self, String> {
        Self::with_base(fcode_protocol::profile::default_daemon_url())
    }

    pub(super) fn with_base(base: impl Into<String>) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|error| error.to_string())?;
        Ok(Self {
            base: base.into(),
            client,
        })
    }

    pub(super) async fn health(&self) -> bool {
        let Ok(response) = self
            .client
            .get(format!("{}/healthz", self.base))
            .timeout(Duration::from_millis(600))
            .send()
            .await
        else {
            return false;
        };
        response.status().is_success()
    }

    pub(super) async fn get(&self, path: &str) -> Result<Value, String> {
        let response = self
            .client
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .map_err(|error| error.to_string())?;
        decode(response).await
    }

    pub(super) async fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        let response = self
            .client
            .post(format!("{}{path}", self.base))
            .json(&body)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        decode(response).await
    }

    pub(super) async fn delete(&self, path: &str) -> Result<Value, String> {
        let response = self
            .client
            .delete(format!("{}{path}", self.base))
            .send()
            .await
            .map_err(|error| error.to_string())?;
        decode(response).await
    }
}

fn collapse_backend_prefix(message: &str) -> String {
    const PREFIX: &str = "model backend failed: ";
    let mut text = message.trim();
    let had_prefix = text.starts_with(PREFIX);
    while let Some(rest) = text.strip_prefix(PREFIX) {
        text = rest.trim_start();
    }
    if had_prefix {
        format!("{PREFIX}{text}")
    } else {
        text.to_string()
    }
}

fn decode_error_message(status: u16, body: &str) -> String {
    let parsed = serde_json::from_str::<Value>(body).ok().and_then(|value| {
        value
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    let message = parsed.unwrap_or_else(|| truncate(body.trim(), 400));
    format!(
        "daemon HTTP {status}: {}",
        collapse_backend_prefix(&message)
    )
}

async fn decode(response: reqwest::Response) -> Result<Value, String> {
    let status = response.status();
    let body = response.text().await.map_err(|error| error.to_string())?;
    if !status.is_success() {
        return Err(decode_error_message(status.as_u16(), &body));
    }
    if body.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&body).map_err(|error| format!("invalid daemon JSON: {error}"))
}

pub(super) async fn ensure_daemon() -> Result<Api, String> {
    let api = Api::new()?;
    if api.health().await {
        return Ok(api);
    }
    let data = data_dir();
    std::fs::create_dir_all(&data).map_err(|error| error.to_string())?;
    let log = std::fs::File::create(data.join("daemon.log")).map_err(|error| error.to_string())?;
    let mut command = Command::new(sibling("fcode-daemon"));
    command
        .arg("--db")
        .arg(data.join("fcode.sqlite3"))
        .arg("--http")
        .arg(format!(
            "127.0.0.1:{}",
            fcode_protocol::profile::http_port()
        ))
        .env(
            "FCODE_PROFILE",
            fcode_protocol::profile::active_profile().as_str(),
        )
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|error| error.to_string())?)
        .stderr(log);
    #[cfg(unix)]
    command
        .arg("--socket")
        .arg(data.join("ipc").join("fcode.sock"));
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Own process group so Ctrl+C in the caller's terminal cannot stop
        // a shared daemon, matching the desktop app.
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        // Hidden console in a new process group, matching the desktop app.
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    // The daemon outlives this command. On Windows a plain spawn also hands
    // it every inheritable handle of the caller, including both ends of a
    // pipeline, so `fcode doctor | Out-Null` never saw the end of its output
    // (issue #112). Take the inherit flag off this process's standard
    // handles right before the spawn; std gives the child fresh copies of
    // the stdin and log handles above.
    fcode_winjob::clear_standard_handle_inheritance()
        .map_err(|error| format!("cannot detach daemon launch: {error}"))?;
    let child = command.spawn().map_err(|error| {
        format!("daemon is offline and cannot be started ({error}); run `fcode-daemon` manually")
    })?;
    // Deliberately hand the child to the OS: dropping the handle never
    // stops the daemon. The daemon writes its own pid once it is listening.
    drop(child);
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if api.health().await {
            return Ok(api);
        }
    }
    Err(format!(
        "daemon did not become healthy; see {}",
        data.join("daemon.log").display()
    ))
}

pub(super) fn urlencode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

pub(super) fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_string();
    }
    let mut text = value.chars().take(max).collect::<String>();
    text.push('…');
    text
}

/// Retained for command parsing tests.
#[must_use]
pub fn model_defaults() -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("model", DEFAULT_MODEL.to_string()),
        ("daemon", fcode_protocol::profile::default_daemon_url()),
    ])
}

/// First ready chat `provider/model` route in a daemon `/api/v1/models`
/// payload. Image-only routes are skipped; readiness is the daemon's own
/// credential view, so the default never guesses a vendor.
#[must_use]
pub fn first_ready_route(value: &Value) -> Option<String> {
    value["models"]
        .as_array()?
        .iter()
        .filter(|entry| {
            entry["ready"].as_bool().unwrap_or(false)
                && entry["capability"].as_str() != Some("image")
        })
        .find_map(|entry| entry["route"].as_str())
        .map(str::to_string)
}

/// Resolve the model route for a command. An empty configured default (zero
/// vendor bias) resolves to the first ready route reported by the daemon;
/// without any ready route the error states how to connect a provider.
pub(super) async fn resolve_model(api: &Api, model: &str) -> Result<String, String> {
    if !model.trim().is_empty() {
        return Ok(model.to_string());
    }
    let catalog = api.get("/api/v1/models").await?;
    first_ready_route(&catalog).ok_or_else(|| {
        "no model configured: set FCODE_MODEL, pass --model, run `/connect` in the TUI, run `fcode providers connect <id>`, or check `fcode doctor`"
            .to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_model_carries_no_vendor_bias() {
        assert!(DEFAULT_MODEL.is_empty());
        assert_eq!(model_defaults()["model"], "");
    }

    #[test]
    fn daemon_error_body_never_double_wraps_the_backend_prefix() {
        let body = r#"{"code":"Backend","message":"model backend failed: model backend failed: provider returned HTTP 404"}"#;
        let message = decode_error_message(502, body);
        assert_eq!(
            message,
            "daemon HTTP 502: model backend failed: provider returned HTTP 404"
        );
        assert_eq!(message.matches("model backend failed:").count(), 1);
        let raw = decode_error_message(502, "plain upstream error");
        assert_eq!(raw, "daemon HTTP 502: plain upstream error");

        let denied = r#"{"code":"ToolPolicyDenied","message":"tool policy denied: command `python` is not on the shell allowlist; approve in ask mode or add FCODE_SHELL_ALLOWLIST"}"#;
        let denied = decode_error_message(403, denied);
        assert!(
            denied.contains("daemon HTTP 403: tool policy denied:"),
            "{denied}"
        );
        assert!(!denied.contains("model backend failed:"), "{denied}");
    }

    #[test]
    fn attach_arg_helpers_extract_daemon_and_session() {
        let parsed = parse_attach_args(vec![
            "sess-123".to_string(),
            "--daemon".to_string(),
            "http://127.0.0.1:9999/".to_string(),
            "--inline".to_string(),
        ])
        .expect("parse attach args");
        assert_eq!(extract_session_arg(&parsed).as_deref(), Some("sess-123"));
        assert_eq!(
            extract_daemon_arg(&parsed).as_deref(),
            Some("http://127.0.0.1:9999/")
        );
        assert_eq!(
            extract_daemon_arg(&["--daemon=http://127.0.0.1:7777".to_string()]).as_deref(),
            Some("http://127.0.0.1:7777")
        );
        let repeated = vec![
            "--session".to_string(),
            "old-sess".to_string(),
            "--session=new-sess".to_string(),
            "--daemon".to_string(),
            "http://127.0.0.1:1111/".to_string(),
            "--daemon=http://127.0.0.1:2222/".to_string(),
            "--inline".to_string(),
        ];
        assert_eq!(extract_session_arg(&repeated).as_deref(), Some("new-sess"));
        assert_eq!(
            extract_daemon_arg(&repeated).as_deref(),
            Some("http://127.0.0.1:2222/")
        );
        assert_eq!(
            strip_daemon_args(repeated),
            vec!["--session", "old-sess", "--session=new-sess", "--inline"]
        );
        assert!(parse_attach_args(vec![]).is_err());
    }

    #[test]
    fn worktree_arg_extraction_keeps_optional_name_and_other_flags() {
        let (request, rest) = extract_worktree_arg(&[
            "--worktree".to_string(),
            "review-lane".to_string(),
            "--cwd".to_string(),
            "repo".to_string(),
        ]);
        assert_eq!(request, Some(Some("review-lane".to_string())));
        assert_eq!(rest, vec!["--cwd", "repo"]);
        let (request, rest) =
            extract_worktree_arg(&["--worktree=auto".to_string(), "--json".to_string()]);
        assert_eq!(request, Some(Some("auto".to_string())));
        assert_eq!(rest, vec!["--json"]);
        let (request, rest) =
            extract_worktree_arg(&["--worktree".to_string(), "--cwd".to_string()]);
        assert_eq!(request, Some(None));
        assert_eq!(rest, vec!["--cwd"]);
    }

    #[test]
    fn first_ready_route_skips_unready_and_image_models() {
        let value = json!({"models": [
            {"route": "acme/gpt-vision", "capability": "image", "ready": true},
            {"route": "beta/not-ready", "capability": "chat", "ready": false},
            {"route": "beta/chat-model", "capability": "chat", "ready": true},
        ]});
        assert_eq!(
            first_ready_route(&value).as_deref(),
            Some("beta/chat-model")
        );
        assert_eq!(
            first_ready_route(&json!({"models": []})),
            None,
            "no ready route resolves to nothing rather than a guessed vendor"
        );
    }

    #[test]
    fn parse_attach_args_accepts_positional_and_flag_session_ids() {
        assert_eq!(
            parse_attach_args(vec!["sess-123".to_string(), "--inline".to_string()]).unwrap(),
            vec!["--session", "sess-123", "--inline"]
        );
        assert_eq!(
            parse_attach_args(vec![
                "--resume".to_string(),
                "sess-456".to_string(),
                "--cwd".to_string(),
                "/tmp".to_string()
            ])
            .unwrap(),
            vec!["--session", "sess-456", "--cwd", "/tmp"]
        );
        assert!(parse_attach_args(vec![]).is_err());
        assert!(parse_attach_args(vec!["a".to_string(), "b".to_string()]).is_err());
    }

    #[test]
    fn remote_cwd_accepts_absolute_paths_of_either_os_convention() {
        // The daemon host may be POSIX while the client is Windows and the
        // other way round, so paths absolute under either convention pass.
        assert!(remote_cwd_is_absolute(Path::new("/srv/repo")));
        assert!(remote_cwd_is_absolute(Path::new("C:\\srv\\repo")));
        assert!(remote_cwd_is_absolute(Path::new("C:/srv/repo")));
        assert!(remote_cwd_is_absolute(Path::new(r"\\daemon\srv\repo")));
        assert!(remote_cwd_is_absolute(
            &std::env::current_dir().expect("cwd")
        ));
        // Relative and drive-relative paths stay rejected.
        assert!(!remote_cwd_is_absolute(Path::new("srv/repo")));
        assert!(!remote_cwd_is_absolute(Path::new("C:srv")));
        assert!(!remote_cwd_is_absolute(Path::new(".")));
    }

    #[test]
    fn tui_worktree_cwd_is_canonical_for_local_daemon_and_absolute_for_remote() {
        let dir = tempfile::tempdir().expect("tempdir");
        let args = vec!["--cwd".to_string(), dir.path().display().to_string()];
        assert_eq!(
            resolve_tui_worktree_cwd(&args, false).expect("local cwd"),
            dunce::canonicalize(dir.path()).expect("canonical")
        );
        let relative = vec!["--cwd".to_string(), ".".to_string()];
        assert!(resolve_tui_worktree_cwd(&relative, true).is_err());
        let absolute = vec!["--cwd".to_string(), "/srv/repo".to_string()];
        assert_eq!(
            resolve_tui_worktree_cwd(&absolute, true).expect("remote absolute cwd"),
            PathBuf::from("/srv/repo")
        );
    }

    #[tokio::test]
    async fn tui_worktree_rejects_resume_and_remote_environment_before_posting() {
        use std::sync::{Arc, Mutex};

        let posted: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let app = axum::Router::new()
            .route(
                "/api/v1/environments/active",
                axum::routing::get(|| async { axum::Json(json!({"id": "ssh:dev"})) }),
            )
            .route(
                "/api/v1/worktrees",
                axum::routing::post({
                    let posted = Arc::clone(&posted);
                    move |axum::Json(body): axum::Json<Value>| {
                        let posted = Arc::clone(&posted);
                        async move {
                            posted.lock().expect("posted").push(body);
                            axum::Json(json!({}))
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock");
        let base = format!("http://{}", listener.local_addr().expect("addr"));
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let api = Api::with_base(base).expect("api");

        let resume_args = vec![
            "--worktree=lane".to_string(),
            "--session".to_string(),
            "sess-1".to_string(),
        ];
        let (requested, rest) = extract_worktree_arg(&resume_args);
        let error = prepare_tui_worktree(&api, false, requested, &rest)
            .await
            .expect_err("resume must be rejected");
        assert!(error.contains("--worktree cannot be combined"), "{error}");
        assert!(posted.lock().expect("posted").is_empty());

        let remote_args = vec!["--worktree=lane".to_string()];
        let (requested, rest) = extract_worktree_arg(&remote_args);
        let error = prepare_tui_worktree(&api, false, requested, &rest)
            .await
            .expect_err("remote environment must be rejected");
        assert!(error.contains("requires the local environment"), "{error}");
        assert!(posted.lock().expect("posted").is_empty());
    }

    #[tokio::test]
    async fn tui_worktree_forwards_extracted_name_to_daemon() {
        use std::sync::{Arc, Mutex};

        let posted: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let app = axum::Router::new()
            .route(
                "/api/v1/environments/active",
                axum::routing::get(|| async { axum::Json(json!({"id": "local"})) }),
            )
            .route(
                "/api/v1/worktrees",
                axum::routing::post({
                    let posted = Arc::clone(&posted);
                    move |axum::Json(body): axum::Json<Value>| {
                        let posted = Arc::clone(&posted);
                        async move {
                            posted.lock().expect("posted").push(body);
                            axum::Json(json!({"worktree": {
                                "name": "review-lane",
                                "path": "/tmp/review-lane",
                                "branch": "fcode/review-lane",
                            }}))
                        }
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock");
        let base = format!("http://{}", listener.local_addr().expect("addr"));
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let api = Api::with_base(base).expect("api");

        let dir = tempfile::tempdir().expect("tempdir");
        let args = vec![
            "--worktree=review-lane".to_string(),
            "--cwd".to_string(),
            dir.path().display().to_string(),
        ];
        let (requested, rest) = extract_worktree_arg(&args);
        let forwarded = prepare_tui_worktree(&api, false, requested, &rest)
            .await
            .expect("named worktree");
        let bodies = posted.lock().expect("posted");
        assert_eq!(bodies.len(), 1, "{bodies:?}");
        assert_eq!(bodies[0]["name"], json!("review-lane"), "{bodies:?}");
        assert_eq!(
            bodies[0]["cwd"],
            json!(
                dunce::canonicalize(dir.path())
                    .expect("canonical")
                    .display()
                    .to_string()
            ),
            "{bodies:?}"
        );
        drop(bodies);
        assert!(
            forwarded
                .windows(2)
                .any(|pair| pair[0] == "--cwd" && pair[1] == "/tmp/review-lane"),
            "the TUI must launch inside the created worktree: {forwarded:?}"
        );
    }
}
