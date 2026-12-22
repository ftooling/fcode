# Benchmarks

Every number on this page was measured in one CI job, from a release build of
the code in this repository on GitHub-hosted runners, inside an isolated
temporary `HOME` / `USERPROFILE` directory. `fcode` and every installable CLI
competitor were measured together; unavailable tools are marked
`N/A (not installed)` or `N/A (install failed)` and never guessed.

::: info Measurement vintage
v1.0.5 is backed by a fresh CI benchmark run. Figures below were recorded on
v1.0.5 (`benchmarks/results.json`) in CI
[run 51123349979](https://github.com/ftooling/fcode/actions/runs/51123349979)
on the runners below. No number on this page is projected.
:::

## Environment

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

Raw evidence, including every sample: `benchmarks/results.json` and
`benchmarks/harness-bench-v1.0.5.json`.

## Multi-competitor startup and footprint

`opencode`, `claude`, `codex`, `gemini`, and `aider` are installed on the
runner in the same job where available. Warm startup uses hyperfine on Ubuntu
(3 warmups / 10 runs) and .NET `Stopwatch` on Windows; cold startup uses 5
runs with no warmup.

| Tool | Ubuntu `--version` warm | Windows `--version` warm | Ubuntu peak RSS | Cold `--version` (Ubuntu) | Binary (Ubuntu / Windows) |
|---|---:|---:|---:|---:|---:|
| `fcode` | 1.29 ms | 15.69 ms | 4.2 MiB | 1.33 ms | 26.0 MB / 19.5 MB |
| `opencode` | 107.24 ms | 111.40 ms | 89.1 MiB | 99.60 ms | 270.5 MB / 272.6 MB |
| `claude` | 11.70 ms | 31.37 ms | 40.7 MiB | 11.71 ms | 326.4 MB / 328.4 MB |
| `codex` | 41.83 ms | 82.84 ms | 49.7 MiB | 41.83 ms | 0.0 MB / 0.0 MB |
| `gemini` | 1647.17 ms | 1524.46 ms | 213.7 MiB | 1676.78 ms | 0.0 MB / 0.0 MB |
| `aider` | 799.46 ms | 901.90 ms | 75.9 MiB | 829.89 ms | 0.0 MB / 0.1 MB |

## Full warm and cold startup tables

### Warm startup median

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 1.29 ms | 1.28 ms | 15.69 ms | 15.57 ms |
| `opencode` | 107.24 ms | 106.43 ms | 111.40 ms | 112.55 ms |
| `claude` | 11.70 ms | 40.23 ms | 31.37 ms | 73.09 ms |
| `codex` | 41.83 ms | 41.94 ms | 82.84 ms | 82.87 ms |
| `gemini` | 1647.17 ms | 1646.71 ms | 1524.46 ms | 1509.87 ms |
| `aider` | 799.46 ms | 812.02 ms | 901.90 ms | 952.06 ms |

### Cold startup median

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

These are single-process CLI measurements, not a claim that every feature has
the same latency.

## fcode internal metrics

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

- Measured CLI versions are the 2026-12-22 v1.0.5 evidence above (`opencode`
  v2.6.4, Claude Code 2.1.355, Codex CLI 0.179.0, Gemini CLI 0.74.1, Aider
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
