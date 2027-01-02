---
description: "Learn the fcode command-line tool and terminal interface: commands, automated runs, keyboard shortcuts, slash commands and recorded demos."
tagline: "Commands, shortcuts, slash commands and terminal demos for daily work."
---

# CLI & TUI

`fcode` is one binary: it starts the TUI, runs headless turns, orchestrates swarms,
and manages the daemon. The TUI (`fcode-tui`) is a Ratatui client that speaks HTTP
and SSE to the daemon: it never owns a second history.

## Recorded demos

Three short VHS terminal recordings of the CLI surfaces documented on this
page. The GIFs ship with the documentation site, so they stay local to your
browser and are never fetched by a local `fcode` binary.

<figure class="shot">
  <img src="/demo/fcode-install-tui.gif" width="560" height="320" alt="Terminal recording running fcode --version, fcode --help, and fcode attach --help." loading="eager" decoding="async" />
</figure>
<figure class="shot">
  <img src="/demo/fcode-attach.gif" width="560" height="320" alt="Terminal recording running fcode daemon status, fcode session list, and fcode attach --help." loading="lazy" decoding="async" />
</figure>
<figure class="shot">
  <img src="/demo/fcode-swarm-mcp.gif" width="560" height="320" alt="Terminal recording running fcode-mcp --version, fcode mcp --help, fcode plugin --help, and fcode swarm --help." loading="lazy" decoding="async" />
</figure>

## `fcode --help`

Output of `fcode --help` on v1.2.0:

```text
fcode: native coding-agent harness

USAGE:
    fcode                        Start the interactive TUI
    fcode <directory>            Start the TUI in a workspace
    fcode tui                    Explicit TUI entry point
    fcode attach <SESSION_ID>    Attach the TUI live to a running daemon session
    fcode run <prompt>           Run one real agent turn
    fcode swarm <goal>           Orchestrate a plan/critic/worker swarm
    fcode daemon [OPTIONS]       Start the daemon
    fcode acp [--protocol 1|2] [--setup]
                                 Start the ACP server or provider setup
    fcode mcp <COMMAND>          Manage MCP servers, native presets and bridges
    fcode models                 Show the strict model allowlist
    fcode providers [COMMAND]    list, search, connect, local, keys, test, add, delete, reload, sync
    fcode sessions               List sessions
    fcode remote <COMMAND>       pair, devices, revoke paired remote devices
    fcode notes <COMMAND>        list, add, delete, export per-session notes
    fcode memory <COMMAND>       remember, search, list, inspect, prune
    fcode automations <COMMAND>  list, plan, add, run, toggle, enable, disable, remove
    fcode schedule <COMMAND>     Alias for automations
    fcode skills <COMMAND>       Discover or install pinned skills
    fcode plugins <COMMAND>      list, create, inspect, install, enable, disable, reload, run
    fcode packs <COMMAND>        Search, inspect, install, update, remove signed vertical packs
    fcode commands <COMMAND>     list and run plugin slash commands
    fcode usage [--json|--otlp]  Show local telemetry & usage summary or export OTLP
    fcode statusline [OPTIONS]   Render compact Clawd-grade companion statusline
    fcode connectors <COMMAND>   Show one-click connector templates
    fcode workspaces <COMMAND>   Recent, pinned, and remembered workspaces
    fcode tree                   List fcode git worktrees
    fcode worktree <COMMAND>     create, list, inspect, diff, patch, apply, remove
    fcode bench [--json]         Run reproducible local micro-benchmarks
    fcode doctor [--redact] [--fix] Diagnose or repair credentials, daemon, data dir
    fcode bug-report [--json]    Generate a PII-scrubbed GitHub issue draft
    fcode update [--check|--yes] Check and verify GitHub Releases updates
    fcode help [COMMAND]         Print this help, or the help of a command
    --profile <NAME>             Runtime profile: dev (8900), rc (8898), stable (8899)
    --version, -h, --help

RUN OPTIONS:
    --cwd <PATH>       Workspace (default: current directory)
    --model <ROUTE>    Provider/model (default: FCODE_MODEL or first ready model)
    --max-steps <N>    Agent step budget per turn (4..512, default 64)
    --runtime-mode <mode>  approval-required, auto-accept-edits, auto, or full-access
    --worktree [name]  Isolate this session in a git worktree
    --json             Machine-readable final object
    --output-format <fmt>  text, json, or stream-json (NDJSON events)

SWARM OPTIONS:
    --cwd <PATH>         Workspace (default: current directory)
    --plan-model <ROUTE>  --critic-model <ROUTE>  --worker-model <ROUTE>
    --parallel <1-4>      --no-worktrees
    --json

WORKTREE OPTIONS:
    --cwd <PATH>          Workspace (default: current directory)
    --base <REV>          Base revision for create (default: HEAD, e.g. HEAD~1 or HEAD^)
    --output, -o <PATH>   Write exact patch bytes to a file (patch)
    --digest <SHA256>     Require the reviewed patch digest before applying (apply, required with --yes)
    --yes, --approve      Confirm applying the reviewed patch named by --digest (apply)
    --force               Remove a dirty, unreadable or unreachable-detached worktree or unmerged branch (remove)
    --json                Machine-readable JSON output
```

The default route comes from `FCODE_MODEL`, falling back to the first ready
provider. `fcode --version` prints the version and baked short git commit SHA
(`fcode 1.2.0 (commit abc1234)`).

## Headless runs

```bash
# one real agent turn, live tool cards on stdout
fcode run --cwd ~/repo "Fix the failing test"

# machine-readable outcome: sessionId, outcome, reasoning, usage
fcode run --json "Summarize the architecture in three bullets."

# NDJSON stream: one event per line plus a final outcome object
fcode run --output-format stream-json "Summarize the architecture in three bullets."

# step budget override: the turn pauses cleanly with a summary at the limit
fcode run --max-steps 32 "Audit the workspace and report findings"

# headless runtime mode (default auto-accept-edits; auto/full-access allow shell)
fcode run --runtime-mode auto "Fix the failing test and run it"

# approval-required needs an interactive approval surface and is rejected by
# fcode run; use it with ACP or the daemon HTTP API instead.
```

`fcode run` exit codes are stable for orchestrators: `0` completed,
`3` paused at the step budget, `4` provider/backend failure, `130` cancelled,
`2` malformed daemon response (missing session id), and `1` for other local
errors.

`fcode run` creates a session, submits one prompt, streams journal events as they
arrive, and prints the final assistant reasoning and token usage. A failure exits
non-zero with the daemon's sanitized error.

## Swarm from the CLI

```bash
fcode swarm --cwd ~/repo \
  --plan-model openai/gpt-5.2 \
  --critic-model anthropic/claude-sonnet-4-5 \
  --worker-model ollama/qwen2.5-coder:7b \
  --parallel 2 \
  "Add a health-check endpoint and verify it"
```

- `--parallel` is clamped to `1..=4` (default `2`).
- `--no-worktrees` runs workers in the shared workspace, which forces serial
  execution because a post-execution conflict cannot undo a shared write.
- `--json` emits the swarm event stream instead of the human summary.

See [Swarm Orchestration](./swarm.md) for the plan and critic contracts.

## Diagnostics and inventory

```bash
fcode doctor        # data dir, daemon, credentials, sibling binaries
fcode providers     # built-in and custom providers with readiness
fcode models        # allowlist revision, ready providers, routes and capability
fcode sessions      # id, status, model, title
fcode tree          # fcode git worktrees in this repository
fcode bench         # local micro-benchmarks (see Benchmarks)
fcode upgrade       # version, channel, install locations
```

`fcode doctor` prints `doctor: OK` only when the data directory is writable, the
daemon answers, and at least one credential is present. Missing sibling binaries
are reported, but do not fail the run.

### Safe local repairs with `--fix`

```bash
fcode doctor --fix            # show proposed repairs, then ask [y/N]
fcode doctor --fix --yes      # apply without prompting (scripts)
fcode doctor --fix --yes --json
```

`fcode doctor --fix` proposes safe local repairs before writing anything:

- create a missing data or config directory;
- set the data and config directories to mode `0700` on Unix when their
  permissions are too broad;
- remove a stale `daemon.pid` file when its PID is no longer running;
- remove stale daemon socket files when no daemon is listening and the
  recorded daemon PID is dead or absent.

Every proposed change is printed before the `[y/N]` prompt. Pass `--yes` to
skip the prompt in scripts. On a non-interactive stdin without `--yes`, the
command exits with an error and changes nothing. If nothing needs repair it
prints `doctor: nothing to fix` and exits 0 without writing anything.
`--fix --yes --json` prints one machine-readable JSON report.

If `~/.local/bin` is not on `PATH`, `--fix` prints the `export PATH=...` line
to add to your shell profile instead of editing shell startup files. The
repairs never touch the journal, provider settings, credentials, or shell rc
files.


## The TUI

Start it with `fcode`, `fcode tui`, or `fcode <directory>`. The launcher starts
`fcode-daemon` on demand, points the TUI at it with `FCODE_DAEMON_URL`, and
forwards `--cwd`.

### Keys

| Key | Action |
|---|---|
| <kbd>Enter</kbd> | send the prompt, or run the selected palette/slash entry |
| <kbd>Esc</kbd> | close an overlay, clear the input, or deny a pending approval |
| <kbd>Tab</kbd> | toggle the swarm hierarchy panel |
| <kbd>↑</kbd> / <kbd>↓</kbd> | scroll the transcript (turns follow mode off) |
| <kbd>PageUp</kbd> / <kbd>PageDown</kbd> | scroll one page (12 lines) |
| <kbd>End</kbd> | resume follow mode |
| <kbd>Backspace</kbd> | delete the last input character |
| <kbd>Ctrl</kbd>+<kbd>P</kbd> / <kbd>Ctrl</kbd>+<kbd>K</kbd> / <kbd>Ctrl</kbd>+<kbd>/</kbd> | open the searchable command palette |
| <kbd>Ctrl</kbd>+<kbd>N</kbd> | start a new draft; the session is created on the first message |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | toggle the swarm side panel |
| <kbd>Ctrl</kbd>+<kbd>L</kbd> | redraw and clear the local transcript (journal kept) |
| <kbd>Ctrl</kbd>+<kbd>O</kbd> | toggle inline diff review |
| <kbd>Ctrl</kbd>+<kbd>T</kbd> | open the session tree |
| <kbd>Ctrl</kbd>+<kbd>A</kbd> / <kbd>Ctrl</kbd>+<kbd>E</kbd> | jump to line start / end |
| <kbd>Ctrl</kbd>+<kbd>W</kbd> / <kbd>Ctrl</kbd>+<kbd>U</kbd> | delete the previous word / clear the line |
| <kbd>Ctrl</kbd>+<kbd>G</kbd> | switch between full-screen and inline viewport |
| <kbd>Ctrl</kbd>+<kbd>R</kbd> | cycle individual reasoning blocks |
| <kbd>Shift</kbd>+<kbd>Tab</kbd> | cycle permission mode |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> / <kbd>Ctrl</kbd>+<kbd>Q</kbd> | quit |

Inline and fullscreen viewports emit DECSET 2026 synchronized output, so the
terminal paints whole frames instead of tearing mid-update.

### Slash commands

Type <kbd>/</kbd> to open completion; <kbd>↑</kbd>/<kbd>↓</kbd> select and
<kbd>Enter</kbd> runs. The registry is the same one <kbd>Ctrl</kbd>+<kbd>P</kbd>
lists.

| Command | Action |
|---|---|
| `/help` | searchable key and command help |
| `/new` | new draft; the session is created on the first message |
| `/continue` | resume a turn paused at the step budget |
| `/sessions`, `/tree` | session tree and branches |
| `/compact`, `/clear` | compact or clear the local transcript |
| `/model <route>` | switch provider/model (no argument opens the picker) |
| `/models` | open the searchable model picker |
| `/goal <goal>` | autonomous implementation loop until verification passes |
| `/fix [failure]` | diagnose and fix the latest failure |
| `/provider` | provider readiness and strict allowlist |
| `/connect` | searchable catalog of 330 providers; connect in place with `<id> --key <key>` or manual `--base-url`, `--wire`, `--models` flags (`/disconnect` removes one) |
| `/effort` | cycle low, medium, high, max, ultra |
| `/permissions` | cycle Ask → Plan → Auto-Edit → Swarm-Auto |
| `/cd [path]` | workspace picker or direct path |
| `/worktree` | show managed git worktrees |
| `/branch` | copy the conversation into a child session |
| `/diff` | toggle the inline diff review |
| `/review` | reviewer pass over the current diff |
| `/undo` | restore the newest checkpointed edit |
| `/swarm <goal>` | real orchestrator → planner → critic → worker run |
| `/agents` | open the swarm drawer and inter-agent messages |
| `/research <topic>` | read-only repository research with a report |
| `/memory remember\|search\|list\|prune` | CoALA memory and journal search |
| `/mcp`, `/mcp config` | live session MCP servers and tools, native presets, and configured MCP servers; print raw MCP config |
| `/plugins`, `/skills` | extension hubs (separate plugin list and skill sources) |
| `/rename <title>` | rename the active session |
| `/schedule` | scheduled fail-closed jobs |
| `/theme` | theme request (terminal palette stays authoritative) |
| `/mascot` | toggle formal mascot animation mode |
| `/cost` | token usage and elapsed time |
| `/status` | daemon/session/workspace status |
| `/doctor` | local diagnostics summary |
| `/export` | write the transcript as markdown |
| `/quit` | exit |

Unknown built-in commands fall back to plugin slash commands reported by
`/api/v1/commands`; errors land in the status line as ``unknown command `/foo` ``.

### Overlays

- **Palette** (<kbd>Ctrl</kbd>+<kbd>P</kbd>): filterable list of every slash command.
- **Model picker**: only routes whose provider is ready are selectable.
- **Session tree**: session titles, parent links, branch switching, branch creation.
- **Workspace picker**: directory browser; <kbd>Backspace</kbd> goes to the parent.
- **Memory**: CoALA items and journal search hits.
- **MCP**: configured servers with scope and enabled state.
- **Skills**: built-in, global and workspace `SKILL.md` sources with enabled state.
- **Help**: the key and command reference above.

### Status line

The status line reports the live state of the client: connection, palette hints,
whether a turn is running, workspace confirmation, and errors pushed by the
daemon. It is the quickest way to see why a prompt was refused: for example a
`/swarm` issued before the workspace is confirmed.

## Editor integration

```bash
fcode acp --protocol 1   # Agent Client Protocol, real engine executor
fcode acp --protocol 2
```

Point an ACP client at `command: fcode`, `args: ["acp", "--protocol", "1"]`.
See [Open Standards](./standards.md) for the transport choices.

## Language switch

The TUI and desktop run in English or Turkish. `/language` toggles the choice,
and it persists across sessions; the desktop shell and the main TUI surfaces
follow, while a small number of low-level daemon diagnostics remain English.

## Automations

`/automations` opens the automation planner: list existing routines, plan a new
one from a natural-language goal, add a scheduled or one-shot job, run, toggle,
or remove a routine. Routines persist in the local SQLite store. The planner
selects models from the allowlist and tracks effort levels (low, medium, high,
max, ultra).

## Usage tracking

`/usage` shows per-session token consumption and elapsed time from the local
SQLite telemetry store. OTLP export is opt-in and off by default
(`FCODE_OTEL_PROMPT_CAPTURE`).

TUI session commands include `/new`, `/rename <title>`, `/delete confirm`, `/copy`, `/open`, and `/brand` (wordmark reveal). Typing `@` opens a fuzzy picker over git-tracked files; Tab or Enter inserts `@path`, and sending attaches the referenced file content as bounded context.
