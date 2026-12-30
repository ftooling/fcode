---
description: "Use the fcode desktop app: window layout, message shortcuts, slash commands, settings, updates and the local service log for coding sessions."
tagline: "The desktop app: layout, shortcuts, settings, updates and logs in one window."
---

# Desktop App

`fcode-desktop` is a Tauri v2 application with a TypeScript client over the same
loopback daemon the TUI uses. This page describes v1.0.10. Every panel (transcript,
diff, swarm graph, memory, schedules) is a projection of daemon state, not a
private copy.

The AppShell is persistent. Layout, open tabs, sidebar state, inspector
selection, and the terminal drawer survive workspace switches and restarts; you
get the same window back, not a fresh one.

## Layout

<figure class="shot">
  <img src="/demo/fcode-desktop-layout-dark.webp" width="1180" height="760" alt="fcode desktop window with numbered red callouts 1 to 5 marking the sidebar, topbar, composer, inspector and terminal drawer." loading="lazy" decoding="async" />
  <figcaption>The desktop shell: 1 sidebar, 2 topbar, 3 composer, 4 inspector, 5 terminal drawer.</figcaption>
</figure>

1. **Sidebar**: workspace switcher with the native folder picker, recent and pinned workspaces, open tabs, branch and daemon status, ten side tabs, and the theme toggle in the footer.
2. **Topbar**: session title, id and status, swarm pill, permission pill, and new-session button. Clicking the title opens the rename dialog (also on each session row and through `/rename`). New sessions start with a neutral placeholder title that the active model refines in the background. Model names never live here.
3. **Composer**: the full model route and reasoning effort sit in the input area. Long provider/model IDs wrap and are never truncated with `...`. The picker opens upward with the full route list.
4. **Inspector**: Mission shows the live swarm agent tree with file locks and conflicts. Diff offers unified or side-by-side, filter, copy, and reject. Memory and Snapshot complete the tabs.
5. **Terminal drawer**: a real `portable-pty` shell plus a daemon log tail.

<figure class="shot">
  <img src="/demo/fcode-desktop-diff-panel-dark.webp" width="430" height="307" alt="fcode desktop Inspector Diff panel showing a rate limiter edit to src/middleware/rateLimit.ts with Unified and Side-by-side controls." loading="lazy" decoding="async" />
  <figcaption>Inspector Diff panel showing a session edit to the rate limiter middleware.</figcaption>
</figure>

## Context menus and hover actions

- Project rows reveal `+` (new session in that project) and `⋯` on hover or
  keyboard focus. Right-clicking opens the localized project menu: New session,
  Open folder in file manager, Open terminal here, Copy project path, Switch
  environment, Inspect git repos, Refresh project, and Remove from workspace
  list (non-destructive, never deletes files on disk).

<figure class="shot">
  <img src="/demo/fcode-desktop-context-menu-dark.webp" width="240" height="332" alt="fcode desktop sidebar with the acme-api project row and its right-click menu open, listing New session, Open folder in file manager, Open terminal here, Copy project path, Switch environment, Inspect git repos, Refresh project and Remove from workspace list." loading="lazy" decoding="async" />
  <figcaption>Right-click a project row for the localized project menu.</figcaption>
</figure>

- Session rows reveal Rename and `⋯`. Right-clicking offers Rename session,
  Duplicate / fork session, Copy session ID, Copy resume command, Export
  transcript (Markdown), and Delete session with confirmation. `F2` renames.
- Chat turns and code blocks support Copy message (Markdown), Copy code, Edit &
  resend, and Fork from here; selected text offers Copy as Markdown; text fields
  keep Cut, Copy, Paste, and Select all.
- The WebView2 browser menu is suppressed across the app. Menus stay inside an
  8px viewport margin with keyboard navigation (Arrow keys, Home/End, Enter,
  Escape, Shift+F10).
- The top-left wordmark rests on `fcode` and reveals `f*ckcode` on hover, focus,
  or click with zero layout shift and reduced-motion support.

## Keyboard and composer

| Key | Action |
|---|---|
| <kbd>Enter</kbd> | send (queues if a turn is already running) |
| <kbd>Shift</kbd>+<kbd>Enter</kbd> | newline |
| <kbd>Ctrl</kbd>+<kbd>K</kbd> / <kbd>Ctrl</kbd>+<kbd>P</kbd> | command palette |
| <kbd>Ctrl</kbd>+<kbd>N</kbd> | new draft session (created on the first message) |
| <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>N</kbd> | open a new independent desktop window on the shared daemon |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | toggle sidebar |
| <kbd>Ctrl</kbd>+backtick / <kbd>Ctrl</kbd>+<kbd>~</kbd> / <kbd>Ctrl</kbd>+<kbd>/</kbd> | toggle terminal |
| <kbd>Tab</kbd> | toggle Swarm / agent view while composing |
| <kbd>Shift</kbd>+<kbd>Tab</kbd> | cycle permission mode |
| <kbd>Ctrl</kbd>+<kbd>R</kbd> | cycle reasoning effort |
| <kbd>Esc</kbd> | stop the running turn, or close palette/modal/menu |
| <kbd>↑</kbd> / <kbd>↓</kbd> in the palette | move the selection |

Composer affordances:

- typing `/` opens the slash menu with descriptions;
- typing `@` opens a fuzzy picker over git-tracked and non-ignored files
  (`git ls-files`); choosing a file inserts `@path`, shows a chip, and attaches
  a bounded file context block on send;
- **＋ Attach** adds files or images through the native dialog;
- **▲ Swarm** opens the swarm modal (goal, `max_parallel: 2`);
- **⌨ Terminal** toggles the PTY drawer;
- **■ Stop** appears while a turn is running.

Launching the app or pressing **+ New** opens a draft workspace. No empty session
is written to the daemon; the first message creates exactly one real session.
That behavior is covered by the Playwright lazy-session E2E test.

Attached files are appended to the prompt as workspace paths with an instruction
to read them first. The daemon-side path policy still confines reads to the
session workspace, so attach files that live inside the workspace.

## Slash commands

The composer menu suggests the most common Desktop commands and adds plugin
slash commands registered through `/api/v1/commands`. Dispatched commands:

| Command | Action |
|---|---|
| `/help`, `/clear` | show help, clear the local transcript |
| `/model [route]` | switch route or open the model picker |
| `/providers` | open the two-step provider wizard |
| `/automations`, `/setup` | open Automations or General settings |
| `/plugins` | open Plugins settings |
| `/ask`, `/plan`, `/auto` | set permission mode |
| `/rename [title]`, `/session` | rename the active session, open Session Info |
| `/undo` | revert the newest checkpointed edit |
| `/swarm [goal]` | open the swarm modal or start a swarm run |
| `/memory [text]` | show memory or remember text |
| `/copy [id\|resume\|details\|transcript]` | copy session metadata or transcript |
| `/repos`, `/remote [id]`, `/env [id]`, `/import`, `/artifacts` | refresh repos, switch environment, open importer or artifacts |
| `/language [en\|tr]`, `/usage`, `/telemetry`, `/theme [id]`, `/update`, `/bug-report [notes]` | locale, telemetry, theme, update check, bug report |

Unknown slash lines are sent to the agent as ordinary prompt text.

::: note Permission modes are a real server-side gate
The desktop keeps the last mode in `localStorage` as a local default (new
sessions start at `auto-edit`) and posts it to
`POST /api/v1/sessions/{id}/permission`. The daemon's `PermissionRegistry`
enforces it inside the dispatcher, before any tool runs:

| Mode | `read_file` `search` `web_fetch` `docs_lookup` | `edit_file` `write_file` `delete_file` | `run_command` `project_diagnostics` |
|---|---|---|---|
| `ask` | allowed | **interactive approval** | **interactive approval** |
| `plan` | allowed | denied | denied |
| `auto-edit` | allowed | allowed | allowed |
| `swarm-auto` | allowed | allowed | allowed |

<figure class="shot">
  <img src="/demo/fcode-desktop-approval-dark.webp" width="430" height="258" alt="fcode desktop approval card for an edit_file call on apps/desktop/src/main.ts, showing expanded JSON arguments and Allow once, Allow session, Deny and Hide args buttons." loading="lazy" decoding="async" />
  <figcaption>An ask mode approval card with expanded arguments.</figcaption>
</figure>

In `ask` mode the engine journals `ApprovalRequested`, the desktop shows Allow
once / Allow session / Deny / Inspect args, and dispatch happens only after
`ApprovalResolved`. Deny never calls the dispatcher. See the
[Security Model](./security.md) for the full boundary.
:::

::: note Reasoning effort
The effort label is stored on the session route as a `#variant` suffix
(`openai/gpt-5.2#high`). The wire request uses the bare model id: the
variant is a client hint, stripped before the HTTP call.
:::

## Settings hub

Settings groups providers, models, MCP servers, plugins, skills, and schedules in one sidebar.

<figure class="shot">
  <img src="/demo/fcode-desktop-settings-providers-dark.webp" width="423" height="1024" alt="fcode desktop Settings Providers pane listing Demo, OpenAI, Anthropic, Google Gemini, OpenRouter, Ollama (Local), Mock Provider, Vultr, Google Vertex AI and Amazon Bedrock rows with wire protocol, Ready or Offline status, key count and Manage actions." loading="lazy" decoding="async" />
  <figcaption>Settings, Providers: each saved provider shows its protocol, readiness, keys, and a Manage action.</figcaption>
</figure>

- **Provider catalog**: the searchable 330 provider list behind the two-step
  provider wizard (`/providers` or **Connect Provider**), the presets, and
  custom endpoints, writing through the same validated `providers.toml` path.
- **Custom provider form**: name, base URL, API-key environment variable, wire
  protocol (`openai_chat`, `openai_responses`, `anthropic_messages`,
  `gemini_native`, `vertex`), chat models, and image models. It is written through a
  validated Tauri command that checks the name, URL, env var, and model list
  before touching `~/.config/fcode/providers.toml`. Restart the daemon to load
  changes.
- **Models**: full-width toolbar (search, ready-only filter, counter,
  + Connect Provider), provider-grouped rows with one clean model name,
  provider/context/capability badges, a single Default indicator or Set Default
  action, and a dedicated Dynamic Swarm Routing card with default model and
  per-role overrides.
- **MCP**: the same `mcp.json` registry the CLI edits, through `/api/v1/mcp`.
  Add servers from two tabs: **Local (stdio)** and **Remote (HTTP/SSE)**, with
  env/headers/scope/project under **Advanced**. The list shows Ready/Offline
  status, transport/auth badges, and toggle/remove actions.
- **Inspector**: the snapshot panel shows live connected session MCP servers
  and tools from `GET /api/v1/sessions/{id}/mcp`, plus a collapsible
  **Advanced session options** form for `runtime_mode`,
  `system_prompt_append`, `max_steps`, `max_tokens`, `trust_mcp`, ephemeral
  `mcp_servers`, and per-turn `max_steps` / `max_tokens` / `model` overrides.
  The default composer stays uncluttered.
- **Open raw config**: the MCP, plugins, and provider panels link to the exact
  `mcp.json` / `plugins.json` / `providers.toml` behind them, with a validated
  in-app editor, **Open in system editor**, and folder reveal. The raw file is
  the source of truth; every save revalidates it, and an invalid file is
  refused rather than half-applied.
- **Memory**: searchable workspace semantic memory with add and delete actions.
- **Skills, plugins, connectors**: discovery and management for the extension
  surfaces described in [Extensions](./extensions.md), split cleanly between
  Plugins and Skills tabs.
- **Schedules**: add, list, enable, disable, remove the fail-closed cron jobs.
- **Language**: EN/TR switch. `/language` toggles persistently across sessions.
- **Automation Planner**: plan routines from natural-language goals. Open with
  `/automations` from the TUI or desktop. Create, list, run, toggle, and remove
  automation routines.
- **Telemetry**: local SQLite store with `sqlite-vec` (v0.1.9) + FTS5 RRF (`k=60`).
  Opt-in OTLP export via `FCODE_OTEL_PROMPT_CAPTURE`. `/usage` shows per-session
  token consumption.
- **Theme**: Light/Dark system toggles, persists per-session.

## Updates, profiles, and reporting

- **Profiles:** `FCODE_PROFILE=dev|rc|stable` (or `fcode --profile dev`) isolates config, data, IPC sockets, and loopback ports. `dev` uses `fcode-dev` and port `8900`; `rc` uses `fcode-rc` and port `8898`; `stable` keeps `fcode` and `8899`.
- **Update channel and background downloads:** Settings -> Updates offers the default stable channel and an opt-in release-candidate channel. When auto-download is enabled (default), a detected update downloads and verifies its SHA-256 digest in the background with live progress in the top-right pill and Settings. Cache entries are invalidated whenever the running version or channel changes.
- **Restart to update:** before applying, Desktop persists window bounds, open workspaces, the active session, locale, theme, and a `just_updated_from` marker. Windows shuts down the owned `fcode-daemon.exe`, runs the verified NSIS installer silently through a detached trampoline, and relaunches the app; Linux and macOS open the verified artifact with explicit instructions instead of exiting silently. The next launch restores the previous session and shows a localized What's New view once.
- **Contextual Report on GitHub:** error cards and banners for reportable core failures (daemon disconnect, updater verification/apply failure, SQLite/journal conflict, unexpected provider response parse error, unhandled renderer error) show a localized Report on GitHub button wired to the PII-scrubbed bug-report preview and pre-filled GitHub issue link. Missing/invalid API keys, rate limits, offline/DNS timeouts, and cancellations never show the button.

## Terminal and daemon log

<figure class="shot">
  <img src="/demo/fcode-desktop-terminal-dark.webp" width="380" height="250" alt="fcode desktop terminal drawer with Terminal and Daemon log tabs and daemon log lines showing startup, loopback listening address, MCP server ready, workspace, applied edit and test results." loading="lazy" decoding="async" />
  <figcaption>The terminal drawer with its Daemon log tab open.</figcaption>
</figure>

The terminal runs a fixed program in the selected workspace: `powershell.exe` on
Windows, `bash` elsewhere. Callers cannot inject a program path. The **Daemon
log** tab tails `daemon.log`, where `fcode doctor` points when something fails.

## Build

```bash
pnpm --dir apps/desktop install
pnpm --dir apps/desktop build
pnpm --dir apps/desktop tauri build
```

Windows sidecar and installer pipeline:

```bash
just desktop-win     # xwin build of fcode/fcode-daemon/fcode-tui/fcode-mcp + NSIS bundle
just stage-win       # stage binaries and fcode_1.0.10_x64-setup.exe for inspection
just visual-verify   # screenshot the running app for the PR evidence
```

Requirements: WebView2 on Windows; WebKitGTK 4.1 and GTK 3 development packages on
Linux; Node 22+ with `pnpm` for the webview.

## Security boundary

- Tauri commands allowlist loopback `/api/v1` paths only; `..`, `://`, and
  whitespace are rejected, and the webview never chooses a host or scheme.
- `set_workspace` canonicalizes an existing directory.
- `list_files` uses a bounded, ignore-aware walk that filters `.git`, `target`,
  and `node_modules`.
- The desktop webview talks only to `http://127.0.0.1:8899`.

The full list of residual risks: including why the frontend must stay trusted
code: is in the [Security Model](./security.md).
## v1.0.6 vertical panels, notes, and detached daemon

Desktop renders active vertical packs as a topbar badge, inspector tab,
sidebar panel, and chat workbench strip using escaped declarative templates and
a surgical `--vertical-accent` CSS variable. The Inspector Notes tab adds,
deletes, and exports per-session notes with transcripts. The Tauri shell launches
`fcode-daemon` detached and reuses a healthy daemon on reopen; turns execute in
daemon-owned tasks so closing the window does not interrupt an active turn, and
reopening replays the durable journal.

<figure class="shot">
  <img src="/demo/fcode-desktop-notes-panel-dark.webp" width="343" height="255" alt="fcode desktop Inspector Notes panel listing a saved rate-limit middleware note and a release checklist with titles, timestamps, bodies, and Delete buttons." loading="lazy" decoding="async" />
  <figcaption>Desktop Inspector Notes panel with saved per-session notes.</figcaption>
</figure>
