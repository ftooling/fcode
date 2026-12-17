// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! SQLite WAL + FTS5 + sqlite-vec hybrid query latency benchmark.
//!
//! Run with:
//!   cargo run --release -p fcode-memory --example hybrid-latency -- 1000 100

use std::time::Instant;

use fcode_memory::{EMBEDDING_DIM, MemoryStore, new_summary, user_event};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let count = std::env::args()
        .nth(1)
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(1000)
        .max(10);
    let samples = std::env::args()
        .nth(2)
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(100)
        .max(5);
    let temp = tempfile::tempdir()?;
    let store = MemoryStore::open(temp.path().join("fcode.sqlite3"))?;
    let summary = new_summary("bench", temp.path().display().to_string(), "local/bench");
    store.upsert_session(&summary)?;
    let mut events = Vec::with_capacity(count);
    for index in 0..count {
        let text = format!(
            "durable append-only journal entry {index} covering provider routing, tool policy, \
             swarm locking, and verification evidence"
        );
        let event = user_event(summary.id, (index + 1) as u64, text);
        store.append_event(&event)?;
        let mut embedding = vec![0.0f32; EMBEDDING_DIM];
        for (position, value) in embedding.iter_mut().enumerate() {
            *value = ((index * 31 + position * 17) % 97) as f32 / 97.0;
        }
        store.upsert_embedding(event.id, &embedding)?;
        events.push(event);
    }
    let query = "durable journal provider routing";
    let mut query_embedding = vec![0.0f32; EMBEDDING_DIM];
    for (position, value) in query_embedding.iter_mut().enumerate() {
        *value = ((position * 17) % 97) as f32 / 97.0;
    }
    for _ in 0..5 {
        let _ = store.hybrid_search(query, &query_embedding, 20)?;
    }
    let mut timings = Vec::with_capacity(samples);
    for _ in 0..samples {
        let started = Instant::now();
        let hits = store.hybrid_search(query, &query_embedding, 20)?;
        if hits.is_empty() {
            return Err("hybrid search returned no hits".into());
        }
        timings.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    timings.sort_by(f64::total_cmp);
    let median = timings[timings.len() / 2];
    let p95 = timings[(timings.len() * 95 / 100).min(timings.len() - 1)];
    println!(
        "{}",
        serde_json::json!({
            "events": count,
            "samples": samples,
            "journal_mode": store.journal_mode()?,
            "vec_version": store.vec_version()?,
            "rrf_k": fcode_memory::RRF_K,
            "median_ms": median,
            "p95_ms": p95,
            "mean_ms": timings.iter().sum::<f64>() / timings.len() as f64,
        })
    );
    Ok(())
}
