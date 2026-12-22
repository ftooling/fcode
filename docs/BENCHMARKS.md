# Benchmarks

Every number below was measured by `.github/workflows/benchmarks.yml` in the
same CI job on GitHub-hosted standard runners, inside an isolated temporary
`HOME` / `USERPROFILE` directory. `fcode` and every installable CLI competitor
were built/installed and measured together; unavailable tools are marked
`N/A (not installed)` or `N/A (install failed)` and never guessed.

This page publishes the recorded v1.0.5 run. Raw evidence: `benchmarks/results.json` (schema 1, release 1.0.5) and
`benchmarks/harness-bench-v1.0.5.json`, from [run 51123349979](https://github.com/ftooling/fcode/actions/runs/51123349979)
(commit `f720f8a`, 2026-12-22T17:35:56Z).

## Runners

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-latest (GitHub-hosted)` | `windows-latest (GitHub-hosted)` |
| Platform | Linux x86_64 | Windows x64 |
| Rust | `rustc 1.100.1 (20ddd0171 2026-11-25)` | `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Timer | `hyperfine 2.0.0` | .NET `Stopwatch` |
| Generated at | 2026-12-22T17:35:56Z | 2026-12-22T17:39:07Z |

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
| `fcode` | 1.29 ms | 1.28 ms | 15.69 ms | 15.57 ms |
| `opencode` | 107.24 ms | 106.43 ms | 111.40 ms | 112.55 ms |
| `claude` | 11.70 ms | 40.23 ms | 31.37 ms | 73.09 ms |
| `codex` | 41.83 ms | 41.94 ms | 82.84 ms | 82.87 ms |
| `gemini` | 1647.17 ms | 1646.71 ms | 1524.46 ms | 1509.87 ms |
| `aider` | 799.46 ms | 812.02 ms | 901.90 ms | 952.06 ms |

### Peak RSS for the `--version` probe (Windows sampled working set)

| Tool | Ubuntu `--version` peak RSS | Windows `--version` peak RSS |
|---|---:|---:|
| `fcode` | 4.2 MiB | 2.3 MiB |
| `opencode` | 89.1 MiB | 77.8 MiB |
| `claude` | 40.7 MiB | 8.1 MiB |
| `codex` | 49.7 MiB | 35.0 MiB |
| `gemini` | 213.7 MiB | 128.9 MiB |
| `aider` | 75.9 MiB | 86.1 MiB |

### Cold startup (no warmup, 5 runs; `--version` / `--help` median)

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 1.33 ms | 1.29 ms | 15.46 ms | 15.65 ms |
| `opencode` | 99.60 ms | 104.91 ms | 109.61 ms | 112.26 ms |
| `claude` | 11.71 ms | 42.93 ms | 30.66 ms | 68.38 ms |
| `codex` | 41.83 ms | 41.59 ms | 79.48 ms | 89.60 ms |
| `gemini` | 1676.78 ms | 1663.46 ms | 1537.37 ms | 1500.08 ms |
| `aider` | 829.89 ms | 812.51 ms | 851.24 ms | 935.96 ms |

### Installed footprint (binary / package)

| Tool | Version (Ubuntu) | Ubuntu binary | Ubuntu package | Version (Windows) | Windows binary | Windows package |
|---|---|---:|---:|---|---:|---:|
| `fcode` | 1.0.5 | 26.0 MB | 26.0 MB | 1.0.5 | 19.5 MB | 19.5 MB |
| `opencode` | opencode v2.6.4 | 270.5 MB | 270.5 MB | opencode v2.6.4 | 272.6 MB | 272.6 MB |
| `claude` | 2.1.355 (Claude Code) | 326.4 MB | 326.6 MB | 2.1.355 (Claude Code) | 328.4 MB | 657.1 MB |
| `codex` | codex-cli 0.179.0 | 0.0 MB | 432.9 MB | codex-cli 0.179.0 | 0.0 MB | 508.9 MB |
| `gemini` | 0.74.1 | 0.0 MB | 126.1 MB | 0.74.1 | 0.0 MB | 135.4 MB |
| `aider` | aider 0.86.2 | 0.0 MB | 649.2 MB | aider 0.86.2 | 0.1 MB | 607.8 MB |

## fcode internal metrics

Daemon RSS is read from `/proc/<pid>/status` (`VmRSS`) on Ubuntu with no model
inference running. The hybrid query uses 1,000 indexed events and 100 samples;
MCP uses 500 in-process `DuplexStream` calls.

| Metric | Ubuntu runner | Windows runner |
|---|---:|---:|
| Daemon RSS, idle | 14.7 MiB | N/A |
| Daemon RSS, 10 sessions | 15.2 MiB | N/A |
| Hash read, 20k lines | 2.14 ms | 1.54 ms |
| 200 atomic LINE#HASH edits | 4.51 ms | 6.08 ms |
| Hash edit throughput | 44,373 edits/s | 32,881 edits/s |
| Repository search median | 34.45 ms | 1.34 ms |
| In-process MCP dispatch median | 0.38 ms | N/A |
| SQLite WAL + sqlite-vec + FTS5 RRF (`k=60`) median | 2.75 ms | N/A |
| Hermes Harness-Bench | 7/7 (100.0%) in 5.32 ms | N/A |

Raw evidence: `benchmarks/harness-bench-v1.0.5.json`.

## Architecture and feature comparison

Each tool below solved part of the workflow well. This table compares runtime
architecture and shipped capabilities, checked against upstream documentation on
2026-12-22:

| Tool | Runtime | Surfaces | Provider routing | Edit model | Multi-agent / worktrees | Memory / MCP / ACP |
|---|---|---|---|---|---|---|
| **fcode** | Single native Rust workspace | CLI + Ratatui TUI + Tauri v2 Desktop | 330+ catalog (`/connect`), local probes, Vertex AI ADC, explicit allowlist | `LINE#HASH` atomic anchors + checkpoints | Built-in `/swarm` orchestrator, planner, critic, worktrees | CoALA SQLite/FTS5/vec + MCP client/server + ACP v1/v2 |
| **Claude Code** | Native binary (npm installer; no Node runtime) | CLI + IDE extensions + Desktop app | Anthropic + Bedrock / Vertex AI (ADC) / Foundry | String replace + rewind checkpoints | Subagents / Agent Teams | CLAUDE.md + MCP + Agent SDK (ACP via adapter) |
| **OpenAI Codex** | Rust native binary (npm wrapper) | CLI + Desktop app + IDE extension | OpenAI + Vertex AI (ADC) + Bedrock + custom Responses providers + local Ollama/LM Studio | Patch apply + git diff + sandbox | Subagents + cloud and local threads | AGENTS.md + MCP (ACP via adapter) |
| **OpenCode** | TypeScript (Bun) + Rust desktop | TUI + Desktop + CLI + IDE/ACP | `models.dev` catalog (`/connect`), local Ollama/LM Studio/vLLM, Vertex AI ADC | File read/edit + diff | Build/plan agents + subagents | AGENTS.md + LSP + MCP + ACP v1 |
| **Cline** | TypeScript (Node/Bun) | VS Code + JetBrains + CLI + Tauri desktop | Major clouds incl. Vertex AI + local Ollama/LM Studio | Diffs + checkpoints | Subtasks + multi-agent teams | `.clinerules` + skills + MCP + ACP |
| **Goose** | Rust core + Electron (TypeScript) desktop | CLI + Desktop + ACP server | 85+ providers incl. Vertex AI + local Ollama and in-process local | Approval modes + tool permissions | Subagents + recipes | `.goosehints` + MCP-native + ACP |
| **Continue** | TypeScript (repository read-only, final 2.0.0) | VS Code + JetBrains + CLI | Declarative `config.yaml` providers | Autocomplete + apply blocks | Agent mode in IDE + CLI | Context providers + MCP |
| **Zed Agent** | Native Rust editor | Built into Zed IDE | Zed/BYOK/local providers | Editor buffer edits + review | Agent threads in editor | Zed context + ACP / MCP |
| **Gemini CLI** | Node.js / TypeScript | Terminal CLI + ACP | Google Gemini + Vertex AI (ADC/key) | Tool-driven edits / shell | Session workflows | MCP + ACP |
| **Aider** | Python CLI | CLI terminal | LiteLLM 100+ providers | Search/replace + unified diffs + auto-commits | Architect/editor + repo map | Repo map only (no MCP/ACP) |

Notes: Continue's public repository is read-only after its final 2.0.0 release.
Claude Code and Codex expose ACP through external `claude-acp` and `codex-acp`
adapters; OpenCode, Cline, Goose, Gemini CLI, and fcode speak ACP natively. Only
fcode advertises both stable ACP v1 and preview v2.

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
