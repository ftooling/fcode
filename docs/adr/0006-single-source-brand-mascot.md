# ADR-0006: Single-source brand mascot

- Status: Accepted
- Date: 2026-12-16
- Version: v1.0.1
- License: AGPL-3.0-or-later
- Author: Furkan Köykıran

## Context

Before this release the TUI, Desktop, website, installer, and demo assets each
carried their own mascot art. Small drift between those copies produced
inconsistent sprites across surfaces and made it impossible to assert that
terminal and desktop rendering matched pixel for pixel.

## Decision

Introduce `crates/fcode-brand` as the single source of truth for the companion
mascot:

- One canonical **16×10** sprite grid (plus a **10×6** mini-sprite) locked by a
  `spec-sha256` hash; an accidental spec change fails the build until the hash
  is intentionally updated.
- Seven states: `idle`, `blink`, `thinking`, `working`, `swarm`, `success`,
  `error`.
- Renderers for truecolor half-block, 256-color, 16-color, and `NO_COLOR`
  terminals.
- Deterministic exporters for SVG, JSON, PNG, ICO, and NSIS BMP so the
  website, installer, and Desktop app all consume the same spec.
- `fcode statusline` renders a compact companion for shell prompts.

TUI and Desktop render from the same spec; 100% pixel parity is asserted by the
`brand_spec_determinism` Harness-Bench task.

## Consequences

- Every surface regenerates assets from `crates/fcode-brand`; hand-edited
  copies are not accepted.
- A deliberate sprite edit requires updating the spec and `spec-sha256`
  together in one atomic change.
- Demo screenshots were regenerated from the single-source pipeline; the
  `website/public/demo/` set is the only supported capture set.
- Adding a state or renderer is a single-crate change with shared tests.

## Alternatives

- **Keep per-client art with visual tests:** rejected; pixel assertions cannot
  prove origin parity and drift returns on the next edit.
- **Runtime SVG-only rendering in the TUI:** rejected; terminal color depth and
  `NO_COLOR` need native half-block/byte paths, not image decoding.
- **External icon pipeline:** rejected; adds a Node/build dependency and breaks
  the single-source invariant.
