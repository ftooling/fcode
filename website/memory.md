---
description: "Learn how fcode keeps every session in a local database log, builds searchable memory on top and lets you inspect it from the CLI or app."
tagline: "How fcode stores sessions and memory, searches them and lets you inspect them."
---

# Memory

Status: v1.0.10. fcode keeps the append-only **session journal** (the source of
truth for every turn) and the **CoALA memory** layers on top of it in a local
SQLite database, in WAL mode under the daemon's data directory. A local SQLite
**`TelemetryStore`** sits alongside them.

## The four layers

| Layer | Holds |
|---|---|
| `working` | short-lived state for the current task |
| `episodic` | what happened: prior runs, outcomes, evidence |
| `semantic` | durable facts about the codebase and its contracts |
| `procedural` | how to work here: commands, conventions, recipes |

Items are written through an append-only oplog with frozen snapshots, so a memory
can be inspected and audited rather than silently overwritten.

## Search substrate

- **FTS5** indexes user, assistant, tool, and error text from the journal.
- **sqlite-vec** stores 384-dimensional embeddings.
- **Reciprocal rank fusion (RRF)** merges the FTS and vector ranks into one
  result list.

Embedding generation is a separate concern: the store accepts vectors and runs
hybrid retrieval without a Python dependency. Journal search (`memory search`)
returns the matching events with their session id; memory search returns items
from the layers.

## CLI

```bash
# remember something in the semantic layer (the default)
fcode memory remember "The health check lives in crates/api/src/health.rs"

# choose a layer explicitly
fcode memory remember --layer procedural "Run `just ci` before opening a PR"

# search the journal and memory
fcode memory search "health check"

# list a layer (default: semantic, up to 200 items)
fcode memory list
fcode memory list episodic

# inspect one item across all four layers
fcode memory inspect 019b3f2c-...

# destructive: refuses to run without --yes
fcode memory prune --layer working --yes
```

Subcommands: `remember`, `search`, `list`, `inspect`, `prune`. `prune` defaults to
the `working` layer and fails closed with
`refusing to delete '<layer>' memory without --yes`.

## TUI and desktop

```text
/memory remember <text>     store in the semantic layer
/memory search <query>      journal and memory hits in the overlay
/memory list                open the CoALA memory overlay
/memory prune               points at the CLI command; it never deletes silently
```

The desktop's **Memory** inspector tab shows layer items and search results for
the active workspace; `/memory` switches to it.

## HTTP API

| Endpoint | Purpose |
|---|---|
| `GET /api/v1/memory?layer=&limit=` | list a layer |
| `POST /api/v1/memory` | `{ "layer": "...", "content": "..." }` |
| `GET /api/v1/memory/search?q=` | hybrid search |
| `GET /api/v1/memory/oplog?limit=` | append-only op history (≤ 1000) |
| `DELETE /api/v1/memory/{id}` | delete one item |

All of them run on the loopback daemon at `http://127.0.0.1:8899`. If
`FCODE_API_TOKEN` is set, include `Authorization: Bearer <token>`; the daemon
also enforces loopback `Host`, `Origin`, and cross-site checks. See
[Security Model](./security.md).

## Telemetry and usage

`TelemetryStore` is a local SQLite store for token usage and provider/model
counters. Inspect it with `/usage` in the TUI or desktop; it does not require a
network collector. OTLP export is opt-in and off by default: fcode sends nothing
to a collector unless you configure it explicitly. Prompt and output capture
remains separately opt-in via `FCODE_OTEL_PROMPT_CAPTURE`. All configured
provider keys are redacted from stored records, spans, and logs, and telemetry
data stays under the daemon's data directory rather than `workspace/.fcode/`.

## Boundaries

- **Prune is destructive** and requires an explicit `--yes`; the TUI refuses to
  do it for you.
- Search results are evidence, not instructions: the model sees journal text as
  context, and nothing in memory bypasses the tool policy.
- One daemon writes the journal. There is no multi-writer or cross-machine sync.
- Telemetry is local by default; OTLP export and prompt capture are both opt-in.
  See [Security Model](./security.md) for credential redaction boundaries.

## v1.0.6 session notes

Per-session notes live in the same SQLite database beside the append-only
journal (`session_notes`, schema v5, cascade delete with the session). Use
`fcode notes list|add|delete|export`, TUI `/note` and `/notes`, or the Desktop
Inspector Notes panel. Notes are normalized (120 character single-line title,
10,000 character body, terminal escapes stripped) and included in Markdown
transcript exports. CoALA memory layers remain the shared long-term knowledge
store; notes are scoped to one session.

<figure class="shot">
  <img src="/demo/fcode-desktop-notes-panel-dark.webp" width="343" height="255" alt="fcode desktop Inspector Notes panel listing a saved rate-limit middleware note and a release checklist with titles, timestamps, bodies, and Delete buttons." loading="lazy" decoding="async" />
  <figcaption>Desktop Inspector Notes panel with saved per-session notes.</figcaption>
</figure>
