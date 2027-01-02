# fcode Wiki

**fcode** is a native Rust coding-agent harness. One event-sourced daemon owns
the journal and the agent loop; a Ratatui terminal, a Tauri v2 desktop app, and
a headless CLI are clients of that daemon.

Version: **v1.1.0** · License: **AGPL-3.0-or-later** · Documentation:
**https://ftooling.dev/fcode/** · Repository: **public**

## What is in v1.1.0

- `/connect` searches an embedded catalog of 330 providers and uses a two-step
  setup (pick provider, paste key or one-click local/Vertex ADC, Connect and
  Test) with a collapsible Advanced / Manual Edit section. Twenty-five presets
  cover OpenAI, Anthropic, Gemini, Google Vertex AI, OpenRouter, and friends;
  custom providers live in `providers.toml`; a multi-key `KeyPool` rotates
  credentials. Unsupported catalog wires are visibly marked unavailable.
- Local model servers need no key and no setup: the zero-credential loopback
  presets for Ollama, LM Studio, llama.cpp, and vLLM register automatically and
  discover their models from the server.
- MCP server over stdio plus a per-session external MCP client over stdio,
  Streamable HTTP, and SSE with ephemeral `mcp_servers`, static `mcp.json`,
  namespaced tools, headless trust policy, per-server timeouts, teardown, and
  the SSRF guard on remote URLs.
- One-click raw config editing for `mcp.json`, `plugins.json`, and
  `providers.toml` from the desktop, through a schema-validated endpoint.
- A built-in `/swarm` skill: orchestrator, planner, critic, and workers as real
  engine sessions in isolated git worktrees.
- Desktop AppShell with left navigation that stays visible across every view,
  and a first-run privacy that is one toggle.
- EN/TR UI locales, nine desktop themes, and DECSET 2026 synchronized
  output in both TUI viewports.
- Harness-Bench 7/7 (100.0%): three anchored-edit tasks (exact replace,
  stale-hash rejection, atomic multi-line edit), swarm lock-conflict safety,
  the telemetry SQLite roundtrip, brand-spec determinism, and dispatch
  throughput.

### New in v1.1.0

- Token-level assistant streaming across daemon SSE, IPC, ACP, TUI, and Desktop,
  with the journal remaining the source of truth across retries and
  cancellations.
- Desktop tray popover with live session rows, quick `ask` approvals, and
  notifications for finished turns and pending approvals.
- Single-session `--worktree` isolation with reviewed-diff apply and optional
  post-edit LSP diagnostics when `FCODE_LSP=1` is set in the daemon environment.
- ACP terminal sign-in (`fcode acp --setup`), `--help` for every command group,
  and npm, Homebrew, and Scoop packaging.

### Added in v1.0.6

- Native Google Vertex AI dialect with pure-Rust ADC/OAuth2 Bearer auth,
  global/regional endpoints, Gemini `functionResponse`, `thoughtSignature`
  round-trip, and cached token usage.
- Two-step provider setup across CLI/TUI/Desktop, honest 330-provider catalog
  metadata, local server detection, model-aware `max_tokens`, and `#variant`
  selection.
- Headless ACP/daemon session hooks (`runtime_mode`, `system_prompt_append`,
  per-session `max_steps`, model override) and structured tool/usage events.
- Per-session external MCP tools and plugin `post_tool` hooks, bundle slash
  command parity, and version/SHA-256 install pinning.
- Enriched opt-in anonymous `turn_completed` metrics with zero PII and custom
  providers masked as `custom`.

### New in v1.0.4

- Configurable agent step budget (default 64, range 4..512) with a graceful
  tool-less wrap-up summary and a resumable `max_steps_reached` pause card plus
  Continue action in Desktop and `/continue` in the TUI.
- Typed daemon error semantics (no HTTP 500 for controlled stop conditions),
  single structured error card with collapsed technical details, and
  double-wrapped error prefixes removed.
- Settings/About layout fixes: full-width panels, reachable bottom cards, no
  nested 68vh modal scroller, and no horizontal chat clipping.
- Canonical square brand mark and `fcode` / `f*ckcode` wordmark on About and
  onboarding; real short git commit SHA baked into every binary and About.
- English-only source language policy with a tested guard, bindings drift
  guard, release metadata fidelity guard, and sitemap validation.
- Anonymous diagnostics remain opt-in, allowlisted, property-filtered, scrubbed,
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

::: note Releases
fcode is developed in this public repository and publishes releases on
[GitHub Releases](https://github.com/ftooling/fcode/releases). Install with
`install.sh`, `install.ps1`, npm, Homebrew, Scoop, or build from source: see
[Getting Started](Getting-Started).
:::

## Contributing and security

See [Contributing](https://github.com/ftooling/fcode/blob/main/CONTRIBUTING.md)
for the gates (`just ci`), the code invariants, and the ADR policy. Report
vulnerabilities through GitHub Private Vulnerability Reporting or
security@ftooling.dev, never in a public issue: see
[SECURITY.md](https://github.com/ftooling/fcode/blob/main/SECURITY.md).

### Added in v1.0.6

- Declarative vertical pack v2 manifests (`[vertical]`, `[[modes]]`, `[[ui_panels]]`) with safe host rendering in Desktop and TUI.
- Native per-session notes (`fcode notes`, `/note`, `/notes`, Desktop Notes inspector) stored in SQLite with transcript export.
- Detached daemon turns surviving client disconnects with async acknowledgement, status endpoint, and SSE/journal replay.
- Workspace-wide canonical repository mutation locks with bounded queueing, crash-safe cleanup, and Windows Job Object child-tree teardown.
