# Benchmarks

Every number on this page was measured in one CI job, from a release build of
the code in this repository on GitHub-hosted runners, inside an isolated
temporary `HOME` / `USERPROFILE` directory. `fcode` and every installable CLI
competitor were measured together; unavailable tools are marked
`N/A (not installed)` or `N/A (install failed)` and never guessed.

::: info Measurement vintage
v1.0.5 carries the recorded v1.0.2 evidence forward without claiming a new run.
Figures below were recorded on v1.0.2 (`benchmarks/results.json`) in CI
[run 50552398228](https://github.com/ftooling/fcode/actions/runs/50552398228)
on the runners below. No number on this page is projected.
:::

## Environment

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-latest (GitHub-hosted)` | `windows-latest (GitHub-hosted)` |
| Platform | Linux x86_64 | Windows x64 |
| Rust | `rustc 1.100.1 (20ddd0171 2026-11-25)` | `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Timer | `hyperfine 2.0.0` | .NET `Stopwatch` |
| Generated at | 2026-12-19T23:18:56Z | 2026-12-19T23:18:56Z |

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
| `fcode` | 1.10 ms | 31.27 ms | 4.1 MiB | 1.03 ms | 23.5 MB / 17.2 MB |
| `opencode` | 81.50 ms | 196.18 ms | 88.9 MiB | 79.88 ms | 270.5 MB / 272.6 MB |
| `claude` | 10.39 ms | 62.34 ms | 40.2 MiB | 9.45 ms | 324.4 MB / 326.5 MB |
| `codex` | 36.83 ms | 115.63 ms | 48.9 MiB | 34.74 ms | 0.0 MB / 0.0 MB |
| `gemini` | 1291.13 ms | 2642.90 ms | 211.4 MiB | 1244.44 ms | 0.0 MB / 0.0 MB |
| `aider` | 613.87 ms | 1308.44 ms | 75.8 MiB | 615.78 ms | 0.0 MB / 0.1 MB |

## Full warm and cold startup tables

### Warm startup median

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 1.10 ms | 1.01 ms | 31.27 ms | 31.29 ms |
| `opencode` | 81.50 ms | 85.04 ms | 196.18 ms | 191.30 ms |
| `claude` | 10.39 ms | 35.80 ms | 62.34 ms | 122.94 ms |
| `codex` | 36.83 ms | 37.15 ms | 115.63 ms | 110.80 ms |
| `gemini` | 1291.13 ms | 1242.84 ms | 2642.90 ms | 2661.53 ms |
| `aider` | 613.87 ms | 627.22 ms | 1308.44 ms | 1381.21 ms |

### Cold startup median

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 1.03 ms | 1.06 ms | 31.32 ms | 31.29 ms |
| `opencode` | 79.88 ms | 77.75 ms | 186.37 ms | 190.93 ms |
| `claude` | 9.45 ms | 34.82 ms | 53.67 ms | 105.96 ms |
| `codex` | 34.74 ms | 36.78 ms | 124.26 ms | 109.47 ms |
| `gemini` | 1244.44 ms | 1251.39 ms | 2632.72 ms | 2645.44 ms |
| `aider` | 615.78 ms | 626.74 ms | 1309.13 ms | 1329.73 ms |

### Installed footprint (binary / package)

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
| Daemon RSS, idle | 13.6 MiB | N/A |
| Daemon RSS, 10 sessions | 14.3 MiB | N/A |
| Hash read, 20k lines | 1.43 ms | 1.74 ms |
| 200 atomic LINE#HASH edits | 3.50 ms | 5.93 ms |
| Hash edit throughput | 57,201 edits/s | 33,720 edits/s |
| Repository search median | 24.44 ms | 2.06 ms |
| In-process MCP dispatch median | 0.33 ms | N/A |
| SQLite WAL + sqlite-vec + FTS5 RRF (`k=60`) median | 2.18 ms | N/A |
| Hermes Harness-Bench | 7/7 (100.0%) in 4.63 ms | N/A |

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
| **Cline** | TypeScript (Node/Bun) | VS Code, JetBrains, CLI, Tauri desktop | Major clouds incl. Vertex AI + local Ollama/LM Studio | Diffs + checkpoints | Subtasks + multi-agent teams | `.clinerules` + skills + MCP + ACP |
| **Goose** | Rust core + Electron (TypeScript) desktop | CLI, Desktop, ACP server | 85+ providers incl. Vertex AI, local Ollama/in-process local | Approval modes + tool permissions | Subagents + recipes | `.goosehints` + MCP-native + ACP |
| **Continue** | TypeScript (repo read-only, final 2.0.0) | VS Code, JetBrains, CLI | `config.yaml` providers | Autocomplete + apply | IDE agent mode + CLI | Context providers + MCP |
| **Zed Agent** | Native Rust | Built into Zed | Zed / BYOK / local | Editor buffer review | Editor threads + ACP clients | Zed context + MCP + ACP |
| **Gemini CLI** | Node.js / TypeScript | Terminal CLI, ACP | Google Gemini + Vertex AI (ADC/key) | Tool-driven edits / shell | Session workflows | MCP + ACP |
| **Aider** | Python CLI | Terminal CLI | LiteLLM | Search/replace + auto-commits | Architect/editor + repo map | Repo map only (no MCP/ACP) |

Notes on this table, checked against upstream documentation and public
repositories on 2026-12-22:

- Measured CLI versions are the 2026-12-19 v1.0.2 evidence above (`opencode`
  v2.6.4, Claude Code 2.1.353, Codex CLI 0.179.0, Gemini CLI 0.74.1, Aider
  0.86.2). Current releases move often; the paired same-runner numbers stay the
  benchmark claim. A `0.0 MB` binary cell is a thin launcher or npm shim; the
  runtime lives in the installed package tree shown in the footprint table.
- Continue's public repository is read-only after its final 2.0.0 release.
- Claude Code and Codex expose ACP through the external `claude-acp` and
  `codex-acp` adapters; OpenCode, Cline, Goose, Gemini CLI, and fcode speak ACP
  natively. Only fcode advertises both stable ACP v1 and preview v2.
- Claude Code's installed binary no longer invokes Node.js; Node.js is only
  needed for the legacy npm install path.
- OpenCode V2 uses a TypeScript server and Bun tooling with a Rust desktop
  client; its Rust CLI/TUI (`opencode-native`) is not shipped yet.

## Method and caveats

- Each tool ran in the same ephemeral GitHub-hosted CI job on the same OS and filesystem, inside an isolated temporary `HOME` / `USERPROFILE` directory. No developer workstation is involved.
- Warm startup uses 3 warmups and 10 runs; cold startup uses 5 runs with no warmup. Ubuntu uses hyperfine, Windows uses .NET `Stopwatch` with peak working-set polling.
- `peak_rss_bytes` is the peak RSS of the CLI `--version` process (on Windows, npm shims resolve to the real runtime entry point and thin launcher stubs are sampled across their child process tree), not a daemon idle-RSS claim.
- Missing tools are recorded honestly as `installed:false` / `N/A (not installed)` / `N/A (install failed)` in the JSON and tables; no marketing figure is substituted.
- Runners are shared, burstable cloud VMs. Absolute numbers move with runner generation; the paired same-runner comparison is the claim.
- Micro-benchmarks measure only the named code paths and exclude model inference latency.
