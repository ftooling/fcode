---
name: fcode-truth-audit
description: Reconcile docs, prior research notes, open GitHub issues, and live Rust/TypeScript code into TRUTH_AUDIT_AND_ROADMAP.md.
---

# fcode Truth Audit

Audit claims against Tier 1 (live runtime) and Tier 2 (source code and git history) before accepting docs, roadmaps, or old operational summaries.

## Procedure
1. Check `git status -sb` and `git log -n 5 --oneline` across `fcode` and sibling vertical repositories (`vertical-template`, `fsecurity`, `freverse`, `fmath`).
2. List open issues and PRs via `gh issue list --state open` and `gh pr list --state open`.
3. Inspect the actual source modules referenced by each claim:
   - Streaming: `crates/fcode-core/src/engine/mod.rs` (`EngineNotification`)
   - Detached turns and locks: `crates/fcode-daemon/src/turns.rs`, `workspace_lock.rs`
   - OS sandboxes: `crates/fcode-tools/src/sandbox.rs`, `crates/fcode-winjob/`
   - MCP lifecycle: `crates/fcode-daemon/src/mcp_session.rs`, `crates/fcode-mcp/`
   - Desktop tray and visibility: `apps/desktop/src-tauri/src/tray.rs`, `apps/desktop/src/main.ts`
4. Classify every item strictly as `IMPLEMENTED & VERIFIED`, `PARTIALLY IMPLEMENTED`, `NOT IMPLEMENTED`, or `OBSOLETE / SUPERSEDED`, citing exact file paths and line numbers.
5. Persist results to `.antigravity-ops/TRUTH_AUDIT_AND_ROADMAP.md` (never commit `.antigravity-ops/`).

## Rules
- Never call `read_file` on binary images (`.png`, `.jpg`, `.jpeg`, `.webp`, `.ico`, `.gif`).
- Keep English-only prose and avoid em-dashes in tracked files.
