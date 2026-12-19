# Benchmarks and Standards

Measured numbers and pinned protocol versions.

## Environment

| Field | Ubuntu runner | Windows runner |
|---|---|---|
| Runner | `ubuntu-24.04` (GitHub-hosted) | `windows-latest` (GitHub-hosted) |
| Platform | Linux x86_64 | Windows x64 |
| Rust | rustc 1.100.1 | rustc 1.100.1 |
| Date | 2026-12-19 | 2026-12-19 |

Raw JSON: `benchmarks/results.json` and `benchmarks/harness-bench-v1.0.1.json`,
recorded in CI
[run 50414053062](https://github.com/ftooling/fcode/actions/runs/50414053062).
Reproduce with `scripts/bench-compare.sh`.

## Live competitor: opencode v2.6.4

Installed on both runners in the same job; `claude`, `codex`, `cline`,
`continue`, `zed`, and `aider` were not installed and are marked
`installed:false`.

| Command | fcode median | opencode median |
|---|---:|---:|
| `--version` (Ubuntu, warm) | **0.96 ms** | 92.96 ms |
| `--help` (Ubuntu, warm) | **0.90 ms** | 93.43 ms |
| `--version` (Windows) | **18.68 ms** | 119.48 ms |
| `--help` (Windows) | **18.32 ms** | 121.23 ms |

Peak RSS for the Ubuntu `--version` probe: **4.2 MiB** warm vs **88.7 MiB**.
Binary footprint: **23.3 MB** (Ubuntu) / **17.2 MB** (Windows) vs **270.5 MB** /
**272.6 MB**. Cold runs and every sample are in the JSON.

## fcode internal metrics

| Metric | Measured |
|---|---:|
| Daemon RSS idle (Ubuntu) | 13.6 MiB |
| Daemon RSS 10 sessions (Ubuntu) | 14.3 MiB |
| Hash read 20k lines (Ubuntu / Windows) | 1.51 ms / 1.28 ms |
| 200 atomic LINE#HASH edits (Ubuntu / Windows) | 3.86 ms / 4.44 ms |
| Hash edit throughput (Ubuntu / Windows) | 51,828 / 45,006 edits/s |
| Nucleo repo search (Ubuntu / Windows) | 26.57 ms / 1.31 ms |
| MCP DuplexStream dispatch median | 0.41 ms |
| Hybrid memory RRF k=60 median (1,000 events) | 2.74 ms |
| Hermes Harness-Bench | 7/7 (100.0%) in 4.09 ms |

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
