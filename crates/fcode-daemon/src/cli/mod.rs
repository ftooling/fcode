// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Unified `fcode` CLI submodules.

mod automations;
mod extensions;
mod notes;
mod ops;
mod packs;
mod providers;
mod remote;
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
    fcode providers [COMMAND]    list, search, connect, local, keys, test, add, delete, reload, sync
    fcode sessions               List sessions
    fcode remote <COMMAND>       pair, devices, revoke paired remote devices
    fcode notes <COMMAND>        list, add, delete, export per-session notes
    fcode memory <COMMAND>       remember, search, list, inspect, prune
    fcode automations <COMMAND>  list, plan, add, run, toggle, enable, disable, remove
    fcode schedule <COMMAND>     Alias for automations
    fcode skills <COMMAND>       Discover or install pinned skills
    fcode plugins <COMMAND>      list, create, inspect, install, enable, disable, reload, run
    fcode packs <COMMAND>        Search, inspect, install, update, remove signed vertical packs
    fcode commands <COMMAND>     list and run plugin slash commands
    fcode usage [--json|--otlp]  Show local telemetry & usage summary or export OTLP
    fcode statusline [OPTIONS]   Render compact Clawd-grade companion statusline
    fcode connectors <COMMAND>   Show one-click connector templates
    fcode workspaces <COMMAND>   Recent, pinned, and remembered workspaces
    fcode tree                   List fcode git worktrees
    fcode worktree <COMMAND>     create, list, inspect, diff, patch, apply, remove
    fcode bench [--json]         Run reproducible local micro-benchmarks
    fcode doctor [--redact] [--fix] Diagnose or repair credentials, daemon, data dir
    fcode bug-report [--json]    Generate a PII-scrubbed GitHub issue draft
    fcode update [--check|--yes] Check and verify GitHub Releases updates
    fcode help [COMMAND]         Print this help, or the help of a command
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

/// Help text for the top-level commands, in the style of [`HELP`]. One shared
/// table answers `--help`, `-h` and `help` (see [`group_help_preflight`]), so
/// a new command is one row here instead of a per-command parser branch that
/// can drift. Free-text groups still take `help` as input
/// ([`FREE_TEXT_GROUPS`]); `daemon` and `serve` forward help to the sibling
/// `fcode-daemon` binary, which owns their option text.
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
    // `plugins panel-demo` (see `extensions.rs`) prints fixed sample panel
    // payloads for panel-contract checks; it is an internal demo and stays
    // out of this user-facing command list on purpose.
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
                                     (default template: statusline)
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
        "packs",
        "\
fcode packs: search, inspect, install, update and remove signed vertical packs

USAGE:
    fcode packs <COMMAND>            Without a command: search

COMMANDS:
    search [QUERY] [--category <CAT>]
                                     Search a verified signed pack catalog
    info <NAME>                      Show one pack entry from the catalog
    install <NAME> [--enable]        Install a pinned pack, disabled by default
    update <NAME> [--yes]            Re-pin an installed pack to the catalog commit
    remove <NAME>                    Remove an installed pack and clear its state

OPTIONS:
    --catalog <PATH>                 Catalog JSON file
    --signature <PATH>               Detached Ed25519 signature file
    --pubkey <HEX|PATH>              Public key override (default: official key)
    --json                           Machine-readable output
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
                                     (default scope: global)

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
    fcode mcp --preset <NAME>        Run one native preset (forwarded to fcode-mcp)
    fcode mcp --list-presets         List native presets (forwarded to fcode-mcp)

COMMANDS:
    list                             Configured servers and their state
    add <NAME> --command <CMD> [--scope global|project] [--project <PATH>]
                                     Register a stdio MCP server
                                     (default scope: global; project scope
                                     requires --project <PATH>)
    remove <NAME>                    Forget a configured server
    toggle <NAME>                    Enable or disable a server in place
    inspect <NAME>                   Show one server's configuration
    add-connector <NAME> [--scope global|project] [--project <PATH>]
                                     Register a connector template as a server
                                     (default scope: global)
    presets                          Native presets shipped with fcode
    bridges                          Planned companion repositories (not shipped)
    install <PRESET>                 Install a native preset by name
    install --manifest <PATH> [--version <SEMVER>] [--sha256 <HEX>]
                                     Install a validated third-party manifest;
                                     --version and --sha256 require --manifest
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
             [--wire <WIRE>] [--models <A,B>] [--test|--no-test] [--json]
                                     Connect a provider (interactive without
                                     flags; aliases: --api-key, --api-key-env)
    local [--json]                   Probe loopback for OpenAI-compatible servers
    probe                            Alias for local
    keys <PROVIDER_ID>               Which credential sources are set
    test <PROVIDER_ID> [KEY_ID]      Live-check credentials and models
    add --id <ID> --base-url <URL> --models <A,B>
        [--api-key <KEY> | --api-key-env <ENV>] [--wire <WIRE>]
                                     Add a custom OpenAI-compatible route
                                     (--wire default: openai_chat; key alias: --key)
    delete <PROVIDER_ID>             Remove a provider (aliases: remove, disconnect)
    reload                           Ask the daemon to reload provider state
    sync [--url <URL>] [--reset] [--json]
                                     Fetch and cache the models.dev catalog
                                     (--reset removes the runtime cache)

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
                                     Store a memory (default layer: semantic)
    search <QUERY>                   Search memories
    list [LAYER]                     List stored memories
                                     (default layer: semantic)
    inspect <ID>                     Show one memory with its metadata
    prune [--layer <NAME>] --yes     Delete a whole memory layer
                                     (default layer: working; --yes is required)

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "remote",
        "\
fcode remote: pair, list, and revoke remote devices

USAGE:
    fcode remote <COMMAND>           Without a command: list devices

COMMANDS:
    pair [--scope read|prompt|approval] [--ttl <SECONDS>]
         [--endpoint <ADDR>] [--label <NAME>] [--json]
                                     Create a one-time pairing link and a
                                     separate 8-digit code (TTL 30..900s,
                                     default 300s)
    devices [--json]                 List paired devices with scope and state
                                     (alias: list, ls)
    revoke <DEVICE_ID> [--json]      Revoke a device immediately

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
    list [--session <ID>] [--json]   List notes, all sessions or one (alias: ls)
    add <SESSION> <TITLE> [--body <TEXT>] [--json]
                                     Add a note to a session
    delete <SESSION> <NOTE_ID>       Delete one note (alias: rm)
    export <SESSION> [--output|-o <PATH>] [--json]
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
    plan <DESCRIPTION...>            Draft an automation from a natural-language
                                     description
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
    list, plan <DESCRIPTION...>, add <CRON> <PROMPT...> [--cwd <PATH>]
        [--model <ROUTE>], run <ID>, toggle <ID>, enable <ID>, disable <ID>,
        remove <ID> (alias: delete)

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "run",
        "\
fcode run: run one real agent turn

USAGE:
    fcode run <PROMPT...> [OPTIONS]

OPTIONS:
    --cwd <PATH>                     Workspace (default: current directory)
    --model <ROUTE>                  Provider/model (default: FCODE_MODEL or
                                     first ready model)
    --max-steps <N>                  Agent step budget per turn (4..512, default 64)
    --runtime-mode <mode>            auto-accept-edits (default), auto, or
                                     full-access (approval-required needs the TUI)
    --worktree [NAME]                Isolate this turn in a git worktree (name optional)
    --json                           Machine-readable final object
    --output-format <fmt>            text, json, or stream-json (NDJSON events)
    -h, --help                       Show this help (a bare help word is the prompt)
",
    ),
    (
        "swarm",
        "\
fcode swarm: orchestrate a plan/critic/worker swarm

USAGE:
    fcode swarm <GOAL...> [OPTIONS]

OPTIONS:
    --cwd <PATH>                     Workspace (default: current directory)
    --plan-model <ROUTE>             --critic-model <ROUTE>  --worker-model <ROUTE>
    --parallel <1-4>                 --no-worktrees
    --json                           Machine-readable final object
    -h, --help                       Show this help (a bare help word is the goal)
",
    ),
    (
        "attach",
        "\
fcode attach: attach the TUI live to a running daemon session

USAGE:
    fcode attach <SESSION_ID> [OPTIONS]

OPTIONS:
    --session <ID>                   Session id instead of a positional (alias: --resume)
    --cwd <PATH>                     Workspace to attach in
    --daemon <URL>                   Daemon URL instead of the auto-started one
    --inline                         Compact inline viewport instead of the full TUI
    -h, --help                       Show this help
",
    ),
    (
        "sessions",
        "\
fcode sessions: list sessions from the daemon

USAGE:
    fcode sessions                   List sessions known to the daemon
    fcode sessions show <ID>         Show one session and its verification status

OPTIONS:
    --json                           Machine-readable object for `sessions show`
    -h, --help                       Show this help
",
    ),
    (
        "models",
        "\
fcode models: show the strict model allowlist

USAGE:
    fcode models                     Show the strict model allowlist
    (no options; daemon-backed)

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "usage",
        "\
fcode usage: local telemetry & usage summary

USAGE:
    fcode usage [OPTIONS]

OPTIONS:
    --json                           Machine-readable summary
    --otlp                           Export collected OTLP spans instead
    -h, --help                       Show this help
",
    ),
    (
        "doctor",
        "\
fcode doctor: diagnose credentials, daemon, and data dir

USAGE:
    fcode doctor [OPTIONS]

OPTIONS:
    --redact                         Scrub paths and details from the report
    --fix                            Propose and apply safe local repairs
    --yes                            Apply --fix repairs without prompting
    --json                           Machine-readable --fix report
    -h, --help                       Show this help
",
    ),
    (
        "bench",
        "\
fcode bench: run reproducible local micro-benchmarks

USAGE:
    fcode bench [OPTIONS]

OPTIONS:
    --json                           Machine-readable results
    -h, --help                       Show this help
",
    ),
    (
        "bug-report",
        "\
fcode bug-report: generate a PII-scrubbed GitHub issue draft

USAGE:
    fcode bug-report [OPTIONS]

OPTIONS:
    --title <TEXT>                   Issue title override
    --notes <TEXT>                   Extra notes for the draft
    --json                           Machine-readable draft
    -h, --help                       Show this help
",
    ),
    (
        "statusline",
        "\
fcode statusline: render the compact companion statusline

USAGE:
    fcode statusline [OPTIONS]

OPTIONS:
    --state <NAME>                   Mascot state (default: idle)
    --tick <N>                       Animation tick (default: 0)
    --label <TEXT>                   Status text (default: fcode ready)
    --json                           Machine-readable payload
    --ascii                          Monochrome rendering (also honours NO_COLOR)
    -h, --help                       Show this help
",
    ),
    (
        "tree",
        "\
fcode tree: list fcode git worktrees

USAGE:
    fcode tree                       List worktrees of this repository
    (no options)

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "worktree",
        "\
fcode worktree: create, inspect and apply isolated git worktrees

USAGE:
    fcode worktree <COMMAND>         Create and review an isolated git worktree

COMMANDS:
    create [NAME] [--base <REV>]     New worktree and branch from a base (alias: add)
    list                             Worktrees with branch and status (alias: ls)
    inspect <NAME>                   Status, HEAD and changed files (alias: status)
    diff <NAME>                      Review diff with its patch digest
    patch <NAME> [--output <PATH>]   Write exact patch bytes (default: stdout)
    apply <NAME> --digest <SHA256> --yes
                                     Apply the reviewed patch to the repository (requires --yes)
    remove <NAME> [--force]          Delete a worktree and its branch (aliases: rm, delete)

OPTIONS:
    --cwd <PATH>                     Repository (default: current directory)
    --base <REV>                     Base revision for create (default: HEAD)
    --output, -o <PATH>              Write the patch to a file (patch)
    --digest <SHA256>                Reviewed patch digest (apply, required with --yes)
    --yes, --approve                 Confirm applying the patch named by --digest (apply)
    --force                          Remove a dirty, unreadable or unmerged worktree (remove)
    --json                           Machine-readable JSON output
    -h, --help                       Show this help
",
    ),
    (
        "worktrees",
        "\
fcode worktrees: alias for fcode worktree

USAGE:
    fcode worktrees <COMMAND>        Same commands as fcode worktree

COMMANDS:
    create [NAME], list, inspect <NAME>, diff <NAME>,
        patch <NAME> [--output <PATH>], apply <NAME> --digest <SHA256>
        --yes, remove <NAME> [--force]

OPTIONS:
    -h, --help                       Show this help
",
    ),
    (
        "acp",
        "\
fcode acp: start the ACP server with the real engine

USAGE:
    fcode acp [OPTIONS]

OPTIONS:
    --protocol <1|2>                 ACP protocol version (default: 1)
    -h, --help                       Show this help
",
    ),
    (
        "tui",
        "\
fcode tui: start the interactive TUI

USAGE:
    fcode tui [OPTIONS]              Start the TUI in the current workspace

OPTIONS:
    --cwd <PATH>                     Workspace for a new session
    --model <ROUTE>                  Model for a new session
    --session <ID>                   Resume a session (alias: --resume)
    --daemon <URL>                   Daemon URL instead of the auto-started one
    --inline                         Compact inline viewport instead of the full screen
    --worktree [NAME]                Isolate the session in a git worktree (name optional;
                                     not with --session or --resume)
    -h, --help                       Show this help
",
    ),
    (
        "update",
        "\
fcode update: check and verify GitHub Releases updates

USAGE:
    fcode update [OPTIONS]           Alias: fcode upgrade

OPTIONS:
    --check                          Only check; never download
    --yes                            Confirm the download when an update is available
    --json                           Machine-readable check result
    --channel <stable|preview>       Update channel. Precedence: explicit
                                     --channel/--preview, nonblank FCODE_CHANNEL,
                                     saved update_channel setting, then stable
    --preview                        Shorthand for --channel preview
    --stable                         Shorthand for --channel stable
    -h, --help                       Show this help
",
    ),
    (
        "upgrade",
        "\
fcode upgrade: alias for fcode update

USAGE:
    fcode upgrade [OPTIONS]          Same options as fcode update

OPTIONS:
    --check, --yes, --json           See fcode update --help
    --channel <stable|preview>       See fcode update --help
    --preview, --stable              See fcode update --help
    -h, --help                       Show this help
",
    ),
    (
        "help",
        "\
fcode help: print the general help, or the help of one command

USAGE:
    fcode help                       Same text as fcode --help
    fcode help <COMMAND>             Help for that command

OPTIONS:
    -h, --help                       Show this help
",
    ),
];

/// Every top-level command the dispatcher accepts. Drives the typo hint in
/// the unknown-command path, and the tests pin it to both the dispatch arms
/// (`known_commands_match_the_dispatcher_arms`) and the help rows
/// (`every_known_command_has_a_help_answer`), so no table can drift silently.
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
    "help",
    "mcp",
    "memory",
    "models",
    "notes",
    "packs",
    "plugins",
    "providers",
    "remote",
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
    "worktree",
    "worktrees",
];

/// Free-text command groups: their first positional argument is prose, so
/// `fcode run help me` or `fcode swarm help with X` must stay a prompt or a
/// goal. Only a leading `--help` or `-h` answers with help for these rows.
const FREE_TEXT_GROUPS: &[&str] = &["run", "swarm"];

/// Index from which a group forwards its arguments verbatim to another
/// program, so their `--help` belongs to that program and not to fcode.
/// `mcp serve`/`--preset`/`--list-presets` hand everything to fcode-mcp from
/// the first token; `plugins run` and `commands run` forward the plugin
/// command and its arguments after the routing name (the plugin,
/// respectively the slash-command, token).
fn forwarded_args_start(command: &str, args: &[String]) -> Option<usize> {
    let first = args.first().map(String::as_str)?;
    match command {
        "mcp" if matches!(first, "serve" | "--preset" | "--list-presets") => Some(1),
        "plugins" | "commands" if first == "run" => Some(2),
        _ => None,
    }
}

/// Whether the arguments ask for help: `--help` or `-h` at any position of
/// the group's own arguments, or the bare word `help` as the first argument
/// (never for free-text groups). Scanning stops at a `--` separator and at
/// arguments forwarded to another program ([`forwarded_args_start`], clamped
/// to the arguments that are present, so a routing word alone scans
/// nothing), so a `--help` behind `--`, or one the target program owns, is
/// not intercepted here. Anywhere else a help flag is a help request, even
/// in an option-value position: this preflight cannot consult the group's
/// own parser, and a table of value-taking options drifts from it
/// (`workspaces add . --pin` treats `--pin` as a boolean, so it was already
/// wrong). The `--` separation is this scan's own rule; whether literal text
/// behind it survives depends on the group's parser, and `statusline` and
/// `notes` have no separator at all, so a literal `--help` as a statusline
/// label or note text is given up on purpose. Free-text groups only look at
/// the first argument.
fn args_ask_for_help(command: &str, args: &[String]) -> bool {
    let Some(first) = args.first().map(String::as_str) else {
        return false;
    };
    if FREE_TEXT_GROUPS.contains(&command) {
        return matches!(first, "--help" | "-h");
    }
    if first == "help" {
        return true;
    }
    let limit = forwarded_args_start(command, args)
        .unwrap_or(args.len())
        .min(args.len());
    args[..limit]
        .iter()
        .map(String::as_str)
        .take_while(|arg| *arg != "--")
        .any(|arg| matches!(arg, "--help" | "-h"))
}

/// Answer a command's help request centrally: when the arguments ask for
/// help (see [`args_ask_for_help`]) and the command has a [`GROUP_HELP`]
/// row, print that row and exit successfully, doing nothing else. Returns
/// `None` for anything else, so subcommands keep receiving their own
/// arguments and undispatched names keep the unknown-command path. `daemon`
/// and `serve` answer from their own binary instead (see the dispatch arm).
fn group_help_preflight(command: &str, args: &[String]) -> Option<std::process::ExitCode> {
    let (_, text) = GROUP_HELP.iter().find(|(name, _)| *name == command)?;
    if !args_ask_for_help(command, args) {
        return None;
    }
    print!("{text}");
    Some(std::process::ExitCode::SUCCESS)
}

/// What `fcode help [COMMAND]` answers with.
#[derive(Debug, PartialEq)]
enum HelpReply {
    /// Text to print: [`HELP`] for the bare invocation, the [`GROUP_HELP`]
    /// row of the named command otherwise.
    Text(&'static str),
    /// `daemon` and `serve` print their own help from the sibling binary.
    DaemonSibling,
    /// No command of that name; the string is the error, shared with the
    /// dispatch fallback.
    Unknown(String),
}

/// The `fcode help [COMMAND]` answer, decided without printing or spawning
/// so tests can pin it: the bare invocation prints exactly the text of
/// `fcode --help`, `fcode help <command>` prints that command's row,
/// `daemon` and `serve` keep answering from their own binary, and an
/// unknown topic fails like an unknown command.
fn help_reply(topic: Option<&str>) -> HelpReply {
    match topic {
        None => HelpReply::Text(HELP),
        Some("daemon" | "serve") => HelpReply::DaemonSibling,
        Some(name) => GROUP_HELP.iter().find(|(row, _)| *row == name).map_or_else(
            || HelpReply::Unknown(unknown_command_error(name)),
            |(_, text)| HelpReply::Text(text),
        ),
    }
}

/// The unknown-command error, shared by the dispatch fallback and
/// `fcode help <unknown topic>`; the caller prefixes it with `fcode: `.
fn unknown_command_error(name: &str) -> String {
    if name == "extensions" {
        return "unknown command `extensions`; use `fcode plugins list` instead (run `fcode plugins --help`)"
            .to_string();
    }
    match closest_command(name) {
        Some(suggestion) => {
            format!("unknown command `{name}`; did you mean `{suggestion}`? try --help")
        }
        None => format!("unknown command `{name}`; try --help"),
    }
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
/// likely intent. Words of one or two letters are never guessed; three to
/// five tolerate one edit and six or more two; and every candidate must
/// share the first letter. That keeps `cp`, `ui`, `ap`, `fetch` and `start`
/// from guessing, while `plugin` -> `plugins` and `skils` -> `skills` stay.
fn closest_command(input: &str) -> Option<&'static str> {
    let letters = input.chars().count();
    if letters < 3 {
        return None;
    }
    let budget = if letters >= 6 { 2 } else { 1 };
    let head = input.chars().next();
    KNOWN_COMMANDS
        .iter()
        .filter(|candidate| candidate.chars().next() == head)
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
        "daemon" | "serve" => {
            // The sibling daemon binary owns this command's help text, so
            // `--help` and `-h` are forwarded untouched; a leading bare
            // `help` becomes `--help` so it answers too, never starts a server.
            let mut forwarded = args;
            if forwarded.first().is_some_and(|arg| arg == "help") {
                forwarded[0] = "--help".to_string();
            }
            exit(exec_sibling("fcode-daemon", &forwarded))
        }
        "acp" => exit(ops::run_acp(args)),
        "mcp" => exit(extensions::cmd_mcp(args)),
        "models" => exit(run_async(providers::cmd_models(args))),
        "providers" => exit(run_async(providers::cmd_providers(args))),
        "sessions" => exit(run_async(session::cmd_sessions(args))),
        "remote" => exit(remote::cmd_remote(args)),
        "notes" => exit(run_async(notes::cmd_notes(args))),
        "memory" => exit(run_async(session::cmd_memory(args))),
        "automations" | "schedule" => exit(run_async(automations::cmd_automations(args))),
        "skills" => exit(extensions::cmd_skills(args)),
        "plugins" => exit(extensions::cmd_plugins(args)),
        "packs" => exit(packs::cmd_packs(args)),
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
        "help" => match help_reply(args.first().map(String::as_str)) {
            HelpReply::Text(text) => {
                print!("{text}");
                std::process::ExitCode::SUCCESS
            }
            // daemon and serve answer from their own binary (see their arm).
            HelpReply::DaemonSibling => exit(exec_sibling("fcode-daemon", &["--help".to_string()])),
            HelpReply::Unknown(error) => exit(Err(error)),
        },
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
        other if directory_launch_target(other, Path::new(".")).is_some() => {
            let mut tui_args = vec!["--cwd".to_string(), other.to_string()];
            tui_args.extend(args);
            exit(run_tui(tui_args))
        }
        other => exit(Err(unknown_command_error(other))),
    }
}

/// Whether an unmatched top-level word should launch the TUI in that
/// directory. The removed `extensions` command is rejected before the
/// directory check so a stray `extensions/` directory cannot mask its
/// migration guidance, while other existing directories keep working.
fn directory_launch_target<'a>(command: &'a str, cwd: &Path) -> Option<&'a str> {
    (command != "extensions" && cwd.join(command).is_dir()).then_some(command)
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
            .block_on(async {
                api.get(&format!("/api/v1/sessions/{}", path_segment(&session_id)?))
                    .await
            })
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

/// Encode an id as exactly one path segment.
///
/// Ids can be user input, and a raw `/`, `?`, or `#` would address a different
/// daemon route. Dot segments are refused instead: URL parsers resolve even
/// `%2E%2E` as `..`, so encoding cannot keep them in place.
pub(super) fn path_segment(id: &str) -> Result<String, String> {
    if matches!(id, "." | "..") {
        return Err(format!("invalid id `{id}`"));
    }
    Ok(urlencode(id))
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
    fn path_segment_keeps_an_id_in_one_segment() {
        for (id, segment) in [
            ("019b0000-0000-7000", "019b0000-0000-7000"),
            ("a/b", "a%2Fb"),
            ("a?b", "a%3Fb"),
            ("a#b", "a%23b"),
            ("a%2Fb", "a%252Fb"),
            ("../a", "..%2Fa"),
            ("...", "..."),
        ] {
            assert_eq!(path_segment(id).as_deref(), Ok(segment));
        }
        for id in [".", ".."] {
            assert_eq!(path_segment(id), Err(format!("invalid id `{id}`")));
        }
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

    /// `daemon` and `serve` answer `--help`, `-h` and (via a rewrite in the
    /// dispatch arm) `help` by forwarding to the sibling `fcode-daemon`
    /// binary, which prints its own help and exits without starting a
    /// server; their option text lives in that binary, so they intentionally
    /// have no GROUP_HELP row.
    const HELP_FORWARDED_COMMANDS: &[&str] = &["daemon", "serve"];

    #[test]
    fn every_command_answers_help_in_every_spelling() {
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
            let free_text = FREE_TEXT_GROUPS.contains(group);
            for spelling in ["--help", "-h", "help"] {
                let code = group_help_preflight(group, &[spelling.to_string()]);
                if free_text && spelling == "help" {
                    assert!(
                        code.is_none(),
                        "fcode {group} help is free-text input, not a help request"
                    );
                    continue;
                }
                assert_eq!(
                    code.unwrap_or_else(|| panic!(
                        "fcode {group} {spelling} must answer with help"
                    )),
                    std::process::ExitCode::SUCCESS,
                    "fcode {group} {spelling} must exit successfully"
                );
            }
        }
    }

    #[test]
    fn help_preflight_leaves_real_arguments_to_the_groups() {
        // Subcommand arguments and free-text prompts must still reach the
        // existing dispatch untouched; only help tokens intercept.
        assert!(
            group_help_preflight("plugins", &["list".to_string(), "--json".to_string()]).is_none()
        );
        assert!(
            group_help_preflight("memory", &["prune".to_string(), "--yes".to_string()]).is_none()
        );
        assert!(group_help_preflight("notes", &["add".to_string(), "sess".to_string()]).is_none());
        assert!(group_help_preflight("run", &["fix the flaky test".to_string()]).is_none());
        assert!(group_help_preflight("run", &["help".to_string(), "me".to_string()]).is_none());
        assert!(group_help_preflight("swarm", &["help".to_string(), "me".to_string()]).is_none());
        assert!(group_help_preflight("notes", &["--session".to_string()]).is_none());
        // Non-commands are untouched by the preflight.
        assert!(group_help_preflight("zzz-nothing", &["--help".to_string()]).is_none());
    }

    #[test]
    fn help_flags_answer_from_any_own_argument_position() {
        // (command, arguments, must answer with group help)
        let cases: &[(&str, &[&str], bool)] = &[
            // The bug this pins: --help was passed on as a positional value.
            ("providers", &["delete", "--help"], true),
            ("memory", &["prune", "--yes", "-h"], true),
            ("mcp", &["add", "srv", "--help"], true),
            ("notes", &["delete", "sess", "note-1", "--help"], true),
            // A destructive subcommand with --help answers help and never
            // reaches the group parser, so it does nothing.
            ("worktree", &["remove", "lane", "--help"], true),
            ("worktrees", &["delete", "lane", "-h"], true),
            // A `--` separator ends the group's own arguments; the help
            // word behind it is data.
            ("notes", &["list", "--", "--help"], false),
            // Free text: only the first argument can ask for help.
            ("run", &["--help"], true),
            ("run", &["fix", "--help"], false),
            ("swarm", &["-h"], true),
            ("swarm", &["ship", "-h"], false),
            // Forwarded to another program: help belongs to fcode-mcp or
            // to the plugin, never to the fcode group table.
            ("mcp", &["serve", "--help"], false),
            ("mcp", &["--list-presets", "--help"], false),
            ("plugins", &["run", "demo", "greet", "--help"], false),
            // The routing word with nothing behind it: the forwarding index
            // is clamped to the arguments present, so the scan is empty
            // instead of slicing past the end, and the missing name stays
            // the group parser's error.
            ("plugins", &["run"], false),
            ("commands", &["run"], false),
            // A help flag answers even behind an option. This preflight
            // cannot consult the group's own parser, and a table of
            // value-taking options drifts from it: `workspaces add . --pin`
            // treats `--pin` as a boolean, so the old table was already
            // wrong. A literal `--help` as an option value is given up on
            // purpose: only this scan stops at `--`, and `statusline` and
            // `notes` have no separator their parsers honour.
            ("mcp", &["add", "srv", "--command", "--help"], true),
            ("notes", &["export", "sess", "--output", "--help"], true),
            ("workspaces", &["add", ".", "--pin", "--help"], true),
            // A bare help word answers only as the first argument.
            ("providers", &["help"], true),
            ("providers", &["delete", "help"], false),
        ];
        for (command, args, answers_help) in cases {
            let args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
            let code = group_help_preflight(command, &args);
            if *answers_help {
                assert_eq!(
                    code,
                    Some(std::process::ExitCode::SUCCESS),
                    "fcode {command} {args:?} must answer with group help"
                );
            } else {
                assert_eq!(
                    code, None,
                    "fcode {command} {args:?} must reach the group parser untouched"
                );
            }
        }
    }

    #[test]
    fn help_command_prints_general_help_or_the_named_command_row() {
        // `fcode help` answers with exactly the text of `fcode --help`.
        match help_reply(None) {
            HelpReply::Text(text) => assert_eq!(text, HELP),
            other => panic!("fcode help must answer with the top-level text, got {other:?}"),
        }
        // `fcode help <command>` answers with that command's row, every row.
        for &(name, row) in GROUP_HELP {
            match help_reply(Some(name)) {
                HelpReply::Text(text) => assert_eq!(text, row, "fcode help {name}"),
                other => panic!("fcode help {name} must answer with its row, got {other:?}"),
            }
        }
        // The daemon-forwarded commands keep answering from their own binary.
        assert_eq!(help_reply(Some("daemon")), HelpReply::DaemonSibling);
        assert_eq!(help_reply(Some("serve")), HelpReply::DaemonSibling);
        // An unknown topic fails like an unknown command, with the hint.
        match help_reply(Some("plugns")) {
            HelpReply::Unknown(error) => {
                assert_eq!(
                    error,
                    "unknown command `plugns`; did you mean `plugins`? try --help"
                )
            }
            other => panic!("fcode help plugns must be rejected, got {other:?}"),
        }
        match help_reply(Some("zzz-nothing")) {
            HelpReply::Unknown(error) => {
                assert_eq!(error, "unknown command `zzz-nothing`; try --help")
            }
            other => panic!("fcode help zzz-nothing must be rejected, got {other:?}"),
        }
    }

    #[test]
    fn extensions_command_error_points_at_plugins() {
        assert_eq!(
            unknown_command_error("extensions"),
            "unknown command `extensions`; use `fcode plugins list` instead (run `fcode plugins --help`)"
        );
        match help_reply(Some("extensions")) {
            HelpReply::Unknown(error) => assert!(
                error.contains("fcode plugins"),
                "fcode help extensions must point at plugins: {error}"
            ),
            other => panic!("fcode help extensions must be rejected, got {other:?}"),
        }
    }

    #[test]
    fn extensions_guidance_wins_over_a_matching_directory_while_other_directories_launch() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("extensions")).expect("extensions dir");
        std::fs::create_dir(dir.path().join("project")).expect("project dir");
        assert_eq!(
            directory_launch_target("extensions", dir.path()),
            None,
            "a stray extensions directory must not mask the removal guidance"
        );
        assert_eq!(
            directory_launch_target("project", dir.path()),
            Some("project"),
            "an actual workspace directory must still launch"
        );
        assert_eq!(directory_launch_target("missing", dir.path()), None);
    }

    #[test]
    fn typo_hint_points_at_the_closest_command() {
        assert_eq!(closest_command("plugin"), Some("plugins"));
        assert_eq!(closest_command("comands"), Some("commands"));
        assert_eq!(closest_command("skils"), Some("skills"));
        assert_eq!(closest_command("workspace"), Some("workspaces"));
        assert_eq!(closest_command("zzz-nothing"), None);
    }

    #[test]
    fn distant_typos_are_not_guesses() {
        // One or two letters never guess, and five-letter words get only one
        // edit, so these used-to-be false guesses stay silent.
        assert_eq!(closest_command("cp"), None);
        assert_eq!(closest_command("ui"), None);
        assert_eq!(closest_command("ap"), None);
        assert_eq!(closest_command("fetch"), None);
        assert_eq!(closest_command("start"), None);
    }

    #[test]
    fn known_commands_match_the_dispatcher_arms() {
        // Every literal arm of the main dispatch match is either a known
        // command or a top-level flag, in both directions: a new arm needs a
        // KNOWN_COMMANDS row (which then needs a help row), and a row without
        // an arm is dead weight. Parsed from this file's own source because a
        // match statement is not introspectable at runtime.
        let source = include_str!("mod.rs");
        let mut arms: Vec<&str> = Vec::new();
        let mut in_match = false;
        for line in source.lines() {
            if !in_match {
                in_match = line.trim_start().starts_with("match command.as_str() {");
                continue;
            }
            if line.trim_end() == "    }" {
                break;
            }
            let trimmed = line.trim_start();
            if let Some(pattern) = trimmed
                .strip_prefix('"')
                .and_then(|rest| rest.split_once("=>"))
                .map(|(pattern, _)| pattern)
            {
                arms.extend(
                    pattern
                        .split('|')
                        .map(|part| part.trim().trim_matches('"'))
                        .filter(|part| !part.is_empty()),
                );
            }
        }
        assert!(
            !arms.is_empty(),
            "the dispatch match in main_entry was not found"
        );
        const TOP_LEVEL_FLAGS: &[&str] = &["--version", "-V", "-h", "--help"];
        let dispatch: std::collections::BTreeSet<&str> = arms
            .iter()
            .filter(|arm| !TOP_LEVEL_FLAGS.contains(arm))
            .copied()
            .collect();
        assert_eq!(
            dispatch.len(),
            arms.iter()
                .filter(|arm| !TOP_LEVEL_FLAGS.contains(arm))
                .count(),
            "duplicate dispatcher arms for the same command"
        );
        let known: std::collections::BTreeSet<&str> = KNOWN_COMMANDS.iter().copied().collect();
        assert_eq!(
            known.len(),
            KNOWN_COMMANDS.len(),
            "KNOWN_COMMANDS contains a duplicate"
        );
        assert_eq!(
            dispatch, known,
            "the dispatch match and KNOWN_COMMANDS drifted"
        );
    }

    #[test]
    fn every_known_command_has_a_help_answer() {
        for command in KNOWN_COMMANDS {
            assert!(
                GROUP_HELP.iter().any(|(name, _)| name == command)
                    || HELP_FORWARDED_COMMANDS.contains(command),
                "`{command}` is dispatched but no GROUP_HELP row answers `fcode {command} --help`"
            );
        }
        for (group, _) in GROUP_HELP {
            assert!(
                KNOWN_COMMANDS.contains(group),
                "GROUP_HELP row `{group}` names a command the dispatcher does not accept"
            );
        }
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
