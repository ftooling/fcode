# Benchmarks

Every number below was measured on the machine described here by
`scripts/bench-compare.sh` and `scripts/bench.sh` in an isolated temporary
`HOME` / `XDG` directory. Competitor numbers are live measurements from
installed binaries on the same host. Tools not installed on this host are
marked absent (`installed:false`); no published marketing range is substituted.

Raw evidence: `benchmarks/results-v1.0.0.json` (schema 1) and
`benchmarks/harness-bench-v1.0.0.json`.

## Machine

| Field | Value |
|---|---|
| Release | fcode v1.0.0 |
| OS | Linux 6.18.58.1-microsoft-standard-WSL2 x86_64 |
| CPU | AMD Ryzen 5 3550H with Radeon Vega Mobile Gfx |
| Cores | 6 |
| RAM | 7.8 GiB |
| Rust | rustc 1.100.1 / cargo 1.100.1 |
| Hyperfine | 2.0.0 |
| Build | `cargo build --release` |
| Date | 2026-12-17 |

Reproduce:

```bash
scripts/bench-compare.sh benchmarks/results-v1.0.0.json
```

## Live competitor comparison: opencode v2.5.1

`opencode` was installed at `~/.opencode/bin/opencode` on this host.
`claude`, `codex`, `cline`, `continue`, `zed`, and `aider` were not installed
on this host and are recorded as `installed:false` in the raw JSON.

Warm startup (`hyperfine --warmup 3 --runs 10`):

| Command | Median | Mean | p95 | Max | Stddev | Peak RSS |
|---|---:|---:|---:|---:|---:|---:|
| fcode `--version` | **3.39 ms** | 3.38 ms | **4.11 ms** | 4.11 ms | 0.35 ms | **4.12 MB** |
| opencode `--version` | 222.06 ms | 213.90 ms | 243.17 ms | 243.17 ms | 22.67 ms | 88.04 MB |
| fcode `--help` | **3.21 ms** | 3.23 ms | **3.63 ms** | 3.63 ms | 0.27 ms | **4.24 MB** |
| opencode `--help` | 151.02 ms | 152.04 ms | 158.27 ms | 158.27 ms | 3.18 ms | 88.03 MB |

Cold startup (no warmup, 5 runs) is also recorded in
`benchmarks/results-v1.0.0.json` (`2.45 ms` median for `fcode --version`,
`151.28 ms` for `opencode --version`). Peak RSS is one process, not a daemon
residency claim.

## Binary footprint

| Binary | Bytes | MiB |
|---|---:|---:|
| `fcode` | 23,170,440 | **22.1** |
| `fcode-daemon` | 25,200,056 | 24.0 |
| `fcode-tui` | 9,283,840 | 8.9 |
| `fcode-mcp` | 15,027,280 | 14.3 |
| opencode v2.5.1 | 274,344,112 | 261.6 |

The Windows NSIS installer (`just stage-win`) bundles the Tauri v2 Desktop app
plus all four sidecar binaries.

## Daemon memory

RSS from `/proc/<pid>/status` (`VmRSS`):

| State | RSS |
|---|---:|
| Idle | 13,500 KiB (**13.2 MiB**) |
| 1 session | 14,240 KiB (**13.9 MiB**) |
| 5 sessions | 14,272 KiB (**13.9 MiB**) |
| 10 sessions | 14,280 KiB (**13.9 MiB**) |

Sessions are real daemon sessions in one workspace with no model inference
running.

## Agent-loop micro-benchmarks

`fcode bench --json` on this host:

| Metric | Value |
|---|---:|
| `hash_read_20k_lines` | 2.80 ms |
| `hash_edit_200_atomic` | 48.96 ms |
| `hash_edit_throughput` | **4,085 edits/s** |
| `repo_search_median` | 84.2 ms |

## MCP and hybrid memory

- In-process `DuplexStream` MCP dispatch (500 samples): median **0.77 ms**,
  p95 **0.96 ms**.
- SQLite WAL + `sqlite-vec` v0.1.9 + FTS5 hybrid query with RRF `k=60`
  (1,000 indexed events, 100 samples): median **4.33 ms**, p95 **4.78 ms**.

## Harness-Bench v1.0.0

`crates/fcode-bench` exercises the workspace engine, provider routing, anchored
edits, memory store, MCP dispatch, brand determinism, and swarm file-lock bus:

| Metric | Value |
|---|---:|
| Scenarios | 7 |
| Passed | **7/7** |
| Pass rate | **100.0%** |
| Duration | 375.29 ms |

Raw evidence: `benchmarks/harness-bench-v1.0.0.json`.

## Architecture and feature comparison

Each tool below solved part of the workflow well. This table shows how `fcode`
compares honestly across runtime architecture and shipped capabilities:

| Tool | Runtime | Surfaces | Provider routing | Edit model | Multi-agent / worktrees | Memory / MCP / ACP |
|---|---|---|---|---|---|---|
| **fcode** | Single native Rust workspace | CLI + Ratatui TUI + Tauri v2 Desktop | 330+ catalog (`/connect`), local probes, explicit allowlist | `LINE#HASH` atomic anchors + checkpoints | Built-in `/swarm` orchestrator, planner, critic, worktrees | CoALA SQLite/FTS5/vec + MCP + ACP v1/v2 |
| **Claude Code** | Node.js / npm runtime | CLI / TUI + IDE extensions | Anthropic + Bedrock/Vertex/Foundry | String-replace + checkpoints | Subagents / Agent Teams | CLAUDE.md + MCP |
| **OpenAI Codex** | Node / Rust CLI + desktop app | CLI + Codex Desktop + IDE | OpenAI + compatible providers | Patch apply + git diff | Cloud & local task threads | AGENTS.md + MCP |
| **OpenCode** | Bun / Go binary (`261.6 MiB` here) | TUI + Desktop + CLI | `models.dev` catalog (`/connect`) | File read/edit + diff | Subagents | LSP + MCP |
| **Cline** | TypeScript VS Code extension | IDE sidebar | OpenAI/Anthropic/local/OpenRouter | Search/replace diffs in editor | Subtask delegation | Workspace rules + MCP |
| **Continue** | TypeScript IDE extension + CLI | IDE chat/edit + CLI | Declarative `config.yaml` providers | Autocomplete + apply blocks | Agent mode in IDE | Context providers + MCP |
| **Zed Agent** | Native Rust editor | Built into Zed IDE | Zed/BYOK/local providers | Editor buffer edits + review | Agent threads in editor | Zed context + ACP / MCP |
| **Aider** | Python CLI | CLI terminal | LiteLLM 100+ providers | Search/replace + unified diffs + auto-commits | Single-agent repo map | Repo map; Python deps |

Where `fcode` focuses its engineering: zero Python or Node runtime, sub-3 ms CLI
startup, shared event-sourced SQLite journal across TUI and Desktop, hash-anchored
edits that reject stale writes, and built-in worktree `/swarm` coordination.

## Windows

`scripts/bench-compare-windows.ps1` measures installed Windows binaries with
.NET `Stopwatch` inside an isolated temporary `USERPROFILE` directory. Output
is written to `benchmarks/results-v1.0.0-windows.json`.

## Method and caveats

- Live timing compared `fcode` and `opencode v2.5.1` on the same machine, OS, and
  filesystem during the same session with no container or VM boundary.
- Warm startup uses 3 warmups and 10 runs; cold startup uses 5 runs with no
  warmup. p95 uses nearest-rank over raw samples.
- Competitors not installed on this host (`claude`, `codex`, `cline`, `continue`,
  `zed`, `aider`) are recorded as `installed:false` rather than estimated.
- Micro-benchmarks measure only the named code paths and exclude model
  inference latency.
