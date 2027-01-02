# fcode Plugin SDK

Status: v1.1.0. Code: `crates/fcode-plugin`. Reference plugins:
`examples/plugins/`.

fcode ships a Cordis-inspired composable plugin runtime: a service registry with
`inject`/`provide` dependency injection, a deterministic lifecycle, an
`EffectScope` for teardown, a capability-scoped security manifest, pre/post-tool
middlewares, and custom commands.

---

## 1. What a plugin is

A plugin is a directory with a `fcode-plugin.toml` manifest at its root. The
manifest declares:

- who the plugin is (`name`, `version`, `description`);
- what it may do (`capabilities`);
- what it exposes to other plugins (`provide`);
- what it needs from other plugins (`inject`);
- how it intercepts tool calls (`[[middlewares]]`);
- what commands it adds (`[[commands]]`).

The host validates the manifest **before** the plugin ever runs: unknown
capabilities, missing services, dependency cycles, and malformed commands are
rejected at load time with a visible error, not discovered at call time.

```text
fcode-plugin.toml   manifest + capability grant
src/                plugin implementation (register / start / ready / dispose)
fcode plugins …     lifecycle and inspection CLI
```

---

## 2. Quick start

```bash
fcode plugins create my-plugin
fcode plugins inspect my-plugin
fcode plugins enable my-plugin
fcode plugins run my-plugin hello
```

`fcode plugins create <name>` scaffolds the manifest, the lifecycle entry
points, and a sample command so the plugin loads immediately. `inspect` prints
the parsed manifest, the granted capability set, the resolved `inject`/`provide`
graph, and the registered middlewares and commands.

---

## 3. Manifest: `fcode-plugin.toml`

```toml
[plugin]
name = "my-plugin"
version = "0.1.0"
description = "Example plugin"

# Capabilities this plugin asks the host to grant.
capabilities = ["tools.read", "commands.register"]

# Services this plugin exposes to the registry.
provide = ["my-plugin/greeting"]

# Services this plugin requires; every one must exist before `register`.
inject = ["fcode/statusline"]

[[commands]]
name = "hello"
description = "Print a greeting through the plugin runtime."

[[middlewares]]
name = "guard-runs"
hook = "post_tool"
order = 10
```

### 3.1 `[plugin]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Unique kebab-case identifier. |
| `version` | string | yes | Bounded semver-style version. |
| `description` | string | no | Shown by `fcode plugins list` and `inspect`. |

### 3.2 `capabilities`

`capabilities` is a list of strings. Each entry is checked against the known
capability set when the manifest is loaded; an unknown capability fails the
load. Capabilities are the **only** authority a plugin gets: the runtime never
infers extra rights from `inject` or from a service name.

| Capability | Grants |
|---|---|
| `tools.read` | Observe read-only tool calls (file reads, search) in the middleware chain. |
| `tools.edit` | Observe mutating tool calls (edit/write) in the middleware chain. |
| `shell.run` | Observe `run_command` invocations. |
| `commands.register` | Register entries through `[[commands]]`. |
| `middlewares.register` | Register pre/post-tool middlewares. |
| `statusline.render` | Contribute to the `fcode statusline` companion output. |
| `journal.read` | Read the session journal projection. |
| `memory.read` | Read workspace memory items. |
| `web.fetch` | Observe guarded `web_fetch`/`docs_lookup` requests. |

Rules:

- the capability list is evaluated at load and again when a middleware or
  command is invoked;
- a denied capability is a visible error, never a silent no-op;
- widening a capability is a manifest change and re-runs the full validation.

### 3.3 `provide` and `inject`

Plugins communicate only through the service registry:

- **`provide = ["<plugin>/<service>"]`** publishes a service during `register`.
- **`inject = ["<plugin>/<service>"]`** declares a dependency the plugin cannot
  start without.

The host builds a dependency DAG from these declarations:

- a missing `inject` target fails `register` with the exact unmet service;
- a cycle between plugins fails `register`; the DAG must be acyclic;
- services are resolved once, at `start`, and are stable for the plugin's
  lifetime.

Two plugins never call each other directly; they meet at the registry, which
keeps the graph inspectable by `fcode plugins inspect`.

### 3.4 `[[middlewares]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Unique middleware id. |
| `hook` | `pre_tool` \| `post_tool` | yes | Runs before or after the dispatcher. |
| `order` | integer | no | Ascending order within a hook; ties break by plugin name. |

Semantics:

- a **`pre_tool`** middleware sees the tool name and arguments before the
  dispatcher runs and may **allow** or **deny** the call; a deny becomes a
  normal failed `ToolCallCompleted` the model can see, exactly like the policy
  gate;
- a **`post_tool`** middleware sees the bounded result after completion;
- middlewares never bypass the engine's write-ahead claim, the approval gate,
  or the workspace policy; they can only tighten a decision;
- a middleware panic is caught and treated as a denial for `pre_tool` and as a
  no-op for `post_tool`;
- a plugin without `middlewares.register` cannot install a middleware even if
  it lists `[[middlewares]]`: the manifest check wins.

### 3.5 `[[commands]]`

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Command name, unique across enabled plugins. |
| `description` | string | no | Shown in `fcode plugins inspect`. |

Commands run through `fcode plugins run <plugin> <command>` (CLI) and are
listed by `fcode plugins inspect <plugin>`. A command inherits the plugin's
capability grant and the same tool policy as any other host action; it cannot
widen it.

---

## 4. Lifecycle

```text
register  ->  start  ->  ready  ->  (running)  ->  dispose
```

| Phase | Contract |
|---|---|
| `register` | Validate the manifest, publish `provide` services, resolve `inject`. Failure here means the plugin never starts. |
| `start` | Open resources, wire middlewares and commands. |
| `ready` | The plugin is visible to users and other plugins; `fcode plugins list` shows `ready`. |
| `dispose` | Tear down everything the plugin created. Runs exactly once, even on shutdown or reload. |

Determinism rules:

- phases run in order, once, for every enabled plugin;
- `fcode plugins reload` runs `dispose` then the full sequence again;
- `EffectScope` owns every subscription, timer, and hook a plugin registered:
  `dispose` ends the scope, so nothing leaks across a reload;
- a failure in `start` or `ready` rolls back to `dispose` and marks the plugin
  `failed` with the reason;
- disabled plugins are parsed but never reach `register`.

---

## 5. CLI reference

```bash
fcode plugins list                       # name, version, state, capabilities
fcode plugins create <name>              # scaffold manifest + lifecycle + command
fcode plugins inspect <name>             # parsed manifest, grants, DI graph, hooks
fcode plugins install <path-or-source>   # validate and copy into the plugin store
fcode plugins enable <name>
fcode plugins disable <name>
fcode plugins reload <name>              # dispose + full lifecycle again
fcode plugins run <name> <command>       # invoke a declared [[commands]] entry
```

Every command validates the manifest first; `install` never executes plugin
code before the capability check passes. A workspace plugin under
`<workspace>/.fcode/plugins/` is listed as `off` with the reason
`workspace plugins are not started yet; install it for the user`; the daemon
does not start it, and `fcode plugins enable` refuses it with that reason
without writing state. `fcode plugins install --workspace` prints that same
reason; install the plugin for the user instead.

---

## 6. Reference plugins

Three plugins ship under `examples/plugins/`. They are the executable
specification for the runtime. Read them before writing your own.

### 6.1 `git-guard-plugin`

Demonstrates **`pre_tool` middlewares and the deny path**.

- Declares `tools.edit` and `shell.run` so it can observe writes and git
  commands.
- Installs a `pre_tool` middleware that inspects mutating calls and denies
  actions that would violate repository hygiene (for example, a commit authored
  under a non-maintainer identity or a staged secret pattern), returning a
  visible tool error the model can react to.
- Shows that a denial is a normal failed tool completion: the journal records
  the attempt, the dispatcher is never reached, and no approval is skipped.

```bash
fcode plugins inspect git-guard-plugin
fcode plugins enable git-guard-plugin
```

### 6.2 `pr-helper-plugin`

Demonstrates **`[[commands]]` and `journal.read`**.

- Registers a command that reads the session journal projection and drafts a
  focused PR summary from the turn history.
- Declares only the capabilities it needs (`commands.register`, `journal.read`);
  it has no write or shell authority at all.
- Shows command registration, description wiring, and invocation:

```bash
fcode plugins inspect pr-helper-plugin
fcode plugins run pr-helper-plugin <command>
```

### 6.3 `custom-statusline-plugin`

Demonstrates **`provide`/`inject` and `statusline.render`**.

- Provides its own statusline service and injects the host `fcode/statusline`
  service to compose with the built-in companion.
- Renders extra session context into `fcode statusline` output.
- Shows `EffectScope` hygiene: the render subscription is owned by the scope
  and disappears on `dispose`/`reload`.

```bash
fcode statusline
fcode plugins reload custom-statusline-plugin
fcode statusline   # output returns to the built-in renderer after disable
```

---

## 7. Security boundaries

- Capabilities are declared, granted, and re-checked; nothing is implicit.
- Middlewares can only tighten a decision. They cannot approve what the
  approval gate would ask about, bypass the workspace path policy, or widen the
  shell allowlist.
- Plugin commands run under the same tool policy as the rest of the host.
- A manifest with an unknown capability, a duplicate command, a DI cycle, or a
  missing service fails closed at load.
- Plugins are part of the same trust boundary as the desktop frontend: treat
  third-party manifests like third-party code and review them before
  `fcode plugins install`.
- Workspace plugins are listed but not started yet. Installed user plugins are
  trusted as third-party code only after explicit enablement, and a workspace
  plugin never replaces a user plugin of the same name.

See [SECURITY_MODEL.md](SECURITY_MODEL.md) and
[ADR-0009](adr/0009-cordis-plugin-architecture.md).

---

## 8. Checklist for a new plugin

1. `fcode plugins create <name>`.
2. Declare the smallest `capabilities` set that works.
3. Publish `provide` services and declare `inject` dependencies; keep the DAG
   acyclic.
4. Implement `register`/`start`/`ready`/`dispose`; put every subscription in an
   `EffectScope`.
5. Add `[[middlewares]]` only where they tighten behavior, and `[[commands]]`
   for user-facing actions.
6. Run `fcode plugins inspect <name>` until the graph is what you expect, then
   `just ci`.

Every source file carries:

```rust
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
```

---

## 9. v1.0.5 bundle substrate, slash commands, and pinning

- `pre_tool` and `post_tool` middlewares both execute in the workspace
  dispatcher. A `deny` becomes a visible tool error; `annotate` notes are
  attached to the tool output.
- Bundles may declare `[[commands]]` with names such as `math`, `/math`,
  `prove`, `hack`, or `bounty`, plus `[[tools]]` and `[[mcp_bridges]]`.
- The daemon exposes `GET /api/v1/commands` and `POST /api/v1/commands/run`.
  Plugin command execution is bounded to 30 seconds and 1 MiB of output, kills
  the Unix process group on timeout, and installs reject symlinked staged trees
  and hidden staging directories.
  `fcode commands list|run`, the TUI unknown-slash fallback, and Desktop slash
  palette/dispatch all use the same endpoints.
- `fcode plugins install` and `fcode skills install` accept `--version` and
  `--sha256` in addition to `--pin`; `fcode mcp install --manifest` verifies
  `--version` and `--sha256` against the bridge manifest file. Mismatches fail
  and remove the staged copy.
- `fmath` and `fsecurity` are not bundled; the substrate is generic and tested
  with temporary bundle manifests.

## 10. v1.0.6 vertical packs and declarative UI panels

v1.0.6 adds an optional, backwards-compatible v2 manifest surface for vertical
workbenches. Existing v1.0.5 manifests parse without changes.

```toml
name = "example-vertical"
version = "0.1.0"
description = "Generic example vertical pack"
capabilities = ["commands.register", "process", "ui.panels", "vertical.mode", "mcp.bridge"]

[vertical]
id = "example"
display_name = "Example Workbench"
playful_name = "Example Lab"
tagline = "A small generic vertical template"
accent_hex = "#E5484D"
accent_ink_dark = "#FF6B70"
accent_ink_light = "#090D12"
default_mode = "focus"
system_prompt_file = "prompts/vertical.md"

[[modes]]
id = "focus"
slash_command = "/example"
label = "Example Focus"
description = "Focused read-only workflow"
permission_profile = "plan"
system_prompt_append = "Stay within the example workflow."
default_tools = ["read_file", "search"]
required_capabilities = ["commands.register", "process"]

[[ui_panels]]
id = "example_status"
title = "Example Status"
slot = "inspector"
kind = "status_ledger"
source_command = "status_json"
refresh_on = "turn_end"
actions = [{ id = "refresh", label = "Refresh", command = "status_json", args = [] }]
```

Validation rules:

- `[[ui_panels]]` requires the `ui.panels` capability; `[[modes]]` requires
  `vertical.mode`; `source_mcp_tool` requires `mcp.bridge`. `[vertical]` metadata
  alone needs no panel capability, and a panel's `source_command` requires
  `process`. Panel action commands must reference a declared plugin command or
  a declared mode slash command.
- `accent_hex`, `accent_ink_dark`, and `accent_ink_light` must be `#RRGGBB`.
- `system_prompt_file` is resolved only inside the plugin directory; absolute
  paths, `..`, backslashes, symlinks, non-regular files, and files over 64 KiB
  are rejected.
- Modes use one of `ask`, `plan`, `auto-edit`, or `swarm-auto`. Slash commands
  start with `/` and are unique per manifest. `required_capabilities` must name
  declared capabilities.
- Slots: `sidebar`, `inspector`, `topbar_badge`, `workbench_tab`.
- Panel kinds and the schema_version=1 JSON contract:

```json
{"schema_version":1,"kind":"status_ledger","badge":{"label":"...","tone":"neutral|accent|ok|warn|danger"},"items":[{"label":"...","value":"...","tone":"..."}]}
{"schema_version":1,"kind":"key_value","entries":[{"key":"...","value":"..."}]}
{"schema_version":1,"kind":"table","columns":["..."],"rows":[["..."]],"empty_text":"..."}
{"schema_version":1,"kind":"log_stream","lines":[{"ts":"...","level":"info|warn|error","text":"..."}]}
{"schema_version":1,"kind":"action_bar","actions":[{"id":"...","label":"...","command":"...","args":["..."]}]}
```

Panel sources are declared plugin commands or MCP tools. Fetches time out
after 15 seconds and are bounded to 256 KiB; payloads are validated before the
host renders escaped text. No plugin HTML, CSS, or JavaScript is evaluated.

Daemon endpoints:

- `GET /api/v1/verticals` lists active packs, modes, panels, and MCP bridges.
- `GET /api/v1/verticals/{id}/panels/{panel_id}` validates and returns one panel
  payload (optional `session_id` and `cwd` query parameters).
- `POST /api/v1/sessions/{id}/vertical` accepts `vertical`, `mode`,
  `slash_command`, or `clear`. Activation injects validated prompt fragments,
  applies the mode permission profile, and attaches declared MCP bridges.
- Vertical MCP bridges inherit the canonical session workspace `cwd`; workspaces
  resolving inside the fcode config or data directories are rejected.
- `POST /api/v1/sessions` accepts optional `vertical` and `mode` fields.

See `examples/plugins/example-vertical` and ADR 0017.

## 11. Lifecycle hooks (sessions, compaction, sub-agents)

Plugins may declare bounded, read-only lifecycle hooks. Hooks are declared in
the manifest, require the `hooks.lifecycle` capability, and executable hooks
also require `process`. They can observe, annotate, warn, or guard
`before_compaction`; they never widen session permissions, approvals, or
capabilities.

```toml
capabilities = ["hooks.lifecycle", "process"]

[[hooks]]
name = "session-note"
event = "session_start"
action = "annotate"
message = "workspace opened"

[[hooks]]
name = "compaction-guard"
event = "before_compaction"
action = "block"
executable = "sh"
args = ["-c", "exit 0"]
timeout_ms = 5000
```

Hook fields:

| Key | Type | Required | Meaning |
|---|---|---|---|
| `name` | string | yes | Unique hook name within the plugin (`[A-Za-z0-9_.-]`, max 48 bytes). |
| `event` | string | yes | One of the six lifecycle events below. |
| `action` | `observe` \| `annotate` \| `warn` \| `block` | yes | What the hook does with its result. |
| `message` | string | no | Bounded visible note for `annotate` and `warn` (max 1024 bytes, control characters rejected); on a blocked `block` hook it prefixes the block reason derived from stderr or exit details. |
| `executable` | string | no | Bare program name; required for `block`, omitted means declarative only. |
| `args` | string array | no | Arguments passed verbatim to the executable (max 32, 1024 bytes each). |
| `timeout_ms` | integer | no | Per-hook timeout in `100..=15000`; defaults to `5000`. |

A manifest may declare at most 64 hooks (`MAX_PLUGIN_HOOKS`).

Isolation and limits:

- Hooks run with a cleared environment containing only `PATH`, `HOME` (plus
  Windows essentials on Windows), and `FCODE_HOOK_EVENT`,
  `FCODE_HOOK_PLUGIN`, and `FCODE_HOOK_NAME`.
- The event payload is delivered as JSON on stdin (max 32 KiB); the hook runs
  with the workspace as its current directory.
- Each of stdout and stderr is capped at 16 KiB; visible messages are capped at
  2 KiB. Exceeding a limit is a visible error.
- On timeout, output overflow, and once the direct hook process exits, the
  host kills remaining descendants with the process group (a Windows Job
  Object on Windows) so inherited pipes are released.
- Matching hooks run in deterministic order: plugin name ascending, then hook
  name ascending. Every error, timeout, output overflow, annotation, warning,
  and block is visible in the dispatch report and host logs.
- Only `action = "block"` on `before_compaction` can deny a lifecycle point.
  The hook is a guard: exit 0 allows compaction without blocking, and any
  failure, timeout, output overflow, payload too large, or missing capability
  blocks compaction with a visible `hook_blocked` error. `block` requires an
  `executable` and is rejected on any other event at manifest validation.

Every stdin payload is a JSON object with the canonical `event` field plus
these event-specific fields:

| Event | Payload fields |
|---|---|
| `session_start` | `session_id`, `cwd`, `model`, `title`, `permission`, `surface`, `environment_id`, `trust_mcp`, `vertical` |
| `prompt_sent` | `session_id`, `cwd`, `model`, `title`, `turn_id`, `text` (truncated to 8000 chars), `text_truncated`, `image_count` |
| `file_changed` | `session_id`, `cwd`, `tool`, `operation` (`edited`, `written`, `deleted`), `path`, `turn_id`, `call_id` |
| `before_compaction` | `session_id`, `cwd`, `model`, `title`, `event_count`, `last_seq`, `dropped_messages`, `retained_messages`, `reason`, `phase` (`before`) |
| `after_compaction` | `session_id`, `cwd`, `model`, `title`, `event_count`, `last_seq`, `dropped_messages`, `retained_messages`, `reason`, `phase` (`after`) |
| `subagent_end` | `run_id`, `agent_id`, `role`, `session_id`, `cwd`, `model`, `goal` (truncated to 2000 chars), `status` (`completed`, `cancelled`, `failed`), `stop`, `tool_count`, `touched_files` (max 200, 512 chars each), `text` (truncated to 4000 chars), `duration_ms` |

Each hook result in a report includes `plugin`, `hook`, `event`, `action`,
`status` (`ok`, `failed`, `timed_out`, `output_exceeded`, `payload_too_large`,
`capability_denied`), `ok`, `blocked`, `exit_code`, `message`, bounded `stdout`
and `stderr`, and `duration_ms`. A dispatch report carries `event`, `blocked`,
and ordered `results`.

Daemon integration:

- Interactive session creation through the HTTP API and the TUI handoff
  returns `hooks.session_start` (and `hooks.prompt_sent` when an inline prompt
  ran through the HTTP/TUI prompt path).
- Interactive prompt submission through the HTTP/TUI prompt path returns
  `hooks.prompt_sent`.
- IPC `StartSession` dispatches the same `session_start` hooks, and IPC
  `SubmitPrompt` dispatches `prompt_sent` before the turn starts, but the IPC
  protocol carries no hook report: `StartSession` answers with `session_id`,
  `turn_id`, and `seq`, and `SubmitPrompt` answers with an immediate `Ack`.
  Both records are written to the daemon log instead.
- Successful `edit_file`, `write_file`, and `delete_file` calls dispatch
  `file_changed` and append visible hook notes to the tool output.
- `POST /api/v1/sessions/{id}/compact` accepts optional `dropped_messages`,
  `retained_messages`, and `reason`, dispatches `before_compaction` then
  `after_compaction`, returns both reports and `visible_messages`, or returns
  `409 hook_blocked` when a guard denies compaction. The TUI `/compact` command
  calls this endpoint before compacting its local transcript.
- Swarm worker completion dispatches `subagent_end` and emits visible hook
  messages on the swarm event stream.
- Background scheduler jobs, ACP sessions, and automation planner sessions are
  excluded from lifecycle hook dispatch.
