# Desktop App

`fcode-desktop` is a Tauri v2 application with a TypeScript client over the
same loopback daemon the TUI uses. Every panel (transcript, diff, swarm graph,
memory, schedules) is a projection of daemon state, not a private copy.

## Layout

Three columns over one workspace:

```text
┌──────────────┬──────────────────────────────┬──────────────┐
│ Sidebar      │ Topbar: session, status,     │ Inspector    │
│  workspace   │ permission, + Session        │  Mission     │
│  Sessions    ├──────────────────────────────┤  Diff        │
│  Automations │ Chat: reasoning, tool cards, │  Memory      │
│  MCP         │ markdown, usage              │  Snapshot    │
│  Plugins     ├──────────────────────────────┤              │
│  Models      │ Composer: full model route,  │              │
│  Memory      │ effort, / menu, @ files      │              │
│  Settings    │                              │              │
└──────────────┴──────────────────────────────┴──────────────┘
                    Terminal drawer: PTY · daemon log
```

- **Sidebar**: workspace switcher with the native folder picker, recent and
  pinned workspaces, open-workspace tabs, branch and daemon status, the seven
  nav entries (Sessions, Automations, MCP, Plugins, Models, Memory, Settings),
  and a theme toggle in the footer.
- **Topbar**: session title, id and status; the swarm pill; the permission
  pill; the new-session button. Model names never live here.
- **Composer deck**: the full model route and reasoning effort live in the
  input area. Long provider/model IDs wrap; they are never truncated with `...`.
  The picker opens upward with a full-route list.
- **Inspector**: Mission (live swarm agent tree with file locks and
  conflicts), Diff (unified or side-by-side, filter, copy, reject), Memory,
  Snapshot.
- **Terminal drawer**: a real `portable-pty` shell plus a daemon log tail.

## Project, session, and message actions

- Hovering a project row reveals inline `+` (new session in that project) and
  `⋯` (project actions) buttons without clipping the environment badge or
  session count. Right-clicking the row opens the same localized menu: New
  session, Open folder in file manager, Open terminal here, Copy project path,
  Switch environment, Inspect git repos, Refresh project, and a non-destructive
  Remove from workspace list.
- Hovering a session row reveals Rename and `⋯` actions. Right-clicking opens
  Rename session, Duplicate / fork session, Copy session ID, Copy resume
  command, Export transcript (Markdown), and Delete session (confirmed, journal
  only, never files on disk). `F2` renames the focused session.
- Right-clicking a chat turn or code block offers Copy message (Markdown), Copy
  code, Edit & resend for user prompts, and Fork from here. Selecting text in
  chat offers Copy as Markdown; inputs and textareas keep Cut, Copy, Paste, and
  Select all in the custom menu.
- The raw WebView2 browser menu (Reload, Save As, Print, Inspect) is suppressed
  globally. Context menus use fixed positioning, flip/shift inside an 8px
  viewport margin, and support Arrow keys, Home/End, Enter, Escape, and
  Shift+F10.
- The top-left wordmark rests on `fcode` and reveals `f*ckcode` on hover, focus,
  or click with a fixed-width stacked overlay and zero layout shift. Motion is
  disabled under `prefers-reduced-motion` or formal mode.

## Persistent AppShell navigation

The sidebar drives an AppShell controller with seven views: chat, automations,
mcp, plugins, models, memory, and settings. Switching views swaps the main
panel and leaves the sidebar visible and clickable: no view can hide, dim, or
inert the navigation, and the shell recovers the sidebar if a modal or overlay
leaves it in a hidden state. Clicking a session, a project, `+`, or Search from
any page returns to chat and keeps the sidebar highlight in sync.

## Keyboard and composer

| Key | Action |
|---|---|
| <kbd>Enter</kbd> | send (queues if a turn is already running) |
| <kbd>Shift</kbd>+<kbd>Enter</kbd> | newline |
| <kbd>Ctrl</kbd>+<kbd>K</kbd> / <kbd>Ctrl</kbd>+<kbd>P</kbd> | command palette |
| <kbd>Ctrl</kbd>+<kbd>N</kbd> | new draft session (created on the first message) |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | toggle sidebar |
| <kbd>Ctrl</kbd>+backtick / <kbd>Ctrl</kbd>+<kbd>~</kbd> / <kbd>Ctrl</kbd>+<kbd>/</kbd> | toggle terminal |
| <kbd>Tab</kbd> | toggle Swarm / agent view while composing |
| <kbd>Shift</kbd>+<kbd>Tab</kbd> | cycle permission mode |
| <kbd>Ctrl</kbd>+<kbd>R</kbd> | cycle reasoning effort |
| <kbd>Esc</kbd> | stop the running turn, or close palette/modal/menu |
| <kbd>↑</kbd> / <kbd>↓</kbd> in the palette | move the selection |

Composer affordances:

- typing `/` opens the slash menu with descriptions;
- typing `@` opens a fuzzy file picker backed by git-tracked and non-ignored
  files (`git ls-files`); choosing a file inserts `@path`, shows a removable
  chip, and attaches the file content as bounded prompt context on send;
- **＋ Attach** adds files or images through the native dialog;
- **▲ Swarm** opens the swarm modal (goal, `max_parallel: 2`);
- **⌨ Terminal** toggles the PTY drawer;
- **■ Stop** appears while a turn is running.

Launching the app or pressing **+ New** opens a draft workspace. No empty
session is written to the daemon; the first message creates exactly one real
session. The Playwright lazy-session E2E test covers this.

Attached files are appended to the prompt as workspace paths with an
instruction to read them first. The daemon-side path policy still confines
reads to the session workspace, so attach files that live inside the workspace.

## Permission modes

The desktop persists the last mode in `localStorage` (new sessions start at
`auto-edit`) and posts it to `POST /api/v1/sessions/{id}/permission`. The engine
and dispatcher enforce it before any tool runs:

| Mode | Read tools | Mutating tools (`edit_file`/`write_file`/`delete_file`) | Shell (`run_command`/`project_diagnostics`) |
|---|---|---|---|
| `ask` | allowed | **interactive approval** | **interactive approval** |
| `plan` | allowed | **denied** | **denied** |
| `auto-edit` | allowed | allowed | **denied** |
| `swarm-auto` | allowed | allowed | allowed |

In `ask` mode the engine journals `ApprovalRequested` with the exact arguments,
sets the session to `awaiting_approval`, and waits. The Desktop card offers
Allow once, Allow session, Deny, and Inspect args. The decision is journaled as
`ApprovalResolved` before dispatch; Deny never calls the dispatcher. A daemon
restart durably denies orphaned requests. See
[Security Model](https://github.com/ftooling/fcode/blob/main/docs/SECURITY_MODEL.md).

## Reasoning effort

`/reason` cycles low, medium, high, max, ultra. The label is stored on the
session route as a `#variant` suffix
(`openai/gpt-5#high`).

::: note The variant never reaches the provider
The wire request uses the bare model id: the `#variant` suffix is a client hint
that is stripped before the HTTP call. Choosing `ultra` does not change what the
upstream model receives.
:::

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

## Settings

The Settings hub covers language, themes, providers, models, MCP, plugins,
skills, connectors, automations, privacy, updates, and shortcuts.

- **Provider wizard**: first-run or on-demand via `/providers` or **Connect
  Provider**: pick a catalog provider from the 330 entries, a preset, a detected
  local server, or a custom endpoint. The wizard validates the key and route,
  then writes `~/.config/fcode/providers.toml` through a validated Tauri
  command.
- **Custom provider form**: name, base URL, API-key environment variable,
  wire protocol (`openai_chat`, `openai_responses`, `anthropic_messages`,
  `gemini_native`, `vertex`), chat models, and image models. The command checks the name,
  URL, env var, and model list before touching the file. Restart the daemon to
  load changes.
- **Models**: full-width toolbar, provider-grouped rows with a single name,
  provider/context/capability badges, one Default indicator or Set Default
  action, and a dedicated Dynamic Swarm Routing card.
- **MCP**: local stdio and remote `streamable_http`/`sse` servers, on the same
  `mcp.json` registry the CLI edits, through `/api/v1/mcp`. The add form uses
  Local (stdio) and Remote (HTTP/SSE) tabs with Advanced env/headers/scope,
  and offers one-click raw config editing plus system editor/folder open.
- **Memory**: searchable semantic memory with add and delete actions.
- **Plugins & Skills**: separate tabs: Plugins lists version, scope, status,
  permissions and reload/toggle/delete; Skills lists Built-in, Global and
  Workspace sources, toggles them, scaffolds new skills, and opens folders.
- **Skills, plugins, connectors**: discovery and management for the extension
  surfaces in [Extensions](Extensions-MCP-Plugins-Skills).
- **Schedules**: add, list, enable, disable, remove the fail-closed cron jobs.
- **Open Raw Config**: every provider, MCP, and plugins section links the raw
  file behind it. The editor loads `mcp.json`, `plugins.json`, or
  `providers.toml` through `GET /api/v1/config/raw` and saves through
  `PUT /api/v1/config/raw`. Saves are schema-validated (JSON shape or TOML
  parse) and committed atomically, so a typo comes back as an error instead of
  a broken config.

## Privacy

First run shows one toggle: send anonymous crash reports and basic diagnostics.
Prompts, code, file paths, and keys are never sent. The toggle is off by
default and lives again under Privacy & Telemetry in Settings, where the local
request, token, and latency summaries are always visible. Optional OTLP export
is separate and explicit; sensitive values are redacted before export.

## Terminal and daemon log

The terminal runs a fixed program (`powershell.exe` on Windows, `bash`
elsewhere) in the selected workspace. Callers cannot inject a program path.
The **Daemon log** tab tails `daemon.log`, which is where `fcode doctor` points
when something fails.

## Appearance

System-aware light/dark with manual override, saved in
`~/.config/fcode/settings.toml`, plus nine themes in the picker. Primary UI
copy, error cards, and the mascot animation ship in English and Turkish; a few
low-level technical details remain English. Switch with the Settings language
picker or `FCODE_LANG`.

## Build

```bash
pnpm --dir apps/desktop install
pnpm --dir apps/desktop build
pnpm --dir apps/desktop tauri build
```

Windows sidecar and installer pipeline:

```bash
just desktop-win     # xwin build of fcode/fcode-daemon/fcode-tui/fcode-mcp + NSIS bundle
just stage-win       # stage binaries and fcode_1.0.5_x64-setup.exe for inspection
just visual-verify   # screenshot the running app for PR evidence
```

Requirements: WebView2 on Windows; WebKitGTK 4.1 and GTK 3 development packages
on Linux; Node 22+ with `pnpm` for the webview.

Other shipped behavior: a mode dropdown in the topbar, inline Markdown preview,
grouped tool cards with per-group expand and reject, multi-repo workspaces where
each tool call is scoped to its declared repository, WSL and remote-SSH
workspace discovery (paths canonicalized before use), artifact previews in the
Inspector, and in-app updates.

## Security boundary

- Tauri commands allowlist loopback `/api/v1` paths only; `..`, `://`, and
  whitespace are rejected, and the webview never chooses a host or scheme.
- `set_workspace` canonicalizes an existing directory.
- `list_files` uses a bounded, ignore-aware walk that filters `.git`, `target`,
  and `node_modules`.
- The desktop webview talks only to `http://127.0.0.1:8899`.

Residual risks (including why the frontend must stay trusted code) are in the
[Security Model](https://github.com/ftooling/fcode/blob/main/docs/SECURITY_MODEL.md).

## See also

- [CLI and TUI](CLI-and-TUI): the terminal client and its key bindings.
- [Swarm Orchestration](Swarm-Orchestration): what the Mission inspector shows.
- [Troubleshooting](Troubleshooting): desktop launch and WebView2 issues.
