# ADR-0008: Natural-language automation planner

- Status: Accepted
- Date: 2026-12-16
- Version: v1.0.0
- License: AGPL-3.0-or-later
- Author: Furkan Köykıran

## Context

Scheduling recurring agent work previously required hand-authoring cron
expressions and session fields. That excluded non-expert users and encouraged
copying raw cron strings with ambiguous time zones, workspace paths, or
permission expectations. A Gemini Scheduled-style natural-language planner
needed a durable record that still executes through the normal engine security
boundaries.

## Decision

Add `AutomationRoutine` in `crates/fcode-daemon/src/schedule.rs` and a planner
above it:

- **Durable routine record:** name, five-field UTC cron schedule, prompt,
  workspace, model route, enabled flag, and `last_run`.
- **Planner session:** natural-language input runs in a dedicated session with
  `session_kind = "automation_planner"`, whose output is a reviewable structured
  routine candidate.
- **Desktop:** an NL prompt bar, Active Routines list with `last_run`, starter
  routine Suggestions, and Edit with Planner for existing routines.
- **CLI:** `fcode automations {list,plan,add,run,toggle,remove}`.
- **TUI:** `/automations` provides the same list and planner flow.
- **Execution boundary:** firing a routine creates an ordinary engine session
  in the configured workspace/cwd, honoring the permission mode, approval gate,
  write-ahead tool claims, shell allowlist, and path policy unchanged. Planning
  does not save or enable a routine without review.
- **Prompt safety:** NL input and planner output are untrusted text; the
  persisted schedule, workspace, and route define authority, not the prose.

## Consequences

- Users can create and edit routines in plain language while the stored artifact
  remains explicit, diffable, and portable.
- Cron schedules are normalized to UTC so behavior does not depend on the
  machine timezone.
- Approval behavior in `Ask` mode is unchanged: unattended runs may block on the
  normal approval path rather than bypassing it.
- Planner output must be validated before `add`; malformed fields fail closed.
- `last_run` gives users visible feedback without adding a second execution
  engine.

## Alternatives

- **Raw cron editor only:** rejected; poor ergonomics and easy timezone mistakes.
- **Dedicated privileged automation runner:** rejected; would create a second
  policy boundary and a bypass risk for approvals.
- **Let the planner execute immediately:** rejected; users must review the
  structured routine before it becomes active.
