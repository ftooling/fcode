# Use Cases

Workflows the v1.0.6 engine, CLI, TUI, and desktop support.

---

## 1. The verification loop

**Prompt**

```text
Run the workspace tests. Diagnose the first failure, make the smallest correct
change, and run the check again. Report the exact commands and output.
```

**What happens**

1. The model calls `run_command` with `cargo nextest run --workspace`.
2. The output is journaled as a tool completion.
3. The model reads the failing file with `read_file`, receiving `LINE#HASH`
   anchors.
4. It calls `edit_file` with the exact anchors.
5. It reruns the check and reports stdout/stderr.
6. The turn ends only when the model returns a final answer; the engine caps the
   loop at 16 steps.

**Why the result is auditable**

- The tool claim is durable before execution.
- The edit cannot apply against a stale line hash.
- The command is policy-gated and sandboxed on Linux.
- The journal has the full evidence trail.

---

## 2. Repository research with `/research`

```text
/research How does the provider allowlist prevent an unlisted model from
reaching the network? Include file references and failure paths.
```

The prompt is read-only: the worker/agent is instructed not to modify files, and
the TUI/desktop show the search/read tools. The output is a structured report
citing file paths.

Good for:

- onboarding to an unfamiliar crate;
- architecture reviews;
- finding duplicated abstractions;
- preparing an ADR.

---

## 3. Parallel feature exploration with `/swarm`

```text
/swarm Add a /healthz endpoint to the service, add a test, and verify the
workspace still builds.
```

Flow:

1. Planner returns atomic tasks with write paths.
2. Critic approves or vetoes the plan.
3. Workers run in isolated worktrees.
4. The file-lock bus catches overlapping writes.
5. The inspector shows agents, tools, claims, conflicts, and critic notes.
6. Each worker's result stays in its worktree for review.

fcode does **not** auto-merge. Review the worktree diffs, then merge the accepted
change yourself.

---

## 4. Session branching

```text
/branch
/model anthropic/claude-sonnet-4
Try a second implementation; keep the original branch untouched.
```

`/branch` copies the conversation into a child session with a parent link. The
original journal is unchanged. `/tree` lists the parent/child relationship.

Use it for:

- comparing two models on the same context;
- trying a risky refactor without losing the original thread;
- keeping a review branch next to an implementation branch.

---

## 5. Model switching mid-session

```text
/model openai/gpt-5
Continue from the current diff, but focus on the failing test.
```

The engine appends a `ModelChanged` event and keeps the history/tool context. The
next provider step uses the new route. No re-prompt is needed.

---

## 6. Daily automation with schedules

```bash
fcode schedule add "0 9 * * 1-5" \
  "Run the test suite, summarize failures, and write a short report." \
  --cwd ~/work/fcode --model openai/gpt-5
```

The daemon checks every 20 seconds. `last_run` is persisted before the job
starts, so a restart cannot double-fire the same minute. A malformed cron or
corrupt file fails closed.

Good for:

- daily PR/CI checks;
- research briefs;
- repo health summaries;
- reminder-style automation that starts a real session.

---

## 7. Memory-assisted work

```text
/memory remember The desktop webview must never call a non-loopback daemon URL.
/memory remember Release builds use pnpm tauri build --runner cargo-xwin.
/memory search allowlist
```

Semantic/procedural items are stored in SQLite with an oplog. Journal FTS search
finds past prompts, answers, tool output, and errors. `/memory prune` is
destructive and requires `--yes` in the CLI.

---

## 8. Editor integration

```bash
fcode acp --protocol 1
```

The ACP server maps editor sessions to real fcode sessions. The editor gets
streamed agent text and cooperative cancellation; the engine keeps its journal
and tool policy.

```bash
fcode mcp serve
```

The MCP server exposes repository tools with `LINE#HASH` editing and schema
locks. Use it from an MCP-capable editor or agent.

---

## 9. Review and handoff

At the end of a turn, the desktop Snapshot panel shows:

- session summary and event count;
- the full recent event JSON;
- the latest diff;
- tool cards with outputs;
- swarm agent tree and conflicts.

The TUI exposes the same data in the transcript, diff card, and Swarm panel.

---

## 10. Natural-language automation planner

Describe the recurring job instead of hand-writing the schedule:

```text
Every weekday at 09:00, run the test suite in ~/work/fcode and post a short
failure summary.
```

The natural-language automation planner turns the request into an explicit job
and schedule plan. It shows the resolved `cwd` and reports the schedule before
anything is registered. The `cwd` must sit inside an approved workspace root;
traversal and symlink escapes fail closed. Registering, editing, or enabling the
automation requires explicit approval, and each scheduled run still respects the
session permission mode and approval gate.

Good for:

- turning a repeated prompt into a reviewed schedule;
- keeping the job working directory pinned to a canonical workspace;
- avoiding silent or malformed automations.

---

## 11. Cordis plugin workflows

Cordis plugins extend fcode without receiving ambient host access. A plugin
declares its required capabilities in its manifest; review that manifest before
enabling the plugin. The Cordis DI container in `crates/fcode-plugin` injects
only the granted capabilities, and
undeclared capability calls fail closed. Plugin tools still run through the
workspace path policy, shell boundary, SSRF guard, session permission mode, and
approval gate. Plugin configuration and state stay outside `workspace/.fcode/`,
and provider keys are redacted from plugin logs and errors.

Good for:

- adding a focused repository or diagnostics workflow as a capability-scoped
  plugin;
- reviewing what a plugin may touch before enabling it;
- extending the tool surface without widening the daemon trust boundary.

---

## 12. What not to use it for

- Unattended merges to `main`; human review is required.
- Adversarial repositories without a VM/container: allowlisted build tools can
  execute project build scripts.
- Public multi-tenant daemon hosting: the v1.0 HTTP API targets one local user,
  enforces loopback `Host`/`Origin` checks, and offers only a single optional
  bearer token, not multi-tenant isolation or authorization.
