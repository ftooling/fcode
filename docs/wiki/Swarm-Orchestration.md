# Swarm Orchestration

A single agent loop is good at one thread of work. Real tasks need
decomposition, an independent critic, and parallel exploration, so fcode
implements those as first-class engine sessions with their own journals.

Every worker has its own journaled session, every tool call keeps the engine's
write-ahead claim and recovery semantics, and every lifecycle event is durable
and replayable by the TUI and the desktop.

The pipeline ships as a built-in skill: `/swarm <goal>` invokes it directly,
and the agent can route a complex multi-file task to it on its own. The skill
is listed with scope `builtin` in the skills and plugins views and toggles
through `plugins.json` (see [Extensions](Extensions-MCP-Plugins-Skills)).

## Lifecycle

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
- the plan is not accepted without a critic `{"verdict":"approve"}`.

The plan prompt asks for disjoint write paths. The file-lock bus is the runtime
enforcement; the critic reviews the static plan.

## Critic contract

The critic must return:

```json
{ "verdict": "approve", "notes": "why the plan is safe and verifiable" }
```

Only the literal `approve` (case-insensitive) passes. Missing or invalid JSON, a
`revise` verdict, or a critic session failure vetoes the run: unless an
explicit fallback is configured.

### Fallback

`SwarmConfig.critic_fallback` has no default. When you configure one and the
primary critic fails, the orchestrator:

1. emits `RouteChanged { from, to, reason }`;
2. reruns the critic on the fallback route;
3. continues only if that critic approves.

There is no silent model swap: without a configured fallback a critic failure
ends the run, and every fallback transition appears in the journal. Pinning the
critic from a different model family than the workers (`--critic-model`) makes
its independent review more meaningful.

## Worktree isolation

`GitWorktrees` wraps the `WorktreeManager` from `fcode-tools`:

- discovers the repository with `gix`;
- creates a `fcode/<run>-<role>-<index>` branch at `HEAD`;
- gives each worker a canonical worktree path, published in `AgentSpawned`;
- never auto-merges and never force-removes a worktree.

Worktrees live under `<repo-parent>/.fcode-worktrees/`. A worker's tools are
bound to that worktree root by the daemon dispatcher, and results are retained
for human review: cleanup is an explicit `git worktree remove` decision.

List them with:

```bash
fcode tree
```

## File-lock conflict bus

Locks are keyed by **repository-relative logical paths**, normalized for `/`,
`.`, and `..`. Two workers editing `src/lib.rs` in different worktrees must
still collide.

```text
touch(path, agent) -> Acquired | Conflict(holder)
release_agent(agent)
```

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

## Read-only roles

Planner, critic, architect, scout, reviewer, and researcher sessions are marked
read-only through `ReadOnlyRegistry`. The dispatcher allows them exactly four
tools: `read_file`, `search`, `web_fetch`, `docs_lookup`, and denies every
other tool with a visible error the model can see. The role check runs **before**
the session permission mode check.

Coder and tester sessions may write, inside their own worktree.

## Concurrency

- `max_parallel` is clamped to `1..=4` by the HTTP API (default 2).
- Without worktrees the effective worker concurrency is forced to 1.
- A Tokio semaphore gates worker execution; provider governors remain the outer
  rate limit, so swarm concurrency never bypasses them.
- `max_tasks` caps plan size; the agent step budget (default 64, range 4..512)
  caps each worker's internal tool loop.

| Situation | Suggested `max_parallel` |
|---|---|
| Rate-limited providers on one machine | 1-2 |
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

## Dynamic capability router

Unless you pin `--plan-model`, `--critic-model`, or `--worker-model`, the
orchestrator resolves each role's route from the capability registry. Agent
roles map to swarm roles (planner and architect to the orchestrator profile,
critic and reviewer to the strict reviewer, coder to the parallel coder, and so
on), and the selector picks a registered, ready route whose profile recommends
that role, preferring a candidate from a different provider than the workers so
the critic's review stays independent. A routing policy can pin per-role routes
and the critic fallback; unpinned roles fall back to the registry.

Every resolved route lands in the run's events, and any later switch emits
`RouteChanged { from, to, reason }`. Nothing is re-routed quietly.

## Known boundaries

- **No automatic merge and no PR creation** from worker worktrees. fcode keeps
  isolated results for review; it never force-merges or deletes a dirty worktree.
- Planner and critic are read-only sessions. If a model ignores that and calls a
  write tool, the dispatcher denies it with a visible tool error.
- A critic fallback, when configured, is a different route: not necessarily a
  different model family.
- The conflict bus is in-process and per-run; one daemon per journal.
- Durable multi-process swarm locks and swarm synthesis with an approved apply
  flow are not shipped behavior; see the [Roadmap](https://github.com/ftooling/fcode/blob/main/docs/ROADMAP.md).

## See also

- [Providers and Models](Providers-and-Models): the routes a swarm can use.
- [Security Model](https://github.com/ftooling/fcode/blob/main/docs/SECURITY_MODEL.md)
 : isolation rules and the shell policy.
- [Troubleshooting](Troubleshooting): runs that stop early or never start.
