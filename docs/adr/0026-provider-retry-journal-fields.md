# ADR 0026: Provider retry journal event and step attempt count

Status: accepted

Target: #149

## Context

Issue #149 adds bounded, capped, jittered provider retries with visible retry
status. Journal replay and clients need to know how many provider attempts a
step used and when an upcoming attempt is waiting after a transient failure.
Previously `SessionEventKind::StepCompleted` had no attempt count, and the
session journal had no event for retry progress.

## Decision

`crates/fcode-protocol/src/event.rs` gains two additive journal schema changes:

- `SessionEventKind::StepCompleted` adds `attempts: u32` with
  `#[serde(default)]`, recording the total provider attempts used by that step,
  including retries.
- `SessionEventKind::ProviderRetry` is added with `turn_id`, `attempt`,
  `max_attempts`, `delay_ms`, and a safe, credential-free `reason` category.
  Every non-string field carries `#[serde(default)]`, and `reason` defaults to
  the empty string so legacy or partial payloads still decode.

The engine appends `ProviderRetry` from the backend retry callback before the
wait and includes `attempts` in `StepCompleted`. The provider layer caps honored
`Retry-After` delays at `MAX_RETRY_AFTER_MS` (60 seconds) and emits only
constant safe retry reason categories.

## Backward compatibility

- Older journals without `attempts` deserialize with `0`, which callers treat
  as one effective attempt via `max(1)`.
- `ProviderRetry` is a new variant in the existing tagged event schema, so old
  journals never contain it and remain readable. Existing variants keep their
  wire shape apart from the defaulted `attempts` field.
- Existing event constructors and snapshots keep working through
  `#[serde(default)]`.

## Consequences

- Replay, telemetry, CLI, TUI, Desktop, and future clients can display retry
  progress and per-step attempt totals from the durable journal.
- Retry visibility is explicit and never hides a provider route change.
- Tests cover legacy decoding, the additive field defaults, and the
  `ProviderRetry` round trip.
