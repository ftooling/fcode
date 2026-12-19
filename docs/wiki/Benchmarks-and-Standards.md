# Benchmarks and Standards

Measured numbers and pinned protocol versions.

## Environment

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-latest (GitHub-hosted)` | `windows-latest (GitHub-hosted)` |
| Platform | Linux x86_64 | Windows x64 |
| Rust | `rustc 1.100.1 (20ddd0171 2026-11-25)` | `rustc 1.100.1 (20ddd0171 2026-11-25)` |
| Timer | `hyperfine 2.0.0` | .NET `Stopwatch` |
| Generated at | 2026-12-19T23:18:56Z | 2026-12-19T23:18:56Z |

Raw JSON: `benchmarks/results.json` and `benchmarks/harness-bench-v1.0.2.json`,
recorded in CI
[run 50552398228](https://github.com/ftooling/fcode/actions/runs/50552398228).
Reproduce with `scripts/bench-compare.sh` and
`scripts/bench-compare-windows.ps1`.

## Multi-competitor startup

Tools installed on both runners where available; unavailable cells are marked
`N/A (not installed)` / `N/A (install failed)` in the JSON and documentation tables.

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
