# ADR-0011: CoALA hybrid memory, append-only oplog, and local telemetry store

- Status: Accepted
- Date: 2026-12-17
- Version: v1.0.1
- License: AGPL-3.0-or-later
- Author: Furkan Köykıran

## Context

`fcode` needs durable workspace memory and searchable session history without external databases, Python embedding pipelines, or background daemons. It also needs local usage accounting (`gen_ai.*`) that never phones home or persists raw secrets.

## Decision

Isolate persistence and retrieval in `crates/fcode-memory`:

- **Embedded SQLite WAL (`MemoryStore`):** Uses bundled `rusqlite` in WAL mode with `FTS5` lexical indexing and `sqlite-vec` (`EMBEDDING_DIM = 384`) vector similarity inside a single process binary.
- **Deterministic hybrid ranking (`rrf_fuse`):** Merges lexical (`SearchHit`) and semantic (`VectorHit`) candidates using Reciprocal Rank Fusion (`RRF_K = 60`) over normalized searchable text (`fts_query`, `searchable_text`).
- **CoALA memory model & oplog (`MemoryLayer`, `OplogEntry`, `MemorySnapshot`):** Organizes records into `working`, `episodic`, `semantic`, and `procedural` layers backed by an append-only operation log and frozen snapshots.
- **Local telemetry accounting (`TelemetryStore`):** Records local `gen_ai.*` span counters and cost estimates (`TelemetrySpanRecord`, `ModelUsageRow`) on disk for `/usage` without enabling network egress by default.

## Consequences

- Zero external database or Python runtime dependencies across Linux, macOS, and Windows.
- Hybrid lexical + vector retrieval completes in low single-digit milliseconds per query against thousands of journal events.
- History remains inspectable, deterministic, and strictly local unless optional OTLP export is explicitly opted in.
