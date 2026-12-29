---
description: "Learn how to set up the fcode repository, follow its Rust and documentation rules, run local checks and prepare a small, clean change."
tagline: "How to set up the project, follow the rules and run all local checks."
---

# Contributing

Status: v1.0.10. fcode is developed under AGPL-3.0-or-later. The contributor
contract is the same one the product is held to: small changes, real evidence,
and no claim without a runnable command behind it.

The canonical document is
[`CONTRIBUTING.md`](https://github.com/ftooling/fcode/blob/main/CONTRIBUTING.md)
in the repository. This page is the navigable version of it.

## Ground rules

- One atomic change per branch. Never push to `main`: open a pull request.
- Never commit credentials, tokens, private keys, or absolute user paths.
- Never rewrite published history or force-push without an explicit instruction.
- Author and committer match the verified maintainer identity. No bots and no
  `Co-Authored-By` trailers.
- Internal scratch files, raw logs, and campaign ledgers stay out of Git.

Every source and script file carries:

```text
SPDX-License-Identifier: AGPL-3.0-or-later
Copyright (C) 2026 Furkan Köykıran
```

## Code invariants

These are enforced by `deny.toml`, the test suite, or review: not by
preference:

| Invariant | Enforcement |
|---|---|
| `jiff` for all date/time work; `chrono` is banned | `cargo deny check` |
| `rmcp >= 3.5.1` with schema locks and same-origin/private-IP validation | schema lock test |
| `gix` for repository reads and worktree discovery; complex writes stay on the system `git` CLI | code review |
| `ratatui 0.30` with DECSET 2026 synchronized output | TUI tests assert the escape sequences |
| `winresource` only under `[target.'cfg(windows)'.build-dependencies]` | `cargo deny` / manifest review |
| Windows paths use canonicalization; no lexical fallback when canonicalization is denied | policy regression tests |
| No Python or LiteLLM runtime dependency | `cargo deny` |
| No hidden provider fallback; a route change must be visible | provider tests |

## Local setup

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
pnpm --dir website install
```

If npm reports `EACCES`, use a prefix you own, for example `npm config set prefix ~/.local` with `~/.local/bin` on your `PATH`, and do not use `sudo`.

Provider keys are optional and only needed for opt-in live tests:

```bash
export OPENAI_API_KEY=...
export ANTHROPIC_API_KEY=...
```

CI uses scripted transports and real SQLite journals. It does not need network
access, and a test must never be skipped to make CI green.

## Formatting and editor setup

Formatting is pinned by the repository `rustfmt.toml`, and editor defaults
(trailing whitespace, final newline, line endings, indentation) are pinned by
`.editorconfig`. Match those files rather than local editor defaults:

```bash
cargo fmt --all
cargo fmt --all -- --check
```

Do not reformat unrelated code in an atomic change, and do not bypass the
`fmt-check` gate.

## The gate

```bash
just ci
```

That runs, in order:

| Recipe | Command |
|---|---|
| `fmt-check` | `cargo fmt --all -- --check` |
| `lint` | `cargo clippy --workspace --all-targets -- -D warnings` |
| `test` | `cargo nextest run --workspace` |
| `deny` | `cargo deny check` |
| `win-check` | `cargo xwin check --workspace --target x86_64-pc-windows-msvc` |
| `desktop-check` | `pnpm --dir apps/desktop typecheck && test && build` |
| `website-check` | `pnpm --dir website install --frozen-lockfile && pnpm --dir website build` |
| `ci-hardening` | `zizmor .github/workflows` and `actionlint` on all three workflows |

The last line prints `ALL LOCAL CI GATES PASSED`. Run `just ci` before
every commit; the pre-commit hook and `fmt-check` are gates, not suggestions.

::: tip `website-check` and the lockfile
`website-check` runs `pnpm --dir website install --frozen-lockfile`. If you
change `website/package.json`, commit the regenerated `website/pnpm-lock.yaml`
in the same pull request or the gate fails.
:::

For UI changes, also run:

```bash
just visual-verify
```

It requires `just stage-win` to have put `fcode-desktop.exe` on the Windows
side first, then drives the real window for screenshot evidence.

## Writing documentation

- Documentation must match shipped behavior. Never advertise an unbuilt feature.
- Every command shown must be one you ran, or one printed by `--help`.
- Benchmarks carry their methodology and environment, or they do not ship.
- New behavior needs a test and runnable evidence in the pull request.

### This website

```bash
pnpm --dir website dev      # http://localhost:5173/
pnpm --dir website build    # website/.vitepress/dist
pnpm --dir website preview
```

Source lives in `website/`. Pages are plain Markdown; the theme is
`website/.vitepress/theme/` matching the design tokens in `apps/desktop/src/styles/tokens.css`.

The `Docs` GitHub Actions workflow builds `website/**` on every push to `main`
and publishes `website/.vitepress/dist` to GitHub Pages at
`https://ftooling.dev/fcode/`.

### The wiki

```bash
scripts/sync-wiki.sh        # copies docs/wiki/*.md and pushes
```

Edit the files under `docs/wiki/`, never the GitHub wiki directly: the script
overwrites the wiki on every run. Links use GitHub wiki style: page names with
no `.md` suffix.

## Commit and PR hygiene

```text
feat(area): ...
fix(area): ...
docs(area): ...
```

The pre-commit hook checks identity, staged campaign artifacts, and secret
patterns. The pull request description states the behavior change, the
evidence, and any known boundary.

## Review

- A clean-context reviewer inspects the full diff.
- Fix every CRITICAL/HIGH finding.
- MEDIUM findings need an explicit follow-up or a fix in the same pull request.
- Security-sensitive changes need a second, independent audit.

## Architecture decisions

Write an ADR under `docs/adr/` when a change adds a new crate or transport, or
changes the journal schema, provider routing or allowlist, tool policy
boundary, or swarm protocol. ADRs are short: context, decision, consequences,
alternatives.

## Reporting a vulnerability

Do not open a public issue. See
[`SECURITY.md`](https://github.com/ftooling/fcode/blob/main/SECURITY.md)
and use GitHub Private Vulnerability Reporting.

## License

By contributing, you agree that your contribution is licensed under
AGPL-3.0-or-later.
