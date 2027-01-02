---
description: "Add capabilities to fcode with skills, plugins, one-click connectors and local or remote MCP servers, and see the rules that keep them safe."
tagline: "Add abilities with skills, plugins, connectors and MCP servers."
---

# Extensions: MCP, Plugins, Skills

Status: v1.1.0. fcode's extension surfaces are small and declarative: skills are
markdown, plugins are a TOML manifest plus a command list, connectors are
one-click templates into the MCP registry. Every remote install is pinned to a
full 40-character commit SHA, so a mutable upstream cannot change what runs on
the next launch.

The CLI commands below are mirrored in the desktop **Settings** hub and the
**Plugins & Skills** page, which keeps Plugins and Skills in separate tabs.
Raw config files and skill/plugin folders open with one click from the desktop
page (and `/mcp config` prints the raw MCP config in the TUI).

## Skills

A skill is a directory with a `SKILL.md` file. fcode discovers them in
precedence order:

| Scope | Root |
|---|---|
| built-in | shipped in the daemon binary (`/swarm`) |
| workspace | `<workspace>/.fcode/skills/<name>/SKILL.md` |
| workspace (legacy) | `<workspace>/.agents/skills/<name>/SKILL.md` |
| global | `~/.config/fcode/skills/<name>/SKILL.md` |

The description shown in listings comes from the front matter `description:`
field, falling back to the first `# ` heading within the first 40 lines. A
workspace or global skill can never shadow the built-in `swarm` entry. Enable
and disable toggles persist in `plugins.json` (`plugins.swarm` for the built-in
command and `skills.<name>` for file skills). The desktop Skills tab can add a
new workspace or global skill and open either skills folder directly; the TUI
exposes the same list with `/skills`.

The agent system prompt includes a concise catalog of enabled skills: each entry
shows the name, scope, and a sanitized, length-capped description. Disabled
skills are omitted. The catalog stops at 64 skills or a 6 KiB byte budget,
whichever comes first, so enabled skills after that limit are omitted from the
prompt. When a task matches a listed skill, the model calls the `skill` tool
with its `name`: for a file-based skill it loads the bounded `SKILL.md`
content, while the built-in `swarm` skill returns `/swarm <goal>` command
guidance rather than loading a `SKILL.md`. The loader rejects unknown or
disabled names, symlinked skill roots, skill directories, or `SKILL.md` files,
and workspace skill roots or paths that resolve outside the canonicalized
workspace; it does not reject every symlinked path component, such as a
`.fcode` directory that points to another directory inside the workspace.
Malformed, oversized, or non-UTF-8 files are reported as normal tool errors
without ending the session. Workspace policy hard-deny rules apply to discovery,
the prompt catalog, and `skill` loads: the standard workspace and global skill
roots are exempt only from the built-in `.fcode` and `~/.config/fcode` directory
deny patterns, while repository-configured hard-deny rules still block them.
Skill text is fenced as untrusted guidance only:
it can suggest a workflow, but it never changes permissions, sandboxing, tool
allowlists, approval policy, or trust boundaries.

```bash
fcode skills list                # discovered skills with scope and path
fcode skills list --json
fcode skills paths               # the roots being scanned
```

The daemon also exposes the same discovery and management through
`GET /api/v1/skills`, `POST /api/v1/skills`, and
`POST /api/v1/skills/{name}/toggle`.

```bash
# install a pinned skill into the user scope
fcode skills install https://github.com/example/journal-summary-skill \
  --pin 0123456789abcdef0123456789abcdef01234567

# install into the current workspace instead
fcode skills install https://github.com/example/journal-summary-skill \
  --pin 0123456789abcdef0123456789abcdef01234567 --workspace
```

Rules:

- the source must be an `https://` Git URL with no whitespace and no `..`;
- `--pin` must be exactly 40 hexadecimal characters: branch and tag names are
  rejected;
- the repository must contain `SKILL.md` at its root, otherwise the install is
  rolled back;
- `.git` metadata is removed after checkout, so an update is a fresh pinned
  install.

With no installed skills present, `list` shows the built-in `swarm` entry and
the hint `no skills found · add .fcode/skills/<name>/SKILL.md`.

## Project instructions

fcode loads repository guidance automatically from the git worktree root (or
the workspace folder when it is not a repository) down to the active working
directory. Parent files appear first and closer files last. At each directory
level `AGENTS.md` is preferred and `CLAUDE.md` is used only when `AGENTS.md` is
absent.

- Per-file limit: 16 KiB; combined limit: 32 KiB, with UTF-8 safe truncation.
- Symlinks must stay inside the repository or workspace root.
- Truncated or skipped files surface warnings and a truncation marker.
- Files are framed as untrusted repository guidance and can never change
  permissions, approval policy, sandbox rules, tool allowlists, or trust
  boundaries.

`GET /api/v1/extensions?cwd=...` and session snapshots list the active files
and warnings. `GET /api/v1/sessions/{id}/instructions` shows one session's
state and `POST /api/v1/sessions/{id}/instructions` with `{"enabled": false}`
turns repository instructions off for that session. New sessions honor the
built-in `plugins.workspace_instructions` toggle in `plugins.json`.

## Plugins: Cordis-inspired DI runtime

A plugin is a directory containing an `fcode-plugin.toml` manifest:

```toml
name = "journal-summary"
version = "1.0.6"
description = "Draft a journal summary from the journal"
capabilities = ["process", "files"]

[[middlewares]]
name = "log"
description = "Log every command execution"

[[commands]]
name = "notes"
description = "Run the journal-summary generator"
executable = "generate-notes"    # bare program name, no path separators
args = ["--from-journal"]
```

### Plugin manifest strict validation

One shared reader (`fcode-plugin`) validates every manifest, in the CLI and in
the daemon alike, so `fcode plugins list` and `GET /api/v1/extensions` always
agree about what is installed and what is broken (`broken_plugins`).
`GET /api/v1/plugins` is the runtime overview of loaded plugins and enablement
hints, not a broken-manifest listing.

- `name`, `version` and `description` are required; `name` must match
  `[a-z0-9_-]` and fit in 1..=48 bytes
- `capabilities` must be one of: `process`, `files`, `network`,
  `tools.register`, `commands.register`, `middleware.tool`, `ui.settings`,
  `ui.panels`, `vertical.mode`, `automation.trigger`, `mcp.bridge`,
  `hooks.lifecycle`
- each contributed extension must declare its capability: `[[commands]]`
  passes manifest validation with `commands.register` alone, but executing a
  command requires `process` and returns a capability denial without it, while
  `process` alone supports execution. Tools, middleware, triggers, bridges,
  modes, panels, settings UI and hooks require `tools.register`,
  `middleware.tool`, `automation.trigger`, `mcp.bridge`, `vertical.mode`,
  `ui.panels`, `ui.settings` and `hooks.lifecycle` respectively (executable
  hooks also require `process`)
- command names must match `[a-zA-Z0-9_-]`
- executables must be bare program names: a path separator or `..` is rejected
- manifest is capped at 256 KiB, and each manifest declares bounded numbers of
  commands, tools, middlewares, triggers, bridges, modes, panels and hooks
  (at most 64 hooks, `MAX_PLUGIN_HOOKS`)
- `version` follows semver
- files a manifest references (`vertical.system_prompt_file`) must exist, stay
  inside the plugin directory, not be a symlink, fit the size cap and be
  UTF-8, checked by the same shared function in the CLI and the daemon

A manifest that fails validation is never skipped silently: `fcode plugins
list` and `GET /api/v1/extensions` report it with its path and reason,
`fcode plugins enable` refuses it, and the daemon logs the same path and
reason.

### Scope

| Scope | Root |
|---|---|
| workspace | `<workspace>/.fcode/plugins/<name>/fcode-plugin.toml` |
| user | `~/.config/fcode/plugins/<name>/fcode-plugin.toml` |

User plugin enable and disable state lives in
`~/.config/fcode/plugins-enabled.json`. `fcode plugins enable|disable` and the
daemon's enable/disable API write that file, and the daemon reads it when it
starts. Built-in plugin toggles live in `~/.config/fcode/plugins.json`; a
missing entry means enabled. `fcode plugins list` reads enabled state from the
running daemon when one is reachable at the same daemon URL that
`enable` and `disable` use; when no daemon runs it reads the files. A user
plugin that is discovered but not enabled is listed as `off` and never runs
until you enable it with `fcode plugins enable <name>`; the CLI listing and
`GET /api/v1/plugins` both name that command while a user plugin is off. A
plugin name in `plugins-enabled.json` enables the **user** plugin of that name
only.

Workspace plugins under `<workspace>/.fcode/plugins/` are listed but not
started yet. `fcode plugins list` and `GET /api/v1/extensions` show such a
plugin as `off` with the reason `workspace plugins are not started yet; install it for the user`;
`fcode plugins enable` refuses it with that reason
and writes no state, and `fcode plugins install --workspace` prints that same
reason. A workspace plugin never replaces a user plugin of the same name. The
empty state hint is `no plugins installed · .fcode/plugins/<name>/fcode-plugin.toml`;
it is not printed when broken plugin directories exist. The desktop Plugins tab lists each plugin with its version,
scope, enabled state and declared permissions (`process`, `files`, `network`),
and offers raw config and global/workspace folder actions without mixing
built-in skills into the list.

### CLI commands

```bash
fcode plugins list                # name, scope, enabled flag, version, description
fcode plugins list --json
fcode plugins inspect journal-summary
fcode plugins enable journal-summary
fcode plugins disable journal-summary

fcode plugins install https://github.com/example/fcode-plugin \
  --pin 0123456789abcdef0123456789abcdef01234567 [--workspace]

fcode plugins reload journal-summary
fcode plugins create journal-summary  # scaffold a new plugin manifest
```

### 3 examples in `examples/plugins/`

1. **journal-summary**: generates a summary from the journal
2. **health-check**: runs `just ci` and reports process/exit code
3. **stats**: summarizes repository statistics (commits, contributors, etc.)

Each example includes an `fcode-plugin.toml`, at least one command, and a
demonstration of `[[middlewares]]` for cross-cutting concerns.

### Lifecycle hooks

Plugins may declare bounded, read-only lifecycle hooks for sessions,
compaction, and sub-agent completion. They require the `hooks.lifecycle`
capability; executable hooks also require `process`. Hooks run with a cleared
environment (only `PATH`, `HOME`, Windows essentials, and `FCODE_HOOK_EVENT`,
`FCODE_HOOK_PLUGIN`, `FCODE_HOOK_NAME`), receive the event JSON on stdin (max
32 KiB), have a per-hook timeout of 100..15000 ms (default 5000), keep at most
16 KiB per output stream, and are torn down with their process group (or
Windows Job Object) on timeout and once the direct hook process exits. They run
in deterministic plugin-name then hook-name order and can never widen
permissions, approvals, or capabilities.

```toml
capabilities = ["hooks.lifecycle", "process"]

[[hooks]]
name = "compaction-guard"
event = "before_compaction"
action = "block"
executable = "sh"
args = ["-c", "exit 0"]
timeout_ms = 5000
```

Fields: `name` (unique, at most 48 bytes, `[A-Za-z0-9_.-]`), `event`, `action`
(`observe`, `annotate`, `warn`, or `block`), optional `message` (at most 1024
bytes, safe display text; a visible note for `annotate`/`warn` and a prefix for
the reason when a `block` hook blocks), optional bare `executable` (required
for `block`), optional `args` (at most 32 arguments, 1024 bytes each), and
optional `timeout_ms` (100..15000, default 5000). A manifest may declare at most
64 hooks (`MAX_PLUGIN_HOOKS`). Only `block` on `before_compaction` is allowed:
exit 0 allows compaction without blocking, and any failure, timeout, output
overflow, payload too large, or missing capability blocks it with a visible
`hook_blocked` error. Errors, timeouts, warnings, annotations, and blocks are
always reported visibly.

Every payload includes the canonical `event` field:

| Event | Payload fields |
|---|---|
| `session_start` | `session_id`, `cwd`, `model`, `title`, `permission`, `surface`, `environment_id`, `trust_mcp`, `vertical` |
| `prompt_sent` | `session_id`, `cwd`, `model`, `title`, `turn_id`, `text` (max 8000 chars), `text_truncated`, `image_count` |
| `file_changed` | `session_id`, `cwd`, `tool`, `operation` (`edited`, `written`, `deleted`), `path`, `turn_id`, `call_id` |
| `before_compaction` | `session_id`, `cwd`, `model`, `title`, `event_count`, `last_seq`, `dropped_messages`, `retained_messages`, `reason`, `phase` (`before`) |
| `after_compaction` | `session_id`, `cwd`, `model`, `title`, `event_count`, `last_seq`, `dropped_messages`, `retained_messages`, `reason`, `phase` (`after`) |
| `subagent_end` | `run_id`, `agent_id`, `role`, `session_id`, `cwd`, `model`, `goal` (max 2000 chars), `status` (`completed`, `cancelled`, `failed`), `stop`, `tool_count`, `touched_files` (max 200, 512 chars each), `text` (max 4000 chars), `duration_ms` |

Reports contain ordered per-hook results with `plugin`, `hook`, `event`,
`action`, `status` (`ok`, `failed`, `timed_out`, `output_exceeded`,
`payload_too_large`, `capability_denied`), `ok`, `blocked`, `exit_code`,
`message`, `stdout`, `stderr`, and `duration_ms`. Interactive session creation
(HTTP API and IPC `StartSession`) and TUI handoff dispatch `session_start`.
Interactive prompt submission (HTTP/TUI prompt path and IPC `SubmitPrompt`)
dispatches `prompt_sent`. Successful `edit_file`, `write_file`, and
`delete_file` calls dispatch `file_changed`. `POST /api/v1/sessions/{id}/compact`
(used by TUI `/compact`) dispatches compaction hooks. Swarm sub-agent completion
dispatches `subagent_end`. Background scheduler jobs, ACP sessions, and
automation planner sessions do not dispatch lifecycle hooks. Matching events
return or emit visible messages; the IPC protocol has no hook report field, so
an IPC dispatch records the report in the daemon log.

## Connectors

Connectors are templates that write a validated MCP server entry into the daemon
registry. Credentials are read from the environment at runtime; no secret is ever
written into `mcp.json`.

```bash
fcode connectors list            # name, description, command, credential env
fcode connectors list --json
fcode connectors add github --scope global
fcode connectors add tavily --scope project --project ~/repo

# the same registry, from the MCP command group
fcode mcp add-connector github --scope global
```

| Connector | Command | Credential |
|---|---|---|
| `github` | `npx -y @modelcontextprotocol/server-github` | `GITHUB_PERSONAL_ACCESS_TOKEN` |
| `exa` | `npx -y exa-mcp-server` | `EXA_API_KEY` |
| `tavily` | `npx -y tavily-mcp` | `TAVILY_API_KEY` |
| `firecrawl` | `npx -y firecrawl-mcp` | `FIRECRAWL_API_KEY` |
| `context7` | `npx -y @upstash/context7-mcp` | `CONTEXT7_API_KEY` |
| `playwright` | `npx -y @playwright/mcp@latest` | none |
| `sqlite` | `npx -y @modelcontextprotocol/server-sqlite` | none |
| `postgres` | `npx -y @modelcontextprotocol/server-postgres` | `DATABASE_URL` |
| `sentry` | `npx -y @sentry/mcp-server` | `SENTRY_AUTH_TOKEN` |
| `linear` | `npx -y linear-mcp` | `LINEAR_API_KEY` |

`scope` must be `global` or `project`; a project scope requires `--project`.
Adding a connector that already exists replaces its entry.

## MCP server

```bash
fcode mcp serve                 # stdio server (spawns fcode-mcp)
fcode mcp list
fcode mcp add local-tools --command /usr/local/bin/my-mcp --scope global
fcode mcp add project-tools --command ./bin/mcp --scope project --project ~/repo
fcode mcp toggle local-tools
fcode mcp inspect local-tools
fcode mcp remove local-tools
```

Configuration: `mcp.json` in the data folder (`$XDG_DATA_HOME/fcode`, else `~/.local/share/fcode`; Windows `%LOCALAPPDATA%\fcode`).

```json
{
  "servers": [
    {
      "name": "project-tools",
      "command": "./bin/mcp",
      "scope": "project",
      "project": "/home/user/repo",
      "enabled": true
    }
  ]
}
```

### Desktop MCP flow

The desktop MCP page keeps the add flow to two clear tabs: **Local (stdio)**
asks for a name, command and arguments, while **Remote (HTTP/SSE)** asks for a
name, URL and optional Bearer/OAuth credentials. Environment variables, custom
headers, scope and project path live under an **Advanced** fold. The list shows
`Ready` / `Offline` / disabled status, transport and auth badges, and toggle or
remove actions. **Open Raw Config** opens a schema-validated in-app editor plus
an **Open in system editor** action; **Open config folder** reveals the live
`mcp.json` location.

### Remote MCP servers

`fcode mcp add` also accepts a remote endpoint:

```bash
fcode mcp add remote-tools --url https://mcp.example.com/rpc --scope global
```

Remote servers run over Streamable HTTP/SSE behind the same network guards as
the web tools: HTTPS only, same-origin validation, and private or IMDS
addresses rejected before the first connection. A remote server that disappears
is a visible tool error, never a silent skip.

### Open raw config

Every registry edit has a raw escape hatch. The desktop MCP and provider panels
open the exact `mcp.json`, `plugins.json`, or `providers.toml` behind them in a
validated editor or the system default editor, and reveal the config folder;
the TUI prints the raw MCP config with `/mcp config`. `fcode mcp inspect`
prints a stored entry as stored, and the CLI writes the same files the panels
read. Saves are validated on write; a file that fails validation is refused and
the last known-good registry stays live.

The server itself (`crates/fcode-mcp`) is a real MCP `2026-07-28` server over
stdio backed by the same policy engine as the daemon:

| Tool | Purpose |
|---|---|
| `read` | read a file with `LINE#HASH` anchors |
| `edit` | atomic anchored replace/delete/insert |
| `search` | gitignore-aware path and content search |
| `policy` | report workspace boundaries |
| `tool_search` | session-local deferred tool discovery |
| `worktree_create` / `worktree_list` / `worktree_remove` | managed worktrees |

- Tool schemas are SHA-256 locked in `schema-lock.json`, validated at build and
  test time; deferred tools unlock per MCP session, not globally.
- Every path is canonicalized and confined to the workspace root; writes are
  disabled in read-only mode.
- OAuth resource metadata must be HTTPS and same-origin, and private/IMDS
  addresses are rejected.
- The stdio server never writes protocol noise to stdout.

### Native presets

`fcode mcp presets` lists six credential-free, workspace-scoped servers:
`fcode-filesystem`, `fcode-git`, `fcode-memory`, `fcode-web`,
`fcode-diagnostics`, and `fcode-docs`. They run over stdio and the in-process `DuplexStream` and
are covered by the SHA-256 schema lock. Install one with
`fcode mcp install fcode-git`.

::: warning What v1.0.6 ships
The MCP **server** (stdio) and **external MCP client** (stdio, Streamable HTTP,
and SSE with per-session `mcp_servers`, static `mcp.json`, headless trust policy,
`mcp__<server>__<tool>` namespacing, per-server timeouts, and teardown), native
presets, the schema lock, the SSRF guard, the Cordis-inspired plugin DI runtime
with working `pre_tool` and `post_tool` middleware hooks, bundle slash command
registration across CLI/TUI/Desktop (`/api/v1/commands`), version/SHA-256
install pin verification, and separate Plugins/Skills management in Desktop and
TUI. No `fmath` or `fsecurity` code is bundled.
:::

## Workspaces

```bash
fcode workspaces list            # numbered recents with pin markers
fcode workspaces list --json
fcode workspaces add ~/work/fcode --pin
fcode workspaces open 2          # by list index
fcode workspaces open ~/work/other
```

Entries are canonicalized, deduplicated, most-recent first, and capped at 30.
`open` launches the TUI in that workspace. State lives in
`~/.config/fcode/workspaces.json`, and the desktop workspace menu reads the same
file.

## Editor integration

```bash
fcode acp --protocol 1          # Agent Client Protocol with the real engine
fcode acp --protocol 2
```

There is no echo executor on the product path: each ACP session maps to a real
fcode session with its own journal (`fcode-acp.sqlite3`), one foreground turn at
a time, and cooperative cancellation. Details in
[Open Standards](./standards.md).
## v1.0.6 vertical packs and safe declarative panels

The v2 manifest adds optional `[vertical]` metadata, slash-command `[[modes]]`,
and host-rendered `[[ui_panels]]` across `sidebar`, `inspector`, `topbar_badge`,
and `workbench_tab` slots. Panels return only bounded schema_version=1 JSON
from a declared plugin command or MCP tool (256 KiB cap, 15 second timeout).
Accent colors are validated as `#RRGGBB`; every value is escaped and no plugin
HTML, CSS, or JavaScript is evaluated. Per-session activation via
`POST /api/v1/sessions/{id}/vertical` injects validated prompt fragments,
applies the mode permission profile, and attaches declared MCP bridges. Vertical
MCP bridges inherit the canonical session workspace `cwd`; panel sources require
trust in approval-required sessions. See `examples/plugins/example-vertical` and
ADR 0017.

<figure class="shot">
  <img src="/demo/fcode-desktop-verticals-status-dark.webp" width="343" height="175" alt="fcode desktop Release Status ledger panel showing Ready to ship and four rows: Tests 14 / 14 passing, Review threads 0 open, Bundle delta -1.8 KB, and Workspace locks 1 held." loading="lazy" decoding="async" />
  <figcaption>Release Status ledger panel with tests, review threads, and workspace locks.</figcaption>
</figure>

## Build your own vertical pack

To build a domain plugin from the template, follow the [5-minute vertical pack guide](https://github.com/ftooling/fcode/blob/main/docs/VERTICAL_PACK_QUICKSTART.md). It walks through cloning `ftooling/vertical-template`, the manifest v2 fields, the MCP server smoke test and installing the finished pack.
