# MCP and ACP

Status: v1.2.0.

---

## 1. MCP server (`fcode mcp serve`)

`crates/fcode-mcp` is a real MCP `2026-07-28` server over stdio, backed by the
same `fcode-tools` policy engine as the daemon.

### Tools

| Tool | Purpose |
|---|---|
| `read` | read a file with `LINE#HASH` anchors |
| `edit` | atomic anchored replace/delete/insert |
| `search` | gitignore-aware path/content search |
| `policy` | report workspace boundaries |
| `tool_search` | session-local deferred tool discovery |
| `worktree_create` / `worktree_list` / `worktree_remove` | managed worktrees |
| `git_status` / `git_diff` | fixed, read-only git commands |
| `memory_put` / `memory_search` | workspace-local CoALA memory |
| `web_fetch` | SSRF-guarded public HTTPS fetch |
| `diagnostics` | workspace and toolchain probes |

### Security

- Tool schemas are SHA-256 locked in `schema-lock.json`; the embedded lock is
  validated at build/test time.
- Deferred tools unlock per MCP session, not globally.
- Every path is canonicalized and confined to the workspace root.
- Reads are policy-gated; writes are disabled in read-only mode.
- OAuth resource metadata is HTTPS, same-origin, and private/IMDS addresses are
  rejected (`ssrf.rs`).
- The stdio server never writes protocol noise to stdout.

### Native presets

Six credential-free, workspace-scoped presets are available over stdio, the
in-process `DuplexStream`, and `fcode mcp --preset <name>`:

| Preset | Tools |
|---|---|
| `fcode-filesystem` | read, edit, search, policy, tool_search |
| `fcode-git` | git status/diff, policy, worktrees |
| `fcode-memory` | memory put/search, policy |
| `fcode-web` | guarded HTTPS fetch, policy |
| `fcode-diagnostics` | diagnostics, policy |
| `fcode-docs` | documentation lookup, policy |

The subset is validated against the full SHA-256 schema lock. `fcode mcp presets`
lists them and `fcode mcp install fcode-git` writes the mcp.json entry.

### Harness bridges

`fcode mcp bridges` lists the planned `agy-bridge`, `codex-bridge`, and
`claude-bridge` companion repositories with status `planned`; they are not
bundled. A reviewed third-party manifest can be installed with
`fcode mcp install --manifest ./bridge.json`. See
[HARNESS_BRIDGES.md](HARNESS_BRIDGES.md) and ADR-0005.

### Manage servers

```bash
fcode mcp list
fcode mcp add local-tools --command /usr/local/bin/my-mcp --scope global
fcode mcp add project-tools --command ./bin/mcp --scope project --project ~/repo
fcode mcp toggle local-tools
fcode mcp inspect local-tools
fcode mcp remove local-tools
```

Configuration: `mcp.json` in the data folder (`$XDG_DATA_HOME/fcode`, else `~/.local/share/fcode`; Windows `%LOCALAPPDATA%\fcode`).

```json
{
  "servers": [
    {
      "name": "project-tools",
      "command": "./bin/mcp",
      "scope": "project",
      "project": "/home/user/repo",
      "enabled": true
    }
  ]
}
```

Global servers are available to every workspace; project-scoped servers are
intended only for the declared project path. The desktop MCP panel edits the same
store through `/api/v1/mcp`.

### External MCP client (per-session tools)

v1.0.5 adds a real external MCP client in `crates/fcode-mcp/src/client.rs` and
the daemon session registry (`crates/fcode-daemon/src/mcp_session.rs`):

- Transports: stdio (newline-delimited JSON-RPC), Streamable HTTP, and HTTP+SSE.
- Config sources: the static `mcp.json` in the data folder (issue #114
  resolver) plus ephemeral
  per-session `mcp_servers` passed to `fcode acp` (`session/new`) or daemon
  `POST /api/v1/sessions`.
- Startup and manifest cache: enabled static `mcp.json` servers are registered
  immediately and connect concurrently in the background (bounded by a
  per-registry connection limit), so an offline or hanging optional server
  never blocks session creation or daemon HTTP replies. The first model step
  of a session waits up to 5 seconds for pending background discovery so a
  healthy uncached server can contribute its tools to the initial provider
  request; a server still offline after that bound does not block later
  steps. Validated tool manifests are cached in `mcp_manifest_cache.json` next
  to `mcp.json` with the full JSON input schema, its SHA-256 digest, and a
  SHA-256 fingerprint of the server's connection settings; secret values
  (env, headers, bearer tokens) are only hashed and never stored in plain
  text.
  Entries older than 30 days, future-dated entries, corrupt entries, schema
  digest mismatches, and fingerprint mismatches are ignored, and live
  discovery replaces the cached list. Toggles (`enabled`, `trusted`,
  `disabled_tools`, timeouts) do not participate in the fingerprint, so the
  full cached manifest still serves a re-enabled tool while its server is
  offline. Cache writes are serialized and use a unique temporary file plus an
  atomic rename.
- Security: explicit loopback HTTP/SSE servers are allowed; remote URLs must be
  HTTPS and pass SSRF validation (`SsrfGuard` + DNS address guard); metadata and
  private non-loopback addresses are blocked.
- Tool surface: discovered tools are namespaced `mcp__<server>__<tool>`
  (sanitized, collision-free, max 64 chars) and advertised alongside native
  `fcode-tools` in the provider schema. Cached tools are advertised
  immediately while a background reconnect is pending, and per-server
  `disabled_tools` filtering applies equally to cached and refreshed
  manifests in definitions, trust checks, calls, session status, and overview.
- Execution: `WorkspaceDispatcher` routes `mcp__*` calls to the session registry
  with per-server timeouts and output bounds; plugin pre/post middleware still
  runs around them. A server without a live client reconnects lazily on the
  first tool invocation under a per-server gate with at most 3 attempts and
  short bounded backoff (100 ms, then 200 ms), reporting the underlying timeout
  or transport error when all attempts fail. If the refreshed manifest no
  longer contains the tool, its input schema changed since the cached
  descriptor, the advertised alias now maps to a different original tool, or
  the refreshed tool is disabled, the call fails before dispatch with a clear
  refresh or disabled-tool message. Advertised aliases are validated against
  the original tool name as well as the server and schema digest.
  A transport drop during a call is never replayed automatically; the stale
  connection is cleared and the next invocation reconnects lazily.
- Toggles: `disabled_tools` accepts original or namespaced tool names. Disabled
  tools are excluded from provider schemas and `tool_definitions`, reported in
  `disabled_count`, and rejected before any lazy reconnect. Re-enabling a tool
  reuses the cached manifest without rediscovering the server.
- Headless trust: host-injected MCP servers are trusted for non-interactive
  `runtime_mode` values (`auto-accept-edits`, `auto`, `full-access`) or when the
  config sets `trusted: true`; ACP `approval-required` fails closed without
  waiting for approval cards; HTTP replies `mcp_trust_required` and ACP fails
  session creation with the same message before spawning untrusted stdio MCP
  servers (static `mcp.json` entries count as untrusted unless `trusted: true`).
  Per-prompt trust changes refresh ephemeral server trust without overriding
  explicit `trusted` flags.
- Transport hardening: validated DNS addresses are pinned on MCP HTTP clients,
  legacy SSE message endpoints must share the original origin, frames/bodies are
  capped at 16 MiB with a 512-tool limit, timeouts are validated in
  250..=120000 ms, pending SSE calls fail when the stream closes, and stdio
  children run in their own Unix process group with drop-time group teardown.
  MCP results pass through the 32 KiB dispatcher output bound.
- Teardown: ending, deleting, or closing a session disconnects all its MCP
  clients, cancels pending background or lazy connection attempts, and clears
  connected tools and cached session state. Static server failures are logged
  and recorded as `status: "error"` while cached tools remain usable; servers
  without a live client and no failure are reported as `status: "connecting"`,
  connected servers as `status: "connected"`. Ephemeral (`fail_fast`) failures
  still roll back newly connected clients and fail session creation cleanly.

---

## 2. ACP server (`fcode acp`)

`crates/fcode-acp` implements ACP v1 and v2 over stdio.

```bash
fcode acp --protocol 1
fcode acp --protocol 2
fcode acp --setup
```

When the client opts into terminal authentication (`clientCapabilities.auth.terminal`
in v1, `capabilities.auth.terminal` in v2), `initialize` advertises a `terminal`
method with `args: ["--setup"]` and `AUTH_REQUIRED` includes the same method;
clients that did not opt in receive no authentication method. `fcode acp --setup`
reuses the interactive provider connect flow (`fcode providers connect`) in a
terminal, exits with an error when the connection test fails, and without a TTY
it exits with `fcode providers connect <id>` (or `--key-env <ENV>`) commands
instead of starting the daemon. ACP v2 also
implements `auth/login` (rejecting the terminal method with `-32602`) and
`auth/logout` (ending the connection's authenticated state without deleting
stored provider configuration).

The server resolves `FCODE_MODEL`, the default model, or the first ready route
from the built-in catalog (including a `vultr` key from the environment) or
custom providers. When no usable model is resolved, the server stays up and
returns `AUTH_REQUIRED` (`-32000`) for prompts, while a detected loopback
provider that needs no API key counts as usable. Setup persists configuration
in a separate process, so the ACP client must restart the server before prompts
use the new model. If `FCODE_MODEL` names a provider without credentials, the
engine executor is still selected and prompt failures are internal errors, not
`AUTH_REQUIRED`.

### Engine executor

`EngineAcpExecutor` maps each ACP session to a real fcode session:

- canonical workspace from `NewSessionRequest`;
- per-session id map and session options;
- one foreground turn at a time;
- cooperative `CancelToken` watcher calls `SessionEngine::cancel_turn`;
- real provider + tool loop, journaled in `fcode-acp.sqlite3`;
- session close disconnects per-session MCP clients and clears permissions.

### Headless orchestrator hooks (v1.0.5)

`NewSessionRequest` accepts native `mcpServers` (stdio, HTTP, SSE) and
`systemPrompt` (`append` mode), plus `_meta` extension fields:

| Field | Meaning |
|---|---|
| `runtime_mode` / `approval_policy` | `approval-required`, `auto-accept-edits`, `auto`, `full-access` |
| `system_prompt_append` | per-session text appended to `AGENT_SYSTEM_PROMPT` |
| `max_steps` | per-session step budget (1..=512 accepted; engine clamps to 4..=512) |
| `max_tokens` | per-session output-token cap |
| `model` + `variant` | route plus optional `#variant` reasoning effort |
| `trust_mcp` | auto-approve host-injected MCP tools |
| `mcp_servers` | custom transport configs (SSE headers, bearer token, timeouts, trusted) |

`PromptRequest` accepts `_meta` overrides for `model` + `variant`, `max_steps`,
`max_tokens`, `runtime_mode`, and `system_prompt_append`.

Structured notifications over ACP:

- `AgentMessageChunk`: incremental assistant text with a per-turn message id as
  provider deltas arrive;
- `ToolCall` / `ToolCallUpdate`: name, raw input, status, `rawOutput`
  (`ok`, `output`, `duration_ms`) and `_meta`;
- `UsageUpdate`: per-step input/output/reasoning/cached token counts in `_meta`
  with step index and model;
- daemon SSE emits the same `tool_call_requested`, `tool_call_completed`, and
  `step_completed` journal events.

Non-streaming fallback: when the provider emits no deltas, the whole journal
answer is delivered as one message at prompt completion: a single complete
`AgentMessageChunk` on v1, an `AgentMessage` on v2.

ACP sessions default to non-interactive `auto`; explicit `approval-required`
uses a fail-closed headless approval gate (deny immediately, never stall).

There is no echo executor on the product path. Test fixtures remain in the
protocol test suite only.

### Protocol behavior

- Version negotiation rejects mismatches explicitly.
- A busy session returns a protocol error, not a queue.
- Cancellation returns the user message id and a cancelled/idle terminal state.
- Close releases the session; a later prompt is rejected.
- Streamed agent text is emitted as chunks; tool execution stays inside the
  engine. Each engine message of a turn gets its own concatenation id: the
  first streamed message uses `fcode-turn-{turn_id}` and every later step
  message rotates to `fcode-turn-{turn_id}-{n}`, so a client merging chunks by
  id never joins two engine messages. The journal reply is authoritative and
  is reconciled against the last streamed message when the turn completes:
  suppression happens only when that message delivered exactly that text; a
  stream cut short receives the missing tail under the same message id; a
  stream that diverged (or never started) receives the whole reply. A client
  is never left with less than the journaled answer. When a turn is cancelled
  or fails, the text that was streamed is journaled as the turn's assistant
  message before the terminal event, as far as the journal's event size budget
  allows (only text beyond that budget is dropped), so every client keeps
  showing what the journal records after a reload.

### Editor configuration

Point the editor's ACP client at:

```text
command: fcode
args: ["acp", "--protocol", "1"]
```

The desktop application does not depend on ACP; it uses HTTP/SSE directly.

---

## 3. Choosing a transport

| Need | Use |
|---|---|
| Editor integration | ACP |
| Repository tools in another agent | MCP stdio |
| fcode TUI/desktop | loopback HTTP + SSE |
| Scripted automation | `fcode run --json` |
| Multi-agent orchestration | `fcode swarm` / `/swarm` |
