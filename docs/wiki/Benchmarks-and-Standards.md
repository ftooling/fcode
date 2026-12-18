# Benchmarks and Standards

Measured numbers and pinned protocol versions.

## Environment

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-24.04` (GitHub-hosted) | `windows-latest` (GitHub-hosted) |
| Platform | Linux x86_64 | Windows x64 |
| Rust | rustc 1.100.1 | rustc 1.100.1 |
| Date | 2026-12-18 | 2026-12-18 |

Raw JSON: `benchmarks/results.json` and `benchmarks/harness-bench-v1.0.1.json`,
recorded in CI
[run 50351011986](https://github.com/ftooling/fcode/actions/runs/50351011986).
Reproduce with `scripts/bench-compare.sh`.

## Live competitor: opencode v2.6.4

Installed on both runners in the same job; `claude`, `codex`, `cline`,
`continue`, `zed`, and `aider` were not installed and are marked
`installed:false`.

| Command | fcode median | opencode median |
|---|---:|---:|
| `--version` (Ubuntu, warm) | **1.36 ms** | 102.16 ms |
| `--help` (Ubuntu, warm) | **1.35 ms** | 103.11 ms |
| `--version` (Windows) | **7.15 ms** | 111.82 ms |
| `--help` (Windows) | **7.11 ms** | 114.20 ms |

Peak RSS for the Ubuntu `--version` probe: **4.0 MiB** warm vs **88.9 MiB**.
Binary footprint: **23.2 MB** (Ubuntu) / **17.0 MB** (Windows) vs **270.5 MB** /
**272.6 MB**. Cold runs and every sample are in the JSON.

## fcode internal metrics

| Metric | Measured |
|---|---:|
| Daemon RSS idle (Ubuntu) | 13.5 MiB |
| Daemon RSS 10 sessions (Ubuntu) | 14.2 MiB |
| Hash read 20k lines (Ubuntu / Windows) | 1.90 ms / 1.38 ms |
| 200 atomic LINE#HASH edits (Ubuntu / Windows) | 4.83 ms / 4.18 ms |
| Hash edit throughput (Ubuntu / Windows) | 41,443 / 47,826 edits/s |
| Nucleo repo search (Ubuntu / Windows) | 28.27 ms / 1.27 ms |
| MCP DuplexStream dispatch median | 0.44 ms |
| Hybrid memory RRF k=60 median (1,000 events) | 2.94 ms |
| Hermes Harness-Bench | 7/7 (100.0%) in 4.65 ms |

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
