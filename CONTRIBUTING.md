# Contributing to fcode

Welcome! `fcode` is an open-source native Rust coding-agent harness (AGPL-3.0-or-later) maintained under [`ftooling/fcode`](https://github.com/ftooling/fcode). Contributions follow the same verification gates as the product.

The shared way of working (issues, `/assign` and `/unassign`, pull requests,
review and merge) is defined once in the organization
[CONTRIBUTING.md](https://github.com/ftooling/.github/blob/main/CONTRIBUTING.md).
This file holds only the technical rules for `fcode`.

---

## 1. Ground rules

- One atomic change per branch; open a PR rather than pushing directly to `main`.
- Never commit credentials, API keys, private keys, or local user paths.
- Every source and script file carries:

```rust
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran
```

- Use `jiff` for date/time work (`chrono` is banned in `deny.toml`).
- MCP uses `rmcp` with schema locks and SSRF validation.
- Keep the binary native: zero Python or LiteLLM runtime dependencies.
- Keep tests real: no `#[ignore]` to mask failures, no placeholder assertions, no fabricated screenshots.
- Preserve `rustfmt.toml` and `.editorconfig`; do not reformat unrelated code.

---

## 2. Local setup

The repository builds with the `stable` Rust toolchain selected by
`rust-toolchain.toml`; the minimum supported version is 1.90 (`rust-version` in
the root `Cargo.toml`).

Node.js 22+ (with npm) and pnpm are needed too; CI uses pnpm 10.15.0, so install Node.js from [nodejs.org](https://nodejs.org/) and pnpm from [pnpm.io/installation](https://pnpm.io/installation).

```bash
rustup toolchain install stable
cargo install cargo-nextest cargo-deny cargo-xwin just
npm install -g lefthook
lefthook install

pnpm --dir apps/desktop install
```

On Linux the desktop crate also needs the system packages of Tauri (Ubuntu 24.04):

```bash
sudo apt-get install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev
```

If npm reports `EACCES`, use a prefix you own, for example `npm config set prefix ~/.local` with `~/.local/bin` on your `PATH`, and do not use `sudo`.

Unit and integration tests run offline against local mock HTTP transports. To run opt-in live provider smoke tests against any configured provider, set generic test variables in your shell or gitignored `~/.config/fcode/secrets.env`:

```bash
export FCODE_TEST_PROVIDER=openai
export FCODE_TEST_MODEL=gpt-5-mini
export FCODE_TEST_API_KEY=...
```

---

## 3. Formatting, lint, and documentation standards

- **Rust formatting:** `rustfmt.toml` defines formatting across the workspace; run `cargo fmt --all -- --check` or `just ci`.
- **Editor defaults:** `.editorconfig` sets UTF-8, LF line endings, and final newlines for Rust, TypeScript, CSS, TOML, Markdown, and shell scripts.
- **Docstrings:** public crates, modules, types, and functions carry concise `///` comments describing behavior, edge cases, and security boundaries.
- **English-only source:** all source comments, identifiers, log messages, error messages, workflow comments, and commit messages MUST be written in English. Only localization tables (`apps/desktop/src/i18n/`, `crates/fcode-tui/src/i18n/`) and explicit localized docs (`locales/`, `docs/localized/`) may contain other scripts. Unicode box-drawing characters, symbols, and UI icons are allowed. `scripts/check-source-language.sh` enforces this in pre-commit and CI; run `bash scripts/test-source-language.sh` after changing the guard.
- **Docs match code:** update `README.md`, `docs/`, and any affected ADR when shipped behavior changes. Never document unbuilt features.

---

## 4. Verification gates

Run the full local suite before opening a PR:

```bash
just ci
```

This runs:

- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo nextest run --workspace`
- `cargo deny check`
- `cargo xwin check --workspace --target x86_64-pc-windows-msvc`
- Desktop Rust crate checks (`just desktop-rust`): `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked --all-targets`
- Desktop `tsc --noEmit`, unit tests, Vite build, and Playwright E2E checks
- VitePress documentation site build and Playwright website E2E
- Repository hygiene, brand/alpha, `zizmor`, and `actionlint` checks

Install the Chromium browser once before running website E2E locally:
`pnpm --dir website test:e2e:install` (CI installs it explicitly).

For UI changes on Windows, also run headless WebView2 verification (`scripts/verify-windows.ps1`) and deterministic screenshot/geometry checks.

For benchmark-sensitive changes, compare against the committed baseline:

```bash
scripts/bench-compare.sh benchmarks/results.json
```

---

## 5. Community workflow and claiming issues

- Everybody claims issues with `/assign` and gives them back with `/unassign`
  under the shared organization rules: one person per issue, at most two open
  claims per person in this repository, and `/unassign` frees only your own
  assignment.
- Use the structured issue forms for bugs and feature requests. They ask for `fcode --version`, surface, OS/architecture, environment, and redacted diagnostics.
- For bug reports, copy diagnostics with Desktop `Settings -> About -> Copy System Info` or run `fcode doctor --redact`.
- First-time contributors are welcome. A maintainer will review PRs and help with any small hygiene fixes needed before merge.

## 6. Commit and PR discipline

- Follow [Conventional Commits](https://www.conventionalcommits.org/) or clear concise commit titles matching `ftooling/fcode` history.
- Keep commits free of bot trailers or local temporary artifacts.
- PRs are auto-labeled by changed paths and conventional title prefixes so `.github/release.yml` produces clean categorized release notes.
- Fill in the pull request template and include the root cause and verification evidence.
- Changes touching the journal schema, provider routing/allowlists, shell/tool boundaries, swarm protocol, or new crates need an ADR under `docs/adr/`.
