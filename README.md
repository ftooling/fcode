<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/fcode-mark-on-light.svg" />
    <img src="assets/brand/fcode-mark-on-dark.svg" width="68" alt="fcode" />
  </picture>
</p>

<h1 align="center">fcode</h1>

<p align="center"><strong>Native Rust coding-agent harness — CLI, Ratatui TUI, Tauri v2 Desktop, MCP, ACP, and multi-agent /swarm on one event-sourced engine.</strong></p>

<p align="center">
  <a href="https://github.com/ftooling/fcode/releases/tag/v1.0.0"><img alt="Release v1.0.0" src="https://img.shields.io/badge/release-v1.0.0-58c4dc.svg" /></a>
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

- **No Python, Node, or Electron:** `fcode --version` starts in **3.39 ms** warm (**2.45 ms** cold, **4.12 MB** peak RSS), and the idle daemon sits at **13.2 MiB**.
- **Edits fail closed on drift:** Every file write uses `LINE#HASH` anchors (`4,085 edits/s`) with automatic checkpoints before mutation.
- **Zero-config launch, 330+ providers:** Pick up existing env keys or local servers automatically (`Ollama`, `LM Studio`, `llama.cpp`, `vLLM`), or connect via the searchable `/connect` catalog across OpenAI, Anthropic, Google Gemini, OpenRouter, Bedrock, Vertex, Azure, and custom compatible gateways.
- **Built-in `/swarm` coordination:** An orchestrator, planner, cross-family critic, and git worktree workers run as real engine sessions with logical file locks and critic veto.
- **Desktop and TUI parity:** 6 zero-credential internal MCP presets (`fcode-filesystem`, `fcode-git`, `fcode-memory`, `fcode-web`, `fcode-diagnostics`, `fcode-docs`), remote Streamable HTTP / SSE MCP servers, one-click raw config editing, integrated `portable-pty` terminal, 9 themes, and EN/TR UI locales.

## Install

**Linux and macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

**Package managers, Desktop installer & source**

```bash
brew install ftooling/tap/fcode
scoop bucket add fcode https://github.com/ftooling/scoop-bucket.git && scoop install fcode
cargo install --git https://github.com/ftooling/fcode.git fcode-cli
```

Windows Desktop installer (`fcode_1.0.0_x64-setup.exe`, bundling Desktop + `fcode` / `fcode-daemon` / `fcode-tui` / `fcode-mcp` with `SHA256SUMS.txt`) is published under [Releases](https://github.com/ftooling/fcode/releases/tag/v1.0.0).

```bash
fcode                # interactive TUI in the current workspace
fcode doctor         # check binaries, data dir, and provider keys
fcode run "..."      # single-shot headless run
```

## Desktop & TUI

| Desktop (Obsidian Dark) | Desktop (Paper Light) | Terminal (Ratatui TUI) |
|---|---|---|
| ![Desktop dark](assets/demo/desktop-dark.png) | ![Desktop light](assets/demo/desktop-light.png) | ![Ratatui TUI](assets/demo/tui-welcome.png) |

## Benchmarks (`v1.0.0`)

Measured live on AMD Ryzen 5 3550H (6 cores, 7.8 GiB RAM, WSL2) in an isolated temp `HOME` ([benchmarks/results-v1.0.0.json](benchmarks/results-v1.0.0.json)):

| Metric | fcode 1.0.0 | opencode 2.5.1 |
|---|---:|---:|
| `--version` warm median | **3.39 ms** (4.12 MB RSS) | 222.06 ms (88.04 MB RSS) |
| `--help` warm median | **3.21 ms** (4.24 MB RSS) | 151.02 ms (88.03 MB RSS) |
| Installed CLI footprint | **22.1 MiB** | 261.6 MiB |

Internal engine metrics (`benchmarks/results-v1.0.0.json` & `benchmarks/harness-bench-v1.0.0.json`): daemon idle **13.2 MiB** (10 sessions **13.9 MiB**), `LINE#HASH` **4,085 edits/s**, in-process MCP `DuplexStream` **0.77 ms** median (p95 **0.96 ms**), CoALA hybrid memory RRF `k=60` **4.33 ms** median (p95 **4.78 ms**), Hermes Harness-Bench **7/7 (100.0%)** in `375.29 ms`. `claude`, `codex`, `cline`, `continue`, `zed`, and `aider` were not installed on this host (`installed:false`). Full methodology: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

## How fcode compares

| Tool | Runtime | Surfaces | Providers | Edits & Multi-agent | Protocols |
|---|---|---|---|---|---|
| **fcode** | Native Rust | CLI, TUI, Tauri v2 Desktop | 330+ (`/connect`), local probes | `LINE#HASH` anchors + `/swarm` worktrees | MCP (`2026-07-28`), ACP v1/v2, OTLP |
| **Claude Code** | Node.js | CLI, IDE extensions | Anthropic, Bedrock, Vertex, Foundry | String replace + subagents | MCP |
| **OpenAI Codex** | Node/Rust + Desktop | CLI, Desktop, IDE | OpenAI + compatible | Patch apply + cloud/local threads | MCP |
| **OpenCode** | Bun / Go | TUI, Desktop, CLI | `models.dev` (`/connect`) | File read/edit + subagents | LSP, MCP |
| **Cline** | TypeScript | VS Code sidebar | Major clouds + local | Diff edits + subtasks | MCP |
| **Continue** | TypeScript | IDE + CLI | `config.yaml` providers | Autocomplete + apply | MCP |
| **Zed Agent** | Native Rust | Zed IDE | Zed / BYOK / local | Editor buffer review | ACP, MCP |
| **Aider** | Python CLI | Terminal CLI | LiteLLM | Search/replace + git auto-commit | Repo map |

## Documentation & security

- Site & Guides: [ftooling.dev/fcode](https://ftooling.dev/fcode/) · [Architecture](docs/ARCHITECTURE.md) · [Standards](docs/STANDARDS.md) · [Providers](docs/PROVIDERS.md) · [Swarm](docs/SWARM.md) · [MCP & ACP](docs/MCP_AND_ACP.md)
- Contributing & ADR policy: [CONTRIBUTING.md](CONTRIBUTING.md)
- Security disclosures: read [SECURITY.md](SECURITY.md) and report privately via GitHub Private Vulnerability Reporting or `security@ftooling.dev`.

## License

[AGPL-3.0-or-later](LICENSE). Copyright (C) 2026 Furkan Köykıran.
