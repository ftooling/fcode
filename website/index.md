---
layout: home
homeShowcase: true
title: fcode
previewTitle: "Open source coding agent, written in Rust"
titleTemplate: open source coding agent
description: "fcode is an open source, local-first coding agent written in Rust: terminal UI, desktop app, CLI and MCP share one daemon on your own machine."
tagline: "One coding agent in your terminal and on your desktop."
---

# fcode

The coding agent that lives on your computer. Open source, written in Rust. Use it in your terminal or as a desktop app. [Read the docs](./getting-started.md).

## Install

**Linux and macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

**Or use a package manager**

```bash
npm install -g @ftooling/fcode      # Linux and macOS (x64, arm64), Windows (x64)
brew install ftooling/tap/fcode     # macOS, Linux
scoop bucket add fcode https://github.com/ftooling/scoop-bucket; scoop install fcode   # Windows
```

Try it without installing: `npx @ftooling/fcode`.

## Start in the terminal. Finish on the desktop.

Start in the terminal and continue in the desktop app. Both show the same session, so you can switch whenever you want.

![fcode terminal app showing the welcome screen and a session prompt](/demo/tui-welcome.png)

![fcode desktop app showing a session workspace and checks matrix](/demo/desktop-dark.png)

[Desktop app](./desktop.md)

## It can't write over a line you just changed.

This holds for line edits. fcode checks the line number and hash before writing, and `/undo` restores the last change.

```text
agent saw  12#173e4451| let retries = 3;
file has   12#a81c1972| let retries = 5;
result     stale anchor
$ /undo
```

[CLI and TUI](./cli-tui.md)

## Commands run in a sandbox.

This holds for local sessions: Landlock on Linux, Seatbelt on macOS, AppContainer on Windows. If the sandbox cannot start, the command does not run, and remote WSL and SSH sessions have no sandbox yet.

- your project: allowed
- `~/.ssh`: blocked
- tools of the system: allowed

[Security model](./security.md)

## Use the model you like.

Run Ollama, LM Studio, llama.cpp, or vLLM locally, or connect Anthropic, OpenAI, or Gemini with your own key.

Ollama, LM Studio, llama.cpp, vLLM, Anthropic, OpenAI, Gemini.

[Providers](./providers.md)

## Small and fast

`fcode --version` answers in 1.27 ms on Ubuntu, and the idle daemon uses 15.1 MiB. See the [benchmarks page](./benchmarks.md) and [results.json](https://github.com/ftooling/fcode/blob/main/benchmarks/results.json).

Add-ons: [fsecurity](https://github.com/ftooling/fsecurity) (scope-bound security audits with SARIF reports), [fmath](https://github.com/ftooling/fmath) (exact math and Lean 4 proof checks), [freverse](https://github.com/ftooling/freverse) (static analysis for ELF, PE, and Mach-O binaries).

Next: [Getting started](./getting-started.md), [GitHub](https://github.com/ftooling/fcode), [Releases](https://github.com/ftooling/fcode/releases).
