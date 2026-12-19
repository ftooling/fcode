# Benchmarks

Every number below was measured by `.github/workflows/benchmarks.yml` in the
same CI job on GitHub-hosted standard runners, inside an isolated temporary
`HOME` / `USERPROFILE` directory. `fcode` and every installable CLI competitor
were built/installed and measured together; unavailable tools are marked
`N/A (not installed)` or `N/A (install failed)` and never guessed.

Raw evidence: `benchmarks/results.json` (schema 1, release 1.0.2) and
`benchmarks/harness-bench-v1.0.2.json`, from [run 50538051280](https://github.com/ftooling/fcode/actions/runs/50538051280)
(commit `f64ed4f`, 2026-12-19T20:54:06Z).

## Runners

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

The Windows line mirrors the CI invocation in `.github/workflows/benchmarks.yml`.

## Multi-competitor comparison

Tools measured on both runners where installable: `fcode`, `opencode v2.6.4`,
`claude` (`@anthropic-ai/claude-code`), `codex` (`@openai/codex`), `gemini`
(`@google/gemini-cli`), and `aider` (`aider-chat` in an isolated Python venv).
Any cell marked `N/A (not installed)` or `N/A (install failed)` means the official
package could not be measured on that runner in this run.

### Warm startup (`--version` / `--help` median)

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 0.95 ms | 0.93 ms | 14.16 ms | 13.09 ms |
| `opencode` | 70.02 ms | 71.69 ms | 113.66 ms | 122.80 ms |
| `claude` | 9.28 ms | 33.54 ms | 33.18 ms | 71.01 ms |
| `codex` | 31.89 ms | 32.57 ms | 85.48 ms | 87.92 ms |
| `gemini` | 1030.72 ms | 1033.65 ms | 1631.21 ms | 1884.01 ms |
| `aider` | 554.48 ms | 538.01 ms | 870.78 ms | 856.14 ms |

### Peak RSS for the `--version` probe

| Tool | Ubuntu `--version` peak RSS | Windows `--version` peak RSS |
|---|---:|---:|
| `fcode` | 4.1 MiB | 4.9 MiB |
| `opencode` | 89.0 MiB | 80.0 MiB |
| `claude` | 40.3 MiB | 19.6 MiB |
| `codex` | 49.6 MiB | 35.1 MiB |
| `gemini` | 213.5 MiB | 129.1 MiB |
| `aider` | 75.8 MiB | 86.1 MiB |

### Cold startup (no warmup, 5 runs; `--version` / `--help` median)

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

## fcode internal metrics

Daemon RSS is read from `/proc/<pid>/status` (`VmRSS`) on Ubuntu with no model
inference running. The hybrid query uses 1,000 indexed events and 100 samples;
MCP uses 500 in-process `DuplexStream` calls.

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

Raw evidence: `benchmarks/harness-bench-v1.0.2.json`.

## Architecture and feature comparison

Each tool below solved part of the workflow well. This table compares runtime
architecture and shipped capabilities:

| Tool | Runtime | Surfaces | Provider routing | Edit model | Multi-agent / worktrees | Memory / MCP / ACP |
|---|---|---|---|---|---|---|
| **fcode** | Single native Rust workspace | CLI + Ratatui TUI + Tauri v2 Desktop | 330+ catalog (`/connect`), local probes, explicit allowlist | `LINE#HASH` atomic anchors + checkpoints | Built-in `/swarm` orchestrator, planner, critic, worktrees | CoALA SQLite/FTS5/vec + MCP + ACP v1/v2 |
| **Claude Code** | Node.js / npm runtime | CLI / TUI + IDE extensions | Anthropic + Bedrock/Vertex/Foundry | String-replace + checkpoints | Subagents / Agent Teams | CLAUDE.md + MCP |
| **OpenAI Codex** | Node / Rust CLI + desktop app | CLI + Codex Desktop + IDE | OpenAI + compatible providers | Patch apply + git diff | Cloud & local task threads | AGENTS.md + MCP |
| **OpenCode** | Bun / Go binary | TUI + Desktop + CLI | `models.dev` catalog (`/connect`) | File read/edit + diff | Subagents | LSP + MCP |
| **Cline** | TypeScript VS Code extension | IDE sidebar | OpenAI/Anthropic/local/OpenRouter | Search/replace diffs in editor | Subtask delegation | Workspace rules + MCP |
| **Continue** | TypeScript IDE extension + CLI | IDE chat/edit + CLI | Declarative `config.yaml` providers | Autocomplete + apply blocks | Agent mode in IDE | Context providers + MCP |
| **Zed Agent** | Native Rust editor | Built into Zed IDE | Zed/BYOK/local providers | Editor buffer edits + review | Agent threads in editor | Zed context + ACP / MCP |
| **Gemini CLI** | Node.js CLI | Terminal CLI | Google Gemini | Tool-driven edits / shell | Session workflows | MCP |
| **Aider** | Python CLI | CLI terminal | LiteLLM 100+ providers | Search/replace + unified diffs + auto-commits | Single-agent repo map | Repo map; Python deps |

Where `fcode` focuses its engineering: zero Python or Node runtime, sub-2 ms CLI
startup, shared event-sourced SQLite journal across TUI and Desktop, hash-anchored
edits that reject stale writes, and built-in worktree `/swarm` coordination.

## Method and caveats

- Each tool ran in the same ephemeral GitHub-hosted CI job on the same OS and filesystem, inside an isolated temporary `HOME` / `USERPROFILE` directory. No developer workstation is involved.
- Warm startup uses 3 warmups and 10 runs; cold startup uses 5 runs with no warmup. Ubuntu uses hyperfine, Windows uses .NET `Stopwatch` with peak working-set polling.
- `peak_rss_bytes` is the peak RSS of the CLI `--version` process (on Windows, npm shims resolve to the real runtime entry point and thin launcher stubs are sampled across their child process tree), not a daemon idle-RSS claim.
- Missing tools are recorded honestly as `installed:false` / `N/A (not installed)` / `N/A (install failed)` in the JSON and tables; no marketing figure is substituted.
- Runners are shared, burstable cloud VMs. Absolute numbers move with runner generation; the paired same-runner comparison is the claim.
- Micro-benchmarks measure only the named code paths and exclude model inference latency.
