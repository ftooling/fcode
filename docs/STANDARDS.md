# Open standards

Status: v1.2.0. fcode implements these standards directly. The “Status” column
distinguishes shipped behavior from boundaries that intentionally fail closed.

| Standard | Version / profile | Status | Where |
|---|---|---|---|
| Model Context Protocol | `2026-07-28` | Server over stdio and in-process `DuplexStream`; external client over stdio, Streamable HTTP, and HTTP+SSE with SSRF guard and DNS pinning; SHA-256 schema lock and deferred tool search | `crates/fcode-mcp`, `rmcp 3.14` |
| Agent Client Protocol | ACP v1 and v2 | Shipped over stdio with cancellation and session lifecycle | `crates/fcode-acp` |
| OpenTelemetry GenAI | `gen_ai.*` semantic conventions | Local SQLite `TelemetryStore` with `/usage`; OTLP push is explicit and off by default; only structured counters are stored, with no prompts, completions, or keys | `crates/fcode-memory/src/telemetry_store.rs`, `crates/fcode-daemon/src/telemetry_api.rs`, `crates/fcode-core/src/telemetry.rs` |
| Cordis plugin DI | Capability-manifest plugin container | Shipped; plugins receive only declared, granted capabilities behind the tool/network/path gates | `crates/fcode-plugin` |
| Hermes Harness-Bench | 7-task harness suite | `7/7 (100.0%)` in the v1.0.6 benchmark run | `crates/fcode-bench`, `benchmarks/harness-bench-v1.0.6.json` |
| Date and time | `jiff` 1.x | Shipped for all timestamps; `chrono` is banned by `deny.toml` | workspace `Cargo.lock` |
| Synchronized terminal output | DECSET 2026 | Shipped in every TUI frame, including the exit guard | `crates/fcode-tui` |
| OpenAPI | 3.1 document | Served at `/openapi.json` with `utoipa` | `crates/fcode-daemon/src/http.rs` |
| JSON Schema | 2020-12 | Tool input schemas and protocol payloads | `crates/fcode-protocol`, `schemars` |
| CoALA memory | Working, episodic, semantic, procedural layers | Shipped with an append-only oplog and frozen snapshots | `crates/fcode-memory` |
| XDG Base Directory | `XDG_DATA_HOME` / XDG config defaults | Shipped; one resolver in `fcode-protocol` serves every surface; `FCODE_DATA_DIR` and `FCODE_CONFIG_DIR` override | daemon, CLI, TUI, Desktop, MCP server |
| Windows Known Folders | `%LOCALAPPDATA%`, `%APPDATA%`, `%USERPROFILE%` | Shipped for data, config, and installer paths | installer and scripts |
| Landlock | Linux ABI via the sandbox helper | Shipped when the helper and kernel support it; shell fails closed otherwise | `crates/fcode-tools/src/sandbox.rs` |
| macOS Seatbelt | SBPL profile via `/usr/bin/sandbox-exec` | Shipped for daemon shell commands with workspace write confinement, scoped temp, device allowlists, sensitive-read denies, and optional network denial; real escape test on macOS CI | `crates/fcode-tools/src/sandbox.rs` |
| Windows AppContainer | Per-workspace profile + security capabilities + Job Object | Shipped for daemon shell commands with workspace/temp ACLs, optional internetClient capability, and kill-on-close teardown; relies on default AppContainer restrictions for other locations and has a real escape test on Windows CI | `crates/fcode-winjob/src/appcontainer.rs` |
| JSON-RPC | 2.0 | Shipped for ACP and MCP transports | `fcode-acp`, `rmcp` |
| OAuth metadata guard | Same-origin `resource_metadata` plus SSRF and DNS checks | Guarded and tested for remote MCP metadata; no production OAuth flow is wired yet | `crates/fcode-mcp/src/ssrf.rs` |

## Security posture

- Every mutating tool call passes the workspace path policy and the session
  permission mode.
- `web_fetch` and `docs_lookup` require HTTPS, reject credentials, block
  metadata/private/loopback addresses, validate DNS answers, and pin the
  validated address for the request. Redirects are followed manually for up to
  five hops, and every hop is rechecked for HTTPS, credentials, blocked
  hosts and addresses, DNS pinning, and loops.
- MCP tool schemas are SHA-256 locked; rug-pull changes fail the lock check.
- The built-in provider allowlist is a request gate, not only a UI filter.

## Compatibility notes

- Daemon shell commands are sandboxed with Landlock on Linux, Seatbelt on
  macOS, and AppContainer on Windows; any setup failure exits 126 fail closed.
  The desktop PTY drawer uses `portable-pty` directly on Windows/macOS and the
  Landlock helper on Linux.
- `chrono` is denied by `deny.toml`; all timestamps use `jiff` 1.x.
- Telemetry is stored locally in SQLite (`TelemetryStore`) and exposed through
  `/usage`; OTLP export is opt-in and disabled unless explicitly configured.
- Cordis plugins run with a capability manifest; the NL automation planner
  requires explicit approval and keeps `cwd` inside approved workspace roots.

## Verified v1.0.6 baseline

From `benchmarks/results.json` and `benchmarks/harness-bench-v1.0.6.json` (2026-12-23T17:46:35Z):

| Measurement | Result |
|---|---|
| `fcode --version` (Ubuntu, warm) | `1.27 ms` |
| `fcode --help` (Ubuntu, warm) | `1.26 ms` |
| `opencode --version` (Ubuntu, warm) | `105.09 ms` |
| `fcode --version` (Windows, warm) | `30.92 ms` |
| Edit throughput | `46,269 edits/s` |
| MCP `DuplexStream` | `0.42 ms` |
| Hybrid memory | `2.72 ms` |
| Hermes Harness-Bench | `7/7 (100.0%)` |
