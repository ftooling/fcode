# Benchmarks and Standards

Measured numbers and pinned protocol versions.

## Environment

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-latest (GitHub-hosted)` | `windows-latest (GitHub-hosted)` |
| Platform | Linux x86_64 | Windows x64 |
| Rust | `rustc 1.100.1 (20ddd0171 2026-11-25)` | `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Timer | `hyperfine 2.0.0` | .NET `Stopwatch` |
| Generated at | 2026-12-19T20:54:06Z | 2026-12-19T20:54:06Z |

Raw JSON: `benchmarks/results.json` and `benchmarks/harness-bench-v1.0.2.json`,
recorded in CI
[run 50538051280](https://github.com/ftooling/fcode/actions/runs/50538051280).
Reproduce with `scripts/bench-compare.sh` and
`scripts/bench-compare-windows.ps1`.

## Multi-competitor startup

Tools installed on both runners where available; unavailable cells are marked
`N/A (not installed)` / `N/A (install failed)` in the JSON and documentation tables.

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
| Seatbelt / AppContainer | fail closed; not wired |
