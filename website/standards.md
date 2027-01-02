---
description: "Check which open protocols and formats fcode uses, how each version is pinned in the code, and what the project does not claim to support."
tagline: "Protocols and formats fcode follows, with pinned versions you can check."
---

# Open Standards

Status: v1.2.0. fcode speaks protocols it does not own. This page records what
is actually pinned in the tree: crate versions come from `Cargo.lock`, protocol
versions from the negotiation code: so you can check the claim against the
source.

## Standards conformance

| Standard | Status | Where |
|---|---|---|
| Cordis plugin DI | Capability-manifest plugin container; only declared, granted capabilities are injected and undeclared access fails closed | `crates/fcode-plugin` |
| Hermes Harness-Bench | `7/7 (100.0%)` in the verified v1.0.6 run | `crates/fcode-bench`, `benchmarks/harness-bench-v1.0.6.json` |
| OpenTelemetry GenAI | Local SQLite `TelemetryStore` with `/usage`; OTLP export opt-in and off by default; secrets redacted | `crates/fcode-core/src/telemetry.rs` |
| `jiff` | 1.x for all date/time work; `chrono` banned by `deny.toml` | `Cargo.lock`, `deny.toml` |

The v1.0.6 run is recorded in `benchmarks/results.json` and
`benchmarks/harness-bench-v1.0.6.json`; numbers and methodology live on the
[Benchmarks](./benchmarks.md) page.

## Protocol surfaces

| Protocol | Version in v1.2.0 | Entry point |
|---|---|---|
| **MCP** (Model Context Protocol) | negotiated by `rmcp` 3.17.0; supports `2025-03-26`, `2025-06-18`, `2025-11-25`, `2026-07-28` | `fcode mcp serve`, `fcode mcp <COMMAND>` |
| **ACP** (Agent Client Protocol) | `agent-client-protocol` 5.10.0; `--protocol 1` and `--protocol 2` | `fcode acp --protocol 1\|2` |
| **HTTP + SSE** | JSON over loopback HTTP, `text/event-stream` for replay and live deltas | `http://127.0.0.1:8899` |

Assistant replies stream token by token when an OpenAI-compatible or Ollama
provider returns SSE. Deltas reach clients as daemon SSE `event: delta` frames,
IPC `AssistantDelta` notifications, ACP `AgentMessageChunk` updates, TUI live
bubbles, and batched Desktop rendering. A JSON response to a streaming request
returns the final reply with no deltas, other providers without streaming send
one final message, and every client reconciles the streamed text against the
journal reply.

### MCP

`crates/fcode-mcp` is a real MCP server over stdio built on `rmcp` 3.17.0. The
protocol version is negotiated during `initialize`: rmcp accepts any client
preference it knows, up to and including `2026-07-28`. The server reports
`serverInfo.name = fcode-mcp` and `serverInfo.version` equal to the crate
version.

What the server exposes:

| Tool | Purpose |
|---|---|
| `read` | read a file with `LINE#HASH` anchors |
| `edit` | atomic anchored replace / delete / insert |
| `search` | gitignore-aware path and content search |
| `policy` | report workspace boundaries |
| `tool_search` | session-local deferred tool discovery |
| `worktree_create` / `worktree_list` / `worktree_remove` | managed git worktrees |

- Tool schemas are SHA-256 locked in `schema-lock.json`, validated at build and
  test time. Deferred tools unlock per MCP session, not globally.
- Every path is canonicalized against the session workspace root.
- OAuth resource metadata must be HTTPS and same-origin; private and IMDS
  addresses are rejected.
- The stdio transport writes protocol frames only: no log noise on stdout.

::: warning Server and validated client
fcode ships the MCP **server** over stdio and a real external MCP **client**
with stdio, Streamable HTTP, and SSE transports. Sessions connect static
`mcp.json` servers plus host-injected per-session `mcp_servers`; tools are
namespaced `mcp__<server>__<tool>`. Stdio servers require `trust_mcp=true` or
`trusted=true` in `approval-required` runtime mode. Remote endpoints must use
HTTPS (explicit loopback HTTP/HTTPS servers are allowed) with same-origin
validation, DNS pinning, and rejection of private and IMDS addresses. Static
`mcp.json` connection failures are logged and skipped; host-injected ephemeral
connect failures fail session creation cleanly, and sessions tear down all
clients on end or delete. The crate also keeps the schema lock, the SSRF guard,
and the management commands (`mcp add`, `toggle`, `inspect`, `remove`,
`add-connector`).
:::

### ACP

```bash
fcode acp --protocol 1
fcode acp --protocol 2
```

`--protocol` parses only `1` or `2` and otherwise errors with
`--protocol requires 1 or 2`. There is no echo executor on the product path:
each ACP session maps to a real fcode session with its own journal
(`fcode-acp.sqlite3`), one foreground turn at a time, with cooperative
cancellation. ACP initialize responses advertise a `terminal` authentication
method whose `args` are `["--setup"]` only when the client opts into terminal
authentication; `AUTH_REQUIRED` carries the method under the same condition.
Running `fcode acp --setup` starts the interactive provider connect flow
(`fcode providers connect`) in a terminal outside the ACP connection, and
without a TTY it prints the non-interactive `fcode providers connect <id>` or
`--key-env <ENV>` commands instead of starting the daemon. ACP v2 rejects
`auth/login` requests with an invalid-params error because terminal setup runs
outside the connection, while `auth/logout` ends the connection's authenticated
state without deleting stored provider configuration. When no usable model is
resolved, sessions stay up and return `AUTH_REQUIRED` (`-32000`) until setup
completes and the ACP client restarts the server, while a reachable local
provider that needs no API key counts as usable. A non-empty `FCODE_MODEL`
without provider credentials selects the engine executor and surfaces internal
errors rather than `AUTH_REQUIRED`.

## Provider wire formats

Custom providers declare one of five wire kinds in `providers.toml`, and each
kind maps to a real upstream specification:

| `wire` value | Specification | Notes |
|---|---|---|
| `openai_chat` | OpenAI Chat Completions | default; also used by most presets |
| `openai_responses` | OpenAI Responses API | used by the `openai` preset |
| `anthropic_messages` | Anthropic Messages API | |
| `gemini_native` | Google Gemini `generateContent` | |
| `vertex` | Google Vertex AI `generateContent` | pure-Rust Google Cloud ADC/OAuth2 |
| `ollama` | loopback alias for `openai_chat` | used by local loopback servers |

The adapters preserve `reasoning_content` across turns (including
empty-but-present), keep tool ids and arguments so the engine can replay tool
messages, stream text and reasoning deltas where the wire format supports
them, and reject named error events rather than committing a partial result.

## Observability

The engine opens a `tracing` span named `gen_ai.chat` carrying the OpenTelemetry
GenAI semantic-convention fields:

```text
gen_ai.operation.name        = "chat"
gen_ai.provider.name         = <provider>
gen_ai.request.model         = <route>
gen_ai.response.model        = <echoed or requested id>
gen_ai.conversation.id       = <session id>
gen_ai.usage.input_tokens    = ...
gen_ai.usage.output_tokens   = ...
```

Prompt and output text are privacy-sensitive and opt-in through
`FCODE_OTEL_PROMPT_CAPTURE`: never enabled by default.

A local SQLite `TelemetryStore` tracks token usage and provider/model counters,
surfaced through `/usage`. OTLP export is opt-in and disabled by
default; it runs only when explicitly configured. All configured provider keys
are redacted from stored telemetry, spans, and logs.

::: note Local first
Telemetry stays in the local `TelemetryStore` unless opt-in OTLP export is
configured. There is no default network exporter and no silent collection.
:::

## Storage

| Component | Version | Notes |
|---|---|---|
| SQLite | `rusqlite` 0.44.0, bundled | WAL mode; no system SQLite required |
| FTS5 | bundled | full-text index over journal events |
| sqlite-vec | 0.1.9 | 384-dimensional vectors, single audited FFI registration |
| Retrieval | RRF (`k = 60`) | merges FTS and vector ranks |

The journal is append-only with frozen memory snapshots, one writer lock per
journal (symlink aliases included), and IPC frames capped at 4 MiB.

## Language and runtime crates

| Crate | Version | Why it is here |
|---|---|---|
| `jiff` | 1.x (`1.1.1` in `Cargo.lock`) | all date/time work; `chrono` is banned by `deny.toml` |
| `rmcp` | 3.17.0 | MCP server, schema locks, same-origin validation |
| `gix` | 0.90.0 | repository reads and worktree discovery |
| `ratatui` | 0.30.2 (`crossterm` 0.29) | TUI; DECSET 2026 synchronized output |
| `axum` | 0.8.9 | daemon HTTP (no default features beyond `http1`, `json`, `query`, `tokio`) |
| `reqwest` | 0.12.28 | provider HTTP over rustls |
| `tokio` | 1.55.0 | async runtime |
| `utoipa` | 6.0.0 | OpenAPI description of the daemon API |
| Tauri | 2.13.1 | desktop shell |

Toolchain floor: **Rust 1.90** (`rust-version` in the workspace `Cargo.toml`,
edition 2024).

## Explicitly not claimed

- **No Python and no LiteLLM** anywhere in the runtime dependency tree.
- **No Electron**; the desktop is Tauri v2 with the system webview.
- **No default OTLP export**: telemetry is local SQLite unless opt-in OTLP
  export is explicitly configured (see above).
- **No cross-machine sync** of the journal.

## Checking a claim

```bash
# exact versions from the lockfile
grep -A1 '^name = "rmcp"' Cargo.lock
grep -A1 '^name = "gix"' Cargo.lock
grep -A1 '^name = "ratatui"' Cargo.lock

# the banned date/time crate
grep -n chrono deny.toml

# MCP protocol constants as compiled
grep -rn 'V_2026_07_28' ~/.cargo/registry/src/*/rmcp-3.17.0/src/model.rs
```
