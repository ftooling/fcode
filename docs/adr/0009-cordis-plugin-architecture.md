# ADR-0009: Cordis plugin architecture

- Status: Accepted
- Date: 2026-12-16
- Version: v1.0.1
- License: AGPL-3.0-or-later
- Author: Furkan Köykıran

## Context

The previous declarative plugin manifest covered executables and command hooks
but had no service composition, explicit lifecycle, or scoped teardown. Plugins
that wanted to share state or extend tool dispatch needed a deterministic
dependency model and a capability boundary that fails closed at load time.

## Decision

Ship a Cordis-inspired plugin runtime in `crates/fcode-plugin`:

- **Service registry with `inject`/`provide`:** plugins publish `<plugin>/<service>`
  services and declare required dependencies, forming a dependency DAG. Missing
  services and cycles fail at load, not at call time.
- **Deterministic lifecycle:** `register → start → ready → dispose`, with
  `reload` performing `dispose` then the full sequence. Failures in `start` or
  `ready` roll back to `dispose`.
- **`EffectScope`:** owns every subscription, timer, and hook a plugin
  registers; ending the scope on `dispose` guarantees no leaks across reload.
- **Capability-scoped manifest (`fcode-plugin.toml`):** declared and granted
  capabilities are validated at load and re-checked on invocation. Unknown
  capabilities and unpermitted middleware/command registration fail closed.
- **Middlewares:** `pre_tool` and `post_tool` hooks inspect tool calls by
  deterministic order. `pre_tool` may allow or deny; a denial is a normal failed
  tool completion. Middlewares can only tighten decisions and never bypass the
  approval gate, path policy, shell allowlist, or write-ahead claims. Panics are
  contained (deny for `pre_tool`, no-op for `post_tool`).
- **Commands:** declared via `[[commands]]` and invoked with
  `fcode plugins run <plugin> <command>` under the same tool policy as the host.
- **CLI:** `fcode plugins {list,create,inspect,install,enable,disable,reload,run}`;
  `inspect` exposes grants, DI graph, hooks, and commands.
- **Reference plugins:** `examples/plugins/` ships `git-guard-plugin`,
  `pr-helper-plugin`, and `custom-statusline-plugin`.

## Consequences

- Plugin composition is inspectable before enabling, and failure modes are
  visible and deterministic.
- Capability grants are the only authority a plugin receives; `inject` never
  implies extra rights.
- Third-party plugins remain in the same trust boundary as third-party code and
  must be reviewed before `install`.
- New host services must be added to the capability/service contract and
  documented in `docs/PLUGIN_SDK.md`.

## Alternatives

- **Direct plugin-to-plugin calls:** rejected; hidden coupling, untestable
  ordering, and no inspectable graph.
- **Ambient host access with runtime checks only:** rejected; load-time fail
  closed with an explicit manifest is easier to audit.
- **Event hooks without scoped teardown:** rejected; reload leaks subscriptions
  and timers.
