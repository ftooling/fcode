# Benchmarks and Standards

Measured numbers and pinned protocol versions.

## Environment

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-latest (GitHub-hosted)` | `windows-latest (GitHub-hosted)` |
| Platform | Linux x86_64 | Windows x64 |
| Rust | `rustc 1.100.1 (20ddd0171 2026-11-25)` | `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Timer | `hyperfine 2.0.0` | .NET `Stopwatch` |
| Generated at | 2026-12-23T17:46:35Z | 2026-12-23T17:54:00Z |

Raw JSON: `benchmarks/results.json` and `benchmarks/harness-bench-v1.0.6.json`,
recorded in CI
[run 51396888809](https://github.com/ftooling/fcode/actions/runs/51396888809).
Reproduce with `scripts/bench-compare.sh` and
`scripts/bench-compare-windows.ps1`.

These tables are historical v1.0.6 evidence and remain the latest committed
baseline until a maintainer manually dispatches
`.github/workflows/benchmarks.yml`, commits its rendered artifacts, and updates
the published benchmark pages from that rendered output to refresh
`benchmarks/results.json`.
The workflow now pins `jcode` v1.12.0, DeepSeek Harness (`dsh`) 0.4.0-rc.1,
Goose v1.64.0, Crush v1.2.1, and `pi` v1.12.0 alongside the existing tools,
verifies official checksums, and does not run curl-to-shell installers. The
next CI run emits schema 2 with interactive time to first input, idle PSS,
and PSS per additional session. See
[docs/BENCHMARKS.md](https://github.com/ftooling/fcode/blob/main/docs/BENCHMARKS.md)
for the eligibility table, license terms, and method limits.

`pingdotgg/t3code` (version 0.1.18, MIT) is pinned as a separate
`category: "control_plane"` record produced by the updated benchmark scripts
in a future run; it is not yet present in the committed schema 1
`results.json`; when recorded, it is excluded from
the single-binary agent CLI composite. It is an Electron and
Node.js/TypeScript orchestration UI and `t3` CLI over external agent CLIs and
ACP providers, not a standalone native agent loop. Attribution is factual only:
not affiliated with T3 Tools, Inc., no T3 branding. Its remote web/mobile UX
maturity and behavioral prompt evals are ahead of fcode's current local-first
surfaces; fcode's ecosystem is also smaller and newer than Claude Code, Codex
CLI, and OpenCode, and fcode is AGPL-3.0-or-later with a solo maintainer.

## Multi-competitor startup

Tools installed on both runners where available; unavailable cells are marked
`N/A (not installed)` / `N/A (install failed)` in the JSON and documentation tables.

| Tool | Ubuntu `--version` warm | Windows `--version` warm | Ubuntu peak RSS | Cold `--version` (Ubuntu) | Binary (Ubuntu / Windows) |
|---|---:|---:|---:|---:|---:|
| `fcode` | 1.27 ms | 30.92 ms | 4.1 MiB | 1.33 ms | 26.6 MB / 19.8 MB |
| `opencode` | 105.09 ms | 174.26 ms | 89.1 MiB | 103.21 ms | 270.5 MB / 272.6 MB |
| `claude` | 11.66 ms | 47.24 ms | 40.8 MiB | 11.46 ms | 326.4 MB / 328.5 MB |
| `codex` | 42.10 ms | 110.67 ms | 49.7 MiB | 42.40 ms | 0.0 MB / 0.0 MB |
| `gemini` | 1665.54 ms | 2424.75 ms | 213.6 MiB | 1661.34 ms | 0.0 MB / 0.0 MB |
| `aider` | 823.50 ms | 1202.65 ms | 75.8 MiB | 838.40 ms | 0.0 MB / 0.1 MB |

## Full warm and cold startup tables

### Warm startup median

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 1.27 ms | 1.26 ms | 30.92 ms | 31.04 ms |
| `opencode` | 105.09 ms | 104.13 ms | 174.26 ms | 156.02 ms |
| `claude` | 11.66 ms | 41.12 ms | 47.24 ms | 90.18 ms |
| `codex` | 42.10 ms | 42.19 ms | 110.67 ms | 110.54 ms |
| `gemini` | 1665.54 ms | 1711.92 ms | 2424.75 ms | 2438.70 ms |
| `aider` | 823.50 ms | 843.24 ms | 1202.65 ms | 1244.53 ms |

### Cold startup median

| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |
|---|---:|---:|---:|---:|
| `fcode` | 1.33 ms | 1.31 ms | 30.38 ms | 31.26 ms |
| `opencode` | 103.21 ms | 105.94 ms | 155.01 ms | 156.41 ms |
| `claude` | 11.46 ms | 41.15 ms | 47.28 ms | 88.64 ms |
| `codex` | 42.40 ms | 43.39 ms | 103.09 ms | 107.96 ms |
| `gemini` | 1661.34 ms | 1680.12 ms | 2433.10 ms | 2435.51 ms |
| `aider` | 838.40 ms | 842.56 ms | 1198.65 ms | 1220.17 ms |

## fcode internal metrics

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

Full methodology and caveats: [docs/BENCHMARKS.md](https://github.com/ftooling/fcode/blob/main/docs/BENCHMARKS.md).
A micro-benchmark is evidence for the named path only; it is not a product-wide
claim and does not include model inference.

## Standards

| Standard | Status |
|---|---|
| MCP `2026-07-28` | shipped, SHA-256 schema lock |
| ACP v1/v2 | shipped |
| OpenAPI 3.1 | served at `/openapi.json` |
| JSON Schema 2020-12 | shipped |
| OpenTelemetry `gen_ai.*` | shipped |
| DECSET 2026 synchronized output | shipped |
| SQLite WAL + FTS5 + sqlite-vec | shipped |
| CoALA memory | shipped |
| Landlock | shipped when available |
| Seatbelt / AppContainer | shipped for daemon shell commands with real escape tests |
