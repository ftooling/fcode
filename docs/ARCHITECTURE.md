# fcode Architecture

Status: v1.2.0. Covers capability routing, key pools, plugin runtime, automation
routines, telemetry, and full EN/TR i18n.
Scope: the native Rust engine, provider runtime, swarm, clients, and security
boundaries that exist in this repository.

---

## 1. Design

fcode separates four concerns that chat-style agents usually blur:

1. **Intent and control**: user prompts, slash commands, model switches,
   branching, cancellation.
2. **Durable truth**: an append-only session journal and projections.
3. **Capability execution**: provider inference, repository tools, shell,
   worktrees, MCP/ACP boundaries.
4. **Presentation**: TUI and desktop clients that replay the same journal.

The daemon is the only journal writer. Clients never own a second history. A
tool cannot run without a write-ahead claim. A provider cannot bypass the model
allowlist. A swarm worker cannot silently accept a conflicting declared write; worktree workers are isolated, shared-workspace workers are serialized, and post-execution conflicts are reported rather than rolled back.

---

## 2. Workspace map

| Crate | Responsibility |
|---|---|
| `fcode-protocol` | Session/event/IPC schema, IDs, frame limits, JSON schema |
| `fcode-provider` | OpenAI-compatible, Anthropic Messages, Gemini native, and OpenAI Responses adapters, SSE merge, allowlist, governor, `KeyPool`, `config_store`, capability registry |
| `fcode-core` | Event-sourced engine, turn ownership, agent loop, claims, recovery, OTel |
| `fcode-tools` | LINE#HASH edits, nucleo search, gix worktrees, path policy, Landlock |
| `fcode-memory` | SQLite WAL journal, FTS5, sqlite-vec, RRF, CoALA, snapshots, `TelemetryStore` |
| `fcode-swarm` | Swarm events, orchestrator, plan/critic gate, file-lock bus, capability `router` |
| `fcode-mcp` | MCP server and external MCP client (stdio, Streamable HTTP, SSE), schema SHA-256 lock, SSRF guard, policy tools |
| `fcode-acp` | ACP v1/v2 protocol server with headless hooks, session MCP, structured tool/usage notifications |
| `fcode-daemon` | HTTP/IPC daemon, real provider runtime, dispatcher, scheduler, automation routines, CLI |
| `fcode-tui` | Ratatui client, reducers, swarm panel, snapshots |
| `fcode-brand` | Brand tokens, wordmark, mascot assets, installer theme |
| `fcode-plugin` | Cordis-style dependency-injection runtime for extensions |
| `fcode-bench` | Hermes Harness-Bench scenarios and JSON report |
| `apps/desktop` | Tauri v2 bridge and TypeScript multi-panel workspace |

Dependency direction is acyclic:

```text
protocol <- memory <- core <- daemon -> provider
                     ^         ^  ^
                     |         |  +-> swarm
                     |         +----> tools
                     +--------------> mcp / acp
tui -> (HTTP/SSE only, no direct journal access)
desktop -> (HTTP/SSE through Tauri commands only)
```

---

## 3. Event-sourced engine

### Journal

- One SQLite database per daemon (`fcode.sqlite3` by default).
- WAL mode, `synchronous=NORMAL`, foreign keys, exclusive writer lock.
- `sessions` projection plus an append-only `events` table.
- Each session has a strictly increasing `seq`, starting at 1.
- Every transition is appended in one transaction with its projection update.
- Event kinds are additively tagged JSON. v1.0 added `SessionBranched`,
  `ModelChanged`, and `parent_id`; older journals remain readable.
- `SessionEventKind::VerificationCompleted` records each verification attempt
  (`turn_id`, `attempt`, `max_attempts`, `status`, bounded `checks`). Schema v7
  projects `verification_status` (`not_checked` default) and
  `verification_checks_json` onto `sessions`, so a missing check run is
  explicit and never reported as `passed` (ADR 0027).

### Turn ownership

- `begin_prompt` validates prompt size, session status, and duplicate turn ids,
  then reserves the session's foreground slot.
- `run_ticket` spawns an engine-owned task. Dropping the caller's future does not
  abandon the turn; cancellation is explicit.
- A cancellation gate races the provider step. A terminal transition is claimed
  under the same lock as `end_session`, so `SessionEnded` is always last.

### Agent loop

`SessionEngine::run_turn` owns the loop:

```text
user event
  -> provider.step(request)
  -> if final text:
       if no verification checks: VerificationCompleted(not_checked)
       else run bounded checks -> VerificationCompleted(passed|failed)
       if failed and retries remain: append feedback, continue
       if failed after cap: assistant message + TurnStop::Failed
  -> else for each tool call:
       claim ToolCallRequested (provider call id + reasoning preserved)
       dispatch through policy gate
       append ToolCallCompleted (bounded output, duration)
       append assistant/tool turns to the provider context
  -> next step
```

The agent step budget (default 64, range 4..512) is the circuit breaker. Intermediate assistant text and
reasoning are kept in the tool context. A failed tool is fed back to the model
as a correctable result, not silently retried.

### Repository instructions

On each turn the engine discovers repository instruction files from the git
worktree root (or the session workspace root when it is not a repository) down
to the active working directory. Parent files are emitted first and closer files
last so more specific guidance appears later. At each directory level
`AGENTS.md` wins and `CLAUDE.md` is used only when `AGENTS.md` is absent.

Discovery is bounded to 16 KiB per file and 32 KiB combined with UTF-8 safe
truncation. Symlinked files must resolve inside the repository or workspace
root, and a working directory outside an explicit root is rejected. Truncated,
skipped, invalid, and escaping entries produce user-visible warnings journaled
as `Notice` events and rendered by the TUI, Desktop, and CLI clients, plus a
truncation marker in the prompt. Remote sessions never read instruction files
from the daemon host.

Repository instructions are untrusted repository guidance. The provider prompt
places them in an explicit guidance-only fence stating that they can never
change permissions, approval policy, sandbox rules, tool allowlists, or trust
boundaries. `SessionOptions::workspace_instructions` can disable discovery for a
session; the daemon exposes the active files and warnings through session
snapshots, `GET /api/v1/extensions`, and
`GET /api/v1/sessions/{id}/instructions` plus
`POST /api/v1/sessions/{id}/instructions`, and persists the global built-in
toggle as `plugins.workspace_instructions` in `plugins.json`.

### History replay

`load_history` reconstructs user, assistant, tool-request, and tool-result turns
from the journal. Consecutive tool requests are grouped into one assistant turn
so upstream tool-call ids and reasoning survive a daemon restart.

### Recovery

- Startup reopens stale `active`/`awaiting_approval` sessions with
  `SessionResumed`.
- Unmatched tool claims are closed with one `ToolCallCompleted { ok: false }`
  per claim. The engine never re-executes an orphaned side effect.
- A symlinked journal alias cannot bypass the exclusive writer lock.

---

## 3.1 Approval gate

- `fcode-core::ApprovalGate` classifies a claimed mutating tool and supplies a
  prompt; the engine appends `ApprovalRequested { turn_id, approval_id, kind,
  summary, arguments }` and sets `awaiting_approval`.
- The daemon `ApprovalBroker` binds the id to a one-shot decision. HTTP
  `POST /api/v1/sessions/{id}/approvals` and IPC `ResolveApproval` resolve it.
- The engine appends `ApprovalResolved` before dispatch. Deny journals a failed
  `ToolCallCompleted` and never calls the dispatcher. Allow-session marks the
  session so later mutations skip the prompt.
- Recovery appends a durable Deny for every orphaned request. The UI card is
  therefore a projection of the journal, never local authority.

## 3.2 Client module boundaries

- `fcode-tui/src/app` separates `state`, `render`, `overlays`, `commands`,
  `mascot`, `animation`, and `input`. State reducers are tested without a
  terminal; the event loop uses a bounded 64-frame channel. The crate is further
  split into focused modules rather than one monolithic file.
- `fcode-core/src/engine` is modularized into the loop, claims, approvals,
  recovery, and history boundaries behind the same `SessionEngine` surface.
- `apps/desktop/src` separates `state/types`, `lib/format`, `lib/i18n`,
  `components/{brand,working,approval,swarm,diff,settings,project-tree}`, and
  `styles/{tokens,base,layout,components,animations}`. `main.ts` is the event
  orchestrator; the inspector is a closed-by-default drawer.
- UI copy ships EN and TR translation tables with full key parity; primary
  navigation, settings, chat, and error cards are localized. A small number of
  low-level diagnostics and technical details remain English by design.

- The foreground turn loop uses a configurable step budget (default 64, range
  4..512 via settings, `FCODE_MAX_AGENT_STEPS`, daemon/CLI flags) and pauses
  with a tool-less wrap-up summary plus `TurnPaused` instead of failing at the
  limit. `fcode run --output-format stream-json` emits NDJSON events.

## 3.3 Plugin runtime

`fcode-plugin` is a Cordis-style dependency-injection runtime for extensions. A
plugin declares the services it consumes and provides; the container resolves
them at load time and rejects missing or cyclic dependencies before activation.
Plugins run in-process under the same policy boundary as built-in code: they do
not receive a policy bypass, a second journal, or a shell escape. A plugin failure
is isolated to its activation and cannot abort the daemon.

## 4. Provider runtime

### Provider access

Built-in routes are gated by the static allowlist in
`crates/fcode-provider/src/policy.rs` (summary: `docs/PROVIDER_MATRIX.md`); a
built-in request passes `ModelPolicy::authorize` before an HTTP request is
built. Every other provider reaches fcode through the 25 presets, the embedded
models.dev catalog (`fcode providers connect <id>`), or a custom `providers.toml`
entry. All five wire dialects are supported: `openai_chat`, `openai_responses`,
`anthropic_messages`, `gemini_native`, and `vertex`.

### Request path

1. Parse `provider/model` (a `#variant` label is stripped before the wire call).
2. Authorize against the built-in allowlist or the custom provider's explicit
   list. Failure is `ModelNotAllowed` before any HTTP request.
3. Acquire the provider governor/rate limit for the request class.
4. Select a credential from the provider `KeyPool` using the configured strategy
   (`round_robin`, `priority_failover`, or `least_used`) and skip keys in
   cooldown.
5. Build a `ChatRequest` with the agent tools and `stream: true` for
   OpenAI-compatible/Ollama routes; native Responses, Anthropic Messages,
   Gemini native, and Vertex drivers set `stream: false` and return complete
   responses.
6. Send through a rustls `reqwest` transport with redirects disabled.
7. Decode JSON or merge SSE. When the engine supplies a delta sink,
   OpenAI-compatible/Ollama streaming forwards each chunk's text and reasoning
   delta through `HttpTransport::send_streaming` and `SseStreamDecoder` before
   the merged response returns; a plain JSON fallback emits no deltas.
   Preserve `reasoning_content`, including empty-but-present values, and
   assemble fragmented tool calls.
8. Return one `ModelStep` to the engine. No tool executes in the provider
   layer, and the durable `AssistantMessage` is written only after the step
   completes. If a retry follows an already-emitted visible delta, the turn
   fails instead of replaying duplicate text.

The engine exposes `EngineNotification::Delta` during steps and forwards
deltas through daemon SSE (`event: delta`), IPC (`AssistantDelta`), and ACP
(`AgentMessageChunk`). Non-streaming backends inherit the default
`step_streaming`/`complete_streaming` methods, emit zero deltas, and degrade to
a single final message.

The OpenAI-compatible adapter tolerates `tool_calls: null`, usage-only
`choices: []` frames, null `role`, repeated complete argument fragments, JSON
fallback for an SSE request, and named error events or truncated streams
(rejected, not partially committed).

### Custom providers

`providers.toml` defines `base_url`, `api_key_env`, `wire`, `chat_models`, and
`image_models`. The config is validated at load time; built-in providers cannot
be redefined or widened by a custom policy. HTTPS is required except for
loopback HTTP.

### Credentials

Keys are read from the environment (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`,
`GEMINI_API_KEY`, or a custom provider's env name). A missing key fails the
request visibly. `ApiKey` has a redacted `Debug` and no `Serialize`.

### Key pools

`fcode_provider::KeyPool` rotates multiple keys for one provider without changing
the route. Strategies are `round_robin`, `priority_failover` (ordered fallback to
the next key), and `least_used` (fewest in-flight/recent uses first). A key that
fails a retryable request enters a cooldown and is skipped until the cooldown
expires. Rotation is observable; it never hides a provider outage or silently
changes the model.

### Capability registry

Every allowlisted route carries declared capabilities (chat, tools, reasoning,
image, context budget). The registry is the source of truth for `/api/v1/models`,
the desktop selector, and swarm routing. A route that claims a capability without
the matching wire support is rejected at config load, not at request time.

### Config store

`fcode_provider::config_store` owns `~/.config/fcode/{providers,workspaces,settings}.toml`.
Provider, workspace, and settings state lives in the user config directory only;
fcode writes no `workspace/.fcode/` config clutter. `FCODE_PROVIDERS_FILE` can
override the provider file, and the desktop Settings panel writes through a
validated Tauri command.

---

## 5. Tools and policy

The daemon's `WorkspaceDispatcher` implements the engine's `ToolDispatcher`:

| Tool | Contract |
|---|---|
| `read_file` | UTF-8 file + `LINE#HASH` anchors; optional line range |
| `skill` | load an enabled skill's bounded `SKILL.md` by name, fenced as untrusted guidance |
| `search` | nucleo/gitignore-aware path and content search |
| `edit_file` | atomic replace/delete/insert_after anchored by line + 4-char hash |
| `write_file` | create/replace a workspace file |
| `run_command` | policy-gated program + args, workspace cwd, 180 s timeout |

Every invocation carries the canonical session `cwd`. The dispatcher builds a
fresh `Policy` for that root, canonicalizes the target, and rejects escapes.
Writes are atomic and preserve CRLF. Shell output and tool output are bounded.

The system prompt also carries a bounded catalog of enabled skills (name,
scope, sanitized description). `skill` loads `SKILL.md` only through confined,
non-symlink paths, caps the file at 32 KiB, and returns malformed or unreadable
files as normal tool errors. Workspace skill text is fenced as untrusted
guidance and cannot widen policy or approvals.

`ReadOnlyRegistry` marks planner/critic/scout/reviewer/researcher sessions.
Those sessions may read and search but cannot write or shell; the denial is a
normal tool error the model can see.

---

## 6. Swarm

Detailed contract: [`SWARM.md`](SWARM.md).

```text
SwarmEngine
  orchestrator (no model call)
    -> planner session (explicit plan JSON)
    -> critic session (explicit approve/revise JSON)
         approve -> workers
         revise  -> fail closed
    -> parallel workers (semaphore cap)
         each in an isolated worktree when available
         logical file claims through FileLockBus
         conflict -> worker fails, event emitted
    -> RunCompleted / RunFailed
```

Every agent is an ordinary engine session, so its tool calls are journaled with
write-ahead claims. Swarm-level events are separate, replayable, and streamed to
clients over SSE and poll.

A primary critic failure can use an explicit `critic_fallback` route. This is
never silent: `RouteChanged { from, to, reason }` is emitted before the fallback
runs.

`fcode-swarm::router` selects a worker/critic route from the capability registry
(required tools, reasoning, context budget) plus availability and key-pool
health. The router only chooses among allowlisted routes; a route change is
surfaced as `RouteChanged`, and the orchestrator never substitutes a route
silently.

Worktrees are retained after a run. fcode never auto-merges or force-deletes a
dirty worker worktree.

---

## 7. Daemon transports

### HTTP

- `GET /healthz`
- sessions: list, create, snapshot, events, prompt, cancel, end, model switch,
  branch, verification get/set
- `GET /api/v1/sessions/{id}/stream`: SSE replay + live events
- swarms: start, list, view, events, stream
- models, providers
- memory: list, remember, search, oplog, delete
- schedules: list, add, remove, toggle
- MCP: list, add, remove, toggle
- `GET /openapi.json`

SSE streams subscribe before reading replay history, deduplicate by sequence,
emit a `lag` event if the broadcast buffer overflowed, and forward live
assistant token deltas as named `delta` events before the durable
`assistant_message` journal event.

### IPC

UDS (Unix) or Named Pipe (Windows), newline-delimited JSON, a mandatory versioned
hello, bounded frames, and the same engine notifications as HTTP, including
`AssistantDelta` notifications for live token streaming.

### Desktop bridge

Tauri commands allowlist loopback `/api/v1` paths only. The webview never chooses
a host or scheme. Live daemon SSE streams are bridged through the typed Tauri
channel commands `daemon_stream`/`daemon_stream_stop` instead of direct webview
HTTP, keeping the CSP IPC-only. The PTY is a fixed shell (`powershell.exe` on
Windows, `bash` elsewhere) launched in the selected workspace.

---

## 7.1 Provider, headless, and MCP flow

- Provider wire drivers: `openai_chat`, `openai_responses`,
  `anthropic_messages`, `gemini_native`, and native `vertex`. Vertex uses ADC
  OAuth2 tokens cached in memory; Gemini body/response share native
  `functionResponse`, `thoughtSignature`, and cached token usage handling.
- Provider setup across CLI, TUI, and Desktop routes through shared daemon APIs:
  `/api/v1/providers/local/probe`, `/api/v1/providers/catalog`, and
  `POST /api/v1/providers/connect` plus the existing advanced manage/key/test/
  delete endpoints.
- `SessionEngine` stores per-session options (`max_steps`, `max_tokens`,
  `system_prompt_append`, `verification_checks`, `verification_max_retries`)
  keyed by session id; `PromptOptions` layer per-turn overrides and model
  switches. Provider default `max_tokens` derives from the model catalog
  output limit unless overridden per request or by `FCODE_MAX_TOKENS`.
- Verification checks are configured at session creation or through
  `GET`/`POST /api/v1/sessions/{id}/verification`. The engine runs at most 8
  checks with clamped timeout/output bounds when the model finishes tool
  calling, journals `VerificationCompleted`, feeds failures back to the model
  up to the retry cap, and reports `verificationStatus`/`verificationChecks` in
  turn outcomes plus `verification_status`/`verification_checks` in session
  summaries. CLI (`fcode run`, `fcode sessions show <id>`), TUI, and Desktop
  surface the status and bounded results.
- Each model step journals `StepCompleted` (`turn_id`, step, model, token usage,
  tool calls, duration, and `attempts`), in addition to `ToolCallRequested` and
  `ToolCallCompleted`. Retried provider attempts emit `ProviderRetry`
  (`turn_id`, `attempt`, `max_attempts`, `delay_ms`, and a safe category
  `reason`) before the wait. Both `attempts` and `ProviderRetry` fields are
  additive with `#[serde(default)]` so older journals stay readable. ACP emits
  structured tool/usage notifications and daemon SSE replays the same journal
  events.
- External MCP sessions connect per-session servers (static `mcp.json` plus
  ephemeral host-injected configs), expose `mcp__<server>__<tool>` tools in the
  provider schema, dispatch through `WorkspaceDispatcher`, and tear down on
  session end/delete/close.
- Plugin middleware evaluates both `pre_tool` and `post_tool` hooks; plugin
  commands are exposed through `/api/v1/commands` and `/api/v1/commands/run` to
  CLI, TUI, and Desktop.

---

## 8. Memory

- SQLite WAL is the same database as the journal.
- FTS5 indexes user/assistant/tool/error text.
- `sqlite-vec` stores 384-dimensional embeddings; RRF fuses FTS and vector ranks.
- CoALA layers: working, episodic, semantic, procedural.
- Memory items have an append-only oplog and frozen snapshots.
- `/memory` exposes remember/search/list/prune; the desktop shows items and
  search results.

Embedding generation is a separate concern; the store accepts vectors and
performs hybrid retrieval without a Python dependency.

---

## 9. Scheduling

Five-field UTC cron with `*`, lists, ranges, and steps. `last_run` is persisted
before a job starts, so a restart or slow turn cannot double-fire the same
minute. Malformed jobs are skipped, never guessed. The daemon owns the loop; the
CLI and desktop edit the same durable file through the API.

`fcode_daemon::schedule::AutomationRoutine` adds durable automation routines on
top of cron: a routine stores its objective, workspace, route, and cadence. A
natural-language planner converts a requested cadence and objective into the
routine fields and shows the resolved schedule before it is saved. The planner
does not invent permissions or widen the workspace; an unparseable cadence fails
closed instead of guessing.

---

## 10. Observability

- `gen_ai.chat` spans carry provider, model, conversation, turn, usage, and
  opt-in prompt/output capture (`FCODE_OTEL_PROMPT_CAPTURE`).
- The engine emits one span per turn; tool events are journaled.
- `fcode_memory::TelemetryStore` persists turn, provider, tool, and latency
  telemetry for the TUI/desktop and benchmark reports, with a bounded retention
  window.
- OTLP export is opt-in and disabled by default. When enabled it uses the same
  sanitized span fields; credentials and prompt/output captures are only sent
  when the operator opted in.
- Daemon errors are sanitized and never echo credentials.
- Swarm and session events are the primary client-visible observability surface.

---

## 11. Failure domains

| Failure | Behavior |
|---|---|
| Provider 429/502/503 | bounded retry/governor; visible error; no silent model swap |
| Malformed SSE | `InvalidResponse`; no partial answer committed |
| Backend panic | caught; turn ends with journaled `Error`; session returns idle |
| Tool panic | caught; failed `ToolCallCompleted`; model can correct |
| Tool timeout | engine limit (default 300 s, dispatcher may override per tool); failed `ToolCallCompleted` with reason and `timeout_ms`; model can correct |
| Verification check fails | bounded output recorded; feedback to model up to retry cap; turn ends `Failed` with `VerificationStatus::Failed` after cap |
| No verification checks | explicit `not_checked` status, never `passed` |
| Client disconnect | turn continues; journal is authoritative |
| Daemon restart | stale turns healed; orphan claims closed exactly once |
| Worker conflict | worker fails; conflict event; declared writes are protected, post-execution paths are reported |
| Critic unavailable | explicit fallback event, or run fails |
| Workspace escape | policy error; no write |
| Corrupt schedule | scheduler fails closed for that job |

---

## 12. Non-goals

- Auto-merging swarm worktrees.
- Multi-writer journals or distributed consensus.
- A hosted control plane.
- Python/LiteLLM runtime paths.
- Silent fallback between providers.

The next milestones are in [`ROADMAP.md`](ROADMAP.md).

## 7.2 v1.0.6 vertical packs, notes, detached turns, and workspace locks

- `crates/fcode-plugin` manifest v2 declares optional `[vertical]`, `[[modes]]`,
  and `[[ui_panels]]`. The host owns rendering for all four declarative slots
  and validates bounded schema_version=1 JSON before escaped rendering.
- `crates/fcode-daemon/src/verticals.rs` exposes vertical discovery, bounded
  panel data, and per-session vertical activation (prompt append, MCP bridges,
  permission profile).
- `crates/fcode-memory` schema v5 adds `session_notes`; the daemon exposes
  `/api/v1/notes` and `/api/v1/sessions/{id}/notes` with Markdown export, and
  CLI/TUI/Desktop provide parity.
- `crates/fcode-daemon/src/turns.rs` runs turns in daemon-owned Tokio tasks so
  HTTP disconnects only drop waiters; clients can use `async: true`, the turn
  status endpoint, or journal/SSE replay. Desktop launches the daemon detached.
- `crates/fcode-daemon/src/workspace_lock.rs` serializes mutating tool calls per
  canonical git worktree root with an in-process async mutex plus OS advisory
  file lock, bounded wait, and `workspace_lock_busy` errors.
- `crates/fcode-winjob` wraps Windows Job Objects for MCP and plugin children.
