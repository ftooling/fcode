# Agent & Contributor Instructions

These rules apply to every human or AI contributor in this repository.

---

## 1. Repository rules

1. The repository is **public**. Everything you commit is published. Never change its visibility.
2. Never push directly to `main`. Work on a branch and land through a PR.
3. Never rewrite published history or force-push unless the maintainer explicitly
   instructs it.
4. Never commit secrets, tokens, private keys, or absolute user paths.
5. Every source and script file carries:

   ```
   SPDX-License-Identifier: AGPL-3.0-or-later
   Copyright (C) 2026 Furkan Köykıran
   ```

6. Author and committer match the verified maintainer identity. No bot or
   `Co-Authored-By` trailers.
7. Internal scratch files, raw logs, and campaign ledgers stay out of Git.

---

## 2. Native Rust invariants

- `jiff` for all date/time work; `chrono` is banned by `deny.toml`.
- `rmcp >= 3.5.1` with schema locks and same-origin/private-IP validation.
- `gix >= 0.89` for repository reads and worktree discovery; complex writes stay
  on the system `git` CLI.
- `ratatui 0.30` with DECSET 2026 synchronized output.
- `winresource` only under `[target.'cfg(windows)'.build-dependencies]`.
- Windows paths use canonicalization; do not fall back to unnormalized lexical
  paths when canonicalization is denied.
- No Python or LiteLLM runtime dependency.
- No hidden provider fallback. A route change must be visible.

---

## 3. Change discipline

1. One atomic change per branch.
2. Explore before editing; preserve unrelated code and formatting.
3. Make the smallest correct change.
4. Root-cause fixes only. Never change a test assertion to hide a failure.
5. No `#[ignore]`, `assert!(true)`, or warning suppression to fake a pass.
6. New behavior needs a test and runnable evidence.
7. Update documentation to match shipped behavior; never advertise unbuilt
   features.
8. Source comments, identifiers, logs, error messages, workflow comments, and
   commit messages MUST be written in English. Only localization tables
   (`apps/desktop/src/i18n/`, `crates/fcode-tui/src/i18n/`) and explicit
   localized docs (`locales/`, `docs/localized/`) may contain non-Latin
   scripts. Unicode box-drawing characters, symbols, and UI icons are allowed.
   Run `scripts/check-source-language.sh` (and `scripts/test-source-language.sh`
   when changing the guard).

---

## 4. Verification

Before a commit:

```bash
just ci
```

For UI changes also run the visual verification described in
`CONTRIBUTING.md`.

Security-sensitive changes need an independent review of the full diff.

---

## 5. Architecture decisions

Add an ADR under `docs/adr/` when changing:

- the journal schema or protocol;
- provider routing or the allowlist;
- the tool/shell policy boundary;
- the swarm protocol;
- a new transport or crate.

---

## 6. Security

Read `docs/SECURITY_MODEL.md`. Do not widen the shell allowlist, path policy,
read-only roles, or model allowlist without a review and regression tests.

### 6.1 Multimodal gateway binary-image ban

The upstream multimodal gateway returns `HTTP 403 (image_url)` whenever a binary
image is loaded into LLM context, which permanently poisons the conversation
history.

- NEVER call `read` on binary image files (`.png`, `.jpg`, `.jpeg`, `.gif`,
  `.webp`, `.bmp`, `.ico`) in the main session OR any sub-agent.
- Inspect `.svg` files directly as plain text/XML.
- Verify generated screenshots and UI surfaces deterministically via Playwright
  DOM/bounding-box geometry & contrast checks, ImageMagick (`identify` /
  histogram / non-blank / corner-alpha checks), and Ratatui
  `TestBackend`/`termlens` cell assertions.
