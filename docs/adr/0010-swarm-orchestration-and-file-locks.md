# ADR-0010: Swarm orchestration, file-lock conflict bus, and role routing

- Status: Accepted
- Date: 2026-12-17
- Version: v1.0.0
- License: AGPL-3.0-or-later
- Author: Furkan Köykıran

## Context

Running multiple coding agents concurrently against one repository fails in two predictable ways: silent overwrites when workers edit the same file in parallel, and opaque fallback routes when one role silently degrades to an unrelated model. Parallel execution also should not require bespoke UI chrome when the same behavior belongs as a built-in `/swarm` skill available to both manual invocation and autonomous orchestrator dispatch.

## Decision

Implement transport-agnostic multi-agent coordination in `crates/fcode-swarm`:

- **Engine-backed role pipeline (`SwarmEngine`):** Orchestrator, planner, cross-family critic, and parallel workers execute as real engine sessions (`SwarmSessionRunner`) wired into the daemon's append-only event journal (`SwarmEvent`).
- **Logical file-lock conflict bus (`FileLockBus`):** Workers declare intended write paths before editing. Conflicting overlapping write claims return a `LockOutcome` conflict and fail the conflicting worker rather than mutating silently.
- **Isolated git worktrees (`WorktreeProvider`, `WorktreeLease`):** Parallel workers run inside separate git worktrees managed through the daemon's `gix`/`git` layer. Worktrees are never auto-merged back to `main` and dirty worktrees are never force-deleted.
- **Explicit capability routing (`SwarmRoutingPolicy`, `resolve_role_route`):** Routes are resolved visibly per role (model + effort tier) from the registered provider catalog. No silent fallback occurs.
- **Built-in `/swarm` skill:** Exposed consistently in the TUI, CLI (`fcode swarm`), and Desktop (`/swarm` built-in skill under Plugins & Skills + in-chat subagent timeline cards) rather than a permanent header toggle.

## Consequences

- File conflicts are caught deterministically before overlapping edits reach disk.
- Cross-family critic veto stops downstream workers with auditable evidence in the swarm stream.
- Human reviewers inspect worker diffs in isolated worktrees before integrating changes.
