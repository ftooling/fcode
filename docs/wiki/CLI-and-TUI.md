# CLI and TUI

`fcode` is one binary: it starts the TUI, runs headless turns, orchestrates
swarms, and manages the daemon. The TUI (`fcode-tui`) is a Ratatui client that
speaks HTTP and SSE to the daemon: it never owns a second history.

## `fcode --help`

Verbatim output on v1.1.0:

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

There is no built-in default route. `fcode run` resolves `--model`, then
`FCODE_MODEL`, then the first ready route; with nothing ready it stops and
points at `fcode providers connect <id>` instead of picking a provider on your
behalf. `fcode --version` prints the package version and baked short git commit
SHA (`fcode 1.1.0 (commit <sha>)`).

## Headless runs

```bash
# one real agent turn, live tool cards on stdout
fcode run --cwd ~/repo --model openai/gpt-5 "Fix the failing test"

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

`fcode run` creates a session, submits one prompt, streams journal events as
they arrive, and prints the final assistant reasoning and token usage. A failure
exits non-zero with the daemon's sanitized error.

`fcode run` exit codes are stable for orchestrators: `0` completed,
`3` paused at the step budget, `4` provider/backend failure, `130` cancelled,
`2` malformed daemon response (missing session id), and `1` for other local
errors.

## Swarm from the CLI

```bash
fcode swarm --cwd ~/repo \
  --plan-model openai/gpt-5 \
  --critic-model anthropic/claude-sonnet-4 \
  --worker-model ollama/qwen2.5-coder:7b \
  --parallel 2 \
  "Add a health-check endpoint and verify it"
```

- `--parallel` is clamped to `1..=4` (default `2`).
- `--no-worktrees` runs workers in the shared workspace, which forces serial
  execution because a post-execution conflict cannot undo a shared write.
- `--json` emits the swarm event stream instead of the human summary.

Details in [Swarm Orchestration](Swarm-Orchestration).

## Worktree isolation

`fcode --worktree [name]` (TUI) and `fcode run --worktree [name]` start a new
session in a git worktree on branch `fcode/<name>` under the shared sibling
directory `<repo-parent>/.fcode-worktrees/<name>`. The base revision defaults
to `HEAD` and accepts ancestry syntax such as `HEAD~1` or `HEAD^`; a name
clash returns a clear conflict error. Session worktree isolation requires the
local environment and is not combined with `--session`/`--resume`.

Manage worktrees from the CLI or the daemon JSON API:

```bash
fcode worktree create [name] [--base REV] [--cwd PATH] [--json]
fcode worktree list [--cwd PATH] [--json]
fcode worktree inspect <name> [--cwd PATH] [--json]
fcode worktree diff <name> [--cwd PATH] [--json]
fcode worktree patch <name> --output FILE [--cwd PATH]
fcode worktree apply <name> --digest sha256:<hex> --yes [--cwd PATH]
fcode worktree remove <name> [--force] [--cwd PATH]
```

- `list` keeps detached, stale (missing path or pruned branch), and unreadable
  managed worktrees visible with a `state` of `ready`, `detached`, `stale`, or
  `unreadable`; one bad entry never fails the list. Stale entries can be
  removed without force; unreadable, dirty, gitignored-file-containing (those
  files are invisible to `git status` yet would be deleted), or detached
  entries whose `HEAD`
  is contained in no branch or tag require `--force` (their commits would
  otherwise become unreachable).
- `diff` reports `changed_files`, skipped untracked non-file entries
  (`skipped_untracked`), display text `patch`, exact bytes `patch_base64`, and
  `patch_digest`, the SHA-256 of the exact bytes. Without a merge base between
  the root `HEAD` and the worktree `HEAD`, `diff` fails with a clear error
  instead of guessing a base. Untracked embedded repositories and directory
  symlinks are skipped and listed, never passed to `git diff --no-index`.
  Rename detection is off, so every new path carries its own `new file mode`
  header and no symlink or submodule can enter the patch as a rename.
- `patch` writes the exact decoded patch bytes to stdout, or to `--output FILE`.
- `apply` requires explicit approval and the reviewed digest: the CLI refuses
  `--yes` without `--digest <patch digest>` before contacting the daemon, so
  approval is always bound to the exact reviewed patch. It recomputes the
  diff, refuses patches changed since review, refuses conflict patches without
  partial application, and refuses patches that create symlinks (`120000`) or
  submodules (`160000`). It applies with `--whitespace=nowarn` so
  `apply.whitespace` configuration cannot rewrite reviewed content. It applies
  to the main workspace without committing or merging.
- Managed git commands never execute repository-configurable filters, hooks,
  pagers, editors, credential helpers or other commands; a changed file that
  requires a filter (Git LFS) is refused with a clear error instead of a wrong
  patch.

HTTP endpoints mirror the CLI: `GET`/`POST /api/v1/worktrees`,
`GET`/`DELETE /api/v1/worktrees/{name}`, `GET /api/v1/worktrees/{name}/diff`
(alias `/patch`), `POST /api/v1/worktrees/{name}/apply`, and
`POST /api/v1/worktrees/{name}/remove`. Session creation accepts
`"worktree": true | "name" | {"enabled", "name", "base"}`; unknown keys are
rejected. See [SECURITY_MODEL](../SECURITY_MODEL.md) for the isolation boundary.

## Diagnostics and inventory

```bash
fcode doctor        # data dir, daemon, credentials, sibling binaries
fcode providers     # built-in and custom providers with readiness
fcode models        # allowlist revision, ready providers, routes and capability
fcode sessions      # id, status, model, title
fcode tree          # fcode git worktrees in this repository
fcode bench         # local micro-benchmarks
fcode update --check  # version and GitHub Releases update status
```

`fcode doctor` prints `doctor: OK` only when the data directory is writable,
the daemon answers, and at least one credential is present. Missing sibling
binaries are reported, but do not fail the run.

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
| <kbd>Ctrl</kbd>+<kbd>P</kbd> / <kbd>Ctrl</kbd>+<kbd>K</kbd> / <kbd>Ctrl</kbd>+<kbd>/</kbd> | open the command palette |
| <kbd>Ctrl</kbd>+<kbd>N</kbd> | start a new draft; the session is created on the first message |
| <kbd>Ctrl</kbd>+<kbd>B</kbd> | toggle the swarm side panel |
| <kbd>Ctrl</kbd>+<kbd>L</kbd> | redraw and clear the local transcript (journal kept) |
| <kbd>Ctrl</kbd>+<kbd>O</kbd> | toggle inline diff review |
| <kbd>Ctrl</kbd>+<kbd>T</kbd> | open the session tree |
| <kbd>Ctrl</kbd>+<kbd>A</kbd> / <kbd>Ctrl</kbd>+<kbd>E</kbd> | jump to line start / end |
| <kbd>Ctrl</kbd>+<kbd>W</kbd> / <kbd>Ctrl</kbd>+<kbd>U</kbd> | delete the previous word / clear the line |
| <kbd>Ctrl</kbd>+<kbd>G</kbd> | switch between full-screen and inline viewport |
| <kbd>Ctrl</kbd>+<kbd>R</kbd> | cycle and toggle individual reasoning blocks |
| <kbd>Shift</kbd>+<kbd>Tab</kbd> | cycle permission mode |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> / <kbd>Ctrl</kbd>+<kbd>Q</kbd> | quit |

The viewport is full-screen by default. <kbd>Ctrl</kbd>+<kbd>G</kbd> switches to
the opt-in inline viewport; `--inline` starts there. Both emit DECSET 2026
synchronized output, so the terminal paints whole frames instead of tearing
mid-update, and both restore the terminal cleanly on exit.

Approval keys are live. In `ask` mode a mutating tool raises the engine-backed
card: <kbd>a</kbd> allow once, <kbd>s</kbd> allow for the session, <kbd>d</kbd>
deny, <kbd>i</kbd> inspect the exact arguments. The engine journals the request
and resolution before dispatch, so the card cannot be bypassed by a local
toggle.

`/help` is searchable: type to filter keys and commands.

### Slash commands

Type <kbd>/</kbd> to open completion; <kbd>↑</kbd>/<kbd>↓</kbd> select and
<kbd>Enter</kbd> runs. The registry is the same one <kbd>Ctrl</kbd>+<kbd>P</kbd>
lists.

| Command | Action |
|---|---|
| `/help` | searchable key and command help |
| `/new` | new draft; the session is created on the first message |
| `/continue` | resume a turn paused at the step budget |
| `/sessions`, `/tree`, `/branch` | session tree, branches, child-session copy |
| `/compact`, `/clear` | compact or clear the local transcript |
| `/model <route>` | switch provider/model (no argument opens the picker) |
| `/models` | open the searchable model picker |
| `/mode`, `/permissions` | cycle Ask → Plan → Auto-Edit → Swarm-Auto |
| `/goal <goal>` | autonomous implementation loop until verification passes |
| `/fix [failure]` | diagnose and fix the latest failure |
| `/provider` | provider readiness and strict allowlist |
| `/providers` | multi-key pool health and key state |
| `/connect [query]` | search the 330 provider catalog and connect in place with `<id> --key <key>` or manual `--base-url` / `--wire` / `--models` flags (`/disconnect` removes one); `fcode providers connect <id>` from the CLI |
| `/effort` | cycle low, medium, high, max, ultra |
| `/cd [path]` | workspace picker or direct path |
| `/repos`, `/remote` | discover git repositories; show remote and branch status |
| `/env` | inspect and switch environments |
| `/setup`, `/import` | setup and diagnostics checks; import config or workspaces |
| `/artifacts` | browse artifacts produced by the current session |
| `/diff` | toggle the inline diff review |
| `/review` | reviewer pass over the current diff |
| `/undo` | restore the newest checkpointed edit |
| `/swarm <goal>` | built-in swarm skill: orchestrator → planner → critic → workers |
| `/agents` | open the swarm drawer and inter-agent messages |
| `/research <topic>` | multi-step repository research with a report |
| `/memory remember\|search\|list\|prune` | CoALA memory and journal search |
| `/mcp`, `/mcp config` | native presets, remote servers, configured MCP entries; raw MCP config |
| `/plugins`, `/skills` | extension hubs (plugins and skill sources separately) |
| `/rename <title>` | rename the active session |
| `/automations` | scheduled fail-closed jobs (`/schedule` is the alias) |
| `/usage`, `/cost` | token usage and elapsed time |
| `/telemetry` | local token and latency summary |
| `/update` | check the update channel and apply updates |
| `/bug-report` | PII-scrubbed issue draft from local diagnostics |
| `/theme` | theme request (terminal palette stays authoritative) |
| `/mascot` | toggle the half-block mascot animation mode |
| `/language` | switch language en/tr |
| `/status` | daemon/session/workspace status |
| `/doctor` | local diagnostics summary |
| `/export` | write the transcript as markdown |
| `/quit` | exit |

Unknown commands land in the status line as ``unknown command `/foo` ``.

### Overlays

- **Palette** (<kbd>Ctrl</kbd>+<kbd>P</kbd>): filterable list of every slash command.
- **Model picker**: only routes whose provider is ready are selectable.
- **Session tree**: parent links, branch switching, branch creation.
- **Workspace picker**: directory browser; <kbd>Backspace</kbd> goes to the parent.
- **Memory**: CoALA items and journal search hits.
- **MCP**: configured servers with transport, scope, and enabled state.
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
fcode mcp serve          # MCP server over stdio for any MCP client
```

Point an ACP client at `command: fcode`, `args: ["acp", "--protocol", "1"]`.
`--protocol` accepts only `1` or `2`; anything else errors with
`--protocol requires 1 or 2`. See [Benchmarks and Standards](Benchmarks-and-Standards)
for the protocol versions involved.

## See also

- [Desktop App](Desktop-App): the same engine in a GUI.
- [Providers and Models](Providers-and-Models): routes and the allowlist.
- [Extensions](Extensions-MCP-Plugins-Skills): MCP, skills, plugins, connectors.


TUI session commands include `/new`, `/rename <title>`, `/delete confirm`, `/copy`, `/open`, and `/brand` (wordmark reveal). Typing `@` opens a fuzzy picker over git-tracked files; Tab or Enter inserts `@path`, and sending attaches the referenced file content as bounded context.

## Notes, vertical panels, and detached turns

- `fcode notes list|add|delete|export` manages per-session notes stored in the
  SQLite journal database. TUI commands are `/note <title> [:: body]` and
  `/notes`.
- TUI renders the active vertical badge in the header, exposes vertical mode
  slash commands, and displays declarative panel data with `/panels`. Use
  `/vertical <id|/mode|clear>` to activate a pack.
- Daemon prompts run in detached background tasks; `POST .../prompt` accepts
  `async: true`, `GET /api/v1/sessions/{id}/turn` exposes status, and SSE replay
  plus the events API recover a completed turn after a client disconnect.
- Workspace mutation tools serialize per canonical git worktree root; queue
  status is visible at `GET /api/v1/workspace-locks`.
