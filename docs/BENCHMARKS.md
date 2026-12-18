# Benchmarks

Every number below was measured in one CI job by `scripts/bench-compare.sh` and
`scripts/bench-compare-windows.ps1` on GitHub-hosted runners, inside an
isolated temporary `HOME` / `USERPROFILE` directory. Competitor numbers are
live measurements from binaries installed on the same runner in the same job.
Tools not installed on a runner are marked absent (`installed:false`); no
published marketing range is substituted.

Raw evidence: `benchmarks/results.json` (schema 1, release 1.0.1) and
`benchmarks/harness-bench-v1.0.1.json`, from
[run 50351011986](https://github.com/ftooling/fcode/actions/runs/50351011986)
(commit `bbd82bd`, 2026-12-18).

## Runners

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-24.04` (GitHub-hosted) | `windows-latest` (GitHub-hosted) |
| Platform | Linux x86_64 | Windows x64 |
| Toolchain | rustc / cargo 1.100.1 | rustc / cargo 1.100.1 |
| Timer | hyperfine 2.0.0 | .NET `Stopwatch` |
| Build | `cargo build --release` | `cargo build --release` |

Reproduce:

```bash
scripts/bench-compare.sh benchmarks/results.json
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/bench-compare-windows.ps1 -BinDir target\release -OutPath benchmarks\results-windows.json
```

The Windows line mirrors the CI invocation in `.github/workflows/benchmarks.yml`.
Run standalone, `scripts/bench-compare-windows.ps1` defaults `-OutPath` to
`benchmarks\results-windows.json`.

## Live competitor comparison: opencode v2.6.4

`opencode v2.6.4` was installed on both runners in the same job. `claude`,
`codex`, `cline`, `continue`, `zed`, and `aider` were not installed and are
recorded as `installed:false` in the raw JSON.

Ubuntu warm startup (`hyperfine --warmup 3 --runs 10`) and cold startup (no
warmup, 5 runs):

| Command | fcode | opencode |
|---|---:|---:|
| `--version` warm median | **1.36 ms** | 102.16 ms |
| `--version` cold median | **1.42 ms** | 103.12 ms |
| `--help` warm median | **1.35 ms** | 103.11 ms |
| `--help` cold median | **1.31 ms** | 103.26 ms |

Peak RSS for the `--version` probe is **4.0 MiB** warm / **4.1 MiB** cold for
fcode and **88.9 MiB** warm / **89.1 MiB** cold for opencode. Peak RSS is one
process, not a daemon residency claim. Every sample is in the JSON.

Windows medians (.NET `Stopwatch` inside the same job):

| Command | fcode | opencode |
|---|---:|---:|
| `--version` median | **7.15 ms** | 111.82 ms |
| `--help` median | **7.11 ms** | 114.20 ms |

## Binary footprint

| Binary | Ubuntu | Windows |
|---|---:|---:|
| `fcode` | 23,172,552 B (**23.2 MB**) | 17,007,616 B (**17.0 MB**) |
| `opencode` v2.6.4 | 270,481,584 B (270.5 MB) | 272,583,048 B (272.6 MB) |

The Windows NSIS installer (`just stage-win`) bundles the Tauri v2 Desktop app
plus all four sidecar binaries.

## Daemon memory (Ubuntu runner)

RSS from `/proc/<pid>/status` (`VmRSS`):

| State | RSS |
|---|---:|
| Idle | 13,784 KiB (**13.5 MiB**) |
| 10 sessions | 14,544 KiB (**14.2 MiB**) |

Sessions are real daemon sessions in one workspace with no model inference
running.

## Agent-loop micro-benchmarks

`fcode bench --json` on each runner:

| Metric | Ubuntu | Windows |
|---|---:|---:|
| `hash_read` 20k lines | 1.90 ms | 1.38 ms |
| `hash_edit` 200 atomic edits | 4.83 ms | 4.18 ms |
| `hash_edit` throughput | **41,443 edits/s** | **47,826 edits/s** |
| `repo_search` median | 28.27 ms | 1.27 ms |

## MCP and hybrid memory (Ubuntu runner)

- In-process `DuplexStream` MCP dispatch (500 samples): median **0.44 ms**.
- SQLite WAL + `sqlite-vec` v0.1.9 + FTS5 hybrid query with RRF `k=60`
  (1,000 indexed events, 100 samples): median **2.94 ms**.

## Harness-Bench v1.0.1

`crates/fcode-bench` exercises the workspace engine: three anchored-edit tasks
(exact replace, stale-hash rejection, atomic multi-line edit), the swarm
file-lock conflict bus, the telemetry SQLite roundtrip, brand-spec determinism,
and dispatch throughput:

| Metric | Value |
|---|---:|
| Scenarios | 7 |
| Passed | **7/7** |
| Pass rate | **100.0%** |
| Duration | 4.65 ms |

Raw evidence: `benchmarks/harness-bench-v1.0.1.json`.

## Architecture and feature comparison

Each tool below solved part of the workflow well. This table shows how `fcode`
compares honestly across runtime architecture and shipped capabilities:

| Tool | Runtime | Surfaces | Provider routing | Edit model | Multi-agent / worktrees | Memory / MCP / ACP |
|---|---|---|---|---|---|---|
| **fcode** | Single native Rust workspace | CLI + Ratatui TUI + Tauri v2 Desktop | 330 catalog (`/connect`), local probes, explicit allowlist | `LINE#HASH` atomic anchors + checkpoints | Built-in `/swarm` orchestrator, planner, critic, worktrees | CoALA SQLite/FTS5/vec + MCP + ACP v1/v2 |
| **Claude Code** | Node.js / npm runtime | CLI / TUI + IDE extensions | Anthropic + Bedrock/Vertex/Foundry | String-replace + checkpoints | Subagents / Agent Teams | CLAUDE.md + MCP |
| **OpenAI Codex** | Node / Rust CLI + desktop app | CLI + Codex Desktop + IDE | OpenAI + compatible providers | Patch apply + git diff | Cloud & local task threads | AGENTS.md + MCP |
| **OpenCode** | Bun / Go binary (`270.5 MB` on the Ubuntu runner) | TUI + Desktop + CLI | `models.dev` catalog (`/connect`) | File read/edit + diff | Subagents | LSP + MCP |
| **Cline** | TypeScript VS Code extension | IDE sidebar | OpenAI/Anthropic/local/OpenRouter | Search/replace diffs in editor | Subtask delegation | Workspace rules + MCP |
| **Continue** | TypeScript IDE extension + CLI | IDE chat/edit + CLI | Declarative `config.yaml` providers | Autocomplete + apply blocks | Agent mode in IDE | Context providers + MCP |
| **Zed Agent** | Native Rust editor | Built into Zed IDE | Zed/BYOK/local providers | Editor buffer edits + review | Agent threads in editor | Zed context + ACP / MCP |
| **Aider** | Python CLI | CLI terminal | LiteLLM 100+ providers | Search/replace + unified diffs + auto-commits | Single-agent repo map | Repo map; Python deps |

Where `fcode` focuses its engineering: zero Python or Node runtime, sub-2 ms CLI
startup, shared event-sourced SQLite journal across TUI and Desktop, hash-anchored
edits that reject stale writes, and built-in worktree `/swarm` coordination.

## Windows

`scripts/bench-compare-windows.ps1` measures installed Windows binaries with
.NET `Stopwatch` inside an isolated temporary `USERPROFILE` directory on the
`windows-latest` runner. In CI the workflow invokes it as
`-BinDir target\release -OutPath benchmarks\results-windows.json`; run
standalone, the script's default `-OutPath` is `benchmarks\results-windows.json`.
The job then merges that file into the `windows` block of
`benchmarks/results.json`.

## Method and caveats

- Each OS comparison ran both tools on the same ephemeral GitHub-hosted
  runner, same OS and filesystem, inside the same CI job. No developer
  workstation is involved.
- Warm startup uses 3 warmups and 10 runs; cold startup uses 5 runs with no
  warmup. The Windows harness reports medians from .NET `Stopwatch` samples.
- Runners are shared, burstable cloud VMs; absolute numbers move with runner
  generation. The paired same-runner, same-job comparison is the figure that
  carries the claim.
- Competitors not installed on the runners (`claude`, `codex`, `cline`,
  `continue`, `zed`, `aider`) are recorded as `installed:false` rather than
  estimated.
- Micro-benchmarks measure only the named code paths and exclude model
  inference latency.
