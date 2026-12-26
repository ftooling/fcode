<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

# Build an fcode Vertical Pack in 5 Minutes

Vertical Packs extend `fcode` with domain-specific modes, bounded declarative UI panels, slash commands, and sandboxed stdio MCP bridges, without bundling webview extensions or modifying core `fcode`.

This guide uses [`ftooling/vertical-template`](https://github.com/ftooling/vertical-template).

## 1. Scaffold from `vertical-template`

```bash
git clone https://github.com/ftooling/vertical-template my-vertical
cd my-vertical
cargo test --workspace
```

## 2. Edit the Vertical Pack v2 Manifest

Inside `plugin/plugin.toml` (or your pack manifest), define:

- `[vertical]`: `id`, `name`, `description`, `accent` hex color, and `schema_version = 1`.
- `[[modes]]`: named workflow modes with scoped `system_prompt_append` and permission profiles (`ask`, `plan`, `auto-edit`). Note that a session's explicit `runtime_mode` acts as an upper permission ceiling.
- `[[ui_panels]]`: declarative `schema_version = 1` read-only panels rendered safely and escaped by both Desktop and TUI hosts.
- `[[mcp_servers]]`: stdio MCP bridge launched with the canonical session workspace `cwd` and protected by OS teardown (Unix process groups / Windows Job Objects).

See [`docs/PLUGIN_SDK.md`](./PLUGIN_SDK.md) for the complete schema reference.

## 3. Build and Smoke-Test Your MCP Bridge

```bash
cargo build --release --workspace
fcode plugins install ./plugin
fcode plugins list
fcode commands list
```

Verify your MCP server responds cleanly to `tools/list` and fails closed when inputs fall outside the session workspace.

## 4. Activate in a Session

- **CLI / API:** attach via `POST /api/v1/sessions/{id}/vertical` or run `fcode plugins inspect <id>`.
- **TUI:** open a session and select your vertical mode via slash command or `fcode attach <SESSION_ID>`.
- **Desktop:** pick your vertical from the session chrome; declarative panels appear in the inspector.

## 5. Production Reference Packs

Inspect real-world packs built on the exact same contract:

- [`ftooling/fsecurity`](https://github.com/ftooling/fsecurity): scope-bound defensive security auditing (SARIF 2.1.0, fail-closed Scope Guard)
- [`ftooling/fmath`](https://github.com/ftooling/fmath): exact rational/interval arithmetic and Lean 4 proof checks
- [`ftooling/freverse`](https://github.com/ftooling/freverse): static-only ELF/PE/Mach-O binary analysis
