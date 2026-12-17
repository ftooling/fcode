# Benchmarks and Standards

Measured numbers and pinned protocol versions.

## Environment

| Field | Value |
|---|---|
| Release | fcode v1.0.0 |
| OS | Linux 6.18.58.1-microsoft-standard-WSL2 x86_64 |
| CPU | AMD Ryzen 5 3550H, 6 cores |
| Memory | 7.8 GiB |
| Rust | rustc 1.100.1 |
| Date | 2026-12-17 |

Raw JSON: `benchmarks/results-v1.0.0.json` and `benchmarks/harness-bench-v1.0.0.json`. Reproduce with
`scripts/bench-compare.sh`.

## Live competitor: opencode v2.5.1

Installed on this exact host; `claude`, `codex`, `cline`, `continue`, `zed`, and
`aider` were not installed and are marked `installed:false`.

| Warm command | fcode median | opencode median | fcode peak RSS | opencode peak RSS |
|---|---:|---:|---:|---:|
| `--version` | **3.39 ms** | 222.06 ms | **4.12 MB** | 88.04 MB |
| `--help` | **3.21 ms** | 151.02 ms | **4.24 MB** | 88.03 MB |

Binary footprint: **22.1 MiB** vs **261.6 MiB**. p95, cold runs, and every
sample are in the JSON.

## fcode internal metrics

| Metric | Measured |
|---|---:|
| Daemon RSS idle | 13.2 MiB |
| Daemon RSS 10 sessions | 13.9 MiB |
| Hash read 20k lines | 2.80 ms |
| 200 atomic LINE#HASH edits | 48.96 ms |
| Hash edit throughput | 4,085 edits/s |
| Nucleo repo search | 84.2 ms |
| MCP DuplexStream dispatch median | 0.77 ms |
| Hybrid memory RRF k=60 median | 4.33 ms |
| Hermes Harness-Bench | 7/7 (100.0%) |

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
