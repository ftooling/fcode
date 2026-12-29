<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/fcode-mark-light.svg" />
    <img src="assets/brand/fcode-mark.svg" width="68" alt="fcode" />
  </picture>
</p>

<h1 align="center">fcode</h1>

<p align="center">
  <a href="https://github.com/ftooling/fcode/releases/tag/v1.0.7"><img alt="Release v1.0.7" src="https://img.shields.io/badge/release-v1.0.7-e5484d.svg" /></a>
  <a href="LICENSE"><img alt="AGPL-3.0-or-later" src="https://img.shields.io/badge/license-AGPL--3.0--or--later-7dd3a8.svg" /></a>
</p>

fcode is an open source, local-first coding agent written in Rust. Use it in the terminal, as a desktop app, or from your editor; every session stays in a local database on your own machine.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="website/public/demo/desktop-light.webp" type="image/webp" />
    <img src="website/public/demo/card/desktop-sessions.webp" width="840" height="525" alt="fcode desktop app showing a session workspace, transcript, sidebar, and checks matrix." />
  </picture>
</p>

## Install

**Linux and macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

**Desktop installer**

Windows Desktop installer (`fcode_1.0.7_x64-setup.exe`, bundling Desktop + `fcode` / `fcode-daemon` / `fcode-tui` / `fcode-mcp` with `SHA256SUMS.txt`) is published under [Releases](https://github.com/ftooling/fcode/releases/tag/v1.0.7).

**From source**

```bash
cargo install --git https://github.com/ftooling/fcode.git fcode-cli
```

Package-manager packaging (Homebrew, Scoop, WinGet, AUR, crates.io) is tracked in [#66](https://github.com/ftooling/fcode/issues/66) and [#67](https://github.com/ftooling/fcode/issues/67).

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

SignPath Foundation has approved fcode; test-signing CI is active, and production Authenticode signing turns on once the HSM release certificate is issued. Until then releases are unsigned and verified with `SHA256SUMS.txt` (see [SECURITY.md](SECURITY.md)).

## First steps

```bash
fcode                # interactive TUI in the current workspace
fcode doctor         # check binaries, data dir, and provider keys
fcode run "..."      # single-shot headless run
```

## What it can do

- **Native Rust, one local database:** one daemon owns the agent loop and append-only SQLite journal for terminal and desktop. Warm startup is 1.27 ms; the idle daemon uses 15.1 MiB.
- **Safe edits, sandboxed shell:** writes use `LINE#HASH` anchors and fail closed on drift. Allowlisted commands run in Landlock, Seatbelt, or AppContainer with no fallback when a helper is missing.
- **Providers, zero-config start:** use existing environment keys or local Ollama, LM Studio, llama.cpp, and vLLM servers, or pick from the searchable 330-provider `/connect` catalog with Vertex AI ADC and custom gateways. Unsupported dialects are marked unavailable.
- **Built-in `/swarm`:** orchestrator, planner, cross-family critic, and git worktree workers run as real sessions with logical file locks and critic veto.
- **Desktop and TUI:** both use runtime modes, per-session notes, memory, automations, vertical packs, WSL and SSH shells, EN/TR locales, and 9 themes. Desktop adds multi-window sessions, image paste, and SHA-256 verified updates; detached turns survive window closes, and Windows ends child process trees.
- **Extensions:** skills, plugins, connectors, and vertical packs add tools and panels without plugin HTML or script.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="website/public/diagrams/architecture-light.svg" type="image/svg+xml" />
    <img src="website/public/diagrams/architecture-dark.svg" width="840" height="585" alt="Diagram: CLI, TUI, and Desktop share one fcode-daemon and SQLite journal over loopback HTTP and SSE; MCP and ACP run as separate stdio processes." />
  </picture>
</p>

## Benchmarks

v1.0.6 evidence ([run 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809), [results.json](benchmarks/results.json)): 1.27 ms warm startup on Ubuntu (30.92 ms on Windows), 4.1 MiB peak RSS, 46,269 `LINE#HASH` edits/s, and 7/7 (100.0%) on Hermes Harness-Bench. Full tables: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

<details>
<summary>How fcode compares (upstream docs checked 2026-12-23; measured CLI versions from run 51396888809 and results.json)</summary>

| Tool | Runtime | Surfaces | Providers | Edits & Multi-agent | Protocols |
|---|---|---|---|---|---|
| **fcode** | Native Rust | CLI, TUI, Tauri v2 Desktop | 330+ (`/connect`), local probes, Vertex AI ADC, explicit allowlist | `LINE#HASH` anchors + `/swarm` file locks | MCP client/server, ACP v1/v2, OTLP |
| **Claude Code** | Native binary (npm installer; no Node runtime) | CLI, IDE extensions, Desktop app | Anthropic, Bedrock, Vertex AI (ADC), Foundry | String replace + rewind checkpoints; subagents / Agent Teams | CLAUDE.md, MCP, Agent SDK (ACP via adapter) |
| **OpenAI Codex** | Rust (native binary; npm wrapper) | CLI, Desktop app, IDE extension | OpenAI, Vertex AI (ADC), Bedrock, custom Responses providers, local Ollama/LM Studio | Patch apply + git diff + sandbox; subagents | AGENTS.md, MCP (ACP via adapter) |
| **OpenCode** | TypeScript (Bun) + Rust desktop | TUI, Desktop, CLI, IDE/ACP | `models.dev` (`/connect`), local Ollama/LM Studio/vLLM, Vertex AI ADC | Read/edit + diff; build/plan agents + subagents | AGENTS.md, LSP, MCP, ACP v1 |
| **Cline** | TypeScript (Node/Bun) | VS Code, JetBrains, CLI, Tauri desktop | Major clouds incl. Vertex AI + local Ollama/LM Studio | Diffs + checkpoints; subtasks + multi-agent teams | `.clinerules`, skills, MCP, ACP |
| **Goose** | Rust core + Electron desktop | CLI, Desktop, ACP server | 85+ providers incl. Vertex AI + local Ollama/in-process local | Approval modes + tool permissions; subagents + recipes | `.goosehints`, MCP-native, ACP |
| **Continue** | TypeScript (repo read-only, final 2.0.0) | VS Code, JetBrains, CLI | `config.yaml` providers | Autocomplete + apply; IDE agent mode + CLI | Context providers, MCP |
| **Zed Agent** | Native Rust | Zed IDE | Zed / BYOK / local | Editor buffer review; editor threads | ACP, MCP |
| **Gemini CLI** | Node.js / TypeScript | Terminal CLI, ACP | Google Gemini + Vertex AI (ADC/key) | Tool-driven edits / shell | MCP, ACP |
| **Aider** | Python CLI | Terminal CLI | LiteLLM | Search/replace + auto-commits; architect/editor + repo map | Repo map only (no MCP/ACP) |

Measured CLI versions come from [run 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809) and [results.json](benchmarks/results.json).

</details>

## Documentation and security

- Guides: [English](https://ftooling.dev/fcode/) · [Türkçe](https://ftooling.dev/fcode/tr/) · [Architecture](docs/ARCHITECTURE.md) · [Roadmap](docs/ROADMAP.md) · [Standards](docs/STANDARDS.md) · [Providers](docs/PROVIDERS.md) · [Swarm](docs/SWARM.md) · [MCP and ACP](docs/MCP_AND_ACP.md)
- [Contributing](CONTRIBUTING.md) · [Licensing](LICENSING.md) · [Security](SECURITY.md), with private reports via GitHub Private Vulnerability Reporting or `security@ftooling.dev`.

## License

[AGPL-3.0-or-later](LICENSE). Copyright (C) 2026 Furkan Köykıran.
