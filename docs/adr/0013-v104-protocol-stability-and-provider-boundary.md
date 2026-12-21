# ADR 0013: Resumable turn pause, typed backend errors, and the v1.0.4 built-in provider boundary

Status: accepted (v1.0.4)

## Context

Long agent turns previously stopped at a fixed internal step ceiling without a
durable pause event or a continue path, and controlled provider failures could
surface as generic HTTP 500 responses. The public tree also shipped built-in
provider entries that referenced personal endpoints and credentials. v1.0.4
needs a resumable step budget, honest error semantics, and a strict built-in
provider boundary that does not expose personal infrastructure.

## Decision

1. **Resumable step budget.** The default budget is 64 steps (configurable
   4..512 through settings, `FCODE_MAX_AGENT_STEPS`, daemon `--max-steps`, and
   `fcode run --max-steps`). Reaching the budget performs a final tool-less
   wrap-up, journals `TurnPaused` with `TurnPauseReason::MaxStepsReached`, and stops the
   turn as paused. TUI `/continue` and Desktop Continue submit a fresh turn
   without replaying completed tool calls. Additive protocol variants
   (`TurnPaused`, `ErrorCode::Backend`) follow the crate version; clients and
   the daemon are updated together in the release.
2. **Typed backend errors.** Provider rate limits, timeouts, and backend
   failures map to typed core errors and stable HTTP statuses instead of
   uncontrolled 500s. Clients render one structured error card with collapsed
   details and a retry action. `fcode run` exposes the same distinctions through
   stable exit codes (0 completed, 1 usage or local error, 2 malformed daemon
   response such as a missing session id, 3 paused, 4 failed or backend error,
   130 cancelled).
3. **Single built-in provider.** The built-in allowlist keeps `vultr` only.
   Personal relay identifiers, endpoints, environment variables, wire adapters,
   and capability routes are removed from the public tree. Any other endpoint is
   a user-declared custom provider with an explicit model list; no hidden
   fallback is added.
4. **Complete stream-json drains.** `fcode run --output-format stream-json`
   paginates every `/events` page before emitting its final outcome record, so
   long turns cannot drop events after the first 200 entries.

## Consequences

- A paused turn is durable and visible in the journal, both clients, and
  `fcode run`; older clients pinned to v1.0.3 are not expected to deserialize
  the new additive event and error variants.
- Users of non-Vultr endpoints configure a custom provider explicitly; the
  public repository contains no personal provider identifiers.
- Backend failures remain distinguishable from local validation errors in the
  API and CLI, and retries do not expose duplicate error cards.
- The protocol schema stays additive within the 1.0.x line, and release gates
  check version parity and the baked commit SHA on every shipped binary.

## Alternatives

- Raising a hidden step ceiling was rejected because it hides cost and progress
  from the user.
- Keeping personal providers as undocumented aliases was rejected because it
  would keep endpoints and identifiers in the public source tree.
- Returning HTTP 200 for paused turns was rejected because callers need a clear
  stop reason and exit code.
