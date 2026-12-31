# ADR 0025: Optional failure fields on ToolCallCompleted

Status: accepted

Target: #150

## Context

Issue #150 gives every tool call a bounded runtime. The engine enforces a
default deadline of 300 seconds and lets dispatchers override the limit per
invocation. When the engine itself ends a call because the deadline expired,
the failed tool result must still tell the model and the user which limit was
reached, and the durable journal must preserve the same structured facts for
replay, diagnostics, and future UI surfaces.

`SessionEventKind::ToolCallCompleted` previously carried only `turn_id`,
`call_id`, `ok`, `output`, and `duration_ms`. A timeout failure was therefore
indistinguishable from any other failed tool result in journal consumers except
by parsing the free-form `output` text, and the configured limit was not
recorded at all.

## Decision

`SessionEventKind::ToolCallCompleted` gains two optional fields:

- `reason: Option<String>` records a structured failure reason when the engine
  ended the call itself, such as an enforced tool timeout. A dispatcher error
  or a successful result leaves it unset.
- `timeout_ms: Option<u64>` records the configured timeout in milliseconds
  when the engine deadline ended the call. It stays unset for every other
  outcome and for attempts where the dispatcher disabled the deadline.

Both fields are serialized with:

```rust
#[serde(default, skip_serializing_if = "Option::is_none")]
```

The error message in `output` remains populated and human-readable, for example
`tool read_file timed out after 300s`. The structured fields complement the
output rather than replacing it.

## Backward compatibility

- Older journal payloads that predate these fields deserialize because
  `#[serde(default)]` supplies `None` for an absent `reason` or `timeout_ms`.
- Newer payloads with `None` fields omit both keys during serialization, so
  ordinary successful and non-timeout failures keep the legacy event shape.
- Non-timeout failures and successful completions serialize to `None` and do
  not emit new keys, preserving existing journal equality checks and clients
  that reject unknown fields.
- The protocol tests cover legacy payload decoding and the optional field
  round trip.

## Consequences

- Journal replay can distinguish an engine-enforced timeout and recover the
  configured limit without parsing text.
- Tool completion consumers that do not know the new keys remain compatible in
  both directions.
- Dispatchers implementing the `ToolDispatcher` timeout hook automatically
  benefit from the recorded reason and limit when the engine deadline fires.
