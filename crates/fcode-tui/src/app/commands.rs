// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Slash-command registry and searchable help content.

/// One palette command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Command {
    /// Slash name.
    pub name: &'static str,
    /// Description.
    pub help: &'static str,
}

/// Full command registry, ordered by workflow.
pub const COMMANDS: &[Command] = &[
    Command {
        name: "/help",
        help: "Searchable command and keyboard help",
    },
    Command {
        name: "/new",
        help: "Start a fresh session in this workspace",
    },
    Command {
        name: "/sessions",
        help: "Session tree, branches, and resume",
    },
    Command {
        name: "/attach",
        help: "Attach live to another daemon session: /attach <session_id>",
    },
    Command {
        name: "/handoff",
        help: "Fork a clean child session with a structured handoff summary: /handoff [title]",
    },
    Command {
        name: "/clear",
        help: "Clear the local transcript (journal is kept)",
    },
    Command {
        name: "/queue",
        help: "Show queued follow-ups or clear them (/queue clear)",
    },
    Command {
        name: "/steer",
        help: "Send a queued follow-up now, interrupting the active turn",
    },
    Command {
        name: "/session",
        help: "Show session ID, environment, model, tokens, and resume command",
    },
    Command {
        name: "/rename",
        help: "Rename the active session: /rename <title>",
    },
    Command {
        name: "/copy",
        help: "Copy the latest assistant reply (or full transcript) to clipboard",
    },
    Command {
        name: "/delete",
        help: "Delete the active session journal: /delete confirm",
    },
    Command {
        name: "/open",
        help: "Open the workspace folder in the system file manager",
    },
    Command {
        name: "/brand",
        help: "Reveal or hide the playful wordmark easter egg",
    },
    Command {
        name: "/compact",
        help: "Compact the local transcript, keep the journal",
    },
    Command {
        name: "/model",
        help: "Switch provider/model without losing context",
    },
    Command {
        name: "/models",
        help: "Open the searchable model picker",
    },
    Command {
        name: "/mode",
        help: "Switch session mode (ask/plan/auto-edit/swarm-auto)",
    },
    Command {
        name: "/goal",
        help: "Run an autonomous implementation loop toward a goal",
    },
    Command {
        name: "/fix",
        help: "Diagnose and fix the latest failure with verification",
    },
    Command {
        name: "/provider",
        help: "Show provider readiness and the strict allowlist",
    },
    Command {
        name: "/providers",
        help: "Inspect multi-key provider pool health and keys",
    },
    Command {
        name: "/connect",
        help: "Search and connect 300+ AI providers",
    },
    Command {
        name: "/effort",
        help: "Cycle reasoning effort: low, medium, high, max, ultra",
    },
    Command {
        name: "/permissions",
        help: "Cycle Ask, Plan, Auto-Edit, Swarm-Auto",
    },
    Command {
        name: "/cd",
        help: "Switch workspace with a directory picker",
    },
    Command {
        name: "/repos",
        help: "Discover and switch git repositories",
    },
    Command {
        name: "/remote",
        help: "Show remote and branch sync status",
    },
    Command {
        name: "/worktree",
        help: "List fcode git worktrees",
    },
    Command {
        name: "/branch",
        help: "Branch this session with its history",
    },
    Command {
        name: "/env",
        help: "Inspect and switch environments",
    },
    Command {
        name: "/setup",
        help: "Run setup and diagnostics checks",
    },
    Command {
        name: "/import",
        help: "Scan and import settings from other tools",
    },
    Command {
        name: "/artifacts",
        help: "Browse recent artifacts and outputs",
    },
    Command {
        name: "/diff",
        help: "Open the inline diff review",
    },
    Command {
        name: "/continue",
        help: "Resume a turn that paused at the step limit",
    },
    Command {
        name: "/review",
        help: "Run a reviewer pass over the current diff",
    },
    Command {
        name: "/undo",
        help: "Restore the newest checkpointed edit",
    },
    Command {
        name: "/tree",
        help: "Session tree and branches",
    },
    Command {
        name: "/swarm",
        help: "Run an orchestrator/plan/critic/worker swarm",
    },
    Command {
        name: "/agents",
        help: "Inspect live swarm agents and messages",
    },
    Command {
        name: "/research",
        help: "Multi-step deep research with a written report",
    },
    Command {
        name: "/memory",
        help: "Remember, search, list, or prune CoALA memory",
    },
    Command {
        name: "/mcp",
        help: "Inspect native MCP presets and servers",
    },
    Command {
        name: "/note",
        help: "Add a note to the active session: /note <title> [:: body]",
    },
    Command {
        name: "/notes",
        help: "Show notes for the active session",
    },
    Command {
        name: "/panels",
        help: "Show declarative panels for the active vertical",
    },
    Command {
        name: "/setting",
        help: "Read or update active vertical pack settings: /setting key=value",
    },
    Command {
        name: "/action",
        help: "Run a guided vertical action: /action [<panel>/]<id> or /action panel=<id> <id> [key=value ...]",
    },
    Command {
        name: "/vertical",
        help: "Activate, list, or clear a vertical workbench pack",
    },
    Command {
        name: "/plugins",
        help: "Inspect Cordis plugins, middleware, tools, and commands",
    },
    Command {
        name: "/skills",
        help: "Discover or install pinned skills",
    },
    Command {
        name: "/automations",
        help: "Plan with natural language or inspect active automations",
    },
    Command {
        name: "/schedule",
        help: "Alias for /automations",
    },
    Command {
        name: "/usage",
        help: "Show local telemetry tokens, latency, and cost summary",
    },
    Command {
        name: "/update",
        help: "Check for updates and apply them",
    },
    Command {
        name: "/telemetry",
        help: "Show or toggle local diagnostics telemetry",
    },
    Command {
        name: "/bug-report",
        help: "Create and send a bug report bundle",
    },
    Command {
        name: "/language",
        help: "Switch interface language: /language en | tr",
    },
    Command {
        name: "/theme",
        help: "Select a TUI theme (dark/light/tokyo-night/...)",
    },
    Command {
        name: "/mascot",
        help: "Toggle the mascot animation / formal mode",
    },
    Command {
        name: "/cost",
        help: "Show token usage for this session",
    },
    Command {
        name: "/status",
        help: "Show daemon, session, and workspace status",
    },
    Command {
        name: "/doctor",
        help: "Run credential and daemon diagnostics",
    },
    Command {
        name: "/export",
        help: "Export the transcript as markdown",
    },
    Command {
        name: "/quit",
        help: "Exit fcode",
    },
];

/// Keyboard shortcuts shown by `/help`.
pub const KEYBINDINGS: &[(&str, &str)] = &[
    ("Ctrl+P / Ctrl+K / Ctrl+/", "Searchable command palette"),
    (
        "Ctrl+N",
        "New draft; the real session is created on the first message",
    ),
    ("Ctrl+B", "Toggle the Swarm side drawer"),
    ("Tab", "Toggle the Swarm drawer (auto-hidden when idle)"),
    (
        "Shift+Tab",
        "Cycle permission mode Ask → Plan → Auto-Edit → Swarm-Auto",
    ),
    ("Ctrl+R", "Cycle and toggle individual reasoning blocks"),
    ("Ctrl+O", "Toggle the diff view"),
    ("Ctrl+T", "Session tree"),
    ("Ctrl+L", "Redraw and clear the local transcript"),
    ("Esc", "Cancel the active turn or close an overlay"),
    (
        "a / s / d / i",
        "Resolve approval: allow, allow session, deny, inspect",
    ),
    ("↑ / ↓", "Prompt history"),
    ("← → Home End", "Cursor editing"),
    (
        "Ctrl+A / E / W / U",
        "Line start, line end, delete word, clear input",
    ),
    ("Ctrl+C / Ctrl+Q", "Quit with clean terminal restoration"),
];
