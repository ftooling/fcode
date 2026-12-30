---
description: "See how fcode splits larger tasks across a planner, a reviewer and parallel workers; locks cover declared paths and report other conflicts."
tagline: "How /swarm splits larger tasks across parallel workers with a reviewer."
---

# Swarm Orchestration

Status: v1.0.10. A single agent loop handles one thread of work well. Larger tasks
need decomposition, an independent critic, and parallel exploration, and fcode
ships those as the built-in `/swarm`: first-class engine sessions, not prompt
tricks.

Every worker has its own journaled session, every tool call keeps the engine's
write-ahead claim and recovery semantics, and every lifecycle event is durable and
replayable by the TUI and the desktop.

## Lifecycle

<figure class="shot">
  <picture class="dark-only">
    <source media="(max-width: 640px)" srcset="/diagrams/swarm-lifecycle-dark-phone.svg" width="360" height="728" />
    <img src="/diagrams/swarm-lifecycle-dark.svg" width="720" height="446" alt="Swarm run lifecycle diagram: RunStarted, PlanProposed, CriticReviewed, Workers per task and RunCompleted; a veto or invalid JSON fails the run with zero workers, a critic provider failure ends the run without RouteChanged when critic_fallback is unset (the default) and an explicit fallback emits RouteChanged and reruns the critic, and declared paths lock before each worker runs." loading="lazy" decoding="async" />
  </picture>
  <picture class="light-only">
    <source media="(max-width: 640px)" srcset="/diagrams/swarm-lifecycle-light-phone.svg" width="360" height="728" />
    <img src="/diagrams/swarm-lifecycle-light.svg" width="720" height="446" alt="Light-theme swarm run lifecycle diagram: RunStarted, PlanProposed, CriticReviewed, Workers per task and RunCompleted; a veto or invalid JSON fails the run with zero workers, a critic provider failure ends the run without RouteChanged when critic_fallback is unset (the default) and an explicit fallback emits RouteChanged and reruns the critic, and declared paths lock before each worker runs." loading="lazy" decoding="async" />
  </picture>
  <figcaption>Critic approval gates the workers. A critic provider failure ends the run unless an explicit fallback is configured. Each worker gets a journaled session, a worktree when enabled, and path locks.</figcaption>
</figure>

A malformed plan fails with `InvalidPlan`; a critic veto fails with `Rejected`.
Both are terminal and visible, and leave zero workers running.

## Plan contract

The planner must return a JSON array:

```json
[
  {
    "role": "coder",
    "task": "Implement the endpoint",
    "write_paths": ["crates/api/src/health.rs"]
  },
  {
    "role": "tester",
    "task": "Run and report the verification",
    "write_paths": []
  }
]
```

Rules enforced by the orchestrator:

- at most `max_tasks` tasks (default 8);
- a non-empty objective per task;
- the role must parse as `architect`, `coder`, `scout`, `reviewer`, `tester`, or
  `researcher` (`planner`, `critic`, and `orchestrator` are reserved);
- the plan is not accepted without a critic `{"verdict":"approve"`.

The plan prompt asks for disjoint write paths. The file-lock bus is the runtime
enforcement; the critic reviews the static plan.

## Critic contract

The critic must return:

```json
{ "verdict": "approve", "notes": "why the plan is safe and verifiable" }
```

Only the literal `approve` (case-insensitive) passes. Missing or invalid JSON, a
`revise` verdict, or a critic session failure vetoes the run: unless an explicit
fallback is configured.

### Fallback

`SwarmConfig.critic_fallback` names an optional backup critic route (default
`None`). When the primary critic fails and no fallback is configured, the run
ends there with no `RouteChanged` event. With a fallback configured, the
orchestrator:

1. emits `RouteChanged { from, to, reason }`;
2. reruns the critic on the fallback route;
3. continues only if that critic approves.

There is no silent model swap: every fallback is journaled and auditable.
Configure a cross-family critic explicitly, for example
`anthropic/claude-sonnet-4-5` as the primary with `openai/gpt-5.2` as the
fallback.

## Dynamic capability-based auto-routing

The swarm router declares worker capabilities and assigns each task to a
model/worktree combination that can do it:

1. **Capability declaration**: each worker declares its capabilities (read,
   write, edit, shell, image) at spawn time.
2. **Model capability map**: the router maps routes to capability profiles
   (e.g., `openai/gpt-5.2` → `{read, write, tools}`).
3. **Cascading selector**: when a task requires a capability, the router tries
   the primary route first; on rate limit, `ModelNotAllowed`, or timeout it
   walks the configured fallback list, for example `openai/gpt-5.2` →
   `anthropic/claude-sonnet-4-5` → `ollama/qwen2.5-coder:7b`. Every hop emits a
   visible `RouteChanged` event.
4. **Worktree isolation**: each worker gets an isolated git worktree; the
   file-lock bus prevents conflicts on declared paths.
5. **Effort selector**: the planner can request an effort level (low, medium,
   high, max, ultra), which the router maps to a model variant (e.g., `#high`).

## Critic/worktrees/file-lock bus

- **Worktree isolation**: `GitWorktrees` wraps the `WorktreeManager` from `fcode-tools`:
  - discovers the repository with `gix`;
  - creates a `fcode/<run>-<role>-<index>` branch at `HEAD`;
  - gives each worker a canonical worktree path, published in `AgentSpawned`;
  - never auto-merges and never force-removes a worktree.
- Worktrees live under `<repo-parent>/.fcode-worktrees/`. A worker's tools are
  bound to that worktree root by the daemon dispatcher, and results are retained
  for human review: cleanup is an explicit `git worktree remove` decision.
- **File-lock conflict bus**: Locks are keyed by repository-relative logical paths,
  normalized for `/`, `.`, and `..`. Two workers editing `src/lib.rs` in different
  worktrees must still collide.

On conflict:
- `ConflictDetected { path, holder, challenger }` is emitted;
- the challenger worker fails and its output is not accepted into the summary;
- no automatic rollback is attempted.

The guarantee is strongest for **declared write paths** in isolated worktrees:
workers claim declared paths before execution. Paths discovered only after a
worker runs are reported after the fact: they cannot undo a write that already
happened. Shared-workspace runs are therefore forced serial, and independent
concurrent runs do not share one global lock registry. Treat the bus as per-run
prevention plus reporting, not as a distributed transaction.

<figure class="shot">
  <img src="/demo/fcode-desktop-mission-panel-dark.webp" width="454" height="654" alt="fcode desktop Mission Control panel showing agents, running workers, file-lock badges, and the agent message log for a /swarm run." loading="lazy" decoding="async" />
  <figcaption>Mission Control showing a native /swarm run with its agents, file locks, and messages.</figcaption>
</figure>

## Concurrency

- `max_parallel` is clamped to `1..=4` by the HTTP API (default 2).
- Without worktrees the effective worker concurrency is forced to 1.
- A Tokio semaphore gates worker execution; provider governors remain the outer
  rate limit, so swarm concurrency never bypasses them.
- `max_tasks` caps plan size; the agent step budget (default 64, range 4..512)
  caps each worker's internal tool loop.

| Situation | Suggested `max_parallel` |
|---|---|
| Free-tier providers on one machine | 1-2 |
| Independent read-only research | 2 |
| Multiple write workers in one repository | 1-2 (worktrees isolate them) |
| `--no-worktrees` shared workspace | 1 (parallel writes are forced serial) |

## Starting a run

```bash
# CLI
fcode swarm --cwd ~/repo --parallel 2 "Add a health-check endpoint and verify it"

# TUI
/swarm Add a health-check endpoint and verify it

# HTTP API
curl -X POST http://127.0.0.1:8899/api/v1/swarms \
  -H 'content-type: application/json' \
  -d '{"goal":"Add a health-check endpoint","cwd":"/home/user/repo","max_parallel":2}'
```

The desktop's **▲ Swarm** button posts the same request with `max_parallel: 2`
and opens the Mission inspector.

## Watching a run

| Endpoint | Behavior |
|---|---|
| `GET /api/v1/swarms/{id}` | full replay view |
| `GET /api/v1/swarms/{id}/events?after_seq=N` | bounded polling |
| `GET /api/v1/swarms/{id}/stream` | SSE replay + live, deduplicated by `seq` |

The event sink keeps a bounded 2048-event replay history per run. TUI and
desktop reducers rebuild the agent tree, conflicts, plan, and critic state from
those events. `fcode swarm` prints the same events as a human summary, including
conflicts (`!! conflict on <path>`) and per-agent results.

## Known boundaries

- No automatic merge and no PR creation from worker worktrees. fcode keeps
  isolated results for review; it never force-merges or deletes a dirty worktree.
- Planner and critic are read-only sessions. If a model ignores that and calls a
  write tool, the dispatcher denies it with a visible tool error the model can
  see.
- The critic fallback is a different route, not necessarily a different model
  family.
- The conflict bus is in-process and per-run; one daemon per journal.

See [Providers & Models](./providers.md) for the routes involved.
