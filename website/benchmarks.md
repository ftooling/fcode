---
description: "Review measured startup time, memory use, binary size and coding agent benchmark results, plus the test machine, method and caveats behind every number."
tagline: "Measured startup time, memory use, binary size and coding agent benchmark results."
---

# Benchmarks

Every number on this page was measured in one CI job, from a release build of
the code in this repository on GitHub-hosted runners, inside an isolated
temporary `HOME` / `USERPROFILE` directory. `fcode` and every installable CLI
competitor were measured together; unavailable tools are marked
`N/A (not installed)` or `N/A (install failed)` and never guessed.

The tables below are historical v1.0.6 evidence and remain the latest committed
baseline until a maintainer manually dispatches
`.github/workflows/benchmarks.yml`, commits its rendered artifacts, and updates
the published benchmark pages from that rendered output to refresh
`benchmarks/results.json`.
The workflow now pins `jcode` v1.12.0, DeepSeek Harness (`dsh`) 0.4.0-rc.1,
Goose v1.64.0, Crush v1.2.1, and `pi` v1.12.0 alongside the existing tools,
verifies official checksums, and does not run curl-to-shell installers. The
next CI run emits schema 2 with interactive time to first input, idle PSS,
and PSS per additional session. The eligibility table, license terms, and
method limits are in
[docs/BENCHMARKS.md](https://github.com/ftooling/fcode/blob/main/docs/BENCHMARKS.md).

`pingdotgg/t3code` (version 0.1.18, MIT) is pinned as a separate
`category: "control_plane"` record produced by the updated benchmark scripts
in a future run; it is not yet present in the committed schema 1
`results.json`; when recorded, it is excluded from
the single-binary agent CLI composite. It is an Electron and Node.js/TypeScript
orchestration UI and `t3` CLI that drives external agent CLIs and ACP providers,
not a standalone native agent loop. Attribution is factual only: not affiliated
with T3 Tools, Inc., and no T3 branding is used. No benchmark figure for
`t3code` is recorded in the committed baseline, so its separate cells remain
`not_measured` until a future run measures that section. Pinned archive URLs,
byte counts, and SHA-256 values are in
[docs/BENCHMARKS.md](https://github.com/ftooling/fcode/blob/main/docs/BENCHMARKS.md).

::: info Measurement vintage
No benchmark run has been recorded on v1.1.0 yet. Figures below were recorded on
v1.0.6 (`benchmarks/results.json`) in CI
[run 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809)
on the runners below (commit `e1b15f2`, 2026-12-23T17:46:35Z). No number on this
page is projected.
:::

## Environment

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

Raw evidence, including every sample: `benchmarks/results.json` and
`benchmarks/harness-bench-v1.0.6.json`.

## Multi-competitor startup and footprint

`opencode`, `claude`, `codex`, `gemini`, and `aider` are installed on the
runner in the same job where available. Warm startup uses hyperfine on Ubuntu
(3 warmups / 10 runs) and .NET `Stopwatch` on Windows; cold startup uses 5
runs with no warmup.

<figure class="shot">
  <picture class="dark-only">
    <source media="(max-width: 640px)" srcset="/diagrams/benchmarks-chart-dark-phone.svg" width="360" height="456" />
    <img src="/diagrams/benchmarks-chart-dark.svg" width="720" height="380" alt="Bar chart titled Peak RSS of --version on Ubuntu, v1.0.6 in MiB: fcode 4.1, claude 40.8, codex 49.7, aider 75.8, opencode 89.1 and gemini 213.6; fcode is highlighted in red." loading="lazy" decoding="async" />
  </picture>
  <picture class="light-only">
    <source media="(max-width: 640px)" srcset="/diagrams/benchmarks-chart-light-phone.svg" width="360" height="456" />
    <img src="/diagrams/benchmarks-chart-light.svg" width="720" height="380" alt="Light-theme bar chart titled Peak RSS of --version on Ubuntu, v1.0.6 in MiB: fcode 4.1, claude 40.8, codex 49.7, aider 75.8, opencode 89.1 and gemini 213.6; fcode is highlighted in red." loading="lazy" decoding="async" />
  </picture>
  <figcaption>Median peak RSS over ten warm --version runs on Ubuntu, v1.0.6 CI (lower is better).</figcaption>
</figure>

| Tool | Ubuntu `--version` warm | Windows `--version` warm | Ubuntu peak RSS | Cold `--version` (Ubuntu) | Binary (Ubuntu / Windows) |
|---|---:|---:|---:|---:|---:|
| `fcode` | 1.27 ms | 30.92 ms | 4.1 MiB | 1.33 ms | 26.6 MB / 19.8 MB |
| `opencode` | 105.09 ms | 174.26 ms | 89.1 MiB | 103.21 ms | 270.5 MB / 272.6 MB |
| `claude` | 11.66 ms | 47.24 ms | 40.8 MiB | 11.46 ms | 326.4 MB / 328.5 MB |
| `codex` | 42.10 ms | 110.67 ms | 49.7 MiB | 42.40 ms | 0.0 MB / 0.0 MB |
| `gemini` | 1665.54 ms | 2424.75 ms | 213.6 MiB | 1661.34 ms | 0.0 MB / 0.0 MB |
| `aider` | 823.50 ms | 1202.65 ms | 75.8 MiB | 838.40 ms | 0.0 MB / 0.1 MB |

## Full warm and cold startup tables

### Warm startup median

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 1.27 ms | 1.26 ms | 30.92 ms | 31.04 ms |
| `opencode` | 105.09 ms | 104.13 ms | 174.26 ms | 156.02 ms |
| `claude` | 11.66 ms | 41.12 ms | 47.24 ms | 90.18 ms |
| `codex` | 42.10 ms | 42.19 ms | 110.67 ms | 110.54 ms |
| `gemini` | 1665.54 ms | 1711.92 ms | 2424.75 ms | 2438.70 ms |
| `aider` | 823.50 ms | 843.24 ms | 1202.65 ms | 1244.53 ms |

### Cold startup median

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

These are single-process CLI measurements, not a claim that every feature has
the same latency.

## fcode internal metrics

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

The hybrid query used 1,000 indexed events and 100 samples with sqlite-vec
v0.1.9. The MCP figure used 500 in-process calls. No model inference is included
in daemon RSS or tool latency.

## Architecture and feature comparison

| Tool | Runtime | Surfaces | Provider catalog | Edit safety | Multi-agent / worktrees | Memory / MCP / ACP |
|---|---|---|---|---|---|---|
| **fcode** | Native Rust | CLI, TUI, Tauri v2 Desktop | 330+ (`/connect`), local probes, Vertex AI ADC, explicit allowlist | `LINE#HASH` anchors + checkpoints | Built-in `/swarm` + file locks | CoALA SQLite + MCP client/server + ACP v1/v2 |
| **Claude Code** | Native binary (npm installer; no Node runtime) | CLI, IDE extensions, Desktop app | Anthropic, Bedrock, Vertex AI (ADC), Foundry | String replace + rewind checkpoints | Subagents / Agent Teams | `CLAUDE.md` + MCP + Agent SDK (ACP via adapter) |
| **OpenAI Codex** | Rust (native binary; npm wrapper) | CLI, Desktop app, IDE extension | OpenAI, Vertex AI (ADC), Bedrock, custom responses providers, local Ollama/LM Studio | Patch apply + git diff + sandbox | Subagents + cloud/local threads | `AGENTS.md` + MCP (ACP via adapter) |
| **OpenCode** | TypeScript (Bun) + Rust desktop | TUI, Desktop, CLI, IDE/ACP | `models.dev` (`/connect`), local Ollama/LM Studio/vLLM, Vertex AI ADC | Read/edit + diff | Build/plan agents + subagents | `AGENTS.md` + LSP + MCP + ACP v1 |
| **Goose** | Rust core + Electron (TypeScript) desktop | CLI, Desktop, ACP server | 85+ providers incl. Vertex AI, local Ollama/in-process local | Approval modes + tool permissions | Subagents + recipes | `.goosehints` + MCP-native + ACP |
| **Gemini CLI** | Node.js / TypeScript | Terminal CLI, ACP | Google Gemini + Vertex AI (ADC/key) | Tool-driven edits / shell | Session workflows | MCP + ACP |
| **Aider** | Python CLI | Terminal CLI | LiteLLM | Search/replace + auto-commits | Architect/editor + repo map | Repo map only (no MCP/ACP) |

Notes on this table, checked against upstream documentation and public
repositories on 2026-12-23:

- Measured CLI versions are the 2026-12-23 v1.0.6 evidence above (`opencode`
  v2.6.4, Claude Code 2.1.357, Codex CLI 0.180.0, Gemini CLI 0.74.1, Aider
  0.86.2). Current releases move often; the paired same-runner numbers stay the
  benchmark claim. A `0.0 MB` binary cell is a thin launcher or npm shim; the
  runtime lives in the installed package tree shown in the footprint table.
- Claude Code and Codex expose ACP through the external `claude-acp` and
  `codex-acp` adapters; OpenCode, Goose, Gemini CLI, and fcode speak ACP
  natively. Only fcode advertises both stable ACP v1 and preview v2.
- Claude Code's installed binary no longer invokes Node.js; Node.js is only
  needed for the legacy npm install path.
- OpenCode V2 uses a TypeScript server and Bun tooling with a Rust desktop
  client; its Rust CLI/TUI (`opencode-native`) is not shipped yet.
- `pingdotgg/t3code` is a separate control-plane reference, not a row in this
  agent CLI table. It is an Electron and Node.js/TypeScript orchestration UI and
  `t3` CLI over external agent CLIs and ACP providers, licensed MIT, with factual
  attribution only and no affiliation with T3 Tools, Inc.

Where `fcode` leads: a single native Rust workspace with no Node.js or Electron
runtime in the core product, sub-2 ms `--version` and `--help` startup on Ubuntu,
low peak RSS, one shared event-sourced SQLite journal across CLI, TUI, and
Desktop, hash-anchored edits that reject stale writes, fail-closed OS sandboxing,
and built-in worktree `/swarm` coordination.

Where `fcode` lags or trades off: its ecosystem, integrations, and community are
smaller and newer than Claude Code, Codex CLI, and OpenCode. It is
AGPL-3.0-or-later rather than permissive, maintained by a solo maintainer, and
has no hosted team SaaS control plane or cross-machine journal sync. Remote WSL
and SSH sessions still have no OS sandbox. Its local desktop and remote API
surfaces are less mature than `t3code`'s remote web and mobile UX, and its
7-task Hermes Harness-Bench is smaller than public behavioral prompt evaluations
around `t3code`. These are current limits, not roadmap promises.

## Method and caveats

- Each tool ran in the same ephemeral GitHub-hosted CI job on the same OS and filesystem, inside an isolated temporary `HOME` / `USERPROFILE` directory. No developer workstation is involved.
- Warm startup uses 3 warmups and 10 runs; cold startup uses 5 runs with no warmup. Ubuntu uses hyperfine, Windows uses .NET `Stopwatch` with peak working-set polling.
- `peak_rss_bytes` is the peak RSS of the CLI `--version` process (on Windows, npm shims resolve to the real runtime entry point and thin launcher stubs are sampled across their child process tree), not a daemon idle-RSS claim.
- Missing tools are recorded honestly as `installed:false` / `N/A (not installed)` / `N/A (install failed)` in the JSON and tables; no marketing figure is substituted.
- Runners are shared, burstable cloud VMs. Absolute numbers move with runner generation; the paired same-runner comparison is the claim.
- Micro-benchmarks measure only the named code paths and exclude model inference latency.
