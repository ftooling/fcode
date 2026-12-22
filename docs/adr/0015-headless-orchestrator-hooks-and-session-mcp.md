# ADR 0015: Headless orchestrator hooks and per-session external MCP client

Status: accepted (v1.0.5)

## Context

Issues #25, #26, and #27 require clean headless integration for hosts such as T3
Code: per-session `max_steps`, model-aware default `max_tokens`, runtime and
approval modes, per-session system prompt append, model and `#variant`
selection, structured tool/usage events, and external MCP tools over stdio and
Streamable HTTP/SSE.

## Decision

1. **Session options.** `SessionEngine` stores per-session runtime options
   (`max_steps`, `max_tokens`, `system_prompt_append`) in memory keyed by
   session id. `PromptOptions` layer per-turn overrides (step limit, token cap,
   model route) on top; a model change is journaled as `ModelChanged`. The
   existing `TurnPaused` step budget, `/continue`, and `FCODE_MAX_AGENT_STEPS`
   knobs remain compatible.
2. **Model-aware max_tokens.** When neither the request nor `FCODE_MAX_TOKENS`
   sets a cap, the provider backend derives it from the catalog model output
   limit and clamps to a safe range (512..=65536).
3. **Journal addition.** `SessionEventKind::StepCompleted` is an additive event
   carrying `turn_id`, one-based `step`, `model`, `TokenUsage`, `tool_calls`,
   and `duration_ms`. Existing event variants keep their schema version and
   optional fields default when absent.
4. **Headless runtime modes.** Daemon session creation accepts `runtime_mode`
   (`approval-required`, `auto-accept-edits`, `auto`, `full-access`), mapping to
   permission modes (`ask`, `auto-edit`, `swarm-auto`). Non-interactive modes
   never wait for TUI or Desktop approval cards. ACP uses a fail-closed headless
   approval gate for `approval-required` so privileged tools are denied
   immediately instead of hanging.
5. **ACP extensions.** `fcode-acp` accepts native `mcpServers` and
   `systemPrompt` (append) plus `_meta` fields (`runtime_mode`,
   `system_prompt_append`, `max_steps`, `max_tokens`, `model` + `variant`,
   `trust_mcp`, `mcp_servers`) on session creation and per-prompt model, step,
   token, and system prompt overrides. It emits ACP `tool_call` /
   `tool_call_update` and `usage_update` notifications with structured `_meta`
   tokens and status.
6. **External MCP client.** `crates/fcode-mcp` implements a pure-Rust client for
   stdio (newline-delimited JSON-RPC), Streamable HTTP, and HTTP+SSE. The daemon
   registry connects static `mcp.json` servers and ephemeral per-session
   `mcp_servers`, namespaces tools as collision-free `mcp__<server>__<tool>`,
   enforces per-server timeouts, reuses SSRF validation (explicit loopback
   servers are allowed; private non-loopback and metadata addresses are
   blocked), exposes tools to the provider schema and dispatcher, and tears
   clients down when sessions end or close.

## Consequences

- CLI, ACP, and daemon HTTP/SSE see the same session semantics and structured
  events.
- External MCP server failures for ephemeral configs fail session creation
  cleanly; static `mcp.json` failures are logged and skipped.
- MCP transport hardening: validated DNS addresses are pinned on HTTP clients
  (provider transport too), legacy SSE endpoints must stay same-origin, pending
  SSE calls fail when the stream closes, frames/bodies/tools are capped, stdio
  children run in their own Unix process group with drop-time teardown, trust
  refreshes per prompt, and `approval-required` rejects untrusted static or
  ephemeral stdio servers before spawn. Provider connect/manage/discover require
  explicit credentials for a `base_url` origin change and drop stored secrets;
  plugin/skill staged installs reject symlinks and plugin commands have a
  bounded timeout and output cap.
