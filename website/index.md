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

Open source coding agent written in Rust. One local daemon serves the terminal UI, desktop app, CLI, and MCP clients. [Read the docs](./getting-started.md).

## Install

macOS / Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

Windows:

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

## One session, terminal and desktop

Start in the terminal and continue in the desktop app. Both show the same session.

![Diagram: CLI, TUI, and Desktop share one daemon and SQLite journal](/diagrams/architecture-dark.svg)

[Desktop app](./desktop.md)

## Edits you can refuse or undo

An edit is refused when the lines changed since fcode read them, and `/undo` brings the old state back.

![fcode desktop session with transcript and checks](/demo/card/desktop-sessions.webp)

[CLI and TUI](./cli-tui.md)

## Commands run in a sandbox

Landlock on Linux, Seatbelt on macOS, AppContainer on Windows. If the sandbox cannot start, the command does not run. Remote WSL and SSH sessions have no sandbox yet.

![Diagram: five steps of every tool call from policy to sandbox](/diagrams/tool-call-path-dark.svg)

[Security model](./security.md)

## Local models or your own key

Use Ollama, LM Studio, llama.cpp, or vLLM locally, or connect a provider from `/connect` with your own key.

![fcode desktop Settings hub](/demo/desktop-settings.webp)

[Providers](./providers.md)

## Small and fast

`fcode --version` answers in 1.27 ms on Ubuntu, and the idle daemon uses 15.1 MiB. See the [benchmarks page](./benchmarks.md) and [results.json](https://github.com/ftooling/fcode/blob/main/benchmarks/results.json).

Add-ons: [fsecurity](https://github.com/ftooling/fsecurity), [fmath](https://github.com/ftooling/fmath), [freverse](https://github.com/ftooling/freverse).

Next: [Getting started](./getting-started.md), [GitHub](https://github.com/ftooling/fcode), [Releases](https://github.com/ftooling/fcode/releases).
