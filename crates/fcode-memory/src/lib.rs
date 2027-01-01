// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Hybrid memory substrate: SQLite WAL journal, FTS5 search, sqlite-vec/RRF,
//! and CoALA memory layers.

pub mod coala;
pub mod error;
pub mod notes;
pub mod rerank;
pub mod store;
pub mod telemetry_store;
pub mod text;

pub use coala::{MemoryId, MemoryItem, MemoryLayer, MemorySnapshot, OplogEntry};
pub use error::MemoryError;
pub use notes::{
    MAX_NOTE_BODY_CHARS, MAX_NOTE_TITLE_CHARS, SessionNote, clean_note_text,
    normalize_note_content, render_notes_markdown,
};
pub use rerank::{LocalReranker, SearchMode, TrigramReranker, trigram_cosine_similarity};
pub use store::{
    DEFAULT_RERANK_CANDIDATES, EMBEDDING_DIM, FusedRank, HybridHit, JournalSearchHit,
    MemoryItemHit, MemoryStore, RRF_K, SCHEMA_VERSION, SearchHit, VectorHit, new_summary, rrf_fuse,
    user_event,
};
pub use telemetry_store::{
    ModelUsageRow, TelemetrySpanRecord, TelemetryStore, TelemetrySummary, estimate_cost_usd,
};
pub use text::{MAX_SEARCH_TEXT, fts_query, searchable_text};

/// Package identifier for this crate.
pub const CRATE_NAME: &str = "fcode-memory";
