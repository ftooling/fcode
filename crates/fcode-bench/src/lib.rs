// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Native Hermes-Bench inspired harness evaluation suite.
//!
//! Seven deterministic, self-contained benchmarks exercise the real workspace
//! crates inside isolated temporary directories: hash-anchored editing,
//! stale-hash rejection, atomic multi-edit batches, swarm lock conflict
//! detection, telemetry round-trips, brand spec determinism, and dispatch
//! overhead throughput.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use fcode_memory::TelemetryStore;
use fcode_swarm::{AgentId, FileLockBus, LockOutcome};
use fcode_tools::{EditOp, HashAnchor, apply_edits, line_hash, read_anchored};
use serde::Serialize;

/// Stable harness identifier reported in JSON output.
pub const HARNESS: &str = "hermes-harness-bench";
/// Harness version reported in JSON output.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Total number of benchmark tasks in the suite.
pub const TASK_COUNT: usize = 7;

/// Outcome of one benchmark task.
#[derive(Debug, Clone, Serialize)]
pub struct BenchTaskResult {
    /// Stable task identifier.
    pub id: &'static str,
    /// Task category.
    pub category: &'static str,
    /// Whether the task passed.
    pub passed: bool,
    /// Wall-clock duration in microseconds.
    pub duration_us: u128,
    /// Human-readable evidence or failure reason.
    pub detail: String,
}

/// Aggregated harness benchmark report.
#[derive(Debug, Clone, Serialize)]
pub struct HarnessBenchReport {
    /// Harness name.
    pub harness: &'static str,
    /// Harness version.
    pub version: &'static str,
    /// Number of passing tasks.
    pub passed: usize,
    /// Total number of tasks.
    pub total: usize,
    /// Summed task duration in milliseconds.
    pub total_duration_ms: f64,
    /// Percentage of passing tasks.
    pub score_pct: f64,
    /// Per-task outcomes in execution order.
    pub tasks: Vec<BenchTaskResult>,
}

/// Run all seven deterministic harness benchmarks and return the report.
#[must_use]
pub fn run_harness_bench() -> HarnessBenchReport {
    let started = Instant::now();
    let mut tasks = Vec::with_capacity(TASK_COUNT);
    run_task(
        &mut tasks,
        "hash_edit_precision",
        "edit",
        hash_edit_precision,
    );
    run_task(
        &mut tasks,
        "stale_hash_rejection",
        "edit",
        stale_hash_rejection,
    );
    run_task(
        &mut tasks,
        "multi_line_atomic_edit",
        "edit",
        multi_line_atomic_edit,
    );
    run_task(
        &mut tasks,
        "swarm_lock_conflict_safety",
        "swarm",
        swarm_lock_conflict_safety,
    );
    run_task(
        &mut tasks,
        "telemetry_sqlite_roundtrip",
        "memory",
        telemetry_sqlite_roundtrip,
    );
    run_task(
        &mut tasks,
        "brand_spec_determinism",
        "brand",
        brand_spec_determinism,
    );
    run_task(
        &mut tasks,
        "dispatch_overhead_throughput",
        "perf",
        dispatch_overhead_throughput,
    );
    let total = tasks.len();
    let passed = tasks.iter().filter(|task| task.passed).count();
    let total_duration_ms = started.elapsed().as_secs_f64() * 1000.0;
    let score_pct = if total == 0 {
        0.0
    } else {
        (passed as f64 / total as f64) * 100.0
    };
    HarnessBenchReport {
        harness: HARNESS,
        version: VERSION,
        passed,
        total,
        total_duration_ms,
        score_pct,
        tasks,
    }
}

fn run_task(
    tasks: &mut Vec<BenchTaskResult>,
    id: &'static str,
    category: &'static str,
    check: fn() -> Result<String, String>,
) {
    let started = Instant::now();
    let outcome = check();
    let duration_us = started.elapsed().as_micros();
    let (passed, detail) = match outcome {
        Ok(detail) => (true, detail),
        Err(detail) => (false, detail),
    };
    tasks.push(BenchTaskResult {
        id,
        category,
        passed,
        duration_us,
        detail,
    });
}

fn temp_repo() -> Result<tempfile::TempDir, String> {
    tempfile::tempdir().map_err(|error| format!("tempdir failed: {error}"))
}

fn write_file(dir: &tempfile::TempDir, name: &str, content: &str) -> Result<PathBuf, String> {
    let path = dir.path().join(name);
    fs::write(&path, content).map_err(|error| format!("write {name} failed: {error}"))?;
    Ok(path)
}

fn read_string(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("read failed: {error}"))
}

fn make_anchor(line: u32, text: &str) -> Result<HashAnchor, String> {
    HashAnchor::new(line, line_hash(text)).map_err(|error| format!("anchor failed: {error}"))
}

fn hash_edit_precision() -> Result<String, String> {
    let dir = temp_repo()?;
    let path = write_file(&dir, "edit.txt", "alpha\nbeta\n")?;
    let file = read_anchored(&path).map_err(|error| format!("read failed: {error}"))?;
    let anchor = make_anchor(1, file.line(1).unwrap_or_default())?;
    let receipt = apply_edits(
        &path,
        &[EditOp::Replace {
            anchor,
            text: "ALPHA".to_string(),
        }],
    )
    .map_err(|error| format!("apply failed: {error}"))?;
    let content = read_string(&path)?;
    if content != "ALPHA\nbeta\n" {
        return Err(format!("unexpected content: {content:?}"));
    }
    if receipt.applied != 1 || receipt.lines_before != 2 || receipt.lines_after != 2 {
        return Err(format!(
            "unexpected receipt: applied={} before={} after={}",
            receipt.applied, receipt.lines_before, receipt.lines_after
        ));
    }
    Ok(format!("exact replace on {} anchored lines", file.len()))
}

fn stale_hash_rejection() -> Result<String, String> {
    let dir = temp_repo()?;
    let path = write_file(&dir, "stale.txt", "alpha\nbeta\n")?;
    let stale = HashAnchor::new(2, "00000000").map_err(|error| error.to_string())?;
    let result = apply_edits(
        &path,
        &[EditOp::Replace {
            anchor: stale,
            text: "overwritten".to_string(),
        }],
    );
    let error = match result {
        Ok(_) => return Err("stale anchor was accepted".to_string()),
        Err(error) => error,
    };
    let content = read_string(&path)?;
    if content != "alpha\nbeta\n" {
        return Err(format!("file was modified: {content:?}"));
    }
    Ok(format!("rejected with {error}"))
}

fn multi_line_atomic_edit() -> Result<String, String> {
    let dir = temp_repo()?;
    let path = write_file(&dir, "batch.txt", "one\ntwo\nthree\n")?;
    let file = read_anchored(&path).map_err(|error| error.to_string())?;
    let insert_anchor = make_anchor(1, file.line(1).unwrap_or_default())?;
    let delete_anchor = make_anchor(2, file.line(2).unwrap_or_default())?;
    let receipt = apply_edits(
        &path,
        &[
            EditOp::InsertAfter {
                anchor: insert_anchor,
                text: "inserted".to_string(),
            },
            EditOp::Delete {
                anchor: delete_anchor,
            },
        ],
    )
    .map_err(|error| format!("apply failed: {error}"))?;
    if receipt.applied != 2 {
        return Err(format!("expected 2 applied edits, got {}", receipt.applied));
    }
    let content = read_string(&path)?;
    if content != "one\ninserted\nthree\n" {
        return Err(format!("unexpected content: {content:?}"));
    }
    Ok("insert and delete committed in one atomic batch".to_string())
}

fn swarm_lock_conflict_safety() -> Result<String, String> {
    let bus = FileLockBus::new();
    let agent_a = AgentId::new();
    let agent_b = AgentId::new();
    match bus.touch("src/lib.rs", agent_a) {
        LockOutcome::Acquired => {}
        LockOutcome::Conflict(holder) => {
            return Err(format!("first claim conflicted with {holder}"));
        }
    }
    match bus.touch("./src/lib.rs", agent_b) {
        LockOutcome::Conflict(holder) if holder == agent_a => {
            Ok(format!("normalized path conflict reported for {holder}"))
        }
        LockOutcome::Conflict(holder) => Err(format!("unexpected conflict holder {holder}")),
        LockOutcome::Acquired => Err("second agent acquired a held lock".to_string()),
    }
}

fn telemetry_sqlite_roundtrip() -> Result<String, String> {
    let dir = temp_repo()?;
    let path = dir.path().join("telemetry.db");
    let store = TelemetryStore::open(&path).map_err(|error| format!("open failed: {error}"))?;
    let summary = store
        .summary(None)
        .map_err(|error| format!("summary failed: {error}"))?;
    if summary.total_requests != 0 {
        return Err(format!(
            "expected 0 requests, got {}",
            summary.total_requests
        ));
    }
    let journal = store
        .journal_mode()
        .map_err(|error| format!("journal_mode failed: {error}"))?;
    if journal != "wal" {
        return Err(format!("expected WAL journal, got {journal}"));
    }
    Ok(format!("clean empty summary on {journal} journal"))
}

fn brand_spec_determinism() -> Result<String, String> {
    let first = fcode_brand::mascot::spec_sha256();
    let second = fcode_brand::mascot::spec_sha256();
    if first != second {
        return Err("spec_sha256 changed between calls".to_string());
    }
    if first.len() != 64 {
        return Err(format!("unexpected digest length {}", first.len()));
    }
    let lowercase_hex = first
        .bytes()
        .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase());
    if !lowercase_hex {
        return Err("digest is not lowercase hex".to_string());
    }
    Ok(format!(
        "{}x{} spec sha256 {}",
        fcode_brand::mascot::GRID_W,
        fcode_brand::mascot::GRID_H,
        &first[..8]
    ))
}

fn dispatch_overhead_throughput() -> Result<String, String> {
    let started = Instant::now();
    for index in 0..100u32 {
        let text = format!("dispatch line {index}");
        let hash = line_hash(&text);
        let anchor =
            HashAnchor::new(index + 1, hash).map_err(|error| format!("anchor failed: {error}"))?;
        if anchor.hash.len() != 8 || anchor.line != index + 1 {
            return Err(format!("anchor validation failed for {anchor}"));
        }
        let rendered = anchor.to_string();
        if !rendered.contains('#') {
            return Err(format!("rendered anchor missing separator: {rendered}"));
        }
    }
    let elapsed = started.elapsed();
    if elapsed.as_millis() >= 50 {
        return Err(format!("100 dispatch checks took {elapsed:?}"));
    }
    Ok(format!(
        "100 dispatch anchors in {} us",
        elapsed.as_micros()
    ))
}
