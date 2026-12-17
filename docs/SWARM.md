# fcode Swarm

Status: v1.0.0. Implementation: `crates/fcode-swarm`, `crates/fcode-daemon/src/swarm_runtime.rs`, `crates/fcode-daemon/src/api_extra.rs`.

---

## 1. Why a native swarm

A single agent loop is good at one thread of work. Real tasks often need
decomposition, an independent critic, and parallel exploration. fcode implements
these as first-class engine sessions, not as prompt tricks:

- every worker has its own journaled session;
- every tool call keeps the engine's write-ahead claim and recovery semantics;
- workers can run in isolated git worktrees;
- a logical file-lock bus catches cross-worktree write collisions;
- the cross-family critic must explicitly approve the plan;
- every lifecycle event is durable and replayable by TUI/desktop clients.

---

## 2. Lifecycle

```text
RunStarted
  AgentSpawned(orchestrator)
  AgentSpawned(planner)
  PlanProposed { tasks }
  AgentSpawned(critic)
  CriticReviewed { approved, notes }
    approved = false -> RunFailed (zero workers)
    provider failure -> RouteChanged -> critic fallback -> CriticReviewed
  for each task (semaphore-capped):
    AgentSpawned(worker, worktree?)
    FileTouched(declared paths)
    ToolStarted / ToolFinished (relayed from the worker session)
    FileTouched(actual writes)
    ConflictDetected (if another worker owns a path)
    AgentCompleted { ok, summary }
  RunCompleted { ok, summary, workers }
```

A malformed plan fails with `InvalidPlan`; a critic veto fails with `Rejected`.
Both are terminal, visible, and leave zero workers running.

---

## 3. Plan contract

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

- at most `max_tasks` (default 8);
- non-empty objective per task;
- role must parse as one of `architect`, `coder`, `scout`, `reviewer`, `tester`,
  `researcher` (planner/critic/orchestrator are reserved);
- the plan is not accepted without a critic `{"verdict":"approve"}`.

The plan prompt asks for disjoint write paths. The file-lock bus is the runtime
enforcement; the critic reviews the static plan.

---

## 4. Critic contract

The critic must return:

```json
{ "verdict": "approve", "notes": "why the plan is safe and verifiable" }
```

Only the literal `approve` (case-insensitive) passes. A missing/invalid JSON
object, a `revise` verdict, or a critic session failure vetoes the run unless an
explicit fallback is configured.

### Fallback

`SwarmConfig.critic_fallback` has no default; you configure an explicit route,
for example `anthropic/claude-sonnet-4#high` or a local
`ollama/llama3.2:3b#high`. When the primary critic fails and a fallback is
configured, the orchestrator:

1. emits `RouteChanged { from, to, reason }`;
2. reruns the critic with the fallback route;
3. continues only if that critic approves.

Without a configured fallback, a critic failure fails the run. There is no
silent model swap.

## 4.1 Capability routing

`fcode_swarm::router` selects a route per role from the provider capability
registry instead of a fixed model table. A request declares the capabilities it
needs (tools, reasoning, context budget); the router filters to allowlisted
routes that advertise them, then applies availability and key-pool cooldown.

- The router chooses only among built-in/custom allowlisted routes.
- A selection that differs from the configured default is emitted as
  `RouteChanged { from, to, reason }` before the worker or critic runs.
- If no allowlisted route satisfies the declared capability, the run fails closed
  with a visible error instead of downgrading the task.

---

## 5. Worktree isolation

`GitWorktrees` wraps `fcode_tools::WorktreeManager`:

- discovers the repository with `gix`;
- creates a `fcode/<run>-<role>-<index>` branch at `HEAD`;
- gives each worker a canonical worktree path;
- never auto-merges or force-removes the worktree.

The path is included in `AgentSpawned` events and shown by the TUI/desktop.
A worker's tools are bound to that worktree root by the daemon dispatcher.

Worktrees live under `<repo-parent>/.fcode-worktrees/`. In this repository that
path is gitignored, so demo worktrees never enter product history.

---

## 6. File-lock / conflict bus

Locks are keyed by **repository-relative logical paths**, normalized for `/`,
`.`, and `..`. This is intentional: two workers editing `src/lib.rs` in
different worktrees must still collide.

```text
touch(path, agent) -> Acquired | Conflict(holder)
release_agent(agent)
```

On conflict:

- `ConflictDetected { path, holder, challenger }` is emitted;
- the challenger worker fails;
- its output is not accepted into the summary;
- no automatic rollback is attempted.

The guarantee is strongest for **declared write paths** and isolated worktrees.
Workers claim declared paths before execution. Paths discovered only after a
worker runs are reported after the fact, so they cannot undo a write that already
happened. Shared-workspace runs are therefore forced serial, and independent
concurrent runs do not share one global lock registry. Treat the conflict bus as
per-run prevention plus reporting, not as a distributed transaction.

The bus is in-process and shared by the daemon's swarm engine. A future
multi-process daemon would need a durable lock registry; v1.0 runs one daemon per
journal.

---

## 7. Concurrency

- `max_parallel` is clamped to `1..=4` by the HTTP API (default 2).
- Without worktrees, the effective worker concurrency is forced to 1 because a
  post-execution conflict cannot undo a shared-workspace write.
- The orchestrator uses a Tokio semaphore around worker execution.
- Provider governors remain the outer rate limit; swarm concurrency does not
  bypass them.
- `max_tasks` caps total plan size. `MAX_AGENT_STEPS` caps each worker's internal
  tool loop.

Recommended settings:

| Situation | `max_parallel` |
|---|---|
| Free-tier providers / one machine | 1–2 |
| Independent read-only research | 2 |
| Multiple write workers in one repo | 1–2 (worktrees still isolate) |
| `--no-worktrees` shared workspace | 1 (parallel writes are forced serial) |

---

## 8. Events over the wire

`SwarmEvent`:

```json
{
  "seq": 12,
  "run_id": "019b...",
  "at": "2026-12-15T12:34:56Z",
  "kind": { "type": "agent_state_changed", "data": { "...": "..." } }
}
```

Transport:

- `GET /api/v1/swarms/{id}` — full replay view;
- `GET /api/v1/swarms/{id}/events?after_seq=N` — bounded polling;
- `GET /api/v1/swarms/{id}/stream` — SSE replay + live, deduped by `seq`;
- TUI/desktop reducers rebuild the agent tree, conflicts, plan, and critic state.

The event sink keeps a bounded 2048-event replay history per run.

---

## 9. Rust API

```rust
let runner = Arc::new(EngineSwarmRunner::new(engine, read_only));
let swarm = SwarmEngine::new(runner, SwarmConfig::default())
    .with_hub(hub)
    .with_worktrees(Arc::new(GitWorktrees::new(&cwd)));

let report = swarm.run("goal", &cwd).await?;
```

`SwarmSessionRunner` is the boundary to the real engine. Tests inject a
`ScriptedRunner` and assert plan parsing, critic gating, concurrency caps, and
conflicts without network access.

---

## 10. Known boundaries

- No automatic merge or PR creation from worker worktrees.
- Worktrees are retained for human review; cleaning them is an explicit `git
  worktree remove` decision.
- Planner/critic are read-only sessions; if a model ignores that and calls a
  write tool, the dispatcher denies it and the model sees the denial.
- The critic fallback is a different route, not necessarily a different model
  family. Any configured preset or custom route (Anthropic, OpenAI, OpenRouter,
  DeepSeek, or a local server) can serve as the fallback; every switch is
  surfaced for auditability.
