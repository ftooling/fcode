// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Local-first, privacy-first usage telemetry: SQLite span analytics.
//!
//! Only structured counters are stored (provider, model, operation, token
//! usage, latency/cost estimates). Raw prompts, completions and tool payloads
//! are never persisted here, so exports stay safe to inspect and share.

use std::collections::HashMap;
use std::path::Path;

use jiff::Timestamp;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use crate::error::MemoryError;

/// Operations accepted by [`TelemetryStore::record_span`].
const SUPPORTED_OPERATIONS: [&str; 4] = ["chat", "tool", "swarm", "key_rotation"];

/// Columns selecting a full [`TelemetrySpanRecord`] in positional order.
const SPAN_COLUMNS: &str = "id, session_id, provider, model, operation, input_tokens, \
     output_tokens, estimated_cost_usd, latency_ms, tool_calls, tool_errors, key_rotations, \
     ok, created_at";

/// Idempotent schema for the telemetry span table and its query indexes.
const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS telemetry_spans (
    id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    operation TEXT NOT NULL,
    input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    estimated_cost_usd REAL NOT NULL DEFAULT 0.0,
    latency_ms INTEGER NOT NULL DEFAULT 0,
    tool_calls INTEGER NOT NULL DEFAULT 0,
    tool_errors INTEGER NOT NULL DEFAULT 0,
    key_rotations INTEGER NOT NULL DEFAULT 0,
    ok INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS telemetry_spans_session_idx
    ON telemetry_spans (session_id, created_at);
CREATE INDEX IF NOT EXISTS telemetry_spans_model_idx
    ON telemetry_spans (provider, model);
";

/// Markers that identify zero-cost models (`:free` variants and local runtimes).
const ZERO_COST_MARKERS: [&str; 12] = [
    ":free",
    "-free",
    "/free",
    "ollama",
    "lmstudio",
    "lm-studio",
    "llamacpp",
    "llama.cpp",
    "local",
    "gguf",
    "mlx",
    "vllm",
];

/// Approximate commercial API pricing in USD per 1M tokens: `(needle, input, output)`.
///
/// Ordered most-specific first so `gpt-4o-mini` wins over `gpt-4o` and
/// `gemini-2.5-flash` wins over `gemini-2.5`.
const MODEL_RATES: [(&str, f64, f64); 24] = [
    ("gpt-5.2", 1.25, 10.00),
    ("gpt-5.1", 1.25, 10.00),
    ("gpt-5-mini", 0.25, 2.00),
    ("gpt-5-nano", 0.05, 0.40),
    ("gpt-5", 1.25, 10.00),
    ("gpt-4.1-mini", 0.40, 1.60),
    ("gpt-4.1", 2.00, 8.00),
    ("gpt-4o-mini", 0.15, 0.60),
    ("gpt-4o", 2.50, 10.00),
    ("o4-mini", 1.10, 4.40),
    ("o3", 2.00, 8.00),
    ("claude-opus", 15.00, 75.00),
    ("claude-sonnet", 3.00, 15.00),
    ("claude-haiku", 0.80, 4.00),
    ("gemini-2.5-pro", 1.25, 10.00),
    ("gemini-2.5-flash", 0.30, 2.50),
    ("gemini-2.5", 1.25, 10.00),
    ("gemini-2.0-flash", 0.10, 0.40),
    ("deepseek-reasoner", 0.55, 2.19),
    ("deepseek-chat", 0.28, 0.42),
    ("grok", 3.00, 15.00),
    ("mistral-large", 2.00, 6.00),
    ("command-r+", 2.50, 10.00),
    ("command-r", 0.15, 0.60),
];

/// One recorded usage span. Contains no prompt or completion text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TelemetrySpanRecord {
    /// Unique span identifier.
    pub id: String,
    /// Owning session identifier.
    pub session_id: String,
    /// Provider identifier (for example `openrouter`, `anthropic`).
    pub provider: String,
    /// Model identifier as requested by the user.
    pub model: String,
    /// Operation kind: `chat`, `tool`, `swarm` or `key_rotation`.
    pub operation: String,
    /// Prompt/input tokens consumed.
    pub input_tokens: u64,
    /// Completion/output tokens produced.
    pub output_tokens: u64,
    /// Estimated USD cost for the span.
    pub estimated_cost_usd: f64,
    /// Wall-clock latency in milliseconds.
    pub latency_ms: u64,
    /// Tool invocations performed during the span.
    pub tool_calls: u64,
    /// Tool invocations that failed during the span.
    pub tool_errors: u64,
    /// API key rotations performed during the span.
    pub key_rotations: u64,
    /// Whether the span completed successfully.
    pub ok: bool,
    /// Creation timestamp in RFC 3339 form.
    pub created_at: String,
}

impl TelemetrySpanRecord {
    /// Create a successful, zero-usage span stamped at the current time.
    pub fn new(
        id: impl Into<String>,
        session_id: impl Into<String>,
        provider: impl Into<String>,
        model: impl Into<String>,
        operation: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            session_id: session_id.into(),
            provider: provider.into(),
            model: model.into(),
            operation: operation.into(),
            input_tokens: 0,
            output_tokens: 0,
            estimated_cost_usd: 0.0,
            latency_ms: 0,
            tool_calls: 0,
            tool_errors: 0,
            key_rotations: 0,
            ok: true,
            created_at: Timestamp::now().to_string(),
        }
    }
}

/// Aggregated usage for one `(provider, model)` pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelUsageRow {
    /// Provider identifier.
    pub provider: String,
    /// Model identifier.
    pub model: String,
    /// Number of spans recorded for this model.
    pub requests: u64,
    /// Summed input tokens.
    pub input_tokens: u64,
    /// Summed output tokens.
    pub output_tokens: u64,
    /// Summed estimated USD cost.
    pub estimated_cost_usd: f64,
    /// Nearest-rank 50th percentile latency in milliseconds.
    pub p50_latency_ms: u64,
    /// Nearest-rank 95th percentile latency in milliseconds.
    pub p95_latency_ms: u64,
    /// Number of spans where `ok` is false.
    pub errors: u64,
}

/// Aggregated telemetry across the whole store or one session.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TelemetrySummary {
    /// Total spans aggregated.
    pub total_requests: u64,
    /// Summed input tokens.
    pub total_input_tokens: u64,
    /// Summed output tokens.
    pub total_output_tokens: u64,
    /// Summed estimated USD cost.
    pub total_estimated_cost_usd: f64,
    /// Summed tool invocations.
    pub total_tool_calls: u64,
    /// Summed failed tool invocations (tool success rate is
    /// `1 - total_tool_errors / total_tool_calls` when calls are non-zero).
    pub total_tool_errors: u64,
    /// Summed key rotations across spans.
    pub total_key_rotations: u64,
    /// Nearest-rank 50th percentile latency in milliseconds.
    pub p50_latency_ms: u64,
    /// Nearest-rank 95th percentile latency in milliseconds.
    pub p95_latency_ms: u64,
    /// Per-model breakdown ordered by request count descending.
    pub by_model: Vec<ModelUsageRow>,
}

/// Estimate the USD cost of a model call from token counts.
///
/// Free variants (`:free`) and local runtimes always return `0.0`. Known
/// commercial models use per-1M-token list-price approximations. Unknown
/// models default to `0.0` so local-first usage never invents costs.
pub fn estimate_cost_usd(model: &str, input_tokens: u64, output_tokens: u64) -> f64 {
    let normalized = model.trim().to_ascii_lowercase();
    let name = normalized.rsplit('/').next().unwrap_or(&normalized);
    if ZERO_COST_MARKERS
        .iter()
        .any(|marker| normalized.contains(marker))
    {
        return 0.0;
    }
    let Some((_, input_rate, output_rate)) = MODEL_RATES
        .iter()
        .find(|(needle, _, _)| name.contains(needle))
    else {
        return 0.0;
    };
    let input_cost = input_tokens as f64 / 1_000_000.0 * input_rate;
    let output_cost = output_tokens as f64 / 1_000_000.0 * output_rate;
    round_usd(input_cost + output_cost)
}

/// SQLite-backed telemetry store.
#[derive(Debug)]
pub struct TelemetryStore {
    conn: Connection,
}

impl TelemetryStore {
    /// Open a file-backed telemetry store, enable WAL, and ensure the schema.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error if the database cannot be opened or migrated.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, MemoryError> {
        let conn = Connection::open(path)?;
        let store = Self { conn };
        store.configure()?;
        store.migrate()?;
        Ok(store)
    }

    /// Open an in-memory telemetry store for tests.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error if the schema cannot be created.
    pub fn open_in_memory() -> Result<Self, MemoryError> {
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.configure()?;
        store.migrate()?;
        Ok(store)
    }

    /// Current `journal_mode` pragma value.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error.
    pub fn journal_mode(&self) -> Result<String, MemoryError> {
        Ok(self
            .conn
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))?)
    }

    fn configure(&self) -> Result<(), MemoryError> {
        self.conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let _mode: String = self
            .conn
            .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        self.conn.pragma_update(None, "synchronous", "NORMAL")?;
        Ok(())
    }

    fn migrate(&self) -> Result<(), MemoryError> {
        self.conn.execute_batch(SCHEMA)?;
        Ok(())
    }

    /// Insert or replace one telemetry span.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::InvalidData`] for an empty id, an unsupported
    /// operation, or a `created_at` that is not RFC 3339; otherwise a SQLite
    /// error.
    pub fn record_span(&self, span: &TelemetrySpanRecord) -> Result<(), MemoryError> {
        if span.id.trim().is_empty() {
            return Err(MemoryError::InvalidData(
                "telemetry span id must not be empty".to_owned(),
            ));
        }
        if !SUPPORTED_OPERATIONS.contains(&span.operation.as_str()) {
            return Err(MemoryError::InvalidData(format!(
                "unsupported telemetry operation: {}",
                span.operation
            )));
        }
        if let Err(error) = span.created_at.parse::<Timestamp>() {
            return Err(MemoryError::InvalidData(format!(
                "invalid telemetry timestamp for {}: {error}",
                span.id
            )));
        }
        self.conn.execute(
            "INSERT INTO telemetry_spans
                (id, session_id, provider, model, operation, input_tokens, output_tokens,
                 estimated_cost_usd, latency_ms, tool_calls, tool_errors, key_rotations,
                 ok, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET
                session_id = excluded.session_id,
                provider = excluded.provider,
                model = excluded.model,
                operation = excluded.operation,
                input_tokens = excluded.input_tokens,
                output_tokens = excluded.output_tokens,
                estimated_cost_usd = excluded.estimated_cost_usd,
                latency_ms = excluded.latency_ms,
                tool_calls = excluded.tool_calls,
                tool_errors = excluded.tool_errors,
                key_rotations = excluded.key_rotations,
                ok = excluded.ok,
                created_at = excluded.created_at",
            params![
                span.id,
                span.session_id,
                span.provider,
                span.model,
                span.operation,
                span.input_tokens.cast_signed(),
                span.output_tokens.cast_signed(),
                span.estimated_cost_usd,
                span.latency_ms.cast_signed(),
                span.tool_calls.cast_signed(),
                span.tool_errors.cast_signed(),
                span.key_rotations.cast_signed(),
                if span.ok { 1 } else { 0 },
                span.created_at,
            ],
        )?;
        Ok(())
    }

    /// Number of stored spans.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error.
    pub fn span_count(&self) -> Result<u64, MemoryError> {
        let count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM telemetry_spans", [], |row| row.get(0))?;
        Ok(as_u64(count))
    }

    /// Aggregate usage, cost, tool health and latencies.
    ///
    /// Latency percentiles use the nearest-rank definition: `p95` of `n`
    /// sorted samples is element `ceil(0.95 * n)` (1-based).
    ///
    /// # Errors
    ///
    /// Returns a SQLite error if the aggregate queries fail.
    pub fn summary(&self, session_id: Option<&str>) -> Result<TelemetrySummary, MemoryError> {
        let mut all_latencies: Vec<u64> = Vec::new();
        let mut latencies_by_model: HashMap<(String, String), Vec<u64>> = HashMap::new();
        {
            let mut statement = self.conn.prepare(
                "SELECT provider, model, latency_ms FROM telemetry_spans
                 WHERE (?1 IS NULL OR session_id = ?1)",
            )?;
            let rows = statement.query_map(params![session_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (provider, model, latency_ms) = row?;
                let latency = as_u64(latency_ms);
                all_latencies.push(latency);
                latencies_by_model
                    .entry((provider, model))
                    .or_default()
                    .push(latency);
            }
        }
        for values in latencies_by_model.values_mut() {
            values.sort_unstable();
        }
        all_latencies.sort_unstable();

        let mut statement = self.conn.prepare(
            "SELECT provider, model,
                    COUNT(*),
                    COALESCE(SUM(input_tokens), 0),
                    COALESCE(SUM(output_tokens), 0),
                    COALESCE(SUM(estimated_cost_usd), 0.0),
                    COALESCE(SUM(CASE WHEN ok = 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(tool_calls), 0),
                    COALESCE(SUM(tool_errors), 0),
                    COALESCE(SUM(key_rotations), 0)
             FROM telemetry_spans
             WHERE (?1 IS NULL OR session_id = ?1)
             GROUP BY provider, model
             ORDER BY COUNT(*) DESC, provider ASC, model ASC",
        )?;
        let rows = statement.query_map(params![session_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, f64>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, i64>(8)?,
                row.get::<_, i64>(9)?,
            ))
        })?;

        let mut by_model = Vec::new();
        let mut total_requests = 0;
        let mut total_input_tokens = 0;
        let mut total_output_tokens = 0;
        let mut total_estimated_cost_usd = 0.0;
        let mut total_tool_calls = 0;
        let mut total_tool_errors = 0;
        let mut total_key_rotations = 0;

        for row in rows {
            let (
                provider,
                model,
                requests,
                input_tokens,
                output_tokens,
                estimated_cost_usd,
                errors,
                tool_calls,
                tool_errors,
                key_rotations,
            ) = row?;
            let requests = as_u64(requests);
            let input_tokens = as_u64(input_tokens);
            let output_tokens = as_u64(output_tokens);
            let errors = as_u64(errors);
            let tool_calls = as_u64(tool_calls);
            let tool_errors = as_u64(tool_errors);
            let key_rotations = as_u64(key_rotations);
            let cost = round_usd(estimated_cost_usd);

            let (p50_latency_ms, p95_latency_ms) = latencies_by_model
                .get(&(provider.clone(), model.clone()))
                .map(|values| (nearest_rank(values, 1, 2), nearest_rank(values, 95, 100)))
                .unwrap_or((0, 0));

            by_model.push(ModelUsageRow {
                provider,
                model,
                requests,
                input_tokens,
                output_tokens,
                estimated_cost_usd: cost,
                p50_latency_ms,
                p95_latency_ms,
                errors,
            });

            total_requests += requests;
            total_input_tokens += input_tokens;
            total_output_tokens += output_tokens;
            total_estimated_cost_usd += cost;
            total_tool_calls += tool_calls;
            total_tool_errors += tool_errors;
            total_key_rotations += key_rotations;
        }

        Ok(TelemetrySummary {
            total_requests,
            total_input_tokens,
            total_output_tokens,
            total_estimated_cost_usd: round_usd(total_estimated_cost_usd),
            total_tool_calls,
            total_tool_errors,
            total_key_rotations,
            p50_latency_ms: nearest_rank(&all_latencies, 1, 2),
            p95_latency_ms: nearest_rank(&all_latencies, 95, 100),
            by_model,
        })
    }

    /// Export the newest `limit` spans as OpenTelemetry OTLP-compatible JSON.
    ///
    /// The payload uses the OTLP `resourceSpans` envelope. Identifiers are
    /// derived deterministically from span ids, and only structured counters
    /// are exported; no raw prompts or completions exist in the store.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error or [`MemoryError::InvalidData`] if a stored
    /// timestamp cannot be parsed as RFC 3339.
    pub fn export_otlp_json(&self, limit: usize) -> Result<serde_json::Value, MemoryError> {
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let mut statement = self.conn.prepare(&format!(
            "SELECT {SPAN_COLUMNS} FROM telemetry_spans
             ORDER BY created_at DESC, id ASC LIMIT ?1"
        ))?;
        let rows = statement.query_map([limit_i64], row_to_span)?;
        let mut spans = Vec::new();
        for row in rows {
            let span = row?;
            let start = span.created_at.parse::<Timestamp>().map_err(|error| {
                MemoryError::InvalidData(format!(
                    "telemetry span {} has invalid created_at: {error}",
                    span.id
                ))
            })?;
            let start_nanos = start.as_nanosecond();
            let end_nanos = start_nanos + i128::from(span.latency_ms) * 1_000_000;
            spans.push(serde_json::json!({
                "traceId": trace_id(&span.id),
                "spanId": span_id(&span.id),
                "name": format!("{} {}", span.operation, span.model),
                "kind": 3,
                "startTimeUnixNano": start_nanos.to_string(),
                "endTimeUnixNano": end_nanos.to_string(),
                "attributes": [
                    {"key": "gen_ai.provider.name", "value": {"stringValue": span.provider.as_str()}},
                    {"key": "gen_ai.request.model", "value": {"stringValue": span.model.as_str()}},
                    {"key": "fcode.operation", "value": {"stringValue": span.operation.as_str()}},
                    {"key": "fcode.session_id", "value": {"stringValue": span.session_id.as_str()}},
                    {"key": "gen_ai.usage.input_tokens", "value": {"intValue": span.input_tokens.to_string()}},
                    {"key": "gen_ai.usage.output_tokens", "value": {"intValue": span.output_tokens.to_string()}},
                    {"key": "fcode.estimated_cost_usd", "value": {"doubleValue": span.estimated_cost_usd}},
                    {"key": "fcode.latency_ms", "value": {"intValue": span.latency_ms.to_string()}},
                    {"key": "fcode.tool_calls", "value": {"intValue": span.tool_calls.to_string()}},
                    {"key": "fcode.tool_errors", "value": {"intValue": span.tool_errors.to_string()}},
                    {"key": "fcode.key_rotations", "value": {"intValue": span.key_rotations.to_string()}},
                    {"key": "fcode.ok", "value": {"boolValue": span.ok}},
                ],
                "status": {"code": if span.ok { 1 } else { 2 }},
            }));
        }
        Ok(serde_json::json!({
            "resourceSpans": [{
                "resource": {
                    "attributes": [
                        {"key": "service.name", "value": {"stringValue": "fcode"}},
                        {"key": "service.version", "value": {"stringValue": env!("CARGO_PKG_VERSION")}},
                        {"key": "telemetry.sdk.name", "value": {"stringValue": "fcode-telemetry"}},
                        {"key": "telemetry.sdk.language", "value": {"stringValue": "rust"}},
                    ]
                },
                "scopeSpans": [{
                    "scope": {
                        "name": "fcode.telemetry",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "spans": spans,
                }]
            }]
        }))
    }
}

/// Convert a stored SQLite integer counter back to `u64`.
fn as_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// Round USD amounts to micro-dollars to keep float sums stable.
fn round_usd(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

/// Nearest-rank percentile over an ascending-sorted slice using integer math:
/// rank `ceil(numerator * len / denominator)` (1-based), clamped to the slice.
fn nearest_rank(sorted: &[u64], numerator: usize, denominator: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let len = sorted.len();
    let rank = (len
        .saturating_mul(numerator)
        .saturating_add(denominator - 1))
        / denominator;
    let index = rank.saturating_sub(1).min(len - 1);
    sorted[index]
}

/// Map one `SELECT {SPAN_COLUMNS}` row to a [`TelemetrySpanRecord`].
fn row_to_span(row: &rusqlite::Row<'_>) -> rusqlite::Result<TelemetrySpanRecord> {
    let ok: i64 = row.get(12)?;
    Ok(TelemetrySpanRecord {
        id: row.get(0)?,
        session_id: row.get(1)?,
        provider: row.get(2)?,
        model: row.get(3)?,
        operation: row.get(4)?,
        input_tokens: as_u64(row.get(5)?),
        output_tokens: as_u64(row.get(6)?),
        estimated_cost_usd: row.get(7)?,
        latency_ms: as_u64(row.get(8)?),
        tool_calls: as_u64(row.get(9)?),
        tool_errors: as_u64(row.get(10)?),
        key_rotations: as_u64(row.get(11)?),
        ok: ok != 0,
        created_at: row.get(13)?,
    })
}

/// 64-bit FNV-1a hash with a caller-supplied seed.
fn fnv1a64(bytes: &[u8], seed: u64) -> u64 {
    let mut hash = seed;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash | 1
}

/// Deterministic 32-hex-character OTLP trace id derived from a span id.
fn trace_id(id: &str) -> String {
    let high = fnv1a64(id.as_bytes(), 0xcbf2_9ce4_8422_2325);
    let low = fnv1a64(id.as_bytes(), 0x9e37_79b9_7f4a_7c15);
    format!("{high:016x}{low:016x}")
}

/// Deterministic 16-hex-character OTLP span id derived from a span id.
fn span_id(id: &str) -> String {
    format!("{:016x}", fnv1a64(id.as_bytes(), 0x8422_2325_cbf2_9ce4))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_span(id: &str, session: &str, model: &str, latency_ms: u64) -> TelemetrySpanRecord {
        TelemetrySpanRecord {
            id: id.to_owned(),
            session_id: session.to_owned(),
            provider: "openai".to_owned(),
            model: model.to_owned(),
            operation: "chat".to_owned(),
            input_tokens: 1_000_000,
            output_tokens: 1_000_000,
            estimated_cost_usd: estimate_cost_usd(model, 1_000_000, 1_000_000),
            latency_ms,
            tool_calls: 0,
            tool_errors: 0,
            key_rotations: 0,
            ok: true,
            created_at: Timestamp::now().to_string(),
        }
    }

    fn string_attr<'a>(span: &'a serde_json::Value, key: &str) -> Option<&'a str> {
        span["attributes"]
            .as_array()?
            .iter()
            .find(|attr| attr["key"].as_str() == Some(key))
            .and_then(|attr| attr["value"]["stringValue"].as_str())
    }

    #[test]
    fn record_span_persists_in_wal_store_and_upserts() -> Result<(), MemoryError> {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("telemetry.db");

        let mut record = make_span("span-1", "session-a", "gpt-5.2", 120);
        record.tool_calls = 1;
        record.tool_errors = 1;
        record.ok = false;
        {
            let store = TelemetryStore::open(&path)?;
            assert_eq!(store.journal_mode()?.to_ascii_lowercase(), "wal");
            store.record_span(&record)?;
            assert_eq!(store.span_count()?, 1);

            let mut updated = record.clone();
            updated.latency_ms = 200;
            updated.ok = true;
            store.record_span(&updated)?;
            assert_eq!(store.span_count()?, 1);
        }

        let reopened = TelemetryStore::open(&path)?;
        let summary = reopened.summary(None)?;
        assert_eq!(summary.total_requests, 1);
        assert_eq!(summary.p50_latency_ms, 200);
        assert_eq!(summary.p95_latency_ms, 200);
        assert_eq!(summary.total_tool_calls, 1);
        assert_eq!(summary.total_tool_errors, 1);
        assert_eq!(summary.by_model.len(), 1);
        assert_eq!(summary.by_model[0].model, "gpt-5.2");
        assert_eq!(summary.by_model[0].errors, 0);
        Ok(())
    }

    #[test]
    fn summary_counts_tools_errors_and_key_rotations() -> Result<(), MemoryError> {
        let store = TelemetryStore::open_in_memory()?;

        let mut chat = make_span("chat-1", "session-a", "gpt-5.2", 100);
        chat.tool_calls = 3;
        chat.tool_errors = 1;
        store.record_span(&chat)?;

        let mut tool = make_span("tool-1", "session-a", "gpt-5.2", 200);
        tool.operation = "tool".to_owned();
        tool.ok = false;
        tool.tool_calls = 2;
        tool.tool_errors = 1;
        store.record_span(&tool)?;

        let mut rotation = make_span("rot-1", "session-a", "gpt-5.2", 50);
        rotation.operation = "key_rotation".to_owned();
        rotation.key_rotations = 1;
        store.record_span(&rotation)?;

        let mut swarm = make_span("swarm-1", "session-a", "deepseek-chat", 400);
        swarm.operation = "swarm".to_owned();
        swarm.tool_calls = 1;
        store.record_span(&swarm)?;

        let summary = store.summary(None)?;
        assert_eq!(summary.total_requests, 4);
        assert_eq!(summary.total_input_tokens, 4_000_000);
        assert_eq!(summary.total_output_tokens, 4_000_000);
        assert_eq!(summary.total_tool_calls, 6);
        assert_eq!(summary.total_tool_errors, 2);
        assert_eq!(summary.total_key_rotations, 1);
        assert_eq!(summary.by_model.len(), 2);
        assert_eq!(summary.by_model[0].model, "gpt-5.2");
        assert_eq!(summary.by_model[0].requests, 3);
        assert_eq!(summary.by_model[0].errors, 1);
        assert_eq!(summary.by_model[1].model, "deepseek-chat");
        assert!(summary.total_estimated_cost_usd > 0.0);
        assert_eq!(
            summary.total_estimated_cost_usd,
            round_usd(
                summary
                    .by_model
                    .iter()
                    .map(|row| row.estimated_cost_usd)
                    .sum()
            )
        );
        Ok(())
    }

    #[test]
    fn estimate_cost_usd_is_zero_for_free_and_local_models() {
        assert_eq!(
            estimate_cost_usd("openrouter/deepseek:free", 1_000_000, 1_000_000),
            0.0
        );
        assert_eq!(
            estimate_cost_usd("qwen3-coder:free", 5_000_000, 5_000_000),
            0.0
        );
        assert_eq!(
            estimate_cost_usd("ollama/qwen3:8b", 1_000_000, 1_000_000),
            0.0
        );
        assert_eq!(
            estimate_cost_usd("lmstudio/local-model", 1_000_000, 1_000_000),
            0.0
        );
        assert_eq!(
            estimate_cost_usd("totally-unknown-model", 1_000_000, 1_000_000),
            0.0
        );
        assert_eq!(estimate_cost_usd("gpt-5.2", 0, 0), 0.0);
    }

    #[test]
    fn estimate_cost_usd_prices_known_commercial_models() {
        let gpt = estimate_cost_usd("gpt-5.2", 1_000_000, 1_000_000);
        assert!((gpt - 11.25).abs() < 1e-9);
        assert!((estimate_cost_usd("gpt-5.2", 1_000, 0) - 0.00125).abs() < 1e-9);
        assert!((estimate_cost_usd("openai/gpt-4o-mini", 1_000_000, 0) - 0.15).abs() < 1e-9);
        assert!(
            estimate_cost_usd("anthropic/claude-sonnet-4-5", 1_000_000, 0)
                > estimate_cost_usd("gemini-2.5-flash", 1_000_000, 0)
        );
        assert!(estimate_cost_usd("gemini-2.5-flash", 1_000_000, 0) > 0.0);
        assert!(estimate_cost_usd("deepseek-chat", 0, 1_000_000) > 0.0);
    }

    #[test]
    fn summary_reports_exact_nearest_rank_percentiles() -> Result<(), MemoryError> {
        let store = TelemetryStore::open_in_memory()?;
        for (index, latency) in [500_u64, 100, 400, 200, 300].into_iter().enumerate() {
            store.record_span(&make_span(
                &format!("p-{index}"),
                "session-p",
                "gpt-5.2",
                latency,
            ))?;
        }
        let summary = store.summary(None)?;
        assert_eq!(summary.p50_latency_ms, 300);
        assert_eq!(summary.p95_latency_ms, 500);
        assert_eq!(summary.by_model[0].p50_latency_ms, 300);
        assert_eq!(summary.by_model[0].p95_latency_ms, 500);
        assert_eq!(summary.by_model[0].requests, 5);
        Ok(())
    }

    #[test]
    fn summary_percentiles_handle_even_sample_count() -> Result<(), MemoryError> {
        let store = TelemetryStore::open_in_memory()?;
        for index in 1..=20_u64 {
            store.record_span(&make_span(
                &format!("e-{index}"),
                "session-e",
                "gpt-5.2",
                index * 10,
            ))?;
        }
        let summary = store.summary(None)?;
        // ceil(0.50 * 20) = 10 -> 10th value is 100 ms.
        assert_eq!(summary.p50_latency_ms, 100);
        // ceil(0.95 * 20) = 19 -> 19th value is 190 ms.
        assert_eq!(summary.p95_latency_ms, 190);
        Ok(())
    }

    #[test]
    fn summary_filters_by_session() -> Result<(), MemoryError> {
        let store = TelemetryStore::open_in_memory()?;
        store.record_span(&make_span("a1", "session-a", "gpt-5.2", 100))?;
        store.record_span(&make_span("a2", "session-a", "gpt-5.2", 200))?;
        store.record_span(&make_span("b1", "session-b", "deepseek-chat", 50))?;

        let all = store.summary(None)?;
        assert_eq!(all.total_requests, 3);
        assert_eq!(all.by_model.len(), 2);

        let session_a = store.summary(Some("session-a"))?;
        assert_eq!(session_a.total_requests, 2);
        assert_eq!(session_a.by_model.len(), 1);
        assert_eq!(session_a.by_model[0].model, "gpt-5.2");
        assert_eq!(session_a.p50_latency_ms, 100);
        assert_eq!(session_a.p95_latency_ms, 200);

        let session_b = store.summary(Some("session-b"))?;
        assert_eq!(session_b.total_requests, 1);
        assert_eq!(session_b.by_model[0].model, "deepseek-chat");

        let missing = store.summary(Some("missing-session"))?;
        assert_eq!(missing.total_requests, 0);
        assert_eq!(missing.p50_latency_ms, 0);
        assert_eq!(missing.p95_latency_ms, 0);
        assert!(missing.by_model.is_empty());
        Ok(())
    }

    #[test]
    fn summary_of_free_model_reports_zero_cost() -> Result<(), MemoryError> {
        let store = TelemetryStore::open_in_memory()?;
        let record = make_span("free-1", "session-f", "openrouter/deepseek:free", 75);
        assert_eq!(record.estimated_cost_usd, 0.0);
        store.record_span(&record)?;
        let summary = store.summary(None)?;
        assert_eq!(summary.total_estimated_cost_usd, 0.0);
        assert_eq!(summary.by_model[0].estimated_cost_usd, 0.0);
        Ok(())
    }

    #[test]
    fn record_span_rejects_invalid_operation_and_timestamp() -> Result<(), MemoryError> {
        let store = TelemetryStore::open_in_memory()?;

        let mut bad_operation = make_span("bad-op", "session-a", "gpt-5.2", 10);
        bad_operation.operation = "teleport".to_owned();
        assert!(matches!(
            store.record_span(&bad_operation),
            Err(MemoryError::InvalidData(_))
        ));

        let mut bad_timestamp = make_span("bad-ts", "session-a", "gpt-5.2", 10);
        bad_timestamp.created_at = "yesterday".to_owned();
        assert!(matches!(
            store.record_span(&bad_timestamp),
            Err(MemoryError::InvalidData(_))
        ));

        let empty_id = make_span("   ", "session-a", "gpt-5.2", 10);
        assert!(matches!(
            store.record_span(&empty_id),
            Err(MemoryError::InvalidData(_))
        ));

        assert_eq!(store.span_count()?, 0);
        Ok(())
    }

    #[test]
    fn export_otlp_json_exports_spans_without_prompts() -> Result<(), MemoryError> {
        let store = TelemetryStore::open_in_memory()?;

        let empty = store.export_otlp_json(10)?;
        assert!(
            empty["resourceSpans"][0]["scopeSpans"][0]["spans"]
                .as_array()
                .expect("spans array")
                .is_empty()
        );

        let mut newer = make_span("span-2", "session-b", "deepseek-chat", 80);
        newer.created_at = "2026-01-02T00:00:00Z".to_owned();
        newer.estimated_cost_usd = estimate_cost_usd(&newer.model, 1_000_000, 1_000_000);
        store.record_span(&newer)?;

        let mut older = make_span("span-1", "session-a", "gpt-5.2", 250);
        older.created_at = "2026-01-01T00:00:00Z".to_owned();
        older.input_tokens = 1_200;
        older.output_tokens = 300;
        older.estimated_cost_usd = estimate_cost_usd(&older.model, 1_200, 300);
        older.tool_calls = 2;
        older.tool_errors = 1;
        older.key_rotations = 1;
        older.ok = false;
        store.record_span(&older)?;

        let export = store.export_otlp_json(10)?;
        let resource = &export["resourceSpans"][0];
        let resource_attrs = resource["resource"]["attributes"]
            .as_array()
            .expect("resource attributes");
        assert!(
            resource_attrs
                .iter()
                .any(|attr| attr["key"].as_str() == Some("service.name")
                    && attr["value"]["stringValue"].as_str() == Some("fcode"))
        );

        let scope = &resource["scopeSpans"][0]["scope"];
        assert_eq!(scope["name"].as_str(), Some("fcode.telemetry"));

        let spans = resource["scopeSpans"][0]["spans"]
            .as_array()
            .expect("spans array");
        assert_eq!(spans.len(), 2);
        // Newest first by created_at.
        assert_eq!(
            string_attr(&spans[0], "gen_ai.request.model"),
            Some("deepseek-chat")
        );

        let detailed = &spans[1];
        assert_eq!(detailed["name"].as_str(), Some("chat gpt-5.2"));
        assert_eq!(detailed["kind"].as_u64(), Some(3));
        assert_eq!(detailed["status"]["code"].as_u64(), Some(2));
        assert_eq!(
            string_attr(detailed, "gen_ai.provider.name"),
            Some("openai")
        );
        assert_eq!(
            string_attr(detailed, "gen_ai.request.model"),
            Some("gpt-5.2")
        );
        assert_eq!(string_attr(detailed, "fcode.operation"), Some("chat"));
        assert_eq!(string_attr(detailed, "fcode.session_id"), Some("session-a"));

        let trace = detailed["traceId"].as_str().expect("traceId");
        assert_eq!(trace.len(), 32);
        assert!(trace.chars().all(|ch| ch.is_ascii_hexdigit()));
        let span_hex = detailed["spanId"].as_str().expect("spanId");
        assert_eq!(span_hex.len(), 16);
        assert!(span_hex.chars().all(|ch| ch.is_ascii_hexdigit()));

        let start: i128 = detailed["startTimeUnixNano"]
            .as_str()
            .expect("start nanos")
            .parse()
            .expect("start i128");
        let end: i128 = detailed["endTimeUnixNano"]
            .as_str()
            .expect("end nanos")
            .parse()
            .expect("end i128");
        assert_eq!(end - start, 250_000_000);

        // Deterministic export with identical content.
        assert_eq!(export, store.export_otlp_json(10)?);
        // Limit is honored.
        let limited = store.export_otlp_json(1)?;
        assert_eq!(
            limited["resourceSpans"][0]["scopeSpans"][0]["spans"]
                .as_array()
                .expect("spans array")
                .len(),
            1
        );
        // No prompt/completion payloads are ever exported.
        let rendered = export.to_string();
        assert!(!rendered.contains("prompt"));
        assert!(!rendered.contains("completion"));
        Ok(())
    }
}
