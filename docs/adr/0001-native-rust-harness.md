# ADR 0001 — Native Rust Harness

- Status: accepted
- Date: 2026-12-14
- Deciders: Furkan Köykıran + setup agent
- Supersedes: the Phase 0 Python implementation path

## Context

The repository already has Phase 0 identity, governance, and brand assets, but no
native harness. The external master plan requires a production-grade Rust core,
an event-sourced daemon, a Ratatui TUI, a Tauri v2 desktop shell, MCP/ACP, and
multi-provider routing.

## Decision

Build the product as a Rust workspace with these crate boundaries:

- `fcode-protocol`: shared IPC/event/session types (`serde`, `schemars`, `jiff`).
- `fcode-provider`: four wire drivers, health probes, `governor`, circuit breaker.
- `fcode-memory`: SQLite WAL + FTS5 + sqlite-vec + RRF + CoALA layers.
- `fcode-tools`: hash-anchored edit, search, gix worktrees, policy gate.
- `fcode-mcp`: `rmcp` 3.x server/client, DuplexStream, deferred tool search.
- `fcode-acp`: ACP v1/v2 server behind `fcode acp`.
- `fcode-core`: event-sourced session loop, claims, recovery, OTel.
- `fcode-daemon`: UDS/Named Pipe + Axum/utoipa API.
- `fcode-tui`: Ratatui inline viewport + DECSET 2026.
- `fcode-swarm`: swarm events, planner/critic/worker orchestration, file locks.
- `apps/desktop`: Tauri v2 three-column desktop workspace.

## Consequences

- The local gate is `just ci`; cloud CI is release/manual only while private.
- There is no Python or LiteLLM runtime/build dependency; brand assets are
  canonical checked-in vectors.
- Every crate is real and testable; the v1.0 engine, swarm, TUI, and desktop are
  shipped rather than skeletons.
