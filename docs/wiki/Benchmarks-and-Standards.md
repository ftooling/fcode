# Benchmarks and Standards

Measured numbers and pinned protocol versions.

## Environment

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-latest (GitHub-hosted)` | `windows-latest (GitHub-hosted)` |
| Platform | Linux x86_64 | Windows x64 |
| Rust | `rustc 1.100.1 (20ddd0171 2026-11-25)` | `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Timer | `hyperfine 2.0.0` | .NET `Stopwatch` |
| Generated at | 2026-12-22T17:35:56Z | 2026-12-22T17:39:07Z |

Raw JSON: `benchmarks/results.json` and `benchmarks/harness-bench-v1.0.5.json`,
recorded in CI
[run 51123349979](https://github.com/ftooling/fcode/actions/runs/51123349979).
Reproduce with `scripts/bench-compare.sh` and
`scripts/bench-compare-windows.ps1`.

## Multi-competitor startup

Tools installed on both runners where available; unavailable cells are marked
`N/A (not installed)` / `N/A (install failed)` in the JSON and documentation tables.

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
