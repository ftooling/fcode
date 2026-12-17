# ADR-0007: Multi-key provider pool and global config store

- Status: Accepted
- Date: 2026-12-16
- Version: v1.0.0
- License: AGPL-3.0-or-later
- Author: Furkan Köykıran

## Context

The previous iteration supported one credential and explicit custom provider
entries, with no rotation when a free-tier key hit rate limits or failed, and
workspace-local `.fcode/` config could hold provider material that risked being
copied into a repository clone. Users also needed guided setup and a way to
verify a key.

## Decision

Follow the `new-api` / `one-api` pool pattern in `crates/fcode-provider` and
move all provider configuration to a global store:

- **`KeyPool`** per provider with three strategies: `round_robin`,
  `priority_failover`, and `least_used`.
- **Exponential cooldown** on `429`, `401`, and `5xx`; a cooled key is skipped
  until its window expires.
- **Live Test Key** verification and a guided Provider Wizard in the provider
  settings surface.
- **Masked secret storage**: stored secrets are never printed back in full;
  `ApiKey` keeps a redacted `Debug` implementation and does not serialize.
- **Global config layout** under `~/.config/fcode/` on Linux/macOS and
  `%APPDATA%\fcode\` on Windows:
  - `providers.toml` — provider definitions, pools, and masked key references;
  - `workspaces.toml` — workspace overrides;
  - `settings.toml` — global preferences.
- **Zero `workspace/.fcode/` pollution**: v1.0.0 never reads or writes provider
  secrets under a workspace.
- **New built-in relay route** recorded in the capability registry with a 1M
  context, 30 RPM, 4 concurrent request profile.
- Capability-aware Swarm routing uses an explicit capability registry; route
  changes are always visible and there is no hidden provider fallback.

## Consequences

- Repositories can be cloned without carrying credentials, and `git status`
  stays clean of config writes.
- Secret redaction becomes a regression-tested invariant across Debug, logs,
  settings responses, and error paths.
- Older setups that kept provider config in `workspace/.fcode/` must migrate to
  the global store; v1.0.0 intentionally does not read workspace secrets.
- Cooldown state is per key, so a failing free-tier key does not stall the pool.
- The allowlist gate remains enforced before every HTTP request; pooling changes
  key selection, not provider authorization.

## Alternatives

- **Rotate keys only on process restart:** rejected; a single `429` would stall
  interactive sessions.
- **Keep workspace-local secrets for convenience:** rejected; credential leakage
  through repository clones outweighs convenience.
- **Silent cross-provider fallback:** rejected; violates the visible-route
  invariant and obscures billing/model changes.
