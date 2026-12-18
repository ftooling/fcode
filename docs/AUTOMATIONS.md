# fcode Automations

Status: v1.0.1. Code: `crates/fcode-daemon/src/schedule.rs`.

fcode ships a Natural-Language Automation Planner: describe a recurring task in
plain language, let fcode turn it into a reviewable structured routine, and run
it on a UTC cron schedule. The same `AutomationRoutine` store powers Desktop, the
CLI, and the TUI.

---

## 1. `AutomationRoutine`

An automation is a durable record with these fields:

| Field | Meaning |
|---|---|
| `name` | Human-readable routine name shown in lists and notices. |
| five-field UTC cron schedule | Standard minute/hour/day-of-month/month/day-of-week UTC expression. |
| prompt | The instruction the routine sends to a fresh engine session on each run. |
| workspace | Workspace root the routine runs inside; this is the cwd boundary. |
| model route | Explicit provider/model route recorded with the routine; route changes are visible. |
| enabled | Whether the scheduler may fire the routine. |
| `last_run` | Timestamp of the most recent execution attempt, persisted for the active list. |

Routines are persisted outside any repository working tree; repository files are
never modified just by adding or editing a routine.

---

## 2. Desktop: Natural-Language Planner

The Desktop Automations view is a planner, not a raw cron editor:

- **Prompt bar** — describe the routine in natural language, for example
  "Every weekday at 09:00 UTC summarize failing tests in the workspace."
- **Planner session** — the prompt bar opens a dedicated synthesis session with
  `session_kind = "automation_planner"`. The planner produces a structured
  `AutomationRoutine` candidate (name, UTC cron schedule, prompt, workspace,
  route, enabled).
- **Active Routines** — saved routines appear in the active list with schedule,
  workspace, enabled state, and `last_run`.
- **Suggestions** — starter routines that can be opened and adjusted before
  saving.
- **Edit with Planner** — reopening an existing routine feeds it back through an
  `automation_planner` session so edits stay in natural language and land as a
  reviewed structured change.

The planner output is reviewable before it is saved or enabled; nothing runs
from plain text alone.

---

## 3. CLI

```bash
fcode automations list
fcode automations plan "Every weekday at 09:00 UTC summarize failing tests"
fcode automations add
fcode automations run <name>
fcode automations toggle <name>
fcode automations remove <name>
```

| Command | Purpose |
|---|---|
| `list` | Show saved `AutomationRoutine` entries with schedule, workspace, enabled state, and `last_run`. |
| `plan` | Ask the planner to turn a natural-language description into a reviewable routine. |
| `add` | Persist a routine after reviewing its structured fields. |
| `run` | Execute a routine immediately as an ordinary engine session and update `last_run`. |
| `toggle` | Enable or disable a routine without deleting it. |
| `remove` | Delete a saved routine. |

---

## 4. TUI

`/automations` opens the same routine list and natural-language planner inside
the TUI. Planned changes show the resulting schedule, workspace, and route
before saving; the active list and `last_run` reflect the same durable store as
Desktop and the CLI.

---

## 5. Execution, permissions, cwd, and prompt safety

A routine never gets a private execution path or elevated authority:

- **Ordinary engine session.** Each fire runs like any other session: the
  write-ahead tool claims, journal, checkpoints, and tool policy apply
  unchanged.
- **Workspace/cwd boundary.** A routine executes with its configured `workspace`
  as the working directory. It cannot escape that root through plan text or
  prompt content; path and symlink policy apply as usual.
- **Permission mode and approvals.** The configured permission mode is honored.
  In `Ask` mode, mutating tools suspend on the normal `ApprovalRequested` path,
  and Deny never dispatches.
- **Prompt is data, not authority.** Natural-language input and planner output
  are untrusted text. Planning produces a reviewable structured record; at
  execution time the prompt is just the session's instruction and cannot widen
  the shell allowlist, provider allowlist, or tool capabilities.
- **Explicit route.** The routine stores its model route; any route change
  remains a visible event with no hidden provider fallback.
- **Disabled routines never fire.** `toggle` controls scheduling; `run` is an
  explicit one-off invocation.

See [SECURITY_MODEL.md](SECURITY_MODEL.md) and
[ADR-0008](adr/0008-nl-automation-planner.md).
