# Benchmarks

Every number on this page was measured in one CI job, from a release build of
the code in this repository on GitHub-hosted runners, inside an isolated
temporary `HOME` / `USERPROFILE` directory. Competitor numbers are measured
live only when the competitor binary was installed on the same runner in the
same job; absent tools are not guessed.

::: info Measurement vintage
Figures below were recorded on v1.0.1 (`benchmarks/results.json`) in CI
[run 50414053062](https://github.com/ftooling/fcode/actions/runs/50414053062)
on the runners below. No number on this page is projected.
:::

## Environment

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-24.04` (GitHub-hosted) | `windows-latest` (GitHub-hosted) |
| Platform | Linux x86_64 | Windows x64 |
| Rust | `rustc 1.100.1` | `rustc 1.100.1` |
| Timer | hyperfine 2.0.0 | .NET `Stopwatch` |
| Date | 2026-12-19 | 2026-12-19 |

Reproduce:

```bash
scripts/bench-compare.sh benchmarks/results.json
powershell -NoProfile -ExecutionPolicy Bypass -File scripts/bench-compare-windows.ps1 -BinDir target\release -OutPath benchmarks\results-windows.json
```

The Windows line mirrors the CI invocation in `.github/workflows/benchmarks.yml`;
run standalone, `scripts/bench-compare-windows.ps1` defaults `-OutPath` to
`benchmarks\results-windows.json`, and CI merges that file into the `windows`
block of `benchmarks/results.json`.

Raw evidence, including every sample: `benchmarks/results.json` and
`benchmarks/harness-bench-v1.0.1.json`.

## Live competitor comparison

`opencode v2.6.4` was installed on both runners in the same job. `claude`,
`codex`, `cline`, `continue`, `zed`, and `aider` were not installed and are
marked `installed:false` in the JSON.

Ubuntu warm startup, hyperfine 3 warmups / 10 runs:

| Command | fcode median | opencode median |
|---|---:|---:|
| `--version` | **0.96 ms** | 92.96 ms |
| `--help` | **0.90 ms** | 93.43 ms |

Windows medians, .NET `Stopwatch`:

| Command | fcode median | opencode median |
|---|---:|---:|
| `--version` | **18.68 ms** | 119.48 ms |
| `--help` | **18.32 ms** | 121.23 ms |

Peak RSS for the Ubuntu `--version` probe: **4.2 MiB** for fcode,
**88.7 MiB** for opencode.

Binary footprint: **23.3 MB** (Ubuntu) / **17.2 MB** (Windows) for fcode vs
**270.5 MB** / **272.6 MB** for opencode v2.6.4.

Cold process startup (no warmup, 5 runs) is also recorded in the JSON. These
are single-process CLI measurements, not a claim that every feature has the
same latency.

## fcode internal metrics

| Metric | Measured |
|---|---:|
| Daemon RSS, idle (Ubuntu) | **13.6 MiB** |
| Daemon RSS, 10 sessions (Ubuntu) | **14.3 MiB** |
| Hash read, 20k-line fixture (Ubuntu / Windows) | **1.51 ms** / 1.28 ms |
| 200 atomic LINE#HASH edits (Ubuntu / Windows) | **3.86 ms** / 4.44 ms |
| Hash edit throughput (Ubuntu / Windows) | **51,828 edits/s** / **45,006 edits/s** |
| Nucleo repository search median (Ubuntu / Windows) | 26.57 ms / 1.31 ms |
| In-process MCP DuplexStream dispatch, median | **0.41 ms** |
| SQLite WAL + sqlite-vec + FTS5 RRF (k=60), median | **2.74 ms** |
| Hermes Harness-Bench | **7/7 (100.0%)** in 4.09 ms |

The hybrid query used 1,000 indexed events and 100 samples with sqlite-vec
v0.1.9. The MCP figure used 500 in-process calls. No model inference is included
in daemon RSS or tool latency.

## Architecture and feature comparison

| Tool | Runtime | Surfaces | Provider catalog | Edit safety | Multi-agent / worktrees | Memory / MCP / ACP |
|---|---|---|---|---|---|---|
| **fcode** | Native Rust | CLI, TUI, Tauri v2 Desktop | 330 (`/connect`), local probes, explicit allowlist | `LINE#HASH` anchors + checkpoints | Built-in `/swarm` + file locks | CoALA SQLite + MCP + ACP v1/v2 |
| **Claude Code** | Node.js | CLI, IDE extensions | Anthropic, Bedrock, Vertex, Foundry | String replace + checkpoints | Subagents / Agent Teams | CLAUDE.md + MCP |
| **OpenAI Codex** | Node / Rust + Desktop | CLI, Desktop, IDE | OpenAI + compatible | Patch apply + git diff | Cloud & local threads | AGENTS.md + MCP |
| **OpenCode** | Bun / Go | TUI, Desktop, CLI | `models.dev` (`/connect`) | Read/edit + diff | Subagents | LSP + MCP |
| **Cline** | TypeScript | VS Code sidebar | Major clouds + local | Search/replace diffs | Subtasks | Workspace rules + MCP |
| **Continue** | TypeScript | IDE extension + CLI | `config.yaml` providers | Autocomplete + apply | IDE agent mode | Context providers + MCP |
| **Zed Agent** | Native Rust | Built into Zed | Zed / BYOK / local | Editor buffer review | Editor threads | Zed context + ACP / MCP |
| **Aider** | Python CLI | Terminal CLI | LiteLLM | Search/replace + auto-commits | Single-agent repo map | Repo map (Python runtime) |

## Method and caveats

- Each OS comparison ran both tools on the same ephemeral GitHub-hosted
  runner, same OS and filesystem, inside the same CI job. No developer
  workstation is involved.
- Hyperfine's medians and the JSON's full statistics (median, mean, p95, max,
  stddev, peak RSS) come from the raw samples; the Windows harness records
  .NET `Stopwatch` medians.
- `fcode doctor` intentionally returns non-zero when a provider key is missing,
  so startup benchmarks record latency, not a pass verdict.
- Missing competitors (`claude`, `codex`, `cline`, `continue`, `zed`, `aider`)
  are reported as `installed:false`. They are never inferred from published
  marketing numbers.
- A micro-benchmark on a shared cloud runner is not a product-wide benchmark.
  It is evidence for the paths it names, and nothing more.
