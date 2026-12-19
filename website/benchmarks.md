# Benchmarks

Every number on this page was measured in one CI job, from a release build of
the code in this repository on GitHub-hosted runners, inside an isolated
temporary `HOME` / `USERPROFILE` directory. `fcode` and every installable CLI
competitor were measured together; unavailable tools are marked
`N/A (not installed)` or `N/A (install failed)` and never guessed.

::: info Measurement vintage
Figures below were recorded on v1.0.2 (`benchmarks/results.json`) in CI
[run 50538051280](https://github.com/ftooling/fcode/actions/runs/50538051280)
on the runners below. No number on this page is projected.
:::

## Environment

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-latest (GitHub-hosted)` | `windows-latest (GitHub-hosted)` |
| Platform | Linux x86_64 | Windows x64 |
| Rust | `rustc 1.100.1 (20ddd0171 2026-11-25)` | `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Timer | `hyperfine 2.0.0` | .NET `Stopwatch` |
| Generated at | 2026-12-19T20:54:06Z | 2026-12-19T20:54:06Z |

Reproduce:

```bash
scripts/bench-compare.sh benchmarks/results.json
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/bench-compare-windows.ps1 -BinDir target\release -OutPath benchmarks\results-windows.json
```

Raw evidence, including every sample: `benchmarks/results.json` and
`benchmarks/harness-bench-v1.0.2.json`.

## Multi-competitor startup and footprint

`opencode`, `claude`, `codex`, `gemini`, and `aider` are installed on the
runner in the same job where available. Warm startup uses hyperfine on Ubuntu
(3 warmups / 10 runs) and .NET `Stopwatch` on Windows; cold startup uses 5
runs with no warmup.

| Tool | Ubuntu `--version` warm | Windows `--version` warm | Ubuntu peak RSS | Cold `--version` (Ubuntu) | Binary (Ubuntu / Windows) |
|---|---:|---:|---:|---:|---:|
| `fcode` | 0.95 ms | 14.16 ms | 4.1 MiB | 0.99 ms | 23.5 MB / 17.2 MB |
| `opencode` | 70.02 ms | 113.66 ms | 89.0 MiB | 71.86 ms | 270.5 MB / 272.6 MB |
| `claude` | 9.28 ms | 33.18 ms | 40.3 MiB | 10.01 ms | 324.4 MB / 326.5 MB |
| `codex` | 31.89 ms | 85.48 ms | 49.6 MiB | 31.56 ms | 0.0 MB / 0.0 MB |
| `gemini` | 1030.72 ms | 1631.21 ms | 213.5 MiB | 1001.83 ms | 0.0 MB / 0.0 MB |
| `aider` | 554.48 ms | 870.78 ms | 75.8 MiB | 541.99 ms | 0.0 MB / 0.1 MB |

## Full warm and cold startup tables

### Warm startup median

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 0.95 ms | 0.93 ms | 14.16 ms | 13.09 ms |
| `opencode` | 70.02 ms | 71.69 ms | 113.66 ms | 122.80 ms |
| `claude` | 9.28 ms | 33.54 ms | 33.18 ms | 71.01 ms |
| `codex` | 31.89 ms | 32.57 ms | 85.48 ms | 87.92 ms |
| `gemini` | 1030.72 ms | 1033.65 ms | 1631.21 ms | 1884.01 ms |
| `aider` | 554.48 ms | 538.01 ms | 870.78 ms | 856.14 ms |

### Cold startup median

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 0.99 ms | 0.97 ms | 15.50 ms | 13.24 ms |
| `opencode` | 71.86 ms | 72.99 ms | 120.22 ms | 122.78 ms |
| `claude` | 10.01 ms | 35.47 ms | 31.78 ms | 66.53 ms |
| `codex` | 31.56 ms | 33.63 ms | 88.68 ms | 80.55 ms |
| `gemini` | 1001.83 ms | 1045.54 ms | 1686.88 ms | 1864.90 ms |
| `aider` | 541.99 ms | 550.90 ms | 879.52 ms | 714.84 ms |

### Installed footprint

| Tool | Version (Ubuntu) | Ubuntu binary | Ubuntu package | Version (Windows) | Windows binary | Windows package |
|---|---|---:|---:|---|---:|---:|
| `fcode` | 1.0.2 | 23.5 MB | 23.5 MB | 1.0.2 | 17.2 MB | 17.2 MB |
| `opencode` | opencode v2.6.4 | 270.5 MB | 270.5 MB | opencode v2.6.4 | 272.6 MB | 272.6 MB |
| `claude` | 2.1.353 (Claude Code) | 324.4 MB | 324.6 MB | 2.1.353 (Claude Code) | 326.5 MB | 653.2 MB |
| `codex` | codex-cli 0.179.0 | 0.0 MB | 432.9 MB | codex-cli 0.179.0 | 0.0 MB | 508.9 MB |
| `gemini` | 0.74.1 | 0.0 MB | 126.1 MB | 0.74.1 | 0.0 MB | 135.4 MB |
| `aider` | aider 0.86.2 | 0.0 MB | 649.2 MB | aider 0.86.2 | 0.1 MB | 607.8 MB |

These are single-process CLI measurements, not a claim that every feature has
the same latency.

## fcode internal metrics

| Metric | Ubuntu runner | Windows runner |
|---|---:|---:|
| Daemon RSS, idle | 13.4 MiB | N/A |
| Daemon RSS, 10 sessions | 13.7 MiB | N/A |
| Hash read, 20k lines | 1.02 ms | 1.06 ms |
| 200 atomic LINE#HASH edits | 2.71 ms | 4.00 ms |
| Hash edit throughput | 73,922 edits/s | 49,966 edits/s |
| Repository search median | 20.04 ms | 0.93 ms |
| In-process MCP dispatch median | 0.21 ms | N/A |
| SQLite WAL + sqlite-vec + FTS5 RRF (`k=60`) median | 1.48 ms | N/A |
| Hermes Harness-Bench | 7/7 (100.0%) in 5.20 ms | N/A |

The hybrid query used 1,000 indexed events and 100 samples with sqlite-vec
v0.1.9. The MCP figure used 500 in-process calls. No model inference is included
in daemon RSS or tool latency.

## Architecture and feature comparison

| Tool | Runtime | Surfaces | Provider catalog | Edit safety | Multi-agent / worktrees | Memory / MCP / ACP |
|---|---|---|---|---|---|---|
| **fcode** | Native Rust | CLI, TUI, Tauri v2 Desktop | 330+ (`/connect`), local probes, explicit allowlist | `LINE#HASH` anchors + checkpoints | Built-in `/swarm` + file locks | CoALA SQLite + MCP + ACP v1/v2 |
| **Claude Code** | Node.js | CLI, IDE extensions | Anthropic, Bedrock, Vertex, Foundry | String replace + checkpoints | Subagents / Agent Teams | CLAUDE.md + MCP |
| **OpenAI Codex** | Node / Rust + Desktop | CLI, Desktop, IDE | OpenAI + compatible | Patch apply + git diff | Cloud & local threads | AGENTS.md + MCP |
| **OpenCode** | Bun / Go | TUI, Desktop, CLI | `models.dev` (`/connect`) | Read/edit + diff | Subagents | LSP + MCP |
| **Cline** | TypeScript | VS Code sidebar | Major clouds + local | Search/replace diffs | Subtasks | Workspace rules + MCP |
| **Continue** | TypeScript | IDE extension + CLI | `config.yaml` providers | Autocomplete + apply | IDE agent mode | Context providers + MCP |
| **Zed Agent** | Native Rust | Built into Zed | Zed / BYOK / local | Editor buffer review | Editor threads | Zed context + ACP / MCP |
| **Gemini CLI** | Node.js | Terminal CLI | Google Gemini | Tool-driven edits / shell | Session workflows | MCP |
| **Aider** | Python CLI | Terminal CLI | LiteLLM | Search/replace + auto-commits | Single-agent repo map | Repo map (Python runtime) |

## Method and caveats

- Each tool ran in the same ephemeral GitHub-hosted CI job on the same OS and filesystem, inside an isolated temporary `HOME` / `USERPROFILE` directory. No developer workstation is involved.
- Warm startup uses 3 warmups and 10 runs; cold startup uses 5 runs with no warmup. Ubuntu uses hyperfine, Windows uses .NET `Stopwatch` with peak working-set polling.
- `peak_rss_bytes` is the peak RSS of the CLI `--version` process (on Windows, npm shims resolve to the real runtime entry point and thin launcher stubs are sampled across their child process tree), not a daemon idle-RSS claim.
- Missing tools are recorded honestly as `installed:false` / `N/A (not installed)` / `N/A (install failed)` in the JSON and tables; no marketing figure is substituted.
- Runners are shared, burstable cloud VMs. Absolute numbers move with runner generation; the paired same-runner comparison is the claim.
- Micro-benchmarks measure only the named code paths and exclude model inference latency.
