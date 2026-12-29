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

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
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
    fcode acp [--protocol 1|2]   Start the ACP server with the real engine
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
    --json             Machine-readable final object
    --output-format <fmt>  text, json, or stream-json (NDJSON events)

SWARM OPTIONS:
    --cwd <PATH>         Workspace (default: current directory)
    --plan-model <ROUTE>  --critic-model <ROUTE>  --worker-model <ROUTE>
    --parallel <1-4>      --no-worktrees
    --json
";

/// Help text for every command group, in the style of the top-level [`HELP`].
/// One shared table answers `--help`, `-h` and `help` for all groups (see
/// [`group_help_preflight`]), so a new group is one row here instead of a
/// per-command parser branch that can drift.
const GROUP_HELP: &[(&str, &str)] = &[
    (
        "skills",
        "\
fcode skills: discover and install pinned skills

USAGE:
    fcode skills <COMMAND>           Without a command: list

COMMANDS:
    list [--json]                    Discovered skills with scope and path
    paths                            Skill roots, most specific first
    install <URL> --pin <SHA> [--version <SEMVER>] [--sha256 <HEX>] [--workspace]
                                     Install from a pinned HTTPS Git source

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "plugins",
        "\
fcode plugins: list, create, install, enable and run plugins

USAGE:
    fcode plugins <COMMAND>          Without a command: list

COMMANDS:
    list [--json]                    Name, scope, on/off, version, description;
                                     broken manifests print path and reason
    create <NAME> [--template tool|middleware|statusline]
                                     Scaffold a plugin in the user plugins dir
    inspect <NAME>                   Parsed manifest and scope as JSON
    install <URL> --pin <SHA> [--version <SEMVER>] [--sha256 <HEX>] [--workspace]
                                     Install from a pinned HTTPS Git source
    enable <NAME>                    Enable a plugin
    disable <NAME>                   Disable a plugin
    reload <NAME>                    Reload a running plugin via the daemon
    run <PLUGIN> <COMMAND> [ARGS]    Execute a plugin command via the daemon

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "commands",
        "\
fcode commands: list and run plugin slash commands

USAGE:
    fcode commands <COMMAND>         Without a command: list

COMMANDS:
    list [--json]                    Commands registered by enabled plugins
    run <COMMAND> [ARGS]             Run a slash command through the daemon

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "connectors",
        "\
fcode connectors: one-click connector templates

USAGE:
    fcode connectors <COMMAND>       Without a command: list

COMMANDS:
    list [--json]                    Templates with their credential variables
    add <NAME> [--scope global|project] [--project <PATH>]
                                     Register a connector template

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "workspaces",
        "\
fcode workspaces: recent, pinned, and remembered workspaces

USAGE:
    fcode workspaces <COMMAND>       Without a command: list

COMMANDS:
    list [--json]                    Remembered workspaces with index and pin
    add <PATH> [--pin]               Remember a workspace
    open <INDEX|PATH>                Open a workspace in the TUI

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "mcp",
        "\
fcode mcp: manage MCP servers, native presets and bridges

USAGE:
    fcode mcp <COMMAND>

COMMANDS:
    list                             Configured servers and their state
    add <NAME> --command <CMD> [--scope global|project] [--project <PATH>]
                                     Register a stdio MCP server
    remove <NAME>                    Forget a configured server
    toggle <NAME>                    Enable or disable a server in place
    inspect <NAME>                   Show one server's configuration
    add-connector <NAME> [--scope global|project] [--project <PATH>]
                                     Register a connector template as a server
    presets                          Native presets shipped with fcode
    bridges                          Planned companion repositories (not shipped)
    install --manifest <PATH> [--version <SEMVER>] [--sha256 <HEX>]
                                     Install a validated third-party manifest
    serve [OPTIONS]                  Run the MCP server (forwards fcode-mcp)

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "providers",
        "\
fcode providers: manage provider routes, keys and the model catalog

USAGE:
    fcode providers [COMMAND]        Without a command: list

COMMANDS:
    list                             Routes, readiness and key counts
    search [QUERY] [--json]          Search the built-in provider catalog
    connect <ID> [--key <KEY> | --key-env <ENV>] [--base-url <URL>]
             [--wire <WIRE>] [--models <A,B>]
                                     Connect a provider (interactive without flags)
    local [--json]                   Probe loopback for OpenAI-compatible servers
    probe                            Alias for local
    keys <PROVIDER_ID>               Which credential sources are set
    test <PROVIDER_ID> [KEY_ID]      Live-check credentials and models
    add --id <ID> --base-url <URL> --api-key <KEY> | --api-key-env <ENV>
        --wire <WIRE> --models <A,B>
                                     Add a custom OpenAI-compatible route
    delete <PROVIDER_ID>             Remove a provider (aliases: remove, disconnect)
    reload                           Ask the daemon to reload provider state

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "memory",
        "\
fcode memory: long-term agent memory

USAGE:
    fcode memory <COMMAND>

COMMANDS:
    remember <CONTENT> [--layer <NAME>]
                                     Store a memory
    search <QUERY>                   Search memories
    list                             List stored memories
    inspect <ID>                     Show one memory with its metadata
    prune                            Delete expired memories

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "notes",
        "\
fcode notes: per-session session notes

USAGE:
    fcode notes <COMMAND>            Without a command: list

COMMANDS:
    list [--session <ID>] [--json]   List notes, all sessions or one
    add <SESSION> <TITLE> [--body <TEXT>] [--json]
                                     Add a note to a session
    delete <SESSION> <NOTE_ID>       Delete one note
    export <SESSION> [--output <PATH>] [--json]
                                     Export a session's notes

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "automations",
        "\
fcode automations: cron-scheduled agent prompts

USAGE:
    fcode automations <COMMAND>      Without a command: list

COMMANDS:
    list                             Configured automations and their state
    plan                             Show the next scheduled runs
    add <CRON> <PROMPT...> [--cwd <PATH>] [--model <ROUTE>]
                                     Add an automation (five-field cron)
    run <ID>                         Trigger one automation now
    toggle <ID>                      Flip the enabled state
    enable <ID>                      Enable an automation
    disable <ID>                     Disable an automation
    remove <ID>                      Delete an automation (alias: delete)

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "schedule",
        "\
fcode schedule: alias for fcode automations

USAGE:
    fcode schedule <COMMAND>         Without a command: list

COMMANDS:
    list, plan, add <CRON> <PROMPT...>, run <ID>, toggle <ID>,
    enable <ID>, disable <ID>, remove <ID>

OPTIONS:
    -h, --help                       Show this help
",
    ),
];

/// Every top-level command the dispatcher accepts. Drives the typo hint in
/// the unknown-command path; kept as data so the hint cannot drift from the
/// dispatch table any more than the dispatch table can drift from help.
const KNOWN_COMMANDS: &[&str] = &[
    "acp",
    "attach",
    "automations",
    "bench",
    "bug-report",
    "commands",
    "connectors",
    "daemon",
    "doctor",
    "mcp",
    "memory",
    "models",
    "notes",
    "plugins",
    "providers",
    "run",
    "schedule",
    "serve",
    "sessions",
    "skills",
    "statusline",
    "swarm",
    "tree",
    "tui",
    "update",
    "upgrade",
    "usage",
    "workspaces",
];

/// Answer a command group's help request centrally: when the first argument
/// is one of `--help`, `-h` or `help` and the command is a group listed in
/// [`GROUP_HELP`], print that group's help and exit successfully. Returns
/// `None` for anything else, so subcommands keep receiving their own
/// arguments and non-group commands keep their current dispatch.
fn group_help_preflight(command: &str, args: &[String]) -> Option<std::process::ExitCode> {
    if !matches!(
        args.first().map(String::as_str),
        Some("--help") | Some("-h") | Some("help")
    ) {
        return None;
    }
    let (_, text) = GROUP_HELP.iter().find(|(name, _)| *name == command)?;
    print!("{text}");
    Some(std::process::ExitCode::SUCCESS)
}

/// Levenshtein edit distance, computed with two rows. Only runs on the
/// unknown-command path against the tiny [`KNOWN_COMMANDS`] list.
fn edit_distance(input: &str, candidate: &str) -> usize {
    let input: Vec<char> = input.chars().collect();
    let candidate: Vec<char> = candidate.chars().collect();
    let mut previous: Vec<usize> = (0..=candidate.len()).collect();
    let mut current = vec![0usize; candidate.len() + 1];
    for (row, head) in input.iter().enumerate() {
        current[0] = row + 1;
        for (column, tail) in candidate.iter().enumerate() {
            let substitution = previous[column] + usize::from(head != tail);
            current[column + 1] = substitution
                .min(current[column] + 1)
                .min(previous[column + 1] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[candidate.len()]
}

/// The known command closest to a typo, when it is close enough to be the
/// likely intent. Short words tolerate a single edit; longer ones two, which
/// catches `plugin` -> `plugins` without guessing for unrelated words.
fn closest_command(input: &str) -> Option<&'static str> {
    let budget = if input.chars().count() >= 5 { 2 } else { 1 };
    KNOWN_COMMANDS
        .iter()
        .map(|candidate| (edit_distance(input, candidate), *candidate))
        .filter(|(distance, _)| *distance <= budget)
        .min()
        .map(|(_, candidate)| candidate)
}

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
    if let Some(code) = group_help_preflight(&command, &args) {
        return code;
    }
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
            match closest_command(other) {
                Some(suggestion) => eprintln!(
                    "fcode: unknown command `{other}`; did you mean `{suggestion}`? try --help"
                ),
                None => eprintln!("fcode: unknown command `{other}`; try --help"),
            }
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

fn run_tui(args: Vec<String>) -> Result<(), String> {
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    let explicit_daemon = extract_daemon_arg(&args);
    let url = if let Some(explicit) = explicit_daemon {
        let api = Api::with_base(explicit.trim_end_matches('/').to_string())?;
        if !runtime.block_on(api.health()) {
            return Err(format!("daemon at `{}` is not reachable", api.base));
        }
        api.base
    } else {
        runtime.block_on(async { ensure_daemon().await.map(|api| api.base) })?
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
        .stdout(log.try_clone().map_err(|error| error.to_string())?)
        .stderr(log);
    #[cfg(unix)]
    command
        .arg("--socket")
        .arg(data.join("ipc").join("fcode.sock"));
    command.spawn().map_err(|error| {
        format!("daemon is offline and cannot be started ({error}); run `fcode-daemon` manually")
    })?;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if api.health().await {
            return Ok(api);
        }
    }
    Err("daemon did not become healthy; see ~/.local/share/fcode/daemon.log".to_string())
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
    fn every_group_answers_help_in_every_spelling() {
        for (group, text) in GROUP_HELP {
            assert!(
                text.starts_with(&format!("fcode {group}: ")),
                "help for {group} must open with its own invocation"
            );
            assert!(
                text.contains(&format!("USAGE:\n    fcode {group} ")),
                "help for {group} must show usage in the top-level style"
            );
            assert!(
                text.contains("-h, --help"),
                "help for {group} must list the help option"
            );
            for spelling in ["--help", "-h", "help"] {
                let code = group_help_preflight(group, &[spelling.to_string()])
                    .unwrap_or_else(|| panic!("fcode {group} {spelling} must answer with help"));
                assert_eq!(
                    code,
                    std::process::ExitCode::SUCCESS,
                    "fcode {group} {spelling} must exit successfully"
                );
            }
        }
    }

    #[test]
    fn help_preflight_leaves_real_arguments_to_the_groups() {
        // Subcommand arguments and non-group commands must still reach the
        // existing dispatch untouched; only a leading help token intercepts.
        assert!(
            group_help_preflight("plugins", &["list".to_string(), "--json".to_string()]).is_none()
        );
        assert!(group_help_preflight("models", &["--help".to_string()]).is_none());
        assert!(group_help_preflight("run", &["fix the flaky test".to_string()]).is_none());
    }

    #[test]
    fn typo_hint_points_at_the_closest_command() {
        assert_eq!(closest_command("plugin"), Some("plugins"));
        assert_eq!(closest_command("comands"), Some("commands"));
        assert_eq!(closest_command("skils"), Some("skills"));
        assert_eq!(closest_command("workspace"), Some("workspaces"));
        assert_eq!(closest_command("zzz-nothing"), None);
    }
}
