<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

# Build an fcode Vertical Pack in 5 Minutes

Vertical Packs extend `fcode` with domain-specific modes, bounded declarative UI panels, slash commands, and stdio MCP bridges, without bundling webview extensions or modifying core `fcode`.

> **Security model:** Vertical activation launches stdio MCP bridges with the daemon user's filesystem permissions. The canonical working directory, cleared environment, and process-group / Windows Job Object teardown do **not** confine filesystem access. Only install and activate trusted bridge executables from reviewed commits.

This guide uses [`ftooling/vertical-template`](https://github.com/ftooling/vertical-template).

## 1. Scaffold from `vertical-template`

```bash
git clone https://github.com/ftooling/vertical-template my-vertical
cd my-vertical
cargo test --workspace
```

## 2. Edit the Vertical Pack v2 Manifest

Place `fcode-plugin.toml` in the plugin directory (for example `plugin/fcode-plugin.toml`), which is the filename discovered by the loader:

- `[vertical]`: `id`, `display_name`, `description`, and `accent_hex` (validated hex color). Note that `schema_version = 1` belongs to each declarative panel's JSON response payload, not to `[vertical]`.
- `[[modes]]`: named workflow modes with scoped `system_prompt_append` and permission profiles (`ask`, `plan`, `auto-edit`). A session's explicit `runtime_mode` acts as an upper permission ceiling.
- `[[ui_panels]]`: declarative read-only panel definitions whose `schema_version = 1` payloads are rendered safely and escaped by both Desktop and TUI hosts.
- `[[mcp_bridges]]`: stdio MCP bridge entries (name, command, args, and optional capabilities) launched with the canonical session workspace `cwd` and cleaned up on teardown (Unix process groups / Windows Job Objects).

See [`docs/PLUGIN_SDK.md`](./PLUGIN_SDK.md) for the complete manifest and panel schema reference.

## 3. Build, Pin, and Install Your Pack

`fcode plugins install` requires an HTTPS Git repository URL and an exact 40-character commit SHA pin:

```bash
cargo build --release --workspace
fcode plugins install https://github.com/<org>/<my-vertical>.git --pin <40-char-commit-sha>
```

If `fcode-daemon` is already running, restart the daemon so it discovers the newly installed pack before listing commands:

```bash
fcode plugins list
fcode commands list
```

Verify your MCP bridge binary responds cleanly to `tools/list` and fails closed when inputs fall outside the session workspace.

## 4. Activate in a Session

- **API:** `POST /api/v1/sessions/{id}/vertical` with JSON body `{"vertical":"<id>"}`.
- **TUI:** attach to a session with `fcode attach <SESSION_ID>` and run `/vertical <id>` (or a declared mode slash command).
- **Desktop:** run `/vertical <id>` (or a mode command) in the composer, then open the inspector to view declarative panels. The session chrome displays the active vertical as a badge.

## 5. Production Reference Packs

Inspect real-world packs built on the exact same contract:

- [`ftooling/fsecurity`](https://github.com/ftooling/fsecurity): scope-bound defensive security auditing (SARIF 2.1.0, fail-closed Scope Guard)
- [`ftooling/fmath`](https://github.com/ftooling/fmath): exact rational/interval arithmetic and Lean 4 proof checks
- [`ftooling/freverse`](https://github.com/ftooling/freverse): static-only ELF/PE/Mach-O binary analysis

Each reference pack also has preview release artifacts: `fsecurity` and `fmath`
publish Linux previews with `SHA256SUMS.txt`, which covers the packaged release
files and not GitHub's source archives; `freverse` publishes a Linux x86_64
preview tarball with the same `SHA256SUMS.txt` coverage and builds from source
on other platforms; `vertical-template` is the source template for manifest v2
packs.
