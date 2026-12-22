---
layout: home
title: fcode
titleTemplate: native coding-agent harness
hero:
  name: fcode
  text: Native coding-agent harness
  tagline: Human intent in, verified software change out. One event-sourced Rust daemon behind a Ratatui terminal, a Tauri v2 desktop app, and a headless CLI.
  image:
    src: /fcode-mascot.svg
    alt: fcode mascot
  actions:
    - theme: brand
      text: Get Started
      link: /getting-started
    - theme: alt
      text: CLI & TUI
      link: /cli-tui
    - theme: alt
      text: View on GitHub
      link: https://github.com/ftooling/fcode
features:
  - title: One engine, every front end
    details: "The fcode CLI/Ratatui TUI, the Tauri v2 desktop app, and ACP/MCP clients all replay the same append-only journal. The daemon is the only journal writer, so there is no second client-side history."
  - title: Zero-config launch, 330 providers
    details: "fcode starts with no configuration: it registers providers whose keys are already in your environment and probes loopback ports for local OpenAI-compatible servers. /connect searches a catalog of 330 providers, and every provider carries an explicit model list. An unlisted model fails with ModelNotAllowed before any HTTP request is built."
  - title: A native swarm
    details: "The built-in /swarm runs an orchestrator, planner, cross-family critic, and parallel workers in isolated git worktrees. A logical file-lock bus fails conflicting workers on declared writes, and a critic veto stops every worker."
  - title: Rust-only runtime
    details: "No Python, no LiteLLM, no Electron. jiff, rmcp, gix, ratatui 0.30, SQLite, and Tauri v2 over one Cargo workspace with static binaries."
---

## Install

Installers and checksums for v1.0.5 are published on the
[GitHub releases page](https://github.com/ftooling/fcode/releases). The install
scripts fetch a release and verify `SHA256SUMS.txt` before touching your `PATH`.

::: code-group

```powershell [Windows PowerShell]
# scripts/install.ps1: release channel
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex

# options: -Version 1.0.5  -InstallDir <path>  -NoPath
# default install dir: %LOCALAPPDATA%\fcode\bin
```

```bash [Linux / macOS]
# scripts/install.sh: release channel
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash

# options: FCODE_VERSION=1.0.5  FCODE_PREFIX=~/.local  FCODE_NO_PATH=1
# installs fcode, fcode-daemon, fcode-tui, fcode-mcp and verifies SHA256SUMS.txt
```

```text [Desktop · NSIS]
# Windows installer produced by `just desktop-win`
fcode_1.0.5_x64-setup.exe

# Bundles the desktop app plus fcode, fcode-daemon, fcode-tui, and fcode-mcp.
# Requires the WebView2 runtime.
```

```bash [Homebrew]
brew tap ftooling/tap
brew install fcode
```

```powershell [Scoop]
scoop bucket add fcode https://github.com/ftooling/scoop-bucket.git
scoop install fcode
```

```bash [Cargo · from source]
# Rust 1.90+ (edition 2024)
git clone https://github.com/ftooling/fcode.git
cd fcode
cargo install --path crates/fcode-daemon --locked
```

:::

Prefer to build everything from source, including the desktop app?
[Getting Started](./getting-started.md) covers the full build.

## First commands

```bash
fcode doctor                 # diagnose credentials, data dir, daemon, sibling binaries
fcode                        # interactive TUI (starts the daemon if needed)
fcode run "Read the architecture, run the relevant tests, and report evidence."
fcode swarm "Add a small health-check endpoint and verify it with the test suite."
```

## About the name

The formal name is `fcode`, which is what package managers, URLs, and search engines see. It also answers to `f*ckcode` when a build fails at the worst possible moment. Hover the wordmark in the top-left corner if you want the playful version, or leave it alone. The binaries and install commands stay plain `fcode` either way.

## In action

Screenshots from the WebView2 and ConPTY verification runs.

**Desktop: welcome screen**

![fcode desktop dark](/demo/desktop-dark.png)

![fcode desktop light](/demo/desktop-light.png)

**Desktop: swarm topology and inter-agent messages**

![fcode swarm](/demo/desktop-swarm.png)

**Desktop: automation planner**

![fcode automations](/demo/desktop-automations.png)

**Desktop: MCP manager**

![fcode MCP manager](/demo/desktop-mcp.png)

**Desktop: settings hub**

![fcode settings hub](/demo/desktop-settings.png)

**TUI: welcome screen**

![fcode TUI](/demo/tui-welcome.png)

## Benchmarks at a glance

Measured live on GitHub-hosted CI runners (`ubuntu-latest` + `windows-latest`)
against all installable CLI competitors in the same job
(`benchmarks/results.json`,
[run 50552398228](https://github.com/ftooling/fcode/actions/runs/50552398228)):

| Tool | Ubuntu `--version` warm | Windows `--version` warm | Ubuntu peak RSS | Cold `--version` (Ubuntu) | Binary (Ubuntu / Windows) |
|---|---:|---:|---:|---:|---:|
| `fcode` | 1.10 ms | 31.27 ms | 4.1 MiB | 1.03 ms | 23.5 MB / 17.2 MB |
| `opencode` | 81.50 ms | 196.18 ms | 88.9 MiB | 79.88 ms | 270.5 MB / 272.6 MB |
| `claude` | 10.39 ms | 62.34 ms | 40.2 MiB | 9.45 ms | 324.4 MB / 326.5 MB |
| `codex` | 36.83 ms | 115.63 ms | 48.9 MiB | 34.74 ms | 0.0 MB / 0.0 MB |
| `gemini` | 1291.13 ms | 2642.90 ms | 211.4 MiB | 1244.44 ms | 0.0 MB / 0.0 MB |
| `aider` | 613.87 ms | 1308.44 ms | 75.8 MiB | 615.78 ms | 0.0 MB / 0.1 MB |

| Internal fcode metric | Measured |
|---|---:|
| Daemon RSS, idle (Ubuntu) | **13.6 MiB** |
| Daemon RSS, 10 sessions (Ubuntu) | **14.3 MiB** |
| Hash read (20k lines, Ubuntu) | **1.43 ms** |
| 200 atomic LINE#HASH edits (Ubuntu) | **3.50 ms** |
| Hash edit throughput (Ubuntu / Windows) | **57,201 / 33,720 edits/s** |
| In-process MCP DuplexStream dispatch median | **0.33 ms** (500 samples) |
| SQLite WAL + sqlite-vec (v0.1.9) + FTS5 RRF (`k=60`) median | **2.18 ms** (1,000 events) |
| Hermes Harness-Bench | **7/7 (100.0%)** in **4.63 ms** |

Cells marked `N/A (not installed)` or `N/A (install failed)` mean the official CLI
package was not measured on that runner. Full methodology, caveats, and architecture
comparison: [Benchmarks](./benchmarks.md).

## Open standards

fcode speaks protocols it does not own, and says so:

- **MCP** `2026-07-28` server over stdio with SHA-256-locked tool schemas, plus
  a v1.0.5 external MCP client supporting stdio, Streamable HTTP, and SSE.
- **ACP** v1 and v2 with a real engine executor behind `fcode acp`.
- **OpenAI-compatible** chat completions, the **Responses API**, **Anthropic
  Messages**, **Gemini generateContent**, and **Vertex AI** `generateContent`
  (pure-Rust ADC/OAuth2) wire formats for custom providers.
- **OpenTelemetry** `gen_ai.chat` spans and an append-only **SQLite** journal
  (WAL, FTS5, sqlite-vec).

v1.0.5 also adds a shared two-step provider setup across CLI, TUI, and
Desktop: pick a detected local server or any of the 330 catalog providers,
then connect with an API key, one-click local connect, or Vertex AI ADC. The
external MCP client scopes servers per session with a trust policy and tears
them down when the session ends.

The full list, with the exact versions fcode pins, is on the
[Open Standards](./standards.md) page.
