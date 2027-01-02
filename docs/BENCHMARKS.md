# Benchmarks

Every number in the tables below was measured by `.github/workflows/benchmarks.yml` in the
same CI job on GitHub-hosted standard runners, inside an isolated temporary
`HOME` / `USERPROFILE` directory. `fcode` and every installable CLI competitor
were built/installed and measured together; unavailable tools are marked
`N/A (not installed)` or `N/A (install failed)` and never guessed.

The latest committed baseline is the historical v1.0.6 run. It remains the
published evidence until a maintainer manually dispatches
`.github/workflows/benchmarks.yml`, commits its rendered artifacts, and updates
the published benchmark pages from that rendered output to refresh
`benchmarks/results.json` and `benchmarks/harness-bench-v<version>.json`. Raw
evidence for that v1.0.6 baseline: `benchmarks/results.json` (schema 1, release
1.0.6) and `benchmarks/harness-bench-v1.0.6.json`, from
[run 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809)
(commit `e1b15f2`, 2026-12-23T17:46:35Z).

## Runners

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-latest (GitHub-hosted)` | `windows-latest (GitHub-hosted)` |
| Platform | Linux x86_64 | Windows x64 |
| Rust | `rustc 1.100.1 (20ddd0171 2026-11-25)` | `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Timer | `hyperfine 2.0.0` | .NET `Stopwatch` |
| Generated at | 2026-12-23T17:46:35Z | 2026-12-23T17:54:00Z |

Reproduce:

```bash
scripts/bench-compare.sh benchmarks/results.json
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/bench-compare-windows.ps1 -BinDir target\release -OutPath benchmarks\results-windows.json
```

The Windows line mirrors the CI invocation in `.github/workflows/benchmarks.yml`.

## Multi-competitor comparison

The recorded v1.0.6 run measured these tools on both runners where installable:
`fcode`, `opencode v2.6.4`, `claude` (`@anthropic-ai/claude-code`), `codex`
(`@openai/codex`), `gemini` (`@google/gemini-cli`), and `aider` (`aider-chat` in
an isolated Python venv). Any cell marked `N/A (not installed)` or
`N/A (install failed)` means the official package could not be measured on that
runner in this run.

### Competitor roster and measurement eligibility

The workflow now also installs pinned `jcode`, DeepSeek Harness (`dsh`),
`goose`, `crush`, and `pi` from official release assets, npm, or PyPI into an
isolated runner prefix. It never runs an upstream curl-to-shell installer.
Release downloads are verified against an upstream SHA-256 manifest or the
pinned SHA-256 of the official asset; npm tarballs are verified against the
registry SHA-512 integrity, and the aider wheel against its PyPI SHA-256. The
next CI run will record their measured cells. Tools or metrics that cannot be
measured fairly are recorded as `N/A (install failed)`, `N/A (not installed)`, or
`N/A (not measured)` with a reason in the JSON; no figure is guessed.

| Tool | Pinned official source | License and terms | Starts without an account | Metrics fair to measure |
|---|---|---|---|---|
| `fcode` | Built from this repository | AGPL-3.0-or-later | Yes | All metrics |
| `jcode` v1.12.0 | GitHub release `v1.12.0` Linux tarball or Windows `.exe`, checked against `SHA256SUMS` | MIT. Minimal install telemetry is disabled with `JCODE_NO_TELEMETRY=1` and `DO_NOT_TRACK=1` | Yes for CLI/TUI startup and its bundled fallback list; provider calls need an account or API key | Startup, footprint, peak RSS, PTY time to first input and idle PSS when the probe succeeds |
| DeepSeek Harness `dsh` 0.4.0-rc.1 | npm `@deepseek-ai/dsh@0.4.0-rc.1` tarball checked against registry SHA-512, Node.js 24.22.3 pinned for all npm tools | MIT. Developer preview and experimental software, no security audit, compatibility-breaking changes possible | Yes for `--version`, `--help`, and Web UI process start; model use needs a key saved in Settings | Startup, footprint, peak RSS |
| `opencode` v2.6.4 | GitHub release `v2.6.4` Linux tarball or Windows zip with pinned SHA-256 | MIT | Yes for startup; model turns need provider credentials | Startup, footprint, peak RSS, PTY time to first input and idle PSS when the probe succeeds |
| Codex CLI 0.180.0 | npm `@openai/codex@0.180.0` tarball checked against registry SHA-512 | Apache-2.0; service use is subject to OpenAI terms | Yes for `--version` and `--help`; model turns need ChatGPT sign-in or an API key | Startup, footprint, peak RSS; interactive metrics recorded `not_measured` because an account is required |
| Claude Code 2.1.357 | npm `@anthropic-ai/claude-code@2.1.357` tarball checked against registry SHA-512 | Proprietary. Copyright Anthropic PBC, all rights reserved. Use is subject to Anthropic Commercial Terms of Service | Yes for `--version` and `--help`; interactive sessions need an Anthropic account or key | Startup, footprint, peak RSS; interactive metrics recorded `not_measured` because an account is required |
| Gemini CLI 0.74.1 | npm `@google/gemini-cli@0.74.1` tarball checked against registry SHA-512 | Apache-2.0; service use is subject to Google terms | Yes for `--version` and `--help`; interactive sessions need Google auth or an API key | Startup, footprint, peak RSS; interactive metrics recorded `not_measured` because an account is required |
| Goose v1.64.0 | GitHub release `v1.64.0` Linux tarball or Windows zip with pinned SHA-256; upstream publishes no checksum manifest | Apache-2.0 | Yes for `--version` and `--help`; sessions need a configured provider and credentials | Startup, footprint, peak RSS; interactive metrics recorded `not_measured` because provider credentials are required |
| Crush v1.2.1 | GitHub release `v1.2.1` Linux tarball or Windows zip checked against upstream `checksums.txt` | FSL-1.1-MIT, source-available with a Competing Use restriction and an MIT future license two years after release. CI downloads and runs it only in an isolated runner prefix and does not redistribute it | Yes for startup; model use needs a provider key or sign-in | Startup, footprint, peak RSS; interactive metrics recorded `not_measured` because provider credentials are required |
| Aider 0.86.2 | PyPI `aider_chat-0.86.2-py3-none-any.whl` checked against its pinned SHA-256 in an isolated Python 3.10 to 3.12 venv | Apache-2.0 | Yes for `--version` and `--help`; model turns need a configured model and key | Startup, footprint, peak RSS; interactive metrics recorded `not_measured` because model credentials are required |
| `pi` v1.12.0 | GitHub release `v1.12.0` Linux tarball or Windows zip checked against `SHA256SUMS` | MIT | Yes for TUI startup; `/login` is needed for a provider and project trust is only prompted for protected project resources | Startup, footprint, peak RSS, PTY time to first input and idle PSS when the probe succeeds |

### Separate control-plane reference: `pingdotgg/t3code` v0.1.18

`pingdotgg/t3code` is produced as a separate `category: "control_plane"` record
by the updated benchmark scripts in a future run; it is not yet present in the
committed schema 1 `results.json`; when recorded, it is excluded from the single-binary agent CLI
composite and its tables. It is an Electron and Node.js/TypeScript orchestration
UI with a `t3` CLI that drives external agent CLIs and ACP providers; it is not a
standalone native agent loop. It is MIT-licensed. Attribution is factual only:
not affiliated with T3 Tools, Inc., and no T3 branding is used.

Pinned release metadata for `v0.1.18`:

| Asset | Bytes | SHA-256 | URL |
|---|---:|---|---|
| Linux CLI archive (`t3-0.1.18-linux-x64.tar.gz`) | 197,752,910 | `f0e117ca1fd9319a6161db432f99db7f51ef26d59e1efdb5dd3001eab97f75b2` | `https://github.com/pingdotgg/t3code/releases/download/v0.1.18/t3-0.1.18-linux-x64.tar.gz` |
| Windows CLI archive (`t3-0.1.18-win32-x64.zip`) | 197,721,282 | `beb0551cc980ea54c04901d3f4266510efa307d27b03fd7f8048a7a41784d26e` | `https://github.com/pingdotgg/t3code/releases/download/v0.1.18/t3-0.1.18-win32-x64.zip` |

The npm launcher `t3@0.1.18` requires Node `>=24.24`. The runner pins Node
24.22.3 for its npm tools, so CI uses the verified CLI archives instead. No
benchmark figure for `t3code` is recorded on the current runner; the separate
control-plane cells stay `not_measured` with a reason until CI measures that
section. No byte count or timing above is a measured benchmark result; the table
is pinned release metadata only.

Per-additional-session memory is measured only for `fcode` in this harness. The
other tools do not expose an unauthenticated local session API together with an
offline scripted-model fixture here, so their cells are `not_measured` with that
reason. jcode's upstream method and numbers are not copied as our result.

### Warm startup (`--version` / `--help` median)

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 1.27 ms | 1.26 ms | 30.92 ms | 31.04 ms |
| `opencode` | 105.09 ms | 104.13 ms | 174.26 ms | 156.02 ms |
| `claude` | 11.66 ms | 41.12 ms | 47.24 ms | 90.18 ms |
| `codex` | 42.10 ms | 42.19 ms | 110.67 ms | 110.54 ms |
| `gemini` | 1665.54 ms | 1711.92 ms | 2424.75 ms | 2438.70 ms |
| `aider` | 823.50 ms | 843.24 ms | 1202.65 ms | 1244.53 ms |

### Peak RSS for the `--version` probe (Windows sampled working set)

| Tool | Ubuntu `--version` peak RSS | Windows `--version` peak RSS |
|---|---:|---:|
| `fcode` | 4.1 MiB | 2.3 MiB |
| `opencode` | 89.1 MiB | 78.1 MiB |
| `claude` | 40.8 MiB | 16.6 MiB |
| `codex` | 49.7 MiB | 32.2 MiB |
| `gemini` | 213.6 MiB | 126.2 MiB |
| `aider` | 75.8 MiB | 86.2 MiB |

### Cold startup (no warmup, 5 runs; `--version` / `--help` median)

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 1.33 ms | 1.31 ms | 30.38 ms | 31.26 ms |
| `opencode` | 103.21 ms | 105.94 ms | 155.01 ms | 156.41 ms |
| `claude` | 11.46 ms | 41.15 ms | 47.28 ms | 88.64 ms |
| `codex` | 42.40 ms | 43.39 ms | 103.09 ms | 107.96 ms |
| `gemini` | 1661.34 ms | 1680.12 ms | 2433.10 ms | 2435.51 ms |
| `aider` | 838.40 ms | 842.56 ms | 1198.65 ms | 1220.17 ms |

### Installed footprint (binary / package)

| Tool | Version (Ubuntu) | Ubuntu binary | Ubuntu package | Version (Windows) | Windows binary | Windows package |
|---|---|---:|---:|---|---:|---:|
| `fcode` | 1.0.6 | 26.6 MB | 26.6 MB | 1.0.6 | 19.8 MB | 19.8 MB |
| `opencode` | opencode v2.6.4 | 270.5 MB | 270.5 MB | opencode v2.6.4 | 272.6 MB | 272.6 MB |
| `claude` | 2.1.357 (Claude Code) | 326.4 MB | 326.7 MB | 2.1.357 (Claude Code) | 328.5 MB | 657.2 MB |
| `codex` | codex-cli 0.180.0 | 0.0 MB | 436.4 MB | codex-cli 0.180.0 | 0.0 MB | 515.2 MB |
| `gemini` | 0.74.1 | 0.0 MB | 126.1 MB | 0.74.1 | 0.0 MB | 135.4 MB |
| `aider` | aider 0.86.2 | 0.0 MB | 649.2 MB | aider 0.86.2 | 0.1 MB | 607.8 MB |

## fcode internal metrics

Daemon RSS is read from `/proc/<pid>/status` (`VmRSS`) on Ubuntu with no model
inference running. The hybrid query uses 1,000 indexed events and 100 samples;
MCP uses 500 in-process `DuplexStream` calls.

| Metric | Ubuntu runner | Windows runner |
|---|---:|---:|
| Daemon RSS, idle | 15.1 MiB | N/A |
| Daemon RSS, 10 sessions | 16.1 MiB | N/A |
| Hash read, 20k lines | 2.00 ms | 2.05 ms |
| 200 atomic LINE#HASH edits | 4.32 ms | 6.61 ms |
| Hash edit throughput | 46,269 edits/s | 30,276 edits/s |
| Repository search median | 38.90 ms | 1.75 ms |
| In-process MCP dispatch median | 0.42 ms | N/A |
| SQLite WAL + sqlite-vec + FTS5 RRF (`k=60`) median | 2.72 ms | N/A |
| Hermes Harness-Bench | 7/7 (100.0%) in 5.03 ms | N/A |

Raw evidence: `benchmarks/harness-bench-v1.0.6.json`.

## Architecture and feature comparison

Each tool below solved part of the workflow well. This table compares runtime
architecture and shipped capabilities, checked against upstream documentation on
2026-12-23:

| Tool | Runtime | Surfaces | Provider routing | Edit model | Multi-agent / worktrees | Memory / MCP / ACP |
|---|---|---|---|---|---|---|
| **fcode** | Single native Rust workspace | CLI + Ratatui TUI + Tauri v2 Desktop | 330+ catalog (`/connect`), local probes, Vertex AI ADC, explicit allowlist | `LINE#HASH` atomic anchors + checkpoints | Built-in `/swarm` orchestrator, planner, critic, worktrees | CoALA SQLite/FTS5/vec + MCP client/server + ACP v1/v2 |
| **Claude Code** | Native binary (npm installer; no Node runtime) | CLI + IDE extensions + Desktop app | Anthropic + Bedrock / Vertex AI (ADC) / Foundry | String replace + rewind checkpoints | Subagents / Agent Teams | CLAUDE.md + MCP + Agent SDK (ACP via adapter) |
| **OpenAI Codex** | Rust native binary (npm wrapper) | CLI + Desktop app + IDE extension | OpenAI + Vertex AI (ADC) + Bedrock + custom Responses providers + local Ollama/LM Studio | Patch apply + git diff + sandbox | Subagents + cloud and local threads | AGENTS.md + MCP (ACP via adapter) |
| **OpenCode** | TypeScript (Bun) + Rust desktop | TUI + Desktop + CLI + IDE/ACP | `models.dev` catalog (`/connect`), local Ollama/LM Studio/vLLM, Vertex AI ADC | File read/edit + diff | Build/plan agents + subagents | AGENTS.md + LSP + MCP + ACP v1 |
| **Goose** | Rust core + Electron (TypeScript) desktop | CLI + Desktop + ACP server | 85+ providers incl. Vertex AI + local Ollama and in-process local | Approval modes + tool permissions | Subagents + recipes | `.goosehints` + MCP-native + ACP |
| **Gemini CLI** | Node.js / TypeScript | Terminal CLI + ACP | Google Gemini + Vertex AI (ADC/key) | Tool-driven edits / shell | Session workflows | MCP + ACP |
| **Aider** | Python CLI | CLI terminal | LiteLLM 100+ providers | Search/replace + unified diffs + auto-commits | Architect/editor + repo map | Repo map only (no MCP/ACP) |

Notes: Claude Code and Codex expose ACP through external `claude-acp` and
`codex-acp` adapters; OpenCode, Goose, Gemini CLI, and fcode speak ACP natively.
Only fcode advertises both stable ACP v1 and preview v2. `pingdotgg/t3code` is a
separate control-plane reference above, not part of this agent CLI comparison.

Where `fcode` leads: zero Python or Node runtime in the core product, sub-2 ms
CLI startup on Ubuntu, low peak RSS, a shared event-sourced SQLite journal across
TUI and Desktop, hash-anchored edits that reject stale writes, a fail-closed OS
sandbox, and built-in worktree `/swarm` coordination.

Where `fcode` lags or trades off: its ecosystem, third-party integrations, and
community are much smaller and newer than Claude Code, Codex CLI, and OpenCode.
`fcode` is AGPL-3.0-or-later rather than permissive, maintained by a solo
maintainer, has no hosted team SaaS control plane or cross-machine journal sync,
and its remote WSL and SSH sessions still have no OS sandbox. Its local desktop
and remote API surfaces are less mature than `t3code`'s remote web and mobile UX,
and its behavioral prompt evaluation suite (7 tasks in Hermes Harness-Bench) is
smaller than public behavioral prompt evaluations around `t3code`. These are
current limits, not roadmap promises.

## Fairness improvements in schema 2

The v1.0.6 evidence is schema 1. New CI runs emit schema 2, which removes
`.internal.rss_kib.five_sessions_kib` from the schema 1 evidence while adding
three measurements.

### Memory per additional session

The method follows the PSS approach in jcode's
`docs/benchmarks/session-pss-2026-12-20.md`: sum `Pss:` from
`/proc/<pid>/smaps_rollup` across the process tree, run five fresh trials, and
take the median of `(PSS for 10 sessions - PSS for 1 session) / 9`. PSS divides
shared pages among mappers, so it does not double-count shared libraries the way
`VmRSS` does.

This harness measures the `fcode` daemon with 1 and 10 empty headless HTTP
sessions and no model turns. That can show the daemon's marginal per-session
cost. It cannot show:

- per-TUI-client memory, because each `fcode` TUI is a separate process and this
  metric sums the daemon only;
- memory from real model turns, tool calls, MCP children, transcripts, or
  terminal scrollback, because the sessions are empty;
- a comparison with jcode's five-turn terminal rows, because the workload and
  process scope differ.

Where `fcode` is worse: the daemon-only number is a lower bound, and a deployment
with 10 separate TUI clients uses more memory than this figure shows. The metric
also cannot claim that `fcode` uses less memory than jcode's terminal or
five-turn rows. We do not publish a cross-tool per-session winner from this
method.

### Time to first input

On Linux, each run opens an 80x24 PTY in an isolated temporary `HOME` and
workspace, launches the tool's terminal UI, waits for the first meaningful
screen line, types a probe without Enter, and records the elapsed time until
the probe is echoed on screen. The reported value is the median of five runs. A
tool that exits, times out, or stalls at a login or onboarding prompt before the
probe echoes is recorded as `not_measured` with the reason.

For `fcode` the launch command is `fcode` from an empty workspace, so the CLI
auto-starts its daemon and this figure includes daemon startup and health
polling. That is intentionally different from the 1 ms `--version` and `--help`
numbers: `fcode`'s daemon health loop also waits 200 ms between checks, so cold
time to first input can be slower than tiny startup probes suggest. This metric
cannot show model turn latency, editor submit, or complete feature readiness. It
only shows that a terminal UI reached an echoed input loop.

### Idle memory

Idle memory is the same process-tree PSS sampled one second after the first
input echo, reported as the median of five runs. For `fcode` it includes the
daemon and TUI client tree; it is idle memory before any model turn, not peak
memory. Windows is recorded as `not_measured` because it has no PSS equivalent
and this workflow does not run a ConPTY probe; Windows startup peak working set
stays in the startup tables. Tools blocked at login are also `not_measured`
instead of reporting a login screen's memory as an agent session.

## Method and caveats

- Each tool ran in the same ephemeral GitHub-hosted CI job on the same OS and filesystem, inside an isolated temporary `HOME` / `USERPROFILE` directory. No developer workstation is involved.
- Warm startup uses 3 warmups and 10 runs; cold startup uses 5 runs with no warmup. Ubuntu uses hyperfine, Windows uses .NET `Stopwatch` with peak working-set polling.
- `peak_rss_bytes` is the peak RSS of the CLI `--version` process (on Windows, npm shims resolve to the real runtime entry point and thin launcher stubs are sampled across their child process tree), not a daemon idle-RSS claim.
- Missing tools are recorded honestly as `installed:false` / `N/A (not installed)` / `N/A (install failed)` in the JSON and tables; no marketing figure is substituted.
- Interactive time to first input and idle PSS are Linux-only; Windows records them as `N/A (not measured)` with a reason. A failed login or onboarding probe is also `not_measured`, never a synthetic time.
- Runners are shared, burstable cloud VMs. Absolute numbers move with runner generation; the paired same-runner comparison is the claim.
- Micro-benchmarks measure only the named code paths and exclude model inference latency.
