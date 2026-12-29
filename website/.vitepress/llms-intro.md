# fcode

> Open source, local-first coding agent written in Rust: terminal UI, desktop
> app, CLI and MCP share one daemon on your own machine, with built-in `/swarm`
> orchestration. License: AGPL-3.0-or-later. Publisher: ftooling.

`fcode` keeps one append-only SQLite journal as the source of truth. The daemon
is the only writer, so the CLI, terminal UI, desktop app, ACP and MCP clients
share the same session state. Zero configuration is needed on first launch:
provider keys from the environment and local model servers are detected
automatically, and `/connect` searches 330 model providers. File, shell,
network, plugin and swarm limits fail closed.

## Quick facts

- Runtime: native Rust, edition 2024, Rust 1.90 or newer; no Python, LiteLLM or Electron
- Clients: `fcode` CLI, `fcode-tui` (Ratatui), `fcode-desktop` (Tauri v2), `fcode-mcp`, `fcode acp`
- Sandbox: Linux Landlock, macOS Seatbelt, Windows AppContainer, fail-closed
- Storage: SQLite in WAL mode with FTS5 full-text search and sqlite-vec
- Full reference: https://ftooling.dev/fcode/llms-full.txt
- Source: https://github.com/ftooling/fcode
- Website: https://ftooling.dev/fcode/
- Security: security@ftooling.dev
