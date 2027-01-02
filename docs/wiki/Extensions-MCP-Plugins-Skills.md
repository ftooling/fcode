# Extensions: MCP, Plugins, Skills

fcode's extension surfaces are deliberately small and declarative: skills are
markdown, plugins are a TOML manifest plus a command list, connectors are
one-click templates into the MCP registry. Every remote install is pinned to a
full 40-character commit SHA, so a mutable upstream cannot change what runs on
the next launch.

The CLI commands below are mirrored in the desktop Settings hub (`/skills`,
`/plugins`, `/connectors`).

## Skills

A skill is a directory with a `SKILL.md` file. fcode discovers them in
precedence order:

| Scope | Root |
|---|---|
| built-in | shipped inside the daemon binary |
| workspace | `<workspace>/.fcode/skills/<name>/SKILL.md` |
| workspace (legacy) | `<workspace>/.agents/skills/<name>/SKILL.md` |
| global | `~/.config/fcode/skills/<name>/SKILL.md` |

The built-in `swarm` skill ships in the binary and registers the `/swarm`
command: autonomous parallel specialist subagents for complex multi-file tasks,
or a manual `/swarm <goal>`. It appears in `fcode skills list` with scope
`builtin` and toggles through the `plugins.json` entry `plugins.swarm`; file
skills toggle through `skills.<name>`. A missing file or entry means enabled. A
workspace or global skill can never shadow it. The desktop **Plugins & Skills**
page keeps Plugins and Skills in separate tabs: the Skills tab lists built-in,
global and workspace sources, toggles them, scaffolds a new skill, and opens
either skills folder; `/api/v1/skills` exposes the same operations. The TUI
`/skills` command lists the same sources and enabled state.

The description shown in listings comes from the front matter `description:`
field, falling back to the first `# ` heading within the first 40 lines.

The agent system prompt includes a concise catalog of enabled skills (name,
scope, and a sanitized, length-capped description); disabled skills are left
out. The catalog stops at 64 skills or a 6 KiB byte budget, whichever comes
first, so enabled skills after that limit are omitted from the prompt. The
`skill` tool takes a `name` argument: for a file-based skill it loads that
skill's bounded `SKILL.md`, while the built-in `swarm` skill returns `/swarm
<goal>` command guidance rather than loading a `SKILL.md`. The loader rejects
unknown or disabled names, symlinked skill roots, skill directories, or
`SKILL.md` files, and workspace skill roots or paths that resolve outside the
canonicalized workspace; it does not reject every symlinked path component,
such as a `.fcode` directory that points to another directory inside the
workspace. Malformed, oversized, or non-UTF-8 files are reported as clear
non-fatal tool errors. Workspace policy hard-deny rules apply to discovery, the
prompt catalog, and `skill` loads: the standard workspace and global skill roots
are exempt only from the built-in `.fcode` and `~/.config/fcode` directory deny
patterns, while repository-configured hard-deny rules still block them. Loaded
skill text is fenced as untrusted guidance only and never grants permissions or
changes policy. The TUI and Desktop surface
`skill` calls with dedicated grouping and target names.

```bash
fcode skills list                # discovered skills with scope and path
fcode skills list --json
fcode skills paths               # the roots being scanned

# install a pinned skill into the user scope
fcode skills install https://github.com/example/release-notes-skill \
  --pin 0123456789abcdef0123456789abcdef01234567

# install into the current workspace instead
fcode skills install https://github.com/example/release-notes-skill \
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
the hint `add .fcode/skills/<name>/SKILL.md`.

## Plugins

A plugin is a directory containing an `fcode-plugin.toml` manifest, wired
through the `fcode-plugin` Cordis DI runtime using `inject`/`provide`
semantics. Plugins live in their own tab, separate from built-in and file
skills; each card shows version, scope, status and declared permissions, with
raw config and global/workspace folder actions.

```toml
name = "release-notes"
version = "1.0.6"
description = "Draft release notes from the journal"
capabilities = ["process", "files"]

[[commands]]
name = "notes"
description = "Run the release-notes generator"
executable = "generate-notes"    # bare program name, no path separators
args = ["--from-journal"]
```

Middlewares can inspect and transform tool calls as they pass through the
runtime; they are registered in `~/.config/fcode/middlewares.toml`.

| Scope | Root |
|---|---|
| workspace | `<workspace>/.fcode/plugins/<name>/fcode-plugin.toml` |
| user | `~/.config/fcode/plugins/<name>/fcode-plugin.toml` |

Validation is strict and shared: one `fcode-plugin` reader validates every
manifest for the CLI and the daemon. The manifest is capped at 256 KiB,
`name`, `version` and `description` are required, `name`
must match `[a-z0-9_-]` and fit in 1..=48 bytes, capabilities must be one of
`process`, `files`, `network`, `tools.register`, `commands.register`,
`middleware.tool`, `ui.settings`, `ui.panels`, `vertical.mode`,
`automation.trigger` or `mcp.bridge`, command names must match `[a-zA-Z0-9_-]`,
and executables must be bare program names: a path separator or `..` is
rejected. Files a manifest references (`vertical.system_prompt_file`: must
exist, stay inside the plugin directory, not be a symlink, fit the size cap
and be UTF-8) are validated by the same shared function in both surfaces. A
manifest that fails validation is listed by `fcode plugins list`
with its path and reason and can never be enabled.

```bash
fcode plugins list                # name, scope, enabled flag, version, description
fcode plugins list --json
fcode plugins inspect release-notes
fcode plugins enable release-notes
fcode plugins disable release-notes

fcode plugins install https://github.com/example/fcode-plugin \
  --pin 0123456789abcdef0123456789abcdef01234567 [--workspace]
```

Enabled state lives in `~/.config/fcode/plugins-enabled.json` (third-party
plugins) and `plugins.json` (built-ins). `fcode plugins list` reads enabled
state from the running daemon when one is reachable at the same daemon URL
that `enable` and `disable` use, and otherwise reads the file. A user plugin
that is discovered but not enabled is listed as `off` and never runs until you
enable it with `fcode plugins enable <name>`. A plugin name in that file
enables the **user** plugin of that name only.

Workspace plugins under `<workspace>/.fcode/plugins/` are listed but not
started yet. `fcode plugins list` and `GET /api/v1/extensions` show such a
plugin as `off` with the reason `workspace plugins are not started yet; install it for the user`;
enabling one is refused with that reason and writes
no state, and `fcode plugins install --workspace` prints that same reason. A
workspace plugin never replaces a user plugin of the same name. The
empty-state hint is
`no plugins installed · .fcode/plugins/<name>/fcode-plugin.toml`.

### Examples

Three example plugins are provided in `examples/plugins/`:

- **`example-diagnostics`**: runs `fcode doctor` and journals the output;
  demonstrates `inject`/`provide` for health-check tools.
- **`example-summariser`**: reads the last journal entry and posts a short
  summary; demonstrates a middleware that strips token usage metadata.
- **`example-translator`**: translates the last assistant response into
  Turkish using an OpenAI-compatible route; demonstrates a plugin with the
  `network` capability.

Each example can be installed from a local path with
`fcode plugins install file://<path-to-example>` plus a `--pin` SHA.

## MCP servers

fcode speaks MCP in both directions: it serves as an MCP server itself, and it
manages local and remote MCP servers you connect.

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

### Remote MCP

Stdio is not the only transport. Through `POST /api/v1/mcp` (the desktop MCP
panel and the API both use it) a server can also be registered over
`streamable_http` or `sse`:

```json
{
  "name": "remote-docs",
  "transport": "streamable_http",
  "url": "https://mcp.example.com/mcp",
  "auth_mode": "bearer",
  "bearer_token": "…",
  "scope": "global",
  "enabled": true
}
```

- `transport` is `stdio`, `streamable_http`, or `sse`; `auth_mode` is `none`,
  `bearer`, `headers`, or `oauth`.
- Secrets are write-only in practice: responses report `has_auth` and mask
  header values (`Authorization: ********`), and a bearer token never appears
  in list output.
- Every URL passes the SSRF guard: loopback, private, link-local, and metadata
  addresses are rejected for remote servers, same as everywhere else.

### Desktop MCP flow and raw config

The desktop MCP page uses two clear tabs: **Local (stdio)** (name, command,
arguments) and **Remote (HTTP/SSE)** (name, URL, optional Bearer/OAuth).
Environment variables, headers, scope and project path live under
**Advanced**. **Open Raw Config** opens a schema-validated editor with an
**Open in system editor** action, **Open config folder** reveals `mcp.json`,
and the TUI has `/mcp config` parity.

### Native presets

`fcode mcp presets` lists six credential-free, workspace-scoped servers:
`fcode-filesystem`, `fcode-git`, `fcode-memory`, `fcode-web`,
`fcode-diagnostics`, and `fcode-docs`. They run over stdio and the in-process
`DuplexStream` and are covered by the SHA-256 schema lock. Install one with
`fcode mcp install fcode-git`.

### Harness bridges

`agy-bridge`, `codex-bridge`, and `claude-bridge` are planned companion
repositories, not bundled binaries. A reviewed third-party manifest can be
installed with `fcode mcp install --manifest ./bridge.json`. See
[HARNESS_BRIDGES.md](https://github.com/ftooling/fcode/blob/main/docs/HARNESS_BRIDGES.md)
and ADR-0005.

### The MCP server itself

The server (`crates/fcode-mcp`) is a real MCP server over stdio built on
`rmcp` 3.14, negotiated up to protocol `2026-07-28`, backed by the same policy
engine as the daemon:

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

::: warning Runtime boundary
v1.0.6 ships the MCP server, native presets, the schema lock, the SSRF guard,
the bridge contract, the per-session external MCP client over stdio,
Streamable HTTP, and HTTP+SSE, and vertical MCP bridges that inherit the
canonical session workspace `cwd`. External MCP tools are namespaced
`mcp__<server>__<tool>`, bounded by per-server timeouts, and torn down when the
session ends. See the [Roadmap](https://github.com/ftooling/fcode/blob/main/docs/ROADMAP.md).
:::

## Raw config editing

Three config files are editable end-to-end from the desktop, through a strict
three-kind allowlist on `GET`/`PUT /api/v1/config/raw`:

| Kind | File | Format |
|---|---|---|
| `mcp` | `mcp.json` (the live MCP registry) | JSON |
| `plugins` | `plugins.json` (built-in toggles) | JSON |
| `providers` | `providers.toml` (provider pool) | TOML |

The kind is validated before any path is built, so there is no traversal
surface and unknown kinds get `400 Bad Request`. A missing file is materialized
with a safe default so the editor always opens on a valid document, and every
save is schema-validated (JSON shape or TOML parse) before the content is
committed atomically through a temporary file and rename.

## Connectors

Connectors are templates that write a validated MCP server entry into the daemon
registry. Credentials are read from the environment at runtime; no secret is
ever written into `mcp.json`.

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

## Workspaces

```bash
fcode workspaces list            # numbered recents with pin markers
fcode workspaces list --json
fcode workspaces add ~/work/my-app --pin
fcode workspaces open 2          # by list index
fcode workspaces open ~/work/other
```

Entries are canonicalized, deduplicated, most-recent first, and capped at 30.
`open` launches the TUI in that workspace. State lives in
`~/.config/fcode/workspaces.json`, and the desktop workspace menu reads the
same file.

## Editor integration

```bash
fcode acp --protocol 1          # Agent Client Protocol with the real engine
fcode acp --protocol 2
```

There is no echo executor on the product path: each ACP session maps to a real
fcode session with its own journal (`fcode-acp.sqlite3`), one foreground turn
at a time, and cooperative cancellation. Details in
[Benchmarks and Standards](Benchmarks-and-Standards).

## See also

- [Providers and Models](Providers-and-Models): routes for the sessions these
  extensions talk to.
- [Troubleshooting](Troubleshooting): MCP servers that will not start.

## v1.0.6 vertical packs and declarative panels

`fcode-plugin.toml` v2 adds optional `[vertical]`, `[[modes]]`, and
`[[ui_panels]]` sections while keeping v1 manifests valid. Vertical metadata
defines validated `#RRGGBB` accents and an optional relative
`system_prompt_file`. Modes map slash commands to permission profiles, prompt
fragments, default tool hints, and required capabilities. Declarative panels
target `sidebar`, `inspector`, `topbar_badge`, or `workbench_tab` slots and use
only bounded schema_version=1 JSON data from a declared plugin command or MCP
tool. Desktop and TUI escape all rendered values and never execute plugin HTML,
CSS, or JavaScript.

- `GET /api/v1/verticals`
- `GET /api/v1/verticals/{id}/panels/{panel_id}`
- `POST /api/v1/sessions/{id}/vertical`
- `examples/plugins/example-vertical` is the generic reference pack.
- ADR 0017 records the design.
