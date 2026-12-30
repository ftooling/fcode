# FAQ

Short answers. Longer ones live on the linked page.

## What is fcode?

A native Rust coding-agent harness. One event-sourced daemon owns the journal
and the agent loop; a Ratatui terminal, a Tauri v2 desktop app, a headless CLI,
and ACP/MCP editor clients are all front ends on top of it. There is no second
client-side history to reconcile.

See [Home](Home) for the architecture sketch.

## What is with the name?

`fcode` is the formal name used by binaries, packages, URLs, and search. It also
answers to `f*ckcode` when a release build breaks at 2 AM; the wordmark reveals
that spelling on hover or click. The playful version is optional and never
appears in commands, package IDs, or install steps.

## Is it free? What does it cost?

The code is AGPL-3.0-or-later. fcode itself charges nothing; model usage is
billed by whatever provider you connect. The `/connect` catalog covers 330
providers, and every one of them uses a key you supply. The local presets
(Ollama, LM Studio, llama.cpp, vLLM) need no key at all and cost only your own
hardware.

## Can I install it today?

Yes. Install with the command for your system:

| System | Command |
|---|---|
| Linux, macOS | `curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh \| bash` |
| Windows | `irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 \| iex` |
| macOS, Linux (Homebrew) | `brew install ftooling/tap/fcode` |
| Windows (Scoop) | `scoop bucket add fcode https://github.com/ftooling/scoop-bucket` then `scoop install fcode` |
| Linux x64/arm64, macOS x64/arm64, Windows x64 (npm) | `npm install -g @ftooling/fcode` or `npx @ftooling/fcode` |

Prebuilt binaries, `SHA256SUMS.txt`, and the Windows NSIS installer ship on the
[latest release](https://github.com/ftooling/fcode/releases). For a source build,
see [Getting Started](Getting-Started).

## Which models can it reach?

Two boundaries:

1. A strict built-in allowlist, checked at config load and again before every
   HTTP request, with no network activity on a miss.
2. Your own presets, catalog connections, and `providers.toml` entries, each
   carrying an explicit model list.

Nothing routes unless you registered it, and there is no hidden fallback. Full
tables in [Providers and Models](Providers-and-Models).

## Do I need an API key?

Not for verified local servers: `ollama`, `lmstudio`, `llamacpp`, and `vllm`
register with no credential only after their OpenAI `/v1/models` endpoint
returns a valid HTTP 200 JSON model list, and the real served model id is
selected automatically. Unrelated services on the same loopback port are
ignored. If no provider is verified, run `/connect` in the TUI or check
`fcode doctor`. For everything else, yes: the daemon starts without a key, but
requests for that provider fail closed with `missing credential: environment
variable …`.

## What is the swarm, exactly?

A real orchestrator → planner → critic → worker pipeline implemented as engine
sessions, with isolated git worktrees, a logical file-lock conflict bus, and a
critic veto that stops every worker. It ships as the built-in `/swarm` skill:
invoke it manually or let a complex multi-file task route to it. It is not a
prompt trick layered on one conversation. See
[Swarm Orchestration](Swarm-Orchestration).

## Will it merge my branch?

No. Workers keep isolated worktrees for human review; fcode never auto-merges
and never force-removes a dirty worktree. Cleanup is your explicit
`git worktree remove`.

## Can it run arbitrary shell commands?

Only bare, allowlisted program names (`cargo`, `git`, `just`, `pnpm`, `rg`, …),
through a policy layer with a 180-second timeout, a sanitized child environment,
and a Landlock sandbox on Linux. Interpreters (`bash`, `python`, `node`) and
network fetchers (`curl`, `wget`) are denied by default. On Windows and macOS
shell runs isolated inside per-workspace AppContainer profiles on Windows and Seatbelt profiles on macOS; any sandbox setup failure exits 126 without running the command unsandboxed.

Details in the
[Security Model](https://github.com/ftooling/fcode/blob/main/docs/SECURITY_MODEL.md).

## Why did my tool call get denied?

Almost certainly a permission mode. `ask` and `plan` allow only `read_file`,
`search`, `web_fetch`, and `docs_lookup`; `auto-edit` and `swarm-auto` allow
writes and the shell. The daemon enforces this per call and returns a visible
error naming the mode. See [Troubleshooting](Troubleshooting).

## Are there interactive approvals?

Yes. In `ask` mode a mutating tool suspends in the engine, the session moves to
`awaiting_approval`, and Desktop or TUI shows the card. <kbd>a</kbd> allows once,
<kbd>s</kbd> allows the rest of the session, <kbd>d</kbd> denies, and
<kbd>i</kbd> inspects the exact arguments. The decision is journaled as
`ApprovalResolved` before dispatch; Deny never calls the dispatcher. A daemon
restart denies orphaned requests. `plan` remains a strict read-only mode.

## Does the desktop let me pick reasoning effort?

Yes: low, medium, high, max, ultra, but be aware the effort is stored as a
`#variant` suffix on the session route and stripped before the HTTP request. It
is a client hint; it does not change what the provider receives.

## Does it stream tokens to the UI?

The protocol defines assistant deltas and step events; clients display live
tool progress and completed steps deterministically across Desktop and TUI.

## Can it call my MCP servers?

Yes, local or remote. `fcode mcp serve` exposes fcode as an MCP server, six
zero-credential internal presets ship bundled (`fcode-filesystem`, `fcode-git`,
`fcode-memory`, `fcode-web`, `fcode-diagnostics`, `fcode-docs`), and the
registry accepts remote servers over `streamable_http` or `sse` with bearer
auth. The schema lock, SSRF guard, and connectors apply as described in
[Extensions](Extensions-MCP-Plugins-Skills).

## Can I edit the raw config files?

Yes. `mcp.json`, `plugins.json`, and `providers.toml` each open in a
one-click editor from the desktop settings, backed by
`GET`/`PUT /api/v1/config/raw`. Saves are schema-validated and committed
atomically, so a broken document bounces back as an error instead of reaching
disk.

## What about memory?

Four CoALA layers (`working`, `episodic`, `semantic`, `procedural`) over an
append-only oplog, backed by FTS5 and sqlite-vec with reciprocal rank fusion.
Hybrid queries measured at a 2.72 ms median over 1,000 events on the Ubuntu CI
runner. See
[Benchmarks and Standards](Benchmarks-and-Standards).

## How fast is it?

On the dual-OS CI runners, `fcode --help` measured a 1.26 ms median on Ubuntu (31.04 ms on Windows), 200 atomic anchored edits took 4.32 ms (46,269 edits/s), and one MCP tool dispatch took 0.42 ms median. Binary footprint is **26.6 MB** vs **270.5 MB** for `opencode v2.6.4`; all installable CLI competitors were measured in the same CI job (see the tables). All with methodology attached; see [Benchmarks and Standards](Benchmarks-and-Standards).

## Does it phone home?

No. Privacy at first run is one toggle: send anonymous crash reports and basic
diagnostics, off by default. Prompts, code, file paths, and keys are never
sent. OTLP export is a separate opt-in, and `DO_NOT_TRACK=1` or
`FCODE_TELEMETRY=0` forces zero egress. Events pass a deterministic
PII/secret/path scrubber before capture, and `fcode bug-report` creates a
scrubbed issue bundle locally on demand.

## How is the HTTP API protected?

By default it binds to loopback (`127.0.0.1:8899`) and targets a single user on
one machine. Every request goes through a token and loopback guard: if
`FCODE_API_TOKEN` holds a non-blank value, all requests on every bind require
`Authorization: Bearer <token>`. The guard also accepts only loopback `Host`
values (`127.0.0.1`, `localhost`, `[::1]`), rejects cross-site `Sec-Fetch-Site`
and non-loopback `Origin` values, and sends no permissive CORS header. Do not
expose port `8899` to a network.

Non-loopback `--http` binds are refused unless `FCODE_ALLOW_REMOTE_API=1` and a
non-blank `FCODE_API_TOKEN` are configured, but the loopback `Host` guard still
applies. Use an SSH tunnel to the loopback port when you need remote access
today; encrypted device pairing ([#125](https://github.com/ftooling/fcode/issues/125))
is planned in the [Roadmap](https://github.com/ftooling/fcode/blob/main/docs/ROADMAP.md).
See the [Security Model](https://github.com/ftooling/fcode/blob/main/docs/SECURITY_MODEL.md).

## Which platforms are supported?

Linux and Windows are the tested paths: the benchmark and CI suites run on
GitHub-hosted runners (`ubuntu-latest` and `windows-latest`), plus a real Windows
E2E run for the installer and desktop. macOS builds, but shell execution there
runs inside a Seatbelt profile that restricts writes to the workspace and denies networking when policy disables it; setup failures fail closed.

## How do I contribute?

```bash
just ci
```

That is the gate: fmt, clippy with `-D warnings`, nextest, cargo-deny, Windows
cross-check, desktop typecheck/tests/build, website build, zizmor, and
actionlint. Read
[Contributing](https://github.com/ftooling/fcode/blob/main/CONTRIBUTING.md)
for the invariants and the ADR policy.

## Where do I report a security issue?

GitHub Private Vulnerability Reporting or security@ftooling.dev, never a public
issue: see
[SECURITY.md](https://github.com/ftooling/fcode/blob/main/SECURITY.md).

## See also

- [Getting Started](Getting-Started)
- [Troubleshooting](Troubleshooting)
- [CLI and TUI](CLI-and-TUI)
