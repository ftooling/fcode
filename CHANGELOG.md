# Changelog

All notable changes to fcode are documented here. Release entries are generated from categorized GitHub release notes on every tag.

## [Unreleased]

## [1.0.4] - 2026-12-21

### New Features

- Configurable agent step budget (default 64, range 4..512) via settings, `FCODE_MAX_AGENT_STEPS`, daemon `--max-steps`, and `fcode run --max-steps`, with a graceful tool-less wrap-up summary and resumable pause.
- `TurnPaused` journal event and Desktop pause card with Continue action; TUI `/continue` command resumes with a fresh step budget.
- Typed daemon error semantics: controlled stop conditions map to clean status codes instead of HTTP 500, and errors are no longer double-wrapped.

### UX & Parity

- One structured localized error card with collapsed technical details and retry action; duplicate error emission removed.
- Settings and About layout fixes: full-width panels, single scroll container, sticky settings nav, reachable bottom cards, and no horizontal chat clipping.
- Canonical square brand mark and `fcode` / `f*ckcode` wordmark on About and onboarding; official brand assets stay theme-aware.
- Clearer sidebar and Settings navigation labels, external-link markers, static license metadata, and EN/TR copy polish.
- Stray markdown markers stripped from session and window titles.

### Bug Fixes

- Real short git commit SHA baked into every binary and About metadata; `COMMIT: dev` can no longer ship from local or release builds.
- Idempotent tool completion when a session ends mid-tool, preventing unmatched pending claims.
- Provider idle read timeout and safer cancellation path for stalled streams.
- Regenerated typed Tauri bindings for `create_worktree_at` and `open_external_url`, and removed the unused custom provider Tauri wrapper that could drop its key argument.

### Security & Hygiene

- Removed internal personal provider integrations, endpoints, environment variables, capability routes, and tests from the public source tree.
- English-only source language policy with a tested guard script wired into pre-commit and CI.
- Dependency, bindings drift, release metadata fidelity, and sitemap validation gates.
- Rust workspaces and provider manifests now agree on version 1.0.4 and publish clean metadata.

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.3...v1.0.4

## [1.0.3] - 2026-12-20

### New Features

* feat(v1.0.3): root-cause provider, desktop UX, privacy, and release polish by @furkankoykiran in https://github.com/ftooling/fcode/pull/21

### Bug Fixes

* fix(release): normalize checksum artifact names and record v1.0.2 changelog and feed by @furkankoykiran in https://github.com/ftooling/fcode/pull/19

### New Contributors

* @EarlVadim made their first contribution in https://github.com/ftooling/fcode/pull/20

### Other Changes

* Fix provider and session management in the desktop app by @EarlVadim in https://github.com/ftooling/fcode/pull/20

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.2...v1.0.3

## [1.0.2] - 2026-12-20

### Highlights

- Native desktop context menus, project and session hover actions, and WebView2 browser-menu lockdown.
- Git-tracked `@` file mentions with fuzzy picker, removable chips, and attached file context in Desktop and TUI.
- First-click popover placement for Model, Environment, Mode, and Repository pickers, plus a scrollable `@` mention picker.
- Top-right localized update pill with download, SHA-256 verification, and staged installer launch.
- Crisp `fcode` wordmark with an optional `f*ckcode` reveal across Desktop, TUI, docs, and the organization profile.
- Categorized release notes, release feed, and automated organization README refresh.
- Remote workspace path anchoring, session lifecycle locking, authorized workspace file APIs, EN/TR polish, and unified form styles.
