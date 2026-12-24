# Benchmarks

Every number below was measured by `.github/workflows/benchmarks.yml` in the
same CI job on GitHub-hosted standard runners, inside an isolated temporary
`HOME` / `USERPROFILE` directory. `fcode` and every installable CLI competitor
were built/installed and measured together; unavailable tools are marked
`N/A (not installed)` or `N/A (install failed)` and never guessed.

This page publishes the recorded v1.0.6 run. Raw evidence: `benchmarks/results.json` (schema 1, release 1.0.6) and
`benchmarks/harness-bench-v1.0.6.json`, from [run 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809)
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

Tools measured on both runners where installable: `fcode`, `opencode v2.6.4`,
`claude` (`@anthropic-ai/claude-code`), `codex` (`@openai/codex`), `gemini`
(`@google/gemini-cli`), and `aider` (`aider-chat` in an isolated Python venv).
Any cell marked `N/A (not installed)` or `N/A (install failed)` means the official
package could not be measured on that runner in this run.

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
