# ADR 0027: Turn verification checks and status projection

Status: accepted

Target: #147

## Context

A task must count as done only when its checks pass. Before this change, a
turn could end with `TurnStop::Completed` as soon as the model produced final
text, even if the project's tests or linters were failing, and the journal,
clients, and APIs had no durable concept of verification. A missing check run
was also indistinguishable from a passing one, which risks showing "passed"
when nothing was checked at all.

Issue #147 defines a bounded session-level list of verification checks. Checks
run after the model finishes tool calling, every attempt records a
`passed`/`failed` outcome with bounded output, and a failed check is fed back
to the model up to a retry cap. Without configured checks the status must be
`not_checked`, never `passed`.

## Decision

### Protocol types

`crates/fcode-protocol/src/verification.rs` adds:

- `VerificationStatus` with snake_case wire values `not_checked`, `passed`,
  and `failed`. Its default is `NotChecked`, and its display label for
  `NotChecked` is `not checked`.
- `VerificationCheckSpec` with `name`, `program`, `args`, optional
  `timeout_ms`, and optional `output_cap`.
- `VerificationCheckResult` with `name`, `program`, `args`, `passed`,
  optional `exit_code`, `duration_ms`, `timed_out`, and bounded `output`.

Bounds are explicit: at most `MAX_VERIFICATION_CHECKS` (8) checks, per-check
timeout between 1 s and 300 s (default 120 s), output cap between 256 bytes and
32 KiB (default 8 KiB), and at most 5 retries (default 2, so one initial
attempt plus retries).

### Journal and projection

`SessionEventKind::VerificationCompleted` is an additive event carrying:

- `turn_id`
- `attempt` (one-based within the turn)
- `max_attempts`
- `status`
- `checks` (bounded `VerificationCheckResult` list, empty when no checks are
  configured)

`SessionSummary` gains `verification_status` and `verification_checks`.
`crates/fcode-memory` bumps `SCHEMA_VERSION` to 7. `MIGRATION_007` adds the
`verification_status` (`not_checked` default) and `verification_checks_json`
(`[]` default) columns to `sessions`, so older journals migrate to the
explicit not-checked state.

A new user message resets the summary projection to `not_checked` with empty
checks; only a completed verification attempt sets `passed` or `failed`.

### Engine and dispatcher behavior

`SessionOptions` gains `verification_checks` and
`verification_max_retries`; `normalize_verification_options` trims names and
programs, drops empty programs, truncates the list to the cap, and clamps
timeout, output cap, and retry values.

When the model produces final text:

1. If no checks are configured, the engine journals
   `VerificationCompleted { attempt: 1, max_attempts: 1, status: NotChecked,
   checks: [] }`. The turn outcome and summary report `not_checked`, never
   `passed`.
2. Otherwise the engine increments the attempt, runs every configured check
   through `ToolDispatcher::verify_check`, bounds each result's output to the
   spec's cap, and journals `VerificationCompleted`.
3. If every check passed, the turn completes with `passed`.
4. If any check failed, the engine appends the model's message and a user
   feedback message describing the failed checks to the in-turn context and
   retries while `attempt < max_attempts` and the step budget has room.
5. When the retry cap or step budget is exhausted, the engine persists the
   final assistant message, returns `TurnStop::Failed`, and leaves the summary
   at `failed` with the last attempt's checks.

`ToolDispatcher::verify_check` defaults to a fail-closed error so dispatchers
that do not implement verification cannot accidentally pass a check.

`WorkspaceDispatcher::verify_check` reuses the workspace policy, read-only
session denial, remote environment routing, sandboxed command execution,
sanitized environment, and bounded stdout/stderr capture. Timeouts kill the
child and produce a bounded timeout message.

### Daemon and client surfaces

- `GET /api/v1/sessions/{id}/verification` returns the configured checks,
  retry budget, and current status/checks; `POST` updates the session options.
- Session creation accepts `verification_checks` and
  `verification_max_retries`.
- Turn outcome JSON exposes camelCase `verificationStatus` and
  `verificationChecks`; session summaries expose snake_case
  `verification_status` and `verification_checks`.
- `fcode run` prints the verification status and bounded failed output.
  `fcode sessions show <id>` prints a session summary including verification
  status and checks.
- The TUI tracks verification state from summaries and
  `verification_completed` events, shows a localized header badge, and adds a
  bounded system note per attempt.
- Desktop applies the same event and summary fields, shows a topbar
  verification badge, and renders verification status and bounded check
  results in session info and exported details. EN, TR, and FA copy is
  localized.

## Backward compatibility

- `VerificationStatus` defaults to `NotChecked` and `checks` has a serde
  default, so older payloads and absent fields decode safely.
- Existing SQLite journals migrate through `MIGRATION_007` to `not_checked`
  with empty checks.
- Clients that do not know the new event ignore it; JSON objects remain
  additive and summary fields use serde defaults where missing.
- No unverified turn can be surfaced as `passed`: the status enum has no
  implicit success state.

## Consequences

- The journal, session summaries, and every client surface share one explicit
  verification vocabulary.
- A failing project check keeps the turn in the feedback loop until it passes
  or the bounded retry budget is spent, and the final failure is durable and
  visible.
- Verification output is bounded on disk, over HTTP, and in client views.
- Future check types can extend `VerificationCheckSpec` without changing the
  status projection.
