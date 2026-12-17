# Benchmarks

Every number on this page was measured on the same host, from a release build of
the code in this repository inside an isolated temporary `HOME` / `XDG` directory.
Competitor numbers are measured live only when the competitor binary was actually
installed; absent tools are not guessed.

::: info Measurement vintage
Figures below were recorded on v1.0.0 (`benchmarks/results-v1.0.0.json`) from a
release build on the host below. No number on this page is projected.
:::

## Environment

| Field | Value |
|---|---|
| Release | fcode v1.0.0 |
| OS | Linux 6.18.58.1-microsoft-standard-WSL2 x86_64 |
| CPU | AMD Ryzen 5 3550H with Radeon Vega Mobile Gfx, 6 cores |
| Memory | 7.8 GiB |
| Rust | `rustc 1.100.1` |
| Hyperfine | 2.0.0 |
| Date | 2026-12-17 |

Reproduce:

```bash
scripts/bench-compare.sh benchmarks/results-v1.0.0.json
```

Raw evidence, including every sample: `benchmarks/results-v1.0.0.json` and
`benchmarks/harness-bench-v1.0.0.json`.

## Live competitor comparison

`opencode v2.5.1` was installed on this exact host. `claude`, `codex`, `cline`,
`continue`, `zed`, and `aider` were not installed and are marked
`installed:false` in the JSON.

Warm startup, hyperfine 3 warmups / 10 runs:

| Command | fcode median | fcode p95 | opencode median | opencode p95 |
|---|---:|---:|---:|---:|
| `--version` | **3.39 ms** | 4.11 ms | 222.06 ms | 243.17 ms |
| `--help` | **3.21 ms** | 3.63 ms | 151.02 ms | 158.27 ms |

Peak RSS for the version probe: **4.12 MB** for fcode, **88.04 MB** for opencode.

Installed binary footprint: **22.1 MiB** for fcode, **261.6 MiB** for
opencode v2.5.1.

Cold process (no warmup, 5 runs) is also recorded in the JSON. These are
single-process CLI measurements, not a claim that every feature has the same
latency.

## fcode internal metrics

| Metric | Measured |
|---|---:|
| Daemon RSS, idle | **13.2 MiB** |
| Daemon RSS, 1 session | **13.9 MiB** |
| Daemon RSS, 5 sessions | **13.9 MiB** |
| Daemon RSS, 10 sessions | **13.9 MiB** |
| Hash read, 20k-line fixture | **2.80 ms** |
| 200 atomic LINE#HASH edits | **48.96 ms** |
| Hash edit throughput | **4,085 edits/s** |
| Nucleo repository search median | **84.2 ms** |
| In-process MCP DuplexStream dispatch, median | **0.77 ms** |
| MCP dispatch p95 | **0.96 ms** |
| SQLite WAL + sqlite-vec + FTS5 RRF (k=60), median | **4.33 ms** |
| Hybrid memory p95 | **4.78 ms** |
| Hermes Harness-Bench | **7/7 (100.0%)** in 375.29 ms |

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
| **Aider** | Python CLI | Terminal CLI | LiteLLM | Search/replace + auto-commits | Single-agent repo map | Repo map (Python runtime) |

## Method and caveats

- Both clients ran on the same machine, same OS, same filesystem, in the same
  session. No container or VM comparison is involved.
- Hyperfine's p95 is computed as nearest-rank from the raw samples; the JSON
  includes median, mean, p95, max, stddev and peak RSS.
- `fcode doctor` intentionally returns non-zero when a provider key is missing,
  so startup benchmarks record latency, not a pass verdict.
- Missing competitors (`claude`, `codex`, `cline`, `continue`, `zed`, `aider`)
  are reported as `installed:false`. They are never inferred from published
  marketing numbers.
- A local micro-benchmark is not a product-wide benchmark. It is evidence for the
  paths it names, and nothing more.
