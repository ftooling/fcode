---
name: fcode-ecosystem-sync
description: Audit and synchronize sibling vertical packs (vertical-template, fsecurity, freverse, fmath) and ftooling.github.io against the latest fcode contract.
---

# fcode Ecosystem Sync

Keep all companion `ftooling/*` repositories aligned with the current `fcode` Vertical Pack v2 manifest and release hygiene contracts.

## Procedure
1. Check `git status -sb`, open issues, and open PRs on `vertical-template`, `fsecurity`, `freverse`, `fmath`, and `ftooling.github.io`.
2. Confirm every vertical pack follows:
   - `schema_version = 2`, valid `[[mcp_bridges]]`, `[[modes]]`, and `[[ui_panels]]` fields.
   - SQLite `WAL` mode, `synchronous = NORMAL`, and `busy_timeout` for any local ledger database.
   - `[profile.release]` stripping, `--locked` release builds, and cross-platform CI/release gates.
3. Run each vertical pack's `fmt`, `clippy`, `test`, and hygiene checks sequentially.
4. Confirm `ftooling.github.io` release metadata, sitemap, blog references, and `llms*.txt` match the latest published `fcode` stable release.
5. Apply fixes strictly through clean branches and pull requests (never push directly to `main`).
