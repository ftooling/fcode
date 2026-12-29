<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/fcode-mark-light.svg" />
    <img src="assets/brand/fcode-mark.svg" width="68" alt="fcode" />
  </picture>
</p>

<h1 align="center">fcode</h1>

<p align="center"><strong>Native Rust coding-agent harness: CLI, Ratatui TUI, Tauri v2 Desktop, MCP, ACP, and multi-agent /swarm on one event-sourced engine.</strong></p>

<p align="center">
  <a href="https://github.com/ftooling/fcode/releases/tag/v1.0.7"><img alt="Release v1.0.7" src="https://img.shields.io/badge/release-v1.0.7-e5484d.svg" /></a>
  <a href="LICENSE"><img alt="AGPL-3.0-or-later" src="https://img.shields.io/badge/license-AGPL--3.0--or--later-7dd3a8.svg" /></a>
  <a href="https://www.rust-lang.org/"><img alt="Rust 1.90+" src="https://img.shields.io/badge/Rust-1.90+-d97757.svg" /></a>
  <a href="docs/STANDARDS.md"><img alt="MCP 2026-07-28" src="https://img.shields.io/badge/MCP-2026--07--28-b48ead.svg" /></a>
  <a href="https://ftooling.dev/fcode/"><img alt="Docs" src="https://img.shields.io/badge/docs-ftooling.dev%2Ffcode-blue.svg" /></a>
</p>

<p align="center">
  <img src="assets/brand/fcode-mascot.svg" width="96" alt="fcode companion" />
</p>

---

## Why fcode

Most coding agents wrap a Node.js or Python loop around shell calls and keep separate UI histories. `fcode` compiles into one native Rust workspace: a single daemon owns the append-only SQLite journal, and the CLI, Ratatui TUI, Tauri v2 Desktop app, ACP editor clients, and MCP servers stay in sync against that journal.

- **No Python, Node, or Electron:** `fcode --version` starts in **1.27 ms** warm (**1.33 ms** cold, **4.1 MiB** peak RSS), and the idle daemon sits at **15.1 MiB**.
- **Edits fail closed on drift:** Every file write uses `LINE#HASH` anchors (`46,269 edits/s`) with automatic checkpoints before mutation.
- **OS-native shell sandboxes:** Allowlisted shell commands run through Landlock on Linux, Seatbelt on macOS, and AppContainer on Windows with real escape tests in CI; missing sandbox helpers fail closed.
- **Zero-config launch, 330 providers:** Pick up existing env keys or local servers automatically (`Ollama`, `LM Studio`, `llama.cpp`, `vLLM`), or connect via the two-step searchable `/connect` catalog across OpenAI, Anthropic, Google Gemini, Google Vertex AI (ADC, no API key), OpenRouter, and custom gateways. Unsupported wire dialects are visibly marked unavailable instead of failing silently.
- **Built-in `/swarm` coordination:** An orchestrator, planner, cross-family critic, and git worktree workers run as real engine sessions with logical file locks and critic veto.
- **Isolated session worktrees:** `fcode --worktree [name]` / `fcode run --worktree [name]` and `fcode worktree create|list|inspect|diff|patch|apply|remove` keep session changes on `fcode/<name>` for digest-bound human review without auto-merging.
- **v1.0.6 vertical substrate and resilience:** declarative v2 plugin vertical packs (`[vertical]`, `[[modes]]`, `[[ui_panels]]`) rendered safely in Desktop/TUI, MCP bridge session `cwd` inheritance, native per-session notes (`fcode notes`, `/note`, Desktop Notes inspector), detached daemon turns surviving client disconnects, workspace-wide canonical repo mutation locks, and Windows Job Object child-tree teardown.
- **Profiles, updater, multi-window, and contextual reports:** `FCODE_PROFILE=dev|rc|stable` and `--profile` isolate config, data, IPC sockets, and loopback ports (`fcode-dev` on `8900`, `fcode-rc` on `8898`, stable on `8899`). The Desktop updater offers a stable default and opt-in RC channel, background SHA-256 verified downloads with progress, restart-to-update with window/session restore, localized post-update What's New, multi-window sessions (`Ctrl+Shift+N`), and a contextual Report on GitHub button only for reportable core errors.
- **Desktop and TUI parity:** 6 zero-credential internal MCP presets (`fcode-filesystem`, `fcode-git`, `fcode-memory`, `fcode-web`, `fcode-diagnostics`, `fcode-docs`), plus a per-session external MCP client over stdio, Streamable HTTP, and SSE with ephemeral `mcp_servers`, static `mcp.json`, namespaced tools, timeouts, and teardown. Headless ACP/daemon hooks add runtime modes, per-session system prompt append, `max_steps`, model `#variant` selection, and structured tool/usage events. Shell commands route over real WSL and SSH sessions; clipboard images paste straight into multimodal models; providers can be imported or deleted through shared daemon APIs; EN/TR UI locales and 9 themes ship throughout.

## About the name

`fcode` is the formal name used by binaries, packages, URLs, and search. The wordmark also has a playful `f*ckcode` reveal for days when the build fights back, but the playful spelling is optional and never appears in commands, package IDs, or install steps.

## Install

**Linux and macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

**Desktop installer & source**

```bash
cargo install --git https://github.com/ftooling/fcode.git fcode-cli
```

Package-manager packaging is listed in the [Roadmap](docs/ROADMAP.md).

Windows Desktop installer (`fcode_1.0.7_x64-setup.exe`, bundling Desktop + `fcode` / `fcode-daemon` / `fcode-tui` / `fcode-mcp` with `SHA256SUMS.txt`) is published under [Releases](https://github.com/ftooling/fcode/releases/tag/v1.0.7).

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

SignPath Foundation has approved fcode; test-signing CI is active, and production Authenticode signing turns on once the HSM release certificate is issued. Until then releases are unsigned and verified with `SHA256SUMS.txt` (see [SECURITY.md](SECURITY.md)).

```bash
fcode                # interactive TUI in the current workspace
fcode doctor         # check binaries, data dir, and provider keys
fcode run "..."      # single-shot headless run
```

## Desktop & TUI

| Desktop (Obsidian Dark) | Desktop (Paper Light) | Terminal (Ratatui TUI) |
|---|---|---|
| ![Desktop dark](assets/demo/desktop-dark.png) | ![Desktop light](assets/demo/desktop-light.png) | ![Ratatui TUI](assets/demo/tui-welcome.png) |

## Demonstration

Short VHS terminal recordings of the CLI (tape sources live next to the GIFs in
[`website/public/demo`](website/public/demo)):

| Install and CLI tour | Daemon attach continuity | MCP, plugins, and swarm |
|---|---|---|
| ![Terminal recording running fcode --version, fcode --help, and fcode attach --help](website/public/demo/fcode-install-tui.gif) | ![Terminal recording running fcode daemon status, fcode session list, and fcode attach --help](website/public/demo/fcode-attach.gif) | ![Terminal recording running fcode-mcp --version, fcode mcp --help, fcode plugin --help, and fcode swarm --help](website/public/demo/fcode-swarm-mcp.gif) |

## Benchmarks (`v1.0.6` evidence)

Benchmark evidence was recorded on v1.0.6. Measured on GitHub-hosted standard CI runners (`ubuntu-latest` and
`windows-latest`) against all installable CLI competitors in the same job
([run 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809),
[benchmarks/results.json](benchmarks/results.json)):

| Tool | Ubuntu `--version` warm | Windows `--version` warm | Ubuntu peak RSS | Cold `--version` (Ubuntu) | Binary (Ubuntu / Windows) |
|---|---:|---:|---:|---:|---:|
| `fcode` | 1.27 ms | 30.92 ms | 4.1 MiB | 1.33 ms | 26.6 MB / 19.8 MB |
| `opencode` | 105.09 ms | 174.26 ms | 89.1 MiB | 103.21 ms | 270.5 MB / 272.6 MB |
| `claude` | 11.66 ms | 47.24 ms | 40.8 MiB | 11.46 ms | 326.4 MB / 328.5 MB |
| `codex` | 42.10 ms | 110.67 ms | 49.7 MiB | 42.40 ms | 0.0 MB / 0.0 MB |
| `gemini` | 1665.54 ms | 2424.75 ms | 213.6 MiB | 1661.34 ms | 0.0 MB / 0.0 MB |
| `aider` | 823.50 ms | 1202.65 ms | 75.8 MiB | 838.40 ms | 0.0 MB / 0.1 MB |

Internal engine metrics (`benchmarks/results.json` & `benchmarks/harness-bench-v1.0.6.json`): daemon idle **15.1 MiB** (10 sessions **16.1 MiB**), `LINE#HASH` **46,269 edits/s**, in-process MCP dispatch **0.42 ms** median, CoALA hybrid memory **2.72 ms** median (1,000 events), Hermes Harness-Bench **7/7 (100.0%)** in `5.03 ms`. `0.0 MB` means a thin npm or launcher shim rather than a standalone native binary (the runtime is in the installed package tree, shown in the full footprint table). Full methodology: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

## How fcode compares

Comparison notes checked against upstream docs on 2026-12-23; measured CLI versions are the v1.0.6 run above.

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

## Documentation & security

- Site & Guides: [English](https://ftooling.dev/fcode/) · [Türkçe](https://ftooling.dev/fcode/tr/) · [Architecture](docs/ARCHITECTURE.md) · [Roadmap](docs/ROADMAP.md) · [Standards](docs/STANDARDS.md) · [Providers](docs/PROVIDERS.md) · [Swarm](docs/SWARM.md) · [MCP & ACP](docs/MCP_AND_ACP.md)
- Contributing & ADR policy: [CONTRIBUTING.md](CONTRIBUTING.md) · [Licensing](LICENSING.md)
- Security disclosures: read [SECURITY.md](SECURITY.md) and report privately via GitHub Private Vulnerability Reporting or `security@ftooling.dev`.

## License

[AGPL-3.0-or-later](LICENSE). Copyright (C) 2026 Furkan Köykıran.
