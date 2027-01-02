<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="assets/brand/fcode-mark-light.svg" />
    <img src="assets/brand/fcode-mark.svg" width="68" alt="fcode" />
  </picture>
</p>

<h1 align="center">fcode</h1>

<p align="center">
  <strong>English</strong> · <a href="README.tr.md">Türkçe</a> · <a href="docs/localized/README.fa.md">Persian (fa)</a>
</p>

<p align="center">
  <a href="https://github.com/ftooling/fcode/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/ftooling/fcode?style=flat&label=release&color=e5484d" /></a>
  <a href="LICENSE"><img alt="AGPL-3.0-or-later" src="https://img.shields.io/badge/license-AGPL--3.0--or--later-7dd3a8.svg" /></a>
</p>

fcode is an open source, local-first coding agent written in Rust. Use it in the terminal, as a desktop app, or from your editor; your sessions are stored on your own machine by default.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="website/public/demo/fcode-desktop-session-light.webp" type="image/webp" />
    <img src="website/public/demo/fcode-desktop-session-dark.webp" width="840" alt="fcode desktop session in acme-api adding a Retry-After header with a tool call, an expanded file edit diff, and passing tests." loading="eager" decoding="async" />
  </picture>
</p>

## Install

**Recommended:** the one-line install script. On Linux and macOS, `install.sh` needs `curl`, `tar`, `awk`, and `sha256sum` or `shasum`, and checks the SHA-256 sums before installing. On Windows, `install.ps1` uses the built-in `Get-FileHash` and `Expand-Archive` and needs no extra tools.

**Linux and macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

<details>
<summary>Other ways to install</summary>

**npm**

```bash
npm install -g @ftooling/fcode      # Linux x64/arm64 (glibc), macOS x64/arm64, Windows x64
```

**Homebrew (macOS, Linux)**

```bash
brew install ftooling/tap/fcode
```

**Scoop (Windows)**

```powershell
scoop bucket add fcode https://github.com/ftooling/scoop-bucket; scoop install fcode
```

**Try it once with npx**

```bash
npx @ftooling/fcode
```

**Desktop app for Windows**

The installer is on the [latest release](https://github.com/ftooling/fcode/releases/latest). It is not signed yet; verify the download with `SHA256SUMS.txt`.

**From source**

Build steps and requirements are in the [getting-started guide](https://ftooling.dev/fcode/getting-started#install-from-source).

</details>

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

SignPath Foundation has approved fcode; test-signing CI is active, and production Authenticode signing turns on once the HSM release certificate is issued. Until then releases are unsigned and verified with `SHA256SUMS.txt` (see [SECURITY.md](SECURITY.md)).

## First steps

```bash
fcode                # interactive TUI in the current workspace
fcode doctor         # check binaries, data dir, and provider keys
fcode run "..."      # single-shot headless run
```

## What it can do

- **Small and fast.** Written in Rust, no Node.js, Python or Electron. `fcode --version` answers in 1.27 ms, and the background daemon needs 15 MiB while idle.
- **One session everywhere.** Start in the terminal, go on in the desktop app. Both show the same session.
- **Edits you can undo.** An edit is refused when the lines changed since fcode read them, and `/undo` brings the old state back.
- **Commands run in a sandbox.** Landlock on Linux, Seatbelt on macOS, AppContainer on Windows. If the sandbox cannot start on your machine, the command does not run. (Remote WSL and SSH sessions have no sandbox yet.)
- **Any model you like.** Local ones through Ollama, LM Studio, llama.cpp or vLLM, or your own key for a provider from the `/connect` list. What fcode cannot talk to yet is marked there.
- **More than one agent.** `/swarm` makes a plan, lets a critic question it, then splits the work between several agents.
- **Try without risk.** `fcode run --worktree=try "..."` works in its own copy of your repository. You read the diff before anything is applied.
- **Extend it.** Skills, plugins and MCP servers. Editors connect through ACP.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="website/public/diagrams/architecture-light.svg" type="image/svg+xml" />
    <img src="website/public/diagrams/architecture-dark.svg" width="840" alt="Diagram: CLI, TUI, and Desktop share one fcode-daemon and SQLite journal over loopback HTTP and SSE; MCP and ACP run as separate stdio processes." loading="lazy" decoding="async" />
  </picture>
</p>

## Benchmarks

Historical v1.0.6 evidence ([run 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809), [results.json](benchmarks/results.json)) remains the latest committed baseline. A maintainer must manually dispatch `.github/workflows/benchmarks.yml`, commit its rendered artifacts, and update the published benchmark pages from that rendered output to refresh `benchmarks/results.json` and the harness JSON: 1.27 ms warm `fcode --version` startup on Ubuntu (30.92 ms on Windows), 4.1 MiB peak RSS for the same command, 46,269 `LINE#HASH` edits/s, and 7/7 (100.0%) on Hermes Harness-Bench. Full tables and limits: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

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
| **pingdotgg/t3code** (control plane) | Electron + Node.js/TypeScript | Web and mobile orchestration UI, `t3` CLI | Drives external agent CLIs and ACP providers; no standalone model loop | Delegates edits and tools to driven agents; multi-CLI orchestration | ACP and external agent CLI orchestration |

Measured CLI versions come from [run 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809) and [results.json](benchmarks/results.json). `pingdotgg/t3code` (version 0.1.18) is produced as a separate `category: "control_plane"` record by the updated benchmark scripts in a future run; it is not yet present in the committed schema 1 `results.json`; when recorded, it is excluded from the single-binary agent CLI benchmark composite. It is MIT-licensed; attribution is factual only, not affiliated with T3 Tools, Inc., with no T3 branding. Its remote web/mobile UX maturity and behavioral prompt evals are areas where `fcode` currently trails.

</details>

## Documentation and security

- Guides: [English](https://ftooling.dev/fcode/) · [Türkçe](https://ftooling.dev/fcode/tr/) · [Architecture](docs/ARCHITECTURE.md) · [Roadmap](docs/ROADMAP.md) · [Standards](docs/STANDARDS.md) · [Providers](docs/PROVIDERS.md) · [Swarm](docs/SWARM.md) · [MCP and ACP](docs/MCP_AND_ACP.md)
- [Contributing](CONTRIBUTING.md) · [Licensing](LICENSING.md) · [Security](SECURITY.md), with private reports via GitHub Private Vulnerability Reporting or `security@ftooling.dev`.

## License

[AGPL-3.0-or-later](LICENSE). Copyright (C) 2026 Furkan Köykıran.
