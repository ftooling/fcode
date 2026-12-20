# fcode Wiki

**fcode** is a native Rust coding-agent harness. One event-sourced daemon owns
the journal and the agent loop; a Ratatui terminal, a Tauri v2 desktop app, and
a headless CLI are clients of that daemon.

Version: **v1.0.3** · License: **AGPL-3.0-or-later** · Documentation:
**https://ftooling.dev/fcode/** · Repository: **public**

## What is in v1.0.3

- `/connect` searches an embedded catalog of 330 providers (a models.dev
  snapshot) and connects one with `fcode providers add <id>`. Twenty-four
  presets cover OpenAI, Anthropic, Gemini, OpenRouter, and friends; custom
  providers live in `providers.toml`; a multi-key `KeyPool` rotates credentials.
- Local model servers need no key and no setup: the zero-credential loopback
  presets for Ollama, LM Studio, llama.cpp, and vLLM register automatically and
  discover their models from the server.
- MCP servers over stdio and remote MCP servers over `streamable_http` or `sse`
  with bearer auth, scrubbed secret display, and the SSRF guard on every URL.
- One-click raw config editing for `mcp.json`, `plugins.json`, and
  `providers.toml` from the desktop, through a schema-validated endpoint.
- A built-in `/swarm` skill: orchestrator, planner, critic, and workers as real
  engine sessions in isolated git worktrees.
- Desktop AppShell with left navigation that stays visible across every view,
  and a first-run privacy that is one toggle.
- EN/TR for every string, nine desktop themes, and DECSET 2026 synchronized
  output in both TUI viewports.
- Harness-Bench 7/7 (100.0%): three anchored-edit tasks (exact replace,
  stale-hash rejection, atomic multi-line edit), swarm lock-conflict safety,
  the telemetry SQLite roundtrip, brand-spec determinism, and dispatch
  throughput.

### New in v1.0.3

- Custom providers survive corrupt or empty records, can be deleted from the
  desktop, and report real readiness from inline keys, key pools, or
  `~/.config/fcode/secrets.env`; `/models` discovery uses wire-correct auth.
- OpenCode imports now parse nested `settings.baseURL`/`apiKey`, object models,
  and `env` arrays, then reload the provider backend immediately.
- Desktop Settings, Automations, Privacy & Telemetry, About, release notes,
  hover actions, portal menus, remote explorer, branch picker, and
  clone/worktree flows received root-cause fixes with Playwright guards.
- Shared display-path normalization covers Windows verbatim/UNC, WSL, and SSH
  paths across every client, and `fcode doctor --redact` produces shareable
  diagnostics without personal paths or secrets.
- Git branch list/switch APIs route through local, WSL, and SSH environments.
- Anonymous diagnostics are opt-in, allowlisted, property-filtered, scrubbed,
  and disabled by `DO_NOT_TRACK=1` or `FCODE_TELEMETRY=0`; see the
  [Privacy Policy](https://ftooling.dev/fcode/privacy).

### New in v1.0.2

- Choosing a WSL distribution (`wsl:<distro>`) or an SSH host routes `git_*`,
  `run_command`, and `project_diagnostics` inside that environment instead of
  the local Windows host, with readable path display and a folder browser for
  remote workspaces (`/env` and `/cd` in the TUI, an environment picker with a
  browse modal on the desktop).
- Queued follow-ups live on one compact strip above the composer with
  **Send now**, **Edit**, and **Cancel**; the TUI matches with `/queue` and
  `/steer`.
- Pasting or dropping an image attaches a thumbnail chip and sends a validated
  base64 attachment (up to 4 per turn, 8 MiB each) to multimodal routes.
- Consecutive tool calls of the same kind collapse into one grouped summary
  with error badges instead of a wall of cards; `Ctrl+G` toggles expansion in
  the TUI.
- A **Session info** popover (desktop topbar) and `/session` (TUI) show the
  session ID, active environment, workspace and branch, model, token and cost
  totals, and elapsed time, with one-click copy of the ID, the
  `fcode --resume <id>` command, or a Markdown transcript.

## Start here

| Page | What it covers |
|---|---|
| [Getting Started](Getting-Started) | build from source, credentials, first commands |
| [CLI and TUI](CLI-and-TUI) | every `fcode` subcommand, flag, key, and slash command |
| [Desktop App](Desktop-App) | the Tauri v2 AppShell, panels, composer, settings |
| [Desktop and TUI Guide](Desktop-and-TUI-Guide) | queue, image prompts, tool grouping, session info, remote environments |
| [Swarm Orchestration](Swarm-Orchestration) | plan, critic, workers, worktrees, conflict bus |
| [Providers and Models](Providers-and-Models) | `/connect` catalog, presets, custom `providers.toml` |
| [Architecture and Safety](Architecture-and-Safety) | environment routing, path display, attachment limits |
| [Extensions](Extensions-MCP-Plugins-Skills) | local and remote MCP, skills, plugins, connectors |
| [Benchmarks and Standards](Benchmarks-and-Standards) | measured numbers, protocol versions, pins |
| [Troubleshooting](Troubleshooting) | symptoms, causes, fixes |
| [FAQ](FAQ) | short answers to the common questions |

## The shape of the system

```text
        fcode (CLI)        fcode-tui (Ratatui)       fcode-desktop (Tauri v2)
                 \                |                /
                  \               |               /
                   +---- HTTP + SSE + IPC ----+
                             |
                       fcode-daemon
                 journal · policy · swarm · scheduler
                             |
       +---------------------+---------------------+
       |                     |                     |
  catalog · presets ·    fcode-tools (native)   fcode-mcp (stdio)
  custom routes          read/edit/search/shell   MCP 2026-07-28
```

Every client replays the same append-only SQLite journal. The daemon is the
only journal writer, so there is no second client-side history to reconcile.

## Rules the product does not bend

- **No hidden provider fallback.** A route change is an explicit `RouteChanged`
  event or a user-visible error.
- **No Python, no LiteLLM, no Electron.** The runtime is one Cargo workspace.
- **No silent model reach.** An unlisted model fails with `ModelNotAllowed`
  before any HTTP request is built.
- **No auto-merge.** Swarm worktrees are kept for human review.
- **No claim without evidence.** Benchmarks print their own methodology.

## Commands you will use most

```bash
fcode doctor                     # diagnose credentials, data dir, daemon, siblings
fcode                            # interactive TUI in the current directory
fcode ~/work/my-repo             # TUI in a workspace
fcode run "Read the architecture and report evidence."
fcode swarm "Add a health-check endpoint and verify it."
fcode bench                      # local micro-benchmarks
fcode models                     # the strict allowlist and readiness
```

::: note Private repository
fcode is developed in a private repository and has no published release yet.
The PowerShell, curl, Homebrew, Scoop, and NSIS installers are real scripts
that download from GitHub Releases, so they fail until a `v*` tag exists. Build
from source: see [Getting Started](Getting-Started).
:::

## Contributing and security

See [Contributing](https://github.com/ftooling/fcode/blob/main/CONTRIBUTING.md)
for the gates (`just ci`), the code invariants, and the ADR policy. Report
vulnerabilities through GitHub Private Vulnerability Reporting or
security@ftooling.dev, never in a public issue: see
[SECURITY.md](https://github.com/ftooling/fcode/blob/main/SECURITY.md).
