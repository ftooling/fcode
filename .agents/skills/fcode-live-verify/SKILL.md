---
name: fcode-live-verify
description: Run zero-fake-green verification for fcode: full workspace CI, sequential vertical packs, live binary E2E checks, fcode-eval CTRF, and RSS profiling.
---

# fcode Live Verification

Unit tests (`--lib`) and `--version` checks are never sufficient for release sign-off.

## Procedure
1. Run full static, build, and packaging gates: `just ci` (or `just verify-release-candidate`).
2. Run each vertical pack sequentially on low CPU load (never in parallel) via `just verify-verticals`.
3. Build release binaries (`cargo build --release --workspace --bins`) and execute live E2E checks in a disposable `/tmp/fcode-live-e2e/` directory:
   - Live `LINE#HASH` edit and test verification.
   - Web fetch redirect validation, actionable 404 hint, and fail-closed localhost/private-IP SSRF block.
   - Multi-repo nested workspace (neutral count when unpinned, accurate branch only when pinned).
   - MCP lifecycle: one working server plus one unreachable server reporting `status: "error"`.
   - Cancellation with `pgrep`/`ps` verification of zero orphan child processes.
   - Daemon-to-TUI live continuity via `fcode attach <SESSION_ID>`.
4. Run `cargo run --release -p fcode-eval -- --mode stub --json /tmp/fcode-eval-ctrf.json` (plus `--mode live` when a live provider is configured).
5. Record RSS MB, CPU%, and pass/fail deltas in `.antigravity-ops/LIVE_VERIFICATION_LOG.md`, then delete disposable temp directories.
