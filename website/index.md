---
layout: home
homeShowcase: true
title: fcode
previewTitle: "Open source coding agent, written in Rust"
titleTemplate: native coding-agent harness
description: "fcode is an open source, local-first coding agent written in Rust: terminal UI, desktop app, CLI and MCP share one daemon on your own machine."
tagline: "One local service powers the terminal, desktop app, CLI and MCP on your machine."
---

# fcode

Native coding-agent harness. Human intent in, verified software change out. One
event-sourced Rust daemon behind a Ratatui terminal, a Tauri v2 desktop app, a
headless CLI, MCP, ACP, and built-in `/swarm` orchestration. Release v1.0.10.

## One engine, every front end

- **Event-sourced daemon:** SQLite WAL journal, sole writer, shared by CLI, TUI,
  Desktop, ACP, and MCP clients.
- **OS-native sandboxing:** Linux Landlock, macOS Seatbelt, and Windows
  AppContainer behind a fail-closed helper for local shell commands.
- **Zero-config launch, 330 providers:** existing environment keys and local
  loopback servers register on first launch; `/connect` searches the catalog.
  Every route is explicit and an unlisted model fails with `ModelNotAllowed`.
- **Native swarm:** orchestrator, planner, critic, and worktree workers with a
  file-lock conflict bus and critic veto.
- **Rust-only runtime:** no Python, LiteLLM, Node, or Electron. `jiff`, `rmcp`,
  `gix`, `ratatui 0.30`, SQLite, and Tauri v2 in one Cargo workspace.

## New in v1.0.10

- **Linux process-group teardown fix:** On Ubuntu 24.04, procps 4.0.4 could make fcode 1.0.5 to 1.0.9 end other processes of the same user when an MCP server closed or a plugin command timed out. Process-group teardown now uses the kernel `kill` syscall through one shared `fcode-winjob::kill_process_group` helper that refuses pid 0 and 1, so MCP client close/drop and plugin command timeouts signal only the child's own process group; timeout teardown no longer signals a process group after the child was reaped.
- **Hidden console for the Windows daemon:** The Desktop daemon keeps a hidden console so its console children (`git`, `wsl.exe`, `ssh`) no longer open visible windows.

## Earlier highlights

- **Cross-platform OS sandboxing (v1.0.7):** `fcode-daemon sandbox-exec` confines local shell commands with Linux Landlock `HardRequirement` (filesystem confinement without socket filtering in v1.0.7; from the next version it also denies TCP bind/connect when network access is denied, while UDP and other socket families are not covered), macOS Seatbelt SBPL, and Windows per-workspace AppContainer plus a kill-on-close Job Object. Setup failure exits 126 and never runs unsandboxed.
- **Native black-box evals (`crates/fcode-eval`, v1.0.7):** zero-Python Rust harness driving real daemon and CLI binaries across `multi_repo`, `policy_denied`, `active_turn_queue`, `edit_verify_undo`, and `swarm_dedup`, emitting CTRF JSON.
- **Multi-repo, policy, and queue hardening (v1.0.7):** structured `ToolPolicyDenied` classification, active-repo `cwd` routing, multi-repo `project_diagnostics`, HTTP 409 `SessionBusy` queueing, atomic `/undo` checkpoint containment (including sibling symlink swaps), and strict `llamacpp` loopback probing.
- **Installer and TUI polish (v1.0.7):** bare `SHA256SUMS.txt` filenames with backwards-compatible Unix/Windows checksum parsing, clean neutral TUI welcome path and Signal Red palette, and mathematical visual anomaly gates.
- **Vertical Pack v2 and declarative UI panels (v1.0.6):** optional `[vertical]`,
  slash-command `[[modes]]`, and host-rendered `[[ui_panels]]` across `sidebar`,
  `inspector`, `topbar_badge`, and `workbench_tab` slots from bounded
  schema_version=1 JSON. Escaped host rendering, validated accents, and
  per-session activation.
- **Session Notes (v1.0.6):** SQLite `session_notes` (schema v5), CLI
  `fcode notes list|add|delete|export`, TUI `/note` and `/notes`, Desktop
  Inspector Notes, and Markdown transcript export.
- **Detached daemon turns (v1.0.6):** prompts run in daemon-owned tasks and survive
  client disconnects; `async: true`, turn status endpoint, and journal/SSE
  replay recover results.
- **Canonical workspace mutation locks (v1.0.6):** serialize file writes, edits, deletes,
  and mutating git commands per canonical git worktree root with bounded
  queueing, structured `workspace_lock_busy` errors, and OS advisory locks
  released on SIGKILL.
- **MCP bridge session `cwd` (v1.0.6):** vertical MCP bridges inherit the canonical
  session workspace `cwd`; panel sources require trust in approval-required
  sessions.
- **Signing status:** SignPath Foundation has approved fcode; test-signing CI is
  verified and active, production Authenticode signing turns on once the HSM
  release certificate is issued. Releases are verified with `SHA256SUMS.txt`
  until then.

## Shipped verticals

- [ftooling/fsecurity](https://github.com/ftooling/fsecurity) v0.1.0 source and
  Linux preview release artifacts with `SHA256SUMS.txt`.
- [ftooling/fmath](https://github.com/ftooling/fmath) v0.1.0 source and Linux
  preview release artifacts with `SHA256SUMS.txt`.
- [ftooling/freverse](https://github.com/ftooling/freverse) v0.1.0 Linux x86_64
  preview tarball with `SHA256SUMS.txt`; other platforms build from source.
- [ftooling/vertical-template](https://github.com/ftooling/vertical-template)
  v0.1.0 source template for manifest v2 packs.

## Install

Installers and checksums for v1.0.10 are published on the
[GitHub releases page](https://github.com/ftooling/fcode/releases). The install
scripts fetch a release and verify `SHA256SUMS.txt` before touching your `PATH`.

```powershell
# Windows PowerShell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

```bash
# Linux / macOS
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

## First commands

```bash
fcode doctor                 # diagnose credentials, data dir, daemon, sibling binaries
fcode                        # interactive TUI (starts the daemon if needed)
fcode run "Read the architecture, run the relevant tests, and report evidence."
fcode swarm "Add a small health-check endpoint and verify it with the test suite."
fcode notes list             # per-session notes
```

## Benchmarks at a glance

Measured live on GitHub-hosted CI runners (`ubuntu-latest` + `windows-latest`)
against all installable CLI competitors in the same job
(`benchmarks/results.json`,
[run 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809)):

| Tool | Ubuntu `--version` warm | Windows `--version` warm | Ubuntu peak RSS | Cold `--version` (Ubuntu) | Binary (Ubuntu / Windows) |
|---|---:|---:|---:|---:|---:|
| `fcode` | 1.27 ms | 30.92 ms | 4.1 MiB | 1.33 ms | 26.6 MB / 19.8 MB |
| `opencode` | 105.09 ms | 174.26 ms | 89.1 MiB | 103.21 ms | 270.5 MB / 272.6 MB |
| `claude` | 11.66 ms | 47.24 ms | 40.8 MiB | 11.46 ms | 326.4 MB / 328.5 MB |
| `codex` | 42.10 ms | 110.67 ms | 49.7 MiB | 42.40 ms | 0.0 MB / 0.0 MB |
| `gemini` | 1665.54 ms | 2424.75 ms | 213.6 MiB | 1661.34 ms | 0.0 MB / 0.0 MB |
| `aider` | 823.50 ms | 1202.65 ms | 75.8 MiB | 838.40 ms | 0.0 MB / 0.1 MB |

| Internal fcode metric | Measured |
|---|---:|
| Daemon RSS, idle (Ubuntu) | **15.1 MiB** |
| Daemon RSS, 10 sessions (Ubuntu) | **16.1 MiB** |
| Hash read (20k lines, Ubuntu) | **2.00 ms** |
| 200 atomic LINE#HASH edits (Ubuntu) | **4.32 ms** |
| Hash edit throughput (Ubuntu / Windows) | **46,269 / 30,276 edits/s** |
| In-process MCP DuplexStream dispatch median | **0.42 ms** (500 samples) |
| SQLite WAL + sqlite-vec (v0.1.9) + FTS5 RRF (`k=60`) median | **2.72 ms** (1,000 events) |
| Hermes Harness-Bench | **7/7 (100.0%)** in **5.03 ms** |

Cells marked `N/A (not installed)` or `N/A (install failed)` mean the official CLI
package was not measured on that runner. Full methodology, caveats, and architecture
comparison: [Benchmarks](./benchmarks.md).

## Open standards

fcode speaks protocols it does not own, and says so:

- **MCP** `2026-07-28` server over stdio with SHA-256-locked tool schemas, plus
  a per-session external MCP client supporting stdio, Streamable HTTP, and SSE.
- **ACP** v1 and v2 with a real engine executor behind `fcode acp`.
- **OpenAI-compatible** chat completions, the **Responses API**, **Anthropic
  Messages**, **Gemini generateContent**, and **Vertex AI** `generateContent`
  (pure-Rust ADC/OAuth2) wire formats for custom providers.
- **OpenTelemetry** `gen_ai.chat` spans and an append-only **SQLite** journal
  (WAL, FTS5, sqlite-vec).

The shared two-step provider setup spans CLI, TUI, and Desktop: pick a detected
local server or any of the 330 catalog providers, then connect with an API key,
one-click local connect, or Vertex AI ADC. The full list, with the exact
versions fcode pins, is on the [Open Standards](./standards.md) page.

## About the name

The formal name is `fcode`, which is what package managers, URLs, and search
engines see. It also answers to `f*ckcode` when a build fails at the worst
possible moment. Hover the wordmark in the top-left corner if you want the
playful version, or leave it alone. The binaries and install commands stay plain
`fcode` either way.
