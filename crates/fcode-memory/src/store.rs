// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! SQLite WAL store for session summaries and the append-only journal.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::path::Path;
use std::sync::Once;
use std::time::Duration;

use fcode_protocol::{
    EventId, SessionEvent, SessionEventKind, SessionId, SessionStatus, SessionSummary, TitleOrigin,
    TurnId, VerificationCheckResult, VerificationStatus,
};
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};

use crate::error::MemoryError;
use crate::rerank::{LocalReranker, SearchMode, TrigramReranker};
use crate::text::{fts_query, searchable_text};

/// Current schema version.
pub const SCHEMA_VERSION: i64 = 8;

/// Number of FTS candidates retrieved before local reranking.
pub const DEFAULT_RERANK_CANDIDATES: u32 = 100;

/// Embedding dimension used by the sqlite-vec index.
pub const EMBEDDING_DIM: usize = 384;

/// Reciprocal-rank-fusion smoothing constant.
pub const RRF_K: u32 = 60;

/// One FTS hit with its BM25 rank (lower is better).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SearchHit {
    /// Matching event.
    pub event: SessionEvent,
    /// SQLite `bm25` rank.
    pub rank: f64,
}

/// One memory-item FTS hit.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MemoryItemHit {
    /// Matching memory item.
    pub item: crate::coala::MemoryItem,
    /// SQLite `bm25` rank (lower is better).
    pub rank: f64,
    /// Local reranker score (higher is better), present in hybrid mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rerank_score: Option<f64>,
}

/// One journal search hit with optional local rerank score.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct JournalSearchHit {
    /// Matching event.
    pub event: SessionEvent,
    /// SQLite `bm25` rank (lower is better).
    pub rank: f64,
    /// Local reranker score (higher is better), present in hybrid mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rerank_score: Option<f64>,
}

#[derive(Debug)]
struct RankedJournalHit(JournalSearchHit);

impl PartialEq for RankedJournalHit {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for RankedJournalHit {}

impl PartialOrd for RankedJournalHit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RankedJournalHit {
    fn cmp(&self, other: &Self) -> Ordering {
        // "Greater" means worse so `BinaryHeap` pops the worst candidate first.
        let left_score = self.0.rerank_score.unwrap_or(0.0);
        let right_score = other.0.rerank_score.unwrap_or(0.0);
        right_score
            .total_cmp(&left_score)
            .then_with(|| self.0.rank.total_cmp(&other.0.rank))
            .then_with(|| other.0.event.seq.cmp(&self.0.event.seq))
            .then_with(|| {
                self.0
                    .event
                    .id
                    .to_string()
                    .cmp(&other.0.event.id.to_string())
            })
    }
}

#[derive(Debug)]
struct RankedMemoryHit(MemoryItemHit);

impl PartialEq for RankedMemoryHit {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for RankedMemoryHit {}

impl PartialOrd for RankedMemoryHit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for RankedMemoryHit {
    fn cmp(&self, other: &Self) -> Ordering {
        // "Greater" means worse so `BinaryHeap` pops the worst candidate first.
        let left_score = self.0.rerank_score.unwrap_or(0.0);
        let right_score = other.0.rerank_score.unwrap_or(0.0);
        right_score
            .total_cmp(&left_score)
            .then_with(|| self.0.rank.total_cmp(&other.0.rank))
            .then_with(|| other.0.item.updated_at.cmp(&self.0.item.updated_at))
            .then_with(|| self.0.item.id.to_string().cmp(&other.0.item.id.to_string()))
    }
}

fn push_top_journal(heap: &mut BinaryHeap<RankedJournalHit>, hit: JournalSearchHit, limit: usize) {
    if limit == 0 {
        return;
    }
    if heap.len() < limit {
        heap.push(RankedJournalHit(hit));
    } else if let Some(worst) = heap.peek() {
        let candidate = RankedJournalHit(hit);
        if candidate.cmp(worst) == Ordering::Less {
            heap.pop();
            heap.push(candidate);
        }
    }
}

fn push_top_memory(heap: &mut BinaryHeap<RankedMemoryHit>, hit: MemoryItemHit, limit: usize) {
    if limit == 0 {
        return;
    }
    if heap.len() < limit {
        heap.push(RankedMemoryHit(hit));
    } else if let Some(worst) = heap.peek() {
        let candidate = RankedMemoryHit(hit);
        if candidate.cmp(worst) == Ordering::Less {
            heap.pop();
            heap.push(candidate);
        }
    }
}

fn compare_journal_hits(left: &JournalSearchHit, right: &JournalSearchHit) -> Ordering {
    right
        .rerank_score
        .unwrap_or(0.0)
        .total_cmp(&left.rerank_score.unwrap_or(0.0))
        .then_with(|| left.rank.total_cmp(&right.rank))
        .then_with(|| right.event.seq.cmp(&left.event.seq))
        .then_with(|| left.event.id.to_string().cmp(&right.event.id.to_string()))
}

fn compare_memory_hits(left: &MemoryItemHit, right: &MemoryItemHit) -> Ordering {
    right
        .rerank_score
        .unwrap_or(0.0)
        .total_cmp(&left.rerank_score.unwrap_or(0.0))
        .then_with(|| left.rank.total_cmp(&right.rank))
        .then_with(|| right.item.updated_at.cmp(&left.item.updated_at))
        .then_with(|| left.item.id.to_string().cmp(&right.item.id.to_string()))
}

/// SQLite-backed session store.
#[derive(Debug)]
pub struct MemoryStore {
    pub(crate) conn: Connection,
}

impl MemoryStore {
    /// Open a file-backed store, enable WAL, and migrate.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error or a migration failure.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, MemoryError> {
        register_sqlite_vec();
        let conn = Connection::open(path)?;
        let store = Self { conn };
        store.configure()?;
        store.migrate()?;
        Ok(store)
    }

    /// Open an in-memory store for tests. WAL is reported as `memory` by
    /// SQLite; the same migrations and pragmas are applied.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error or a migration failure.
    pub fn open_in_memory() -> Result<Self, MemoryError> {
        register_sqlite_vec();
        let conn = Connection::open_in_memory()?;
        let store = Self { conn };
        store.configure()?;
        store.migrate()?;
        Ok(store)
    }

    fn configure(&self) -> Result<(), MemoryError> {
        self.conn.busy_timeout(Duration::from_secs(5))?;
        let _mode: String = self
            .conn
            .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
        self.conn.pragma_update(None, "synchronous", "NORMAL")?;
        self.conn.pragma_update(None, "foreign_keys", "ON")?;
        self.conn.pragma_update(None, "wal_autocheckpoint", 1000)?;
        Ok(())
    }

    fn migrate(&self) -> Result<(), MemoryError> {
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version >= SCHEMA_VERSION {
            return Ok(());
        }
        if version < 1 {
            let transaction = self.conn.unchecked_transaction()?;
            transaction.execute_batch(MIGRATION_001)?;
            transaction.pragma_update(None, "user_version", 1)?;
            transaction.commit()?;
        }
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < 2 {
            let transaction = self.conn.unchecked_transaction()?;
            transaction.execute_batch(MIGRATION_002)?;
            transaction.pragma_update(None, "user_version", 2)?;
            transaction.commit()?;
        }
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < 3 {
            let transaction = self.conn.unchecked_transaction()?;
            transaction.execute_batch(MIGRATION_003)?;
            transaction.pragma_update(None, "user_version", 3)?;
            transaction.commit()?;
        }
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < 4 {
            let transaction = self.conn.unchecked_transaction()?;
            transaction.execute_batch(MIGRATION_004)?;
            transaction.pragma_update(None, "user_version", 4)?;
            transaction.commit()?;
        }
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < 5 {
            let transaction = self.conn.unchecked_transaction()?;
            transaction.execute_batch(MIGRATION_005)?;
            transaction.pragma_update(None, "user_version", 5)?;
            transaction.commit()?;
        }
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < 6 {
            let transaction = self.conn.unchecked_transaction()?;
            transaction.execute_batch(MIGRATION_006)?;
            transaction.pragma_update(None, "user_version", 6)?;
            transaction.commit()?;
        }
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < 7 {
            let transaction = self.conn.unchecked_transaction()?;
            transaction.execute_batch(MIGRATION_007)?;
            // Backfill existing memory items into the FTS index.
            transaction.execute(BACKFILL_MEMORY_ITEMS_FTS, [])?;
            transaction.pragma_update(None, "user_version", 7)?;
            transaction.commit()?;
        }
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version < 8 {
            let transaction = self.conn.unchecked_transaction()?;
            // Databases written by an intermediate revision of the checks
            // branch recorded version 7 with the verification columns but
            // without the memory FTS table, because their v7 step predated
            // it. Repair both layouts before recording version 8.
            //
            // Layout A: the FTS table and triggers. The DDL is idempotent
            // (`IF NOT EXISTS`), so re-running it on a healthy database only
            // recreates triggers that went missing. The backfill runs only
            // when the table was just created, so live triggers cannot
            // duplicate existing index entries.
            let fts_present: bool = transaction.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'memory_items_fts'",
                [],
                |row| row.get::<_, i64>(0).map(|count| count > 0),
            )?;
            transaction.execute_batch(MIGRATION_007)?;
            if !fts_present {
                transaction.execute(BACKFILL_MEMORY_ITEMS_FTS, [])?;
            }
            // Layout B: the verification columns. SQLite has no
            // `ADD COLUMN IF NOT EXISTS`, so probe first: databases written
            // before the v7 collision was resolved already carry them.
            for (column, sql) in [
                ("verification_status", ADD_VERIFICATION_STATUS),
                ("verification_checks_json", ADD_VERIFICATION_CHECKS),
            ] {
                let present: bool = transaction.query_row(
                    "SELECT COUNT(*) FROM pragma_table_info('sessions') WHERE name = ?1",
                    [column],
                    |row| row.get::<_, i64>(0).map(|count| count > 0),
                )?;
                if !present {
                    transaction.execute(sql, [])?;
                }
            }
            transaction.pragma_update(None, "user_version", 8)?;
            transaction.commit()?;
        }
        Ok(())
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

    /// Current schema version.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error.
    pub fn schema_version(&self) -> Result<i64, MemoryError> {
        Ok(self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))?)
    }

    /// Insert or update a session summary.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or JSON error.
    pub fn upsert_session(&self, summary: &SessionSummary) -> Result<(), MemoryError> {
        let status = serde_json::to_string(&summary.status)?;
        let verification_checks = serde_json::to_string(&summary.verification_checks)?;
        self.conn.execute(
            "INSERT INTO sessions
                (id, title, cwd, model, status, created_at, updated_at, last_seq,
                 event_count, parent_id, verification_status, verification_checks_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(id) DO UPDATE SET
                title = excluded.title,
                cwd = excluded.cwd,
                model = excluded.model,
                status = excluded.status,
                updated_at = excluded.updated_at,
                last_seq = MAX(sessions.last_seq, excluded.last_seq),
                event_count = MAX(sessions.event_count, excluded.event_count),
                parent_id = COALESCE(sessions.parent_id, excluded.parent_id),
                verification_status = excluded.verification_status,
                verification_checks_json = excluded.verification_checks_json",
            params![
                summary.id.to_string(),
                summary.title,
                summary.cwd,
                summary.model,
                status,
                summary.created_at.to_string(),
                summary.updated_at.to_string(),
                summary.last_seq.cast_signed(),
                summary.event_count.cast_signed(),
                summary.parent_id.map(|id| id.to_string()),
                summary.verification_status.as_str(),
                verification_checks,
            ],
        )?;
        Ok(())
    }

    /// Load one session summary.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::SessionNotFound`] or a SQLite/JSON error.
    pub fn session(&self, session_id: SessionId) -> Result<SessionSummary, MemoryError> {
        self.conn
            .query_row(
                "SELECT id, title, cwd, model, status, created_at, updated_at, last_seq,
                        event_count, parent_id, verification_status, verification_checks_json
                 FROM sessions WHERE id = ?1",
                [session_id.to_string()],
                row_to_summary,
            )
            .optional()?
            .ok_or_else(|| MemoryError::SessionNotFound(session_id.to_string()))
    }

    /// Delete one session and all of its journal events, FTS rows, and vector
    /// embeddings in a single transaction.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::SessionNotFound`] when the session does not
    /// exist, or a SQLite error.
    pub fn delete_session(&self, session_id: SessionId) -> Result<(), MemoryError> {
        let transaction = self.conn.unchecked_transaction()?;
        let exists: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM sessions WHERE id = ?1",
            [session_id.to_string()],
            |row| row.get(0),
        )?;
        if exists == 0 {
            return Err(MemoryError::SessionNotFound(session_id.to_string()));
        }
        transaction.execute(
            "DELETE FROM session_notes WHERE session_id = ?1",
            [session_id.to_string()],
        )?;
        transaction.execute(
            "DELETE FROM session_options WHERE session_id = ?1",
            [session_id.to_string()],
        )?;
        let event_ids: Vec<String> = {
            let mut statement =
                transaction.prepare("SELECT id FROM events WHERE session_id = ?1")?;
            let rows = statement.query_map([session_id.to_string()], |row| row.get(0))?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(row?);
            }
            ids
        };
        for event_id in event_ids {
            transaction.execute("DELETE FROM memory_vectors WHERE event_id = ?1", [event_id])?;
        }
        transaction.execute(
            "DELETE FROM events_fts WHERE session_id = ?1",
            [session_id.to_string()],
        )?;
        transaction.execute(
            "DELETE FROM sessions WHERE id = ?1",
            [session_id.to_string()],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Insert or replace the durable runtime options JSON for one session.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::SessionNotFound`] for an unknown session or a
    /// SQLite error.
    pub fn set_session_options(
        &self,
        session_id: SessionId,
        options_json: &str,
    ) -> Result<(), MemoryError> {
        let transaction = self.conn.unchecked_transaction()?;
        let exists: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM sessions WHERE id = ?1",
            [session_id.to_string()],
            |row| row.get(0),
        )?;
        if exists == 0 {
            return Err(MemoryError::SessionNotFound(session_id.to_string()));
        }
        transaction.execute(
            "INSERT INTO session_options (session_id, options_json)
             VALUES (?1, ?2)
             ON CONFLICT(session_id) DO UPDATE SET
                options_json = excluded.options_json",
            params![session_id.to_string(), options_json],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Load the durable runtime options JSON for one session, when present.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error.
    pub fn session_options_json(
        &self,
        session_id: SessionId,
    ) -> Result<Option<String>, MemoryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT options_json FROM session_options WHERE session_id = ?1",
                [session_id.to_string()],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Add a note to one session using compatibility normalization.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::InvalidNote`] for empty or oversized content,
    /// [`MemoryError::SessionNotFound`] when the session is missing, or a
    /// SQLite error.
    pub fn add_session_note(
        &self,
        session_id: SessionId,
        title: &str,
        body: &str,
    ) -> Result<crate::notes::SessionNote, MemoryError> {
        self.session(session_id)?;
        let (title, body) =
            crate::notes::normalize_note_content(title, body).map_err(MemoryError::InvalidNote)?;
        let note = crate::notes::SessionNote {
            id: uuid::Uuid::now_v7().to_string(),
            session_id,
            title,
            body,
            created_at: jiff::Timestamp::now(),
        };
        self.conn.execute(
            "INSERT INTO session_notes (id, session_id, title, body, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                note.id,
                note.session_id.to_string(),
                note.title,
                note.body,
                note.created_at.to_string(),
            ],
        )?;
        Ok(note)
    }

    /// List notes for one session in creation order.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::SessionNotFound`] when the session is missing or
    /// a SQLite error.
    pub fn list_session_notes(
        &self,
        session_id: SessionId,
        limit: u32,
    ) -> Result<Vec<crate::notes::SessionNote>, MemoryError> {
        self.session(session_id)?;
        let limit = i64::from(limit.clamp(1, 1000));
        let mut statement = self.conn.prepare(
            "SELECT id, session_id, title, body, created_at
             FROM session_notes WHERE session_id = ?1
             ORDER BY created_at ASC, id ASC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![session_id.to_string(), limit], row_to_note)?;
        let mut notes = Vec::new();
        for row in rows {
            notes.push(row?);
        }
        Ok(notes)
    }

    /// List notes across all sessions, newest first.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error.
    pub fn list_all_session_notes(
        &self,
        limit: u32,
    ) -> Result<Vec<crate::notes::SessionNote>, MemoryError> {
        let limit = i64::from(limit.clamp(1, 5000));
        let mut statement = self.conn.prepare(
            "SELECT id, session_id, title, body, created_at
             FROM session_notes ORDER BY created_at DESC, id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map(params![limit], row_to_note)?;
        let mut notes = Vec::new();
        for row in rows {
            notes.push(row?);
        }
        Ok(notes)
    }

    /// Delete one note scoped to its owning session.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error. Returns `Ok(false)` when the note does not exist
    /// for that session.
    pub fn delete_session_note(
        &self,
        session_id: SessionId,
        note_id: &str,
    ) -> Result<bool, MemoryError> {
        let changed = self.conn.execute(
            "DELETE FROM session_notes WHERE id = ?1 AND session_id = ?2",
            params![note_id, session_id.to_string()],
        )?;
        Ok(changed > 0)
    }

    /// List sessions, newest first.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or JSON error.
    pub fn list_sessions(&self, limit: u32) -> Result<Vec<SessionSummary>, MemoryError> {
        let mut statement = self.conn.prepare(
            "SELECT id, title, cwd, model, status, created_at, updated_at, last_seq,
                    event_count, parent_id, verification_status, verification_checks_json
             FROM sessions ORDER BY updated_at DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([limit.cast_signed()], row_to_summary)?;
        let mut sessions = Vec::new();
        for row in rows {
            sessions.push(row?);
        }
        Ok(sessions)
    }

    /// Append one event and its FTS projection atomically.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::SessionNotFound`] for an unknown session and
    /// [`MemoryError::EventConflict`] for a duplicate id or sequence.
    pub fn append_event(&self, event: &SessionEvent) -> Result<(), MemoryError> {
        let transaction = self.conn.unchecked_transaction()?;
        let exists: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM sessions WHERE id = ?1",
            [event.session_id.to_string()],
            |row| row.get(0),
        )?;
        if exists == 0 {
            return Err(MemoryError::SessionNotFound(event.session_id.to_string()));
        }
        let kind_json = serde_json::to_string(&event.kind)?;
        let inserted = transaction.execute(
            "INSERT INTO events
                (id, session_id, seq, at, schema_version, kind_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                event.id.to_string(),
                event.session_id.to_string(),
                event.seq.cast_signed(),
                event.at.to_string(),
                event.schema_version.cast_signed(),
                kind_json,
            ],
        );
        match inserted {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == ErrorCode::ConstraintViolation =>
            {
                return Err(MemoryError::EventConflict(format!(
                    "session {} seq {} already exists",
                    event.session_id, event.seq
                )));
            }
            Err(error) => return Err(error.into()),
        }
        transaction.execute(
            "INSERT INTO events_fts (event_id, session_id, text) VALUES (?1, ?2, ?3)",
            params![
                event.id.to_string(),
                event.session_id.to_string(),
                searchable_text(event),
            ],
        )?;
        transaction.execute(
            "UPDATE sessions
             SET last_seq = MAX(last_seq, ?2), updated_at = ?3
             WHERE id = ?1",
            params![
                event.session_id.to_string(),
                event.seq.cast_signed(),
                event.at.to_string(),
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Insert a new session and its first event in one transaction.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::EventConflict`] for duplicate ids/sequences and a
    /// SQLite/JSON error otherwise. Nothing is committed on failure.
    pub fn insert_session_and_event(
        &self,
        summary: &SessionSummary,
        event: &SessionEvent,
    ) -> Result<(), MemoryError> {
        self.insert_session_event_and_options(summary, event, None)
    }

    /// Insert a new session, its first event, and optional initial
    /// `session_options` JSON in one transaction.
    ///
    /// This keeps session-creation markers (such as remote workspace metadata)
    /// atomic with the session row so a crash cannot leave a session without
    /// its required options.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::EventConflict`] for duplicate ids/sequences and a
    /// SQLite/JSON error otherwise. Nothing is committed on failure.
    pub fn insert_session_event_and_options(
        &self,
        summary: &SessionSummary,
        event: &SessionEvent,
        options_json: Option<&str>,
    ) -> Result<(), MemoryError> {
        if event.session_id != summary.id || event.seq != 1 {
            return Err(MemoryError::InvalidData(
                "first event must match the new session and start at seq 1".to_string(),
            ));
        }
        let transaction = self.conn.unchecked_transaction()?;
        let status = serde_json::to_string(&summary.status)?;
        let verification_checks = serde_json::to_string(&summary.verification_checks)?;
        transaction.execute(
            "INSERT INTO sessions
                (id, title, cwd, model, status, created_at, updated_at, last_seq, event_count,
                 verification_status, verification_checks_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                summary.id.to_string(),
                summary.title,
                summary.cwd,
                summary.model,
                status,
                summary.created_at.to_string(),
                summary.updated_at.to_string(),
                summary.last_seq.cast_signed(),
                summary.event_count.cast_signed(),
                summary.verification_status.as_str(),
                verification_checks,
            ],
        )?;
        let kind_json = serde_json::to_string(&event.kind)?;
        transaction.execute(
            "INSERT INTO events
                (id, session_id, seq, at, schema_version, kind_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                event.id.to_string(),
                event.session_id.to_string(),
                event.seq.cast_signed(),
                event.at.to_string(),
                event.schema_version.cast_signed(),
                kind_json,
            ],
        )?;
        transaction.execute(
            "INSERT INTO events_fts (event_id, session_id, text) VALUES (?1, ?2, ?3)",
            params![
                event.id.to_string(),
                event.session_id.to_string(),
                searchable_text(event),
            ],
        )?;
        if let Some(options_json) = options_json {
            transaction.execute(
                "INSERT INTO session_options (session_id, options_json)
                 VALUES (?1, ?2)",
                params![summary.id.to_string(), options_json],
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Append several ordered events and persist the final session projection
    /// in one transaction.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::SessionNotFound`], [`MemoryError::EventConflict`],
    /// or a SQLite/JSON error. Nothing is committed on failure.
    pub fn append_events_and_summary(
        &self,
        events: &[SessionEvent],
        summary: &SessionSummary,
    ) -> Result<(), MemoryError> {
        if events.is_empty() {
            return Err(MemoryError::InvalidData(
                "at least one event is required".to_string(),
            ));
        }
        if events.iter().any(|event| event.session_id != summary.id) {
            return Err(MemoryError::InvalidData(
                "event and summary belong to different sessions".to_string(),
            ));
        }
        let transaction = self.conn.unchecked_transaction()?;
        let exists: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM sessions WHERE id = ?1",
            [summary.id.to_string()],
            |row| row.get(0),
        )?;
        if exists == 0 {
            return Err(MemoryError::SessionNotFound(summary.id.to_string()));
        }
        for event in events {
            let kind_json = serde_json::to_string(&event.kind)?;
            let inserted = transaction.execute(
                "INSERT INTO events
                    (id, session_id, seq, at, schema_version, kind_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    event.id.to_string(),
                    event.session_id.to_string(),
                    event.seq.cast_signed(),
                    event.at.to_string(),
                    event.schema_version.cast_signed(),
                    kind_json,
                ],
            );
            match inserted {
                Ok(_) => {}
                Err(rusqlite::Error::SqliteFailure(error, _))
                    if error.code == ErrorCode::ConstraintViolation =>
                {
                    return Err(MemoryError::EventConflict(format!(
                        "session {} seq {} already exists",
                        event.session_id, event.seq
                    )));
                }
                Err(error) => return Err(error.into()),
            }
            transaction.execute(
                "INSERT INTO events_fts (event_id, session_id, text) VALUES (?1, ?2, ?3)",
                params![
                    event.id.to_string(),
                    event.session_id.to_string(),
                    searchable_text(event),
                ],
            )?;
        }
        let status = serde_json::to_string(&summary.status)?;
        let verification_checks = serde_json::to_string(&summary.verification_checks)?;
        let updated = transaction.execute(
            "UPDATE sessions
             SET title = ?2, cwd = ?3, model = ?4, status = ?5, updated_at = ?6,
                 last_seq = ?7, event_count = ?8, verification_status = ?9,
                 verification_checks_json = ?10
             WHERE id = ?1",
            params![
                summary.id.to_string(),
                summary.title,
                summary.cwd,
                summary.model,
                status,
                summary.updated_at.to_string(),
                summary.last_seq.cast_signed(),
                summary.event_count.cast_signed(),
                summary.verification_status.as_str(),
                verification_checks,
            ],
        )?;
        if updated != 1 {
            return Err(MemoryError::SessionNotFound(summary.id.to_string()));
        }
        transaction.commit()?;
        Ok(())
    }

    /// Append one event and persist its session projection in a single
    /// transaction.
    ///
    /// Unlike [`Self::append_event`], this sets the summary's status, sequence,
    /// and event count exactly, so a crash cannot leave a committed turn event
    /// with an idle projection.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::SessionNotFound`], [`MemoryError::EventConflict`],
    /// or a SQLite/JSON error. Nothing is committed on failure.
    pub fn append_event_and_summary(
        &self,
        event: &SessionEvent,
        summary: &SessionSummary,
    ) -> Result<(), MemoryError> {
        if event.session_id != summary.id {
            return Err(MemoryError::InvalidData(
                "event and summary belong to different sessions".to_string(),
            ));
        }
        let transaction = self.conn.unchecked_transaction()?;
        let exists: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM sessions WHERE id = ?1",
            [event.session_id.to_string()],
            |row| row.get(0),
        )?;
        if exists == 0 {
            return Err(MemoryError::SessionNotFound(event.session_id.to_string()));
        }
        let kind_json = serde_json::to_string(&event.kind)?;
        let inserted = transaction.execute(
            "INSERT INTO events
                (id, session_id, seq, at, schema_version, kind_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                event.id.to_string(),
                event.session_id.to_string(),
                event.seq.cast_signed(),
                event.at.to_string(),
                event.schema_version.cast_signed(),
                kind_json,
            ],
        );
        match inserted {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(error, _))
                if error.code == ErrorCode::ConstraintViolation =>
            {
                return Err(MemoryError::EventConflict(format!(
                    "session {} seq {} already exists",
                    event.session_id, event.seq
                )));
            }
            Err(error) => return Err(error.into()),
        }
        transaction.execute(
            "INSERT INTO events_fts (event_id, session_id, text) VALUES (?1, ?2, ?3)",
            params![
                event.id.to_string(),
                event.session_id.to_string(),
                searchable_text(event),
            ],
        )?;
        let status = serde_json::to_string(&summary.status)?;
        let verification_checks = serde_json::to_string(&summary.verification_checks)?;
        let updated = transaction.execute(
            "UPDATE sessions
             SET title = ?2, cwd = ?3, model = ?4, status = ?5, updated_at = ?6,
                 last_seq = ?7, event_count = ?8, verification_status = ?9,
                 verification_checks_json = ?10
             WHERE id = ?1",
            params![
                summary.id.to_string(),
                summary.title,
                summary.cwd,
                summary.model,
                status,
                summary.updated_at.to_string(),
                summary.last_seq.cast_signed(),
                summary.event_count.cast_signed(),
                summary.verification_status.as_str(),
                verification_checks,
            ],
        )?;
        if updated != 1 {
            return Err(MemoryError::SessionNotFound(summary.id.to_string()));
        }
        transaction.commit()?;
        Ok(())
    }

    /// Newest event in a session, without loading the whole journal.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or schema error.
    pub fn latest_event(&self, session_id: SessionId) -> Result<Option<SessionEvent>, MemoryError> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, session_id, seq, at, schema_version, kind_json
                 FROM events WHERE session_id = ?1 ORDER BY seq DESC LIMIT 1",
                [session_id.to_string()],
                row_to_event,
            )
            .optional()?)
    }

    /// Origin of the most recent `SessionRenamed` event, if any.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or schema error.
    pub fn latest_title_origin(
        &self,
        session_id: SessionId,
    ) -> Result<Option<TitleOrigin>, MemoryError> {
        let mut statement = self
            .conn
            .prepare("SELECT kind_json FROM events WHERE session_id = ?1 ORDER BY seq DESC")?;
        let rows = statement.query_map([session_id.to_string()], |row| row.get::<_, String>(0))?;
        for row in rows {
            let kind: SessionEventKind = serde_json::from_str(&row?)?;
            if let SessionEventKind::SessionRenamed { origin, .. } = kind {
                return Ok(Some(origin));
            }
        }
        Ok(None)
    }

    /// Whether any event exists after `seq`.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error.
    pub fn has_events_after(&self, session_id: SessionId, seq: u64) -> Result<bool, MemoryError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM events WHERE session_id = ?1 AND seq > ?2 LIMIT 1",
            params![session_id.to_string(), seq.cast_signed()],
            |row| row.get(0),
        )?;
        Ok(count > 0)
    }

    /// Most recent events, returned oldest-first.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or schema error.
    pub fn recent_events(
        &self,
        session_id: SessionId,
        limit: u32,
    ) -> Result<Vec<SessionEvent>, MemoryError> {
        let mut statement = self.conn.prepare(
            "SELECT id, session_id, seq, at, schema_version, kind_json
             FROM events WHERE session_id = ?1 ORDER BY seq DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(
            params![session_id.to_string(), limit.cast_signed()],
            row_to_event,
        )?;
        let mut events = Vec::new();
        for row in rows {
            events.push(row?);
        }
        events.reverse();
        Ok(events)
    }

    /// Load a contiguous journal window.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or schema error.
    pub fn load_events(
        &self,
        session_id: SessionId,
        after_seq: u64,
        limit: u32,
    ) -> Result<Vec<SessionEvent>, MemoryError> {
        let mut statement = self.conn.prepare(
            "SELECT id, session_id, seq, at, schema_version, kind_json
             FROM events WHERE session_id = ?1 AND seq > ?2
             ORDER BY seq ASC LIMIT ?3",
        )?;
        let rows = statement.query_map(
            params![
                session_id.to_string(),
                after_seq.cast_signed(),
                limit.cast_signed()
            ],
            row_to_event,
        )?;
        let mut events = Vec::new();
        for row in rows {
            events.push(row?);
        }
        Ok(events)
    }

    /// Full-text search across journal events.
    ///
    /// This preserves existing exact FTS behavior.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or schema error.
    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<SearchHit>, MemoryError> {
        let hits = self.search_journal(query, limit, SearchMode::Exact, None)?;
        Ok(hits
            .into_iter()
            .map(|hit| SearchHit {
                event: hit.event,
                rank: hit.rank,
            })
            .collect())
    }

    /// Search journal events using exact FTS5 or hybrid local reranking.
    ///
    /// When `mode` is [`SearchMode::Exact`] (default), results are the same as
    /// [`Self::search`] and reranking is not applied. When `mode` is
    /// [`SearchMode::Hybrid`], FTS5 candidates are reranked deterministically by
    /// a local scorer (default: character trigram cosine). No remote network
    /// calls are made.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or schema error.
    pub fn search_journal(
        &self,
        query: &str,
        limit: u32,
        mode: SearchMode,
        reranker: Option<&dyn LocalReranker>,
    ) -> Result<Vec<JournalSearchHit>, MemoryError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Some(fts) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let candidate_limit = match mode {
            SearchMode::Exact => limit,
            SearchMode::Hybrid => limit.max(DEFAULT_RERANK_CANDIDATES),
        };
        let mut statement = self.conn.prepare(
            "SELECT e.id, e.session_id, e.seq, e.at, e.schema_version, e.kind_json,
                    bm25(events_fts) AS rank
             FROM events_fts
             JOIN events e ON e.id = events_fts.event_id
             WHERE events_fts MATCH ?1
             ORDER BY rank ASC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![fts, candidate_limit.cast_signed()], |row| {
            Ok((row_to_event(row)?, row.get::<_, f64>(6)?))
        })?;
        if !matches!(mode, SearchMode::Hybrid) {
            let mut hits = Vec::new();
            for row in rows {
                let (event, rank) = row?;
                hits.push(JournalSearchHit {
                    event,
                    rank,
                    rerank_score: None,
                });
                if hits.len() == limit as usize {
                    break;
                }
            }
            return Ok(hits);
        }

        // Always include nonlexical candidates for paraphrase recall, even when
        // FTS has lexical hits. Scan all rows (not just the newest window) so
        // relevant older records are not excluded before reranking. Offline only.
        // Score rows lazily and keep only a bounded top-K set in memory.
        let mut lexical_ids: std::collections::HashSet<EventId> = std::collections::HashSet::new();
        let default = TrigramReranker;
        let reranker = reranker.unwrap_or(&default);
        let limit_usize = limit as usize;
        let mut top: BinaryHeap<RankedJournalHit> = BinaryHeap::with_capacity(limit_usize + 1);

        for row in rows {
            let (event, rank) = row?;
            lexical_ids.insert(event.id);
            let text = searchable_text(&event);
            let score = reranker.score(query, &text);
            push_top_journal(
                &mut top,
                JournalSearchHit {
                    event,
                    rank,
                    rerank_score: Some(score),
                },
                limit_usize,
            );
        }

        let mut fallback = self.conn.prepare(
            "SELECT id, session_id, seq, at, schema_version, kind_json
             FROM events",
        )?;
        let rows = fallback.query_map([], row_to_event)?;
        for row in rows {
            let event = row?;
            if lexical_ids.contains(&event.id) {
                continue;
            }
            let text = searchable_text(&event);
            let score = reranker.score(query, &text);
            if score <= 0.0 {
                continue;
            }
            push_top_journal(
                &mut top,
                JournalSearchHit {
                    event,
                    rank: 0.0,
                    rerank_score: Some(score),
                },
                limit_usize,
            );
        }

        let mut hits: Vec<JournalSearchHit> = top.into_iter().map(|hit| hit.0).collect();
        hits.sort_by(compare_journal_hits);
        Ok(hits)
    }

    /// Full-text search across stored CoALA memory items.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or schema error.
    pub fn search_memory_items(
        &self,
        query: &str,
        limit: u32,
        mode: SearchMode,
        reranker: Option<&dyn LocalReranker>,
    ) -> Result<Vec<MemoryItemHit>, MemoryError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Some(fts) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let candidate_limit = match mode {
            SearchMode::Exact => limit,
            SearchMode::Hybrid => limit.max(DEFAULT_RERANK_CANDIDATES),
        };
        let mut statement = self.conn.prepare(
            "SELECT m.id, m.layer, m.content, m.source_event_id, m.metadata_json,
                    m.created_at, m.updated_at, bm25(memory_items_fts) AS rank
             FROM memory_items_fts
             JOIN memory_items m ON m.id = memory_items_fts.item_id
             WHERE memory_items_fts MATCH ?1
             ORDER BY rank ASC LIMIT ?2",
        )?;
        let rows = statement.query_map(
            params![fts, candidate_limit.cast_signed()],
            row_to_memory_item_hit,
        )?;
        if !matches!(mode, SearchMode::Hybrid) {
            let mut hits = Vec::new();
            for row in rows {
                hits.push(row?);
                if hits.len() == limit as usize {
                    break;
                }
            }
            return Ok(hits);
        }

        // Always include nonlexical candidates for paraphrase recall, even when
        // FTS has lexical hits. Scan all rows (not just the newest window) so
        // relevant older records are not excluded before reranking. Offline only.
        // Score rows lazily and keep only a bounded top-K set in memory.
        let mut lexical_ids: std::collections::HashSet<crate::coala::MemoryId> =
            std::collections::HashSet::new();
        let default = TrigramReranker;
        let reranker = reranker.unwrap_or(&default);
        let limit_usize = limit as usize;
        let mut top: BinaryHeap<RankedMemoryHit> = BinaryHeap::with_capacity(limit_usize + 1);

        for row in rows {
            let mut hit = row?;
            lexical_ids.insert(hit.item.id);
            hit.rerank_score = Some(reranker.score(query, &hit.item.content));
            push_top_memory(&mut top, hit, limit_usize);
        }

        let mut fallback = self.conn.prepare(
            "SELECT id, layer, content, source_event_id, metadata_json,
                    created_at, updated_at, 0.0 AS rank
             FROM memory_items",
        )?;
        let rows = fallback.query_map([], row_to_memory_item_hit)?;
        for row in rows {
            let hit = row?;
            if lexical_ids.contains(&hit.item.id) {
                continue;
            }
            let score = reranker.score(query, &hit.item.content);
            if score <= 0.0 {
                continue;
            }
            let mut hit = hit;
            hit.rerank_score = Some(score);
            push_top_memory(&mut top, hit, limit_usize);
        }

        let mut hits: Vec<MemoryItemHit> = top.into_iter().map(|hit| hit.0).collect();
        hits.sort_by(compare_memory_hits);
        Ok(hits)
    }

    /// The sqlite-vec extension version.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error.
    pub fn vec_version(&self) -> Result<String, MemoryError> {
        Ok(self
            .conn
            .query_row("SELECT vec_version()", [], |row| row.get(0))?)
    }

    /// Insert or replace one event embedding.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::InvalidData`] for a wrong dimension, or a SQLite
    /// error.
    pub fn upsert_embedding(
        &self,
        event_id: EventId,
        embedding: &[f32],
    ) -> Result<(), MemoryError> {
        if embedding.len() != EMBEDDING_DIM {
            return Err(MemoryError::InvalidData(format!(
                "embedding has {} dimensions, expected {EMBEDDING_DIM}",
                embedding.len()
            )));
        }
        let json = serde_json::to_string(embedding)?;
        let transaction = self.conn.unchecked_transaction()?;
        transaction.execute(
            "DELETE FROM memory_vectors WHERE event_id = ?1",
            [event_id.to_string()],
        )?;
        transaction.execute(
            "INSERT INTO memory_vectors (event_id, embedding) VALUES (?1, ?2)",
            params![event_id.to_string(), json],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Nearest-neighbor search through sqlite-vec.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::InvalidData`] for a wrong dimension, or a SQLite
    /// error.
    pub fn vector_search(
        &self,
        embedding: &[f32],
        limit: u32,
    ) -> Result<Vec<VectorHit>, MemoryError> {
        if embedding.len() != EMBEDDING_DIM {
            return Err(MemoryError::InvalidData(format!(
                "query embedding has {} dimensions, expected {EMBEDDING_DIM}",
                embedding.len()
            )));
        }
        let mut statement = self.conn.prepare(
            "SELECT event_id, distance FROM memory_vectors
             WHERE embedding MATCH ?1 AND k = ?2
             ORDER BY distance ASC",
        )?;
        let rows = statement.query_map(
            params![serde_json::to_string(embedding)?, limit.cast_signed()],
            |row| {
                let event_id: String = row.get(0)?;
                Ok(VectorHit {
                    event_id: event_id.parse().map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            0,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                    })?,
                    distance: row.get(1)?,
                })
            },
        )?;
        let mut hits = Vec::new();
        for row in rows {
            hits.push(row?);
        }
        Ok(hits)
    }

    /// Combined FTS5 + sqlite-vec search with reciprocal-rank fusion (k=60).
    ///
    /// # Errors
    ///
    /// Returns a SQLite or schema error.
    pub fn hybrid_search(
        &self,
        query: &str,
        embedding: &[f32],
        limit: u32,
    ) -> Result<Vec<HybridHit>, MemoryError> {
        let candidate_limit = limit.saturating_mul(4).max(1);
        let fts = self.search(query, candidate_limit)?;
        let vectors = self.vector_search(embedding, candidate_limit)?;
        let fts_ids: Vec<EventId> = fts.iter().map(|hit| hit.event.id).collect();
        let vector_ids: Vec<EventId> = vectors.iter().map(|hit| hit.event_id).collect();
        let fused = rrf_fuse(&fts_ids, &vector_ids, RRF_K, limit as usize);
        let mut results = Vec::new();
        for rank in fused {
            results.push(HybridHit {
                event: self.event(rank.event_id)?,
                score: rank.score,
                fts_rank: rank.fts_rank,
                vector_rank: rank.vector_rank,
            });
        }
        Ok(results)
    }

    /// Load one event by id.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or schema error.
    pub fn event(&self, event_id: EventId) -> Result<SessionEvent, MemoryError> {
        self.conn
            .query_row(
                "SELECT id, session_id, seq, at, schema_version, kind_json
                 FROM events WHERE id = ?1",
                [event_id.to_string()],
                row_to_event,
            )
            .optional()?
            .ok_or_else(|| MemoryError::InvalidData(format!("event not found: {event_id}")))
    }

    /// Run SQLite's full integrity check.
    ///
    /// A healthy database returns `vec!["ok"]`; SQLite errors are returned as
    /// `Err`, and corruption findings are returned as a vector of messages.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error when the check itself cannot run.
    pub fn integrity_check(&self) -> Result<Vec<String>, MemoryError> {
        let mut statement = self.conn.prepare("PRAGMA integrity_check")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        let mut findings = Vec::new();
        for row in rows {
            findings.push(row?);
        }
        Ok(findings)
    }

    /// Force a WAL checkpoint.
    ///
    /// # Errors
    ///
    /// Returns a SQLite error.
    pub fn checkpoint(&self) -> Result<(), MemoryError> {
        let _: (i64, i64, i64) =
            self.conn
                .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?;
        Ok(())
    }
}

/// One vector search hit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VectorHit {
    /// Event id stored in the vector index.
    pub event_id: EventId,
    /// Cosine distance (lower is closer).
    pub distance: f64,
}

/// One fused hybrid hit.
#[derive(Debug, Clone, PartialEq)]
pub struct HybridHit {
    /// Matching event.
    pub event: SessionEvent,
    /// RRF score.
    pub score: f64,
    /// 1-based FTS rank, when present.
    pub fts_rank: Option<u32>,
    /// 1-based vector rank, when present.
    pub vector_rank: Option<u32>,
}

/// One fused rank entry.
#[derive(Debug, Clone, PartialEq)]
pub struct FusedRank {
    /// Event id.
    pub event_id: EventId,
    /// RRF score.
    pub score: f64,
    /// 1-based FTS rank, when present.
    pub fts_rank: Option<u32>,
    /// 1-based vector rank, when present.
    pub vector_rank: Option<u32>,
}

/// Reciprocal-rank fusion with the standard k constant.
#[must_use]
pub fn rrf_fuse(fts: &[EventId], vectors: &[EventId], k: u32, limit: usize) -> Vec<FusedRank> {
    let mut fused: std::collections::BTreeMap<EventId, FusedRank> =
        std::collections::BTreeMap::new();
    for (index, event_id) in fts.iter().enumerate() {
        let rank = (index + 1) as u32;
        let entry = fused.entry(*event_id).or_insert(FusedRank {
            event_id: *event_id,
            score: 0.0,
            fts_rank: None,
            vector_rank: None,
        });
        entry.score += 1.0 / f64::from(k + rank);
        entry.fts_rank = Some(rank);
    }
    for (index, event_id) in vectors.iter().enumerate() {
        let rank = (index + 1) as u32;
        let entry = fused.entry(*event_id).or_insert(FusedRank {
            event_id: *event_id,
            score: 0.0,
            fts_rank: None,
            vector_rank: None,
        });
        entry.score += 1.0 / f64::from(k + rank);
        entry.vector_rank = Some(rank);
    }
    let mut ranked: Vec<FusedRank> = fused.into_values().collect();
    ranked.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.event_id.cmp(&right.event_id))
    });
    ranked.truncate(limit);
    ranked
}

fn register_sqlite_vec() {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        // SAFETY: `sqlite3_vec_init` is the sqlite-vec extension entry point
        // linked into this binary by the `sqlite-vec` crate. Registration is
        // process-wide, idempotent, and required before creating `vec0`
        // virtual tables. This is the only unsafe call in the crate.
        type ExtensionInit = unsafe extern "C" fn(
            *mut rusqlite::ffi::sqlite3,
            *mut *mut std::os::raw::c_char,
            *const rusqlite::ffi::sqlite3_api_routines,
        ) -> std::os::raw::c_int;
        unsafe {
            rusqlite::ffi::sqlite3_auto_extension(Some(std::mem::transmute::<
                *const (),
                ExtensionInit,
            >(
                sqlite_vec::sqlite3_vec_init as *const (),
            )));
        }
    });
}

fn row_to_note(row: &rusqlite::Row<'_>) -> rusqlite::Result<crate::notes::SessionNote> {
    let session_id: String = row.get(1)?;
    let session_id = session_id.parse().map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let created_at = parse_timestamp(&row.get::<_, String>(4)?, 4)?;
    Ok(crate::notes::SessionNote {
        id: row.get(0)?,
        session_id,
        title: row.get(2)?,
        body: row.get(3)?,
        created_at,
    })
}

fn row_to_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionSummary> {
    let status_json: String = row.get(4)?;
    let status: SessionStatus = serde_json::from_str(&status_json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let created_at: String = row.get(5)?;
    let updated_at: String = row.get(6)?;
    let parent_id: Option<String> = row.get(9)?;
    let verification_status: String = row.get(10)?;
    let verification_checks_json: String = row.get(11)?;
    let verification_status = parse_verification_status(&verification_status, 10)?;
    let verification_checks: Vec<VerificationCheckResult> =
        serde_json::from_str(&verification_checks_json).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                11,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;
    Ok(SessionSummary {
        id: parse_column(row, 0)?,
        parent_id: parent_id
            .map(|value| {
                value.parse().map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        9,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })
            })
            .transpose()?,
        title: row.get(1)?,
        cwd: row.get(2)?,
        model: row.get(3)?,
        status,
        created_at: parse_timestamp(&created_at, 5)?,
        updated_at: parse_timestamp(&updated_at, 6)?,
        last_seq: row.get::<_, i64>(7)?.cast_unsigned(),
        event_count: row.get::<_, i64>(8)?.cast_unsigned(),
        verification_status,
        verification_checks,
    })
}

fn parse_verification_status(value: &str, index: usize) -> rusqlite::Result<VerificationStatus> {
    match value {
        "not_checked" => Ok(VerificationStatus::NotChecked),
        "passed" => Ok(VerificationStatus::Passed),
        "failed" => Ok(VerificationStatus::Failed),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unknown verification status: {other}"),
            )),
        )),
    }
}

fn row_to_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionEvent> {
    let kind_json: String = row.get(5)?;
    let kind = serde_json::from_str(&kind_json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let at: String = row.get(3)?;
    Ok(SessionEvent {
        id: parse_column(row, 0)?,
        session_id: parse_column(row, 1)?,
        seq: row.get::<_, i64>(2)?.cast_unsigned(),
        at: parse_timestamp(&at, 3)?,
        schema_version: row.get::<_, i64>(4)? as u32,
        kind,
    })
}

fn row_to_memory_item_hit(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryItemHit> {
    let layer_str: String = row.get(1)?;
    let layer = layer_str
        .parse::<crate::coala::MemoryLayer>()
        .map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;
    let source_event_id: Option<String> = row.get(3)?;
    let metadata_json: String = row.get(4)?;
    let metadata = serde_json::from_str(&metadata_json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(error))
    })?;
    let created_at = parse_timestamp(&row.get::<_, String>(5)?, 5)?;
    let updated_at = parse_timestamp(&row.get::<_, String>(6)?, 6)?;
    let item = crate::coala::MemoryItem {
        id: parse_column(row, 0)?,
        layer,
        content: row.get(2)?,
        source_event_id: source_event_id
            .map(|value| {
                value.parse().map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        3,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })
            })
            .transpose()?,
        metadata,
        created_at,
        updated_at,
    };
    Ok(MemoryItemHit {
        item,
        rank: row.get(7)?,
        rerank_score: None,
    })
}

fn parse_column<T: std::str::FromStr>(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<T>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    let value: String = row.get(index)?;
    value.parse().map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

fn parse_timestamp(value: &str, index: usize) -> rusqlite::Result<jiff::Timestamp> {
    value.parse().map_err(|error: jiff::Error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

const MIGRATION_001: &str = r"
CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY NOT NULL,
    title TEXT NOT NULL,
    cwd TEXT NOT NULL,
    model TEXT NOT NULL,
    status TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    last_seq INTEGER NOT NULL DEFAULT 0,
    event_count INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS events (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    at TEXT NOT NULL,
    schema_version INTEGER NOT NULL,
    kind_json TEXT NOT NULL,
    UNIQUE(session_id, seq)
);

CREATE INDEX IF NOT EXISTS events_session_seq ON events(session_id, seq);
CREATE INDEX IF NOT EXISTS sessions_updated ON sessions(updated_at DESC);

CREATE VIRTUAL TABLE IF NOT EXISTS events_fts USING fts5(
    event_id UNINDEXED,
    session_id UNINDEXED,
    text,
    tokenize = 'unicode61'
);
";

const MIGRATION_002: &str = r"
CREATE VIRTUAL TABLE IF NOT EXISTS memory_vectors USING vec0(
    event_id TEXT PRIMARY KEY,
    embedding float[384]
);
";

const MIGRATION_003: &str = r"
CREATE TABLE IF NOT EXISTS memory_items (
    id TEXT PRIMARY KEY NOT NULL,
    layer TEXT NOT NULL,
    content TEXT NOT NULL,
    source_event_id TEXT,
    metadata_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS memory_items_layer ON memory_items(layer, updated_at DESC);

CREATE TABLE IF NOT EXISTS memory_oplog (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    op TEXT NOT NULL,
    item_id TEXT NOT NULL,
    layer TEXT,
    payload_json TEXT NOT NULL,
    at TEXT NOT NULL
);

CREATE TRIGGER IF NOT EXISTS memory_oplog_no_update
BEFORE UPDATE ON memory_oplog
BEGIN
    SELECT RAISE(ABORT, 'memory_oplog is append-only');
END;

CREATE TRIGGER IF NOT EXISTS memory_oplog_no_delete
BEFORE DELETE ON memory_oplog
BEGIN
    SELECT RAISE(ABORT, 'memory_oplog is append-only');
END;

CREATE TABLE IF NOT EXISTS memory_snapshots (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at TEXT NOT NULL,
    up_to_oplog_seq INTEGER NOT NULL,
    item_count INTEGER NOT NULL,
    payload_json TEXT NOT NULL
);

CREATE TRIGGER IF NOT EXISTS memory_snapshots_no_update
BEFORE UPDATE ON memory_snapshots
BEGIN
    SELECT RAISE(ABORT, 'memory snapshots are frozen');
END;

CREATE TRIGGER IF NOT EXISTS memory_snapshots_no_delete
BEFORE DELETE ON memory_snapshots
BEGIN
    SELECT RAISE(ABORT, 'memory snapshots are frozen');
END;
";

const MIGRATION_004: &str = r"
ALTER TABLE sessions ADD COLUMN parent_id TEXT;
";

const MIGRATION_005: &str = r"
CREATE TABLE IF NOT EXISTS session_notes (
    id TEXT PRIMARY KEY NOT NULL,
    session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS session_notes_session ON session_notes(session_id, created_at ASC);
";

const MIGRATION_006: &str = r"
CREATE TABLE IF NOT EXISTS session_options (
    session_id TEXT PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    options_json TEXT NOT NULL
);
";

const MIGRATION_007: &str = r"
CREATE VIRTUAL TABLE IF NOT EXISTS memory_items_fts USING fts5(
    item_id UNINDEXED,
    layer UNINDEXED,
    content,
    tokenize = 'unicode61'
);

CREATE TRIGGER IF NOT EXISTS memory_items_ai AFTER INSERT ON memory_items BEGIN
    INSERT INTO memory_items_fts (item_id, layer, content)
    VALUES (new.id, new.layer, new.content);
END;

CREATE TRIGGER IF NOT EXISTS memory_items_ad AFTER DELETE ON memory_items BEGIN
    DELETE FROM memory_items_fts WHERE item_id = old.id;
END;

CREATE TRIGGER IF NOT EXISTS memory_items_au AFTER UPDATE ON memory_items BEGIN
    DELETE FROM memory_items_fts WHERE item_id = old.id;
    INSERT INTO memory_items_fts (item_id, layer, content)
    VALUES (new.id, new.layer, new.content);
END;
";

/// Schema v7 step: index memory items that existed before the FTS table
/// was created. Also used by the v8 step to repair an FTS table that the
/// intermediate version-7 layout never had.
const BACKFILL_MEMORY_ITEMS_FTS: &str = "INSERT INTO memory_items_fts (item_id, layer, content) SELECT id, layer, content FROM memory_items";

/// Schema v8 step: verification columns on `sessions`.
const ADD_VERIFICATION_STATUS: &str =
    "ALTER TABLE sessions ADD COLUMN verification_status TEXT NOT NULL DEFAULT 'not_checked'";

/// Schema v8 step: serialized verification checks on `sessions`.
const ADD_VERIFICATION_CHECKS: &str =
    "ALTER TABLE sessions ADD COLUMN verification_checks_json TEXT NOT NULL DEFAULT '[]'";

/// Build a summary for tests and the daemon.
#[must_use]
pub fn new_summary(
    title: impl Into<String>,
    cwd: impl Into<String>,
    model: impl Into<String>,
) -> SessionSummary {
    let now = jiff::Timestamp::now();
    SessionSummary {
        id: SessionId::new(),
        parent_id: None,
        title: title.into(),
        cwd: cwd.into(),
        model: model.into(),
        status: SessionStatus::Active,
        created_at: now,
        updated_at: now,
        last_seq: 0,
        event_count: 0,
        verification_status: VerificationStatus::NotChecked,
        verification_checks: Vec::new(),
    }
}

/// Build a user-message event for tests and daemon helpers.
#[must_use]
pub fn user_event(session_id: SessionId, seq: u64, text: impl Into<String>) -> SessionEvent {
    SessionEvent::new(
        session_id,
        seq,
        fcode_protocol::SessionEventKind::UserMessage {
            turn_id: TurnId::new(),
            text: text.into(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (tempfile::TempDir, MemoryStore) {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = MemoryStore::open(dir.path().join("fcode.sqlite3")).expect("store");
        (dir, store)
    }

    #[test]
    fn migrations_enable_wal_and_fts5() {
        let (_dir, store) = temp_store();
        assert_eq!(store.journal_mode().expect("journal mode"), "wal");
        assert_eq!(store.integrity_check().expect("integrity"), vec!["ok"]);
        assert_eq!(
            store.schema_version().expect("schema version"),
            SCHEMA_VERSION
        );
        let fts: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM events_fts", [], |row| row.get(0))
            .expect("fts5 table");
        assert_eq!(fts, 0);
        assert!(
            store
                .vec_version()
                .expect("sqlite-vec version")
                .starts_with('v')
        );
    }

    #[test]
    fn session_options_persist_across_reopen_and_delete_with_session() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("options.sqlite3");
        let session = new_summary("options", "/workspace/fcode", "mock-provider/a");
        {
            let store = MemoryStore::open(&path).expect("store");
            store.upsert_session(&session).expect("session");
            assert_eq!(store.session_options_json(session.id).expect("load"), None);
            store
                .set_session_options(session.id, r#"{"max_session_cost_usd":0.5}"#)
                .expect("set");
            store
                .set_session_options(session.id, r#"{"max_session_cost_usd":1.5}"#)
                .expect("replace");
        }
        let store = MemoryStore::open(&path).expect("reopen");
        assert_eq!(
            store.session_options_json(session.id).expect("load"),
            Some(r#"{"max_session_cost_usd":1.5}"#.to_string())
        );
        store.delete_session(session.id).expect("delete");
        assert_eq!(store.session_options_json(session.id).expect("load"), None);
    }

    #[test]
    fn session_upsert_round_trips_and_lists_newest_first() {
        let (_dir, store) = temp_store();
        let first = new_summary("first", "/one", "mock-provider/a");
        let mut second = new_summary("second", "/two", "mock-provider/b");
        second.status = SessionStatus::Idle;
        second.updated_at = first.updated_at + jiff::SignedDuration::from_secs(5);
        store.upsert_session(&first).expect("first");
        store.upsert_session(&second).expect("second");

        let loaded = store.session(second.id).expect("load");
        assert_eq!(loaded, second);
        let listed = store.list_sessions(10).expect("list");
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, second.id);

        let mut updated = first.clone();
        updated.title = "renamed".to_string();
        updated.last_seq = 7;
        store.upsert_session(&updated).expect("update");
        assert_eq!(store.session(first.id).expect("first").title, "renamed");
        assert!(matches!(
            store.session(SessionId::new()),
            Err(MemoryError::SessionNotFound(_))
        ));
    }

    #[test]
    fn events_round_trip_and_conflicts_are_rejected() {
        let (_dir, store) = temp_store();
        let summary = new_summary("journal", "/repo", "mock-provider/model");
        store.upsert_session(&summary).expect("session");
        let first = user_event(summary.id, 1, "find the memory leak");
        let second = SessionEvent::new(
            summary.id,
            2,
            fcode_protocol::SessionEventKind::AssistantMessage {
                turn_id: TurnId::new(),
                text: "use the profiler".to_string(),
                reasoning: Some("heap grows".to_string()),
                model: "mock-provider/model".to_string(),
                usage: None,
            },
        );
        store.append_event(&first).expect("first");
        store.append_event(&second).expect("second");
        let loaded = store.load_events(summary.id, 0, 10).expect("load");
        assert_eq!(loaded, vec![first.clone(), second]);
        assert_eq!(
            store.load_events(summary.id, 1, 10).expect("after").len(),
            1
        );
        assert_eq!(store.session(summary.id).expect("summary").last_seq, 2);

        assert!(matches!(
            store.append_event(&first),
            Err(MemoryError::EventConflict(_))
        ));
        assert!(matches!(
            store.append_event(&user_event(SessionId::new(), 1, "orphan")),
            Err(MemoryError::SessionNotFound(_))
        ));
    }

    #[test]
    fn recent_events_returns_the_newest_window_oldest_first() {
        let (_dir, store) = temp_store();
        let summary = new_summary("recent", "/repo", "mock-provider/model");
        store.upsert_session(&summary).expect("session");
        for seq in 1..=4 {
            store
                .append_event(&user_event(summary.id, seq, format!("event {seq}")))
                .expect("event");
        }
        let recent = store.recent_events(summary.id, 2).expect("recent");
        assert_eq!(
            recent.iter().map(|event| event.seq).collect::<Vec<_>>(),
            vec![3, 4]
        );
        assert!(recent[0].seq < recent[1].seq);
        assert!(
            store
                .recent_events(SessionId::new(), 2)
                .expect("unknown session")
                .is_empty()
        );
    }

    #[test]
    fn fts5_search_finds_events_and_quotes_special_terms() {
        let (_dir, store) = temp_store();
        let summary = new_summary("search", "/repo", "mock-provider/model");
        store.upsert_session(&summary).expect("session");
        store
            .append_event(&user_event(summary.id, 1, "find the memory leak"))
            .expect("user");
        let tool = SessionEvent::new(
            summary.id,
            2,
            fcode_protocol::SessionEventKind::ToolCallCompleted {
                turn_id: TurnId::new(),
                call_id: fcode_protocol::ToolCallId::new(),
                ok: true,
                output: "valgrind reports no heap growth".to_string(),
                duration_ms: 12,
                reason: None,
                timeout_ms: None,
            },
        );
        store.append_event(&tool).expect("tool");

        let hits = store.search("memory", 10).expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].event.seq, 1);
        let hits = store.search("valgrind", 10).expect("search tool");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].event.id, tool.id);
        assert!(store.search("a\"b", 10).expect("quoted").is_empty());
        assert!(store.search("   ", 10).expect("empty").is_empty());
        assert!(store.search("memory", 0).expect("zero").is_empty());
    }

    #[test]
    fn exact_search_compatibility_is_unchanged_when_hybrid_disabled() {
        let (_dir, store) = temp_store();
        let summary = new_summary("compat", "/repo", "mock-provider/model");
        store.upsert_session(&summary).expect("session");
        let first = user_event(summary.id, 1, "allocator memory leak");
        let second = user_event(summary.id, 2, "banana pancake recipe");
        store.append_event(&first).expect("first");
        store.append_event(&second).expect("second");

        let exact = store.search("memory", 10).expect("exact");
        let explicit = store
            .search_journal("memory", 10, SearchMode::Exact, None)
            .expect("explicit exact");
        let explicit_ids: Vec<_> = explicit.iter().map(|hit| hit.event.id).collect();
        let exact_ids: Vec<_> = exact.iter().map(|hit| hit.event.id).collect();
        assert_eq!(explicit_ids, exact_ids);
        assert!(explicit.iter().all(|hit| hit.rerank_score.is_none()));
    }

    #[test]
    fn hybrid_local_rerank_recalls_paraphrase_offline() {
        let (_dir, store) = temp_store();
        let summary = new_summary("hybrid-memory", "/repo", "mock-provider/model");
        store.upsert_session(&summary).expect("session");
        // Lexical mismatch: query uses "allocator heap leak", doc uses "memory leak in allocator".
        // FTS may miss or rank poorly depending on terms; local trigram reranker should lift it.
        let relevant = user_event(
            summary.id,
            1,
            "memory leak in the allocator during indexing",
        );
        let distractor = user_event(
            summary.id,
            2,
            "heap profiler screenshot stored in docs folder",
        );
        let filler = user_event(summary.id, 3, "updated README with install instructions");
        store.append_event(&relevant).expect("relevant");
        store.append_event(&distractor).expect("distractor");
        store.append_event(&filler).expect("filler");

        let hits = store
            .search_journal("allocator heap leak", 2, SearchMode::Hybrid, None)
            .expect("hybrid");
        assert!(!hits.is_empty());
        assert_eq!(hits[0].event.id, relevant.id);
        assert!(hits[0].rerank_score.unwrap_or(0.0) > 0.0);

        // Exact mode remains deterministic and does not fabricate rerank scores.
        let exact = store
            .search_journal("allocator heap leak", 10, SearchMode::Exact, None)
            .expect("exact");
        assert!(exact.iter().all(|hit| hit.rerank_score.is_none()));
    }

    #[test]
    fn hybrid_journal_keeps_paraphrase_when_lexical_hit_exists() {
        let (_dir, store) = temp_store();
        let summary = new_summary("hybrid-memory", "/repo", "mock-provider/model");
        store.upsert_session(&summary).expect("session");
        let relevant = user_event(
            summary.id,
            1,
            "memory leak in the allocator during indexing",
        );
        let lexical_noise = user_event(
            summary.id,
            2,
            format!(
                "allocator heap leak {}",
                "banana pancake recipe ".repeat(200)
            ),
        );
        store.append_event(&relevant).expect("relevant");
        store.append_event(&lexical_noise).expect("noise");

        let hits = store
            .search_journal("allocator heap leak", 10, SearchMode::Hybrid, None)
            .expect("hybrid");
        assert!(
            hits.iter().any(|hit| hit.event.id == relevant.id),
            "paraphrase-relevant journal record must remain when a lexical hit exists"
        );
    }

    #[test]
    fn hybrid_journal_limit_zero_short_circuits_and_top_k_keeps_old_records() {
        let (_dir, store) = temp_store();
        let summary = new_summary("hybrid-limit", "/repo", "mock-provider/model");
        store.upsert_session(&summary).expect("session");

        let relevant_old = user_event(summary.id, 1, "allocator heap leak in allocator memory");
        store.append_event(&relevant_old).expect("old relevant");

        for seq in 2..=249 {
            let text = if seq == 120 {
                "allocator heap leak in parser cache".to_string()
            } else {
                format!("banana pancake recipe note {seq} {}", "filler ".repeat(8))
            };
            store
                .append_event(&user_event(summary.id, seq, text))
                .expect("filler");
        }
        let distractor_new = user_event(summary.id, 250, "allocator note");
        store.append_event(&distractor_new).expect("new distractor");

        let empty = store
            .search_journal("allocator heap leak", 0, SearchMode::Hybrid, None)
            .expect("limit zero");
        assert!(empty.is_empty());

        let hits = store
            .search_journal("allocator heap leak", 2, SearchMode::Hybrid, None)
            .expect("hybrid top-k");
        assert_eq!(hits.len(), 2);
        assert!(
            hits.iter().any(|hit| hit.event.id == relevant_old.id),
            "old relevant record must remain discoverable in bounded top-k results"
        );
        assert!(hits[0].rerank_score.unwrap_or(0.0) >= hits[1].rerank_score.unwrap_or(0.0));
    }

    #[test]
    fn hybrid_memory_items_limit_zero_short_circuits_and_top_k_keeps_old_records() {
        let (_dir, store) = temp_store();
        let relevant_old = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Semantic,
            "allocator heap leak in allocator memory".to_string(),
        );
        store.put_memory_item(&relevant_old).expect("old relevant");

        for idx in 0..248 {
            let item = if idx == 120 {
                crate::coala::MemoryItem::new(
                    crate::coala::MemoryLayer::Semantic,
                    "allocator heap leak in parser cache".to_string(),
                )
            } else {
                crate::coala::MemoryItem::new(
                    crate::coala::MemoryLayer::Semantic,
                    format!("banana pancake recipe note {idx} {}", "filler ".repeat(8)),
                )
            };
            store.put_memory_item(&item).expect("filler");
        }
        let distractor_new = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Semantic,
            "allocator note".to_string(),
        );
        store
            .put_memory_item(&distractor_new)
            .expect("new distractor");

        let empty = store
            .search_memory_items("allocator heap leak", 0, SearchMode::Hybrid, None)
            .expect("limit zero");
        assert!(empty.is_empty());

        let hits = store
            .search_memory_items("allocator heap leak", 2, SearchMode::Hybrid, None)
            .expect("hybrid top-k");
        assert_eq!(hits.len(), 2);
        assert!(
            hits.iter().any(|hit| hit.item.id == relevant_old.id),
            "old relevant record must remain discoverable in bounded top-k results"
        );
        assert!(hits[0].rerank_score.unwrap_or(0.0) >= hits[1].rerank_score.unwrap_or(0.0));
    }

    #[test]
    fn hybrid_journal_finds_relevant_record_beyond_recent_window() {
        let (_dir, store) = temp_store();
        let summary = new_summary("hybrid-memory", "/repo", "mock-provider/model");
        store.upsert_session(&summary).expect("session");
        let relevant = user_event(
            summary.id,
            1,
            "memory leak in the allocator during indexing",
        );
        store.append_event(&relevant).expect("relevant");
        for i in 0..150 {
            let filler = user_event(summary.id, i + 2, format!("banana pancake recipe {i}"));
            store.append_event(&filler).expect("filler");
        }

        let hits = store
            .search_journal("allocator heap leak", 10, SearchMode::Hybrid, None)
            .expect("hybrid");
        assert!(
            hits.iter().any(|hit| hit.event.id == relevant.id),
            "relevant older journal record must remain discoverable beyond recent window"
        );
    }

    #[test]
    fn memory_items_fts_indexes_and_searches_with_hybrid_rerank() {
        let (_dir, store) = temp_store();
        let mut item = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Semantic,
            "memory leak in allocator during indexing".to_string(),
        );
        item.updated_at = item.created_at;
        store.put_memory_item(&item).expect("put");
        let mut other = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Semantic,
            "banana pancake recipe".to_string(),
        );
        other.updated_at = other.created_at;
        store.put_memory_item(&other).expect("put other");

        let exact = store
            .search_memory_items("allocator", 10, SearchMode::Exact, None)
            .expect("exact");
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].item.id, item.id);
        assert!(exact[0].rerank_score.is_none());

        let hybrid = store
            .search_memory_items("allocator heap leak", 10, SearchMode::Hybrid, None)
            .expect("hybrid");
        assert!(!hybrid.is_empty());
        assert_eq!(hybrid[0].item.id, item.id);
        assert!(hybrid[0].rerank_score.unwrap_or(0.0) > 0.0);
    }

    #[test]
    fn hybrid_memory_items_keep_paraphrase_when_lexical_hit_exists() {
        let (_dir, store) = temp_store();
        let mut relevant = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Semantic,
            "memory leak in the allocator during indexing".to_string(),
        );
        relevant.updated_at = relevant.created_at;
        store.put_memory_item(&relevant).expect("put relevant");

        let mut lexical_noise = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Semantic,
            format!(
                "allocator heap leak {}",
                "banana pancake recipe ".repeat(200)
            ),
        );
        lexical_noise.updated_at = lexical_noise.created_at;
        store.put_memory_item(&lexical_noise).expect("put noise");

        let hits = store
            .search_memory_items("allocator heap leak", 10, SearchMode::Hybrid, None)
            .expect("hybrid");
        assert!(
            hits.iter().any(|hit| hit.item.id == relevant.id),
            "paraphrase-relevant item must not be dropped when a lexical hit exists"
        );
    }

    #[test]
    fn hybrid_memory_items_find_relevant_record_beyond_recent_window() {
        let (_dir, store) = temp_store();
        let mut relevant = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Semantic,
            "memory leak in the allocator during indexing".to_string(),
        );
        relevant.updated_at = relevant.created_at;
        store.put_memory_item(&relevant).expect("put relevant");

        for i in 0..150 {
            let mut filler = crate::coala::MemoryItem::new(
                crate::coala::MemoryLayer::Semantic,
                format!("banana pancake recipe {i}"),
            );
            filler.updated_at = filler.created_at;
            store.put_memory_item(&filler).expect("put filler");
        }

        let hits = store
            .search_memory_items("allocator heap leak", 10, SearchMode::Hybrid, None)
            .expect("hybrid");
        assert!(
            hits.iter().any(|hit| hit.item.id == relevant.id),
            "relevant older record must remain discoverable beyond recent window"
        );
    }

    #[test]
    fn hybrid_memory_item_search_keeps_short_lexical_hits() {
        let (_dir, store) = temp_store();
        let mut item = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Working,
            "fix db index for session lookup".to_string(),
        );
        item.updated_at = item.created_at;
        store.put_memory_item(&item).expect("put");

        let hits = store
            .search_memory_items("db", 10, SearchMode::Hybrid, None)
            .expect("hybrid short query");
        assert!(
            hits.iter().any(|hit| hit.item.id == item.id),
            "short (< 3 chars) lexical FTS hits must not be dropped in hybrid mode"
        );
        let hit = hits
            .iter()
            .find(|hit| hit.item.id == item.id)
            .expect("lexical hit present");
        assert!(
            hit.rerank_score.unwrap_or(-1.0) >= 0.0,
            "lexical hit must include a rerank score"
        );
    }

    #[test]
    fn migration_v7_backfills_memory_item_fts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("old.sqlite3");
        let item = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Semantic,
            "allocator leak note".to_string(),
        );
        let item_id = item.id;
        {
            let store = MemoryStore::open(&path).expect("open");
            // Simulate a pre-v7 database state: item exists in memory_items but the
            // v7 FTS table/triggers are absent and schema version is rolled back.
            // This makes the next open exercise the real v6->v7 migration/backfill.
            store.put_memory_item(&item).expect("put");
            store
                .conn
                .execute_batch(
                    "DROP TRIGGER IF EXISTS memory_items_ai;
                     DROP TRIGGER IF EXISTS memory_items_ad;
                     DROP TRIGGER IF EXISTS memory_items_au;
                     DROP TABLE IF EXISTS memory_items_fts;
                     PRAGMA user_version = 6;",
                )
                .expect("simulate pre-v7 schema");

            let fts_exists: i64 = store
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'memory_items_fts'",
                    [],
                    |row| row.get(0),
                )
                .expect("fts table probe");
            assert_eq!(fts_exists, 0, "FTS table must be absent before reopen");
            let trigger_count: i64 = store
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name IN ('memory_items_ai', 'memory_items_ad', 'memory_items_au')",
                    [],
                    |row| row.get(0),
                )
                .expect("trigger probe");
            assert_eq!(
                trigger_count, 0,
                "v7 FTS triggers must be absent before reopen"
            );
            assert_eq!(store.schema_version().expect("version"), 6);
        }

        let reopened = MemoryStore::open(&path).expect("reopen");
        assert_eq!(
            reopened.schema_version().expect("version"),
            SCHEMA_VERSION,
            "reopen must apply v7 migration"
        );
        let fts_exists: i64 = reopened
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'memory_items_fts'",
                [],
                |row| row.get(0),
            )
            .expect("fts table probe");
        assert_eq!(fts_exists, 1, "migration must recreate FTS table");

        let exact = reopened
            .search_memory_items("allocator", 10, SearchMode::Exact, None)
            .expect("exact search");
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].item.id, item_id);

        let hybrid = reopened
            .search_memory_items("allocator leak", 10, SearchMode::Hybrid, None)
            .expect("hybrid search");
        assert!(
            hybrid.iter().any(|hit| hit.item.id == item_id),
            "hybrid search must find the pre-existing item via migrated backfill"
        );
    }

    #[test]
    fn migration_v8_repairs_intermediate_v7_layout_without_fts() {
        // Databases written by the intermediate revision of the checks branch
        // recorded user_version 7 with the verification columns but without
        // the memory FTS table, and the old v8 step recorded version 8 without
        // creating it. The v8 step must repair that layout: recreate the FTS
        // table and triggers, backfill once, and keep the verification columns
        // that are already present.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("intermediate.sqlite3");
        let item = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Semantic,
            "intermediate layout note".to_string(),
        );
        let item_id = item.id;
        {
            let store = MemoryStore::open(&path).expect("open");
            store.put_memory_item(&item).expect("put");
            // The current schema carries the verification columns, so rolling
            // the version back to 7 with the FTS table and triggers dropped
            // reproduces exactly the intermediate layout.
            store
                .conn
                .execute_batch(
                    "DROP TRIGGER IF EXISTS memory_items_ai;
                     DROP TRIGGER IF EXISTS memory_items_ad;
                     DROP TRIGGER IF EXISTS memory_items_au;
                     DROP TABLE IF EXISTS memory_items_fts;
                     PRAGMA user_version = 7;",
                )
                .expect("simulate intermediate v7 layout");
            let columns: i64 = store
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM pragma_table_info('sessions')
                     WHERE name IN ('verification_status', 'verification_checks_json')",
                    [],
                    |row| row.get(0),
                )
                .expect("verification column probe");
            assert_eq!(columns, 2, "intermediate layout keeps verification columns");
            let fts_exists: i64 = store
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'memory_items_fts'",
                    [],
                    |row| row.get(0),
                )
                .expect("fts table probe");
            assert_eq!(fts_exists, 0, "intermediate layout must lack the FTS table");
            assert_eq!(store.schema_version().expect("version"), 7);
        }

        let reopened = MemoryStore::open(&path).expect("reopen");
        assert_eq!(
            reopened.schema_version().expect("version"),
            SCHEMA_VERSION,
            "reopen must finish the repair and record version 8"
        );
        let fts_exists: i64 = reopened
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'memory_items_fts'",
                [],
                |row| row.get(0),
            )
            .expect("fts table probe");
        assert_eq!(fts_exists, 1, "v8 repair must recreate the FTS table");
        let triggers: i64 = reopened
            .conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND name IN ('memory_items_ai', 'memory_items_ad', 'memory_items_au')",
                [],
                |row| row.get(0),
            )
            .expect("trigger probe");
        assert_eq!(triggers, 3, "v8 repair must recreate the FTS triggers");
        let indexed: i64 = reopened
            .conn
            .query_row("SELECT COUNT(*) FROM memory_items_fts", [], |row| {
                row.get(0)
            })
            .expect("fts count");
        let rows: i64 = reopened
            .conn
            .query_row("SELECT COUNT(*) FROM memory_items", [], |row| row.get(0))
            .expect("memory item count");
        assert_eq!(
            indexed, rows,
            "the repair backfills exactly once, without duplicating entries"
        );

        let exact = reopened
            .search_memory_items("intermediate", 10, SearchMode::Exact, None)
            .expect("exact search");
        assert!(
            exact.iter().any(|hit| hit.item.id == item_id),
            "search must find the item written before the repair"
        );

        // The restored triggers keep the index in sync after the repair.
        let second = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Semantic,
            "written after the repair".to_string(),
        );
        let second_id = second.id;
        reopened.put_memory_item(&second).expect("put second");
        let after = reopened
            .search_memory_items("repair", 10, SearchMode::Exact, None)
            .expect("exact search after repair");
        assert!(
            after.iter().any(|hit| hit.item.id == second_id),
            "the recreated triggers must index new items"
        );
    }

    #[test]
    fn migration_v8_is_idempotent_for_a_healthy_database() {
        // A healthy v7 database must not gain duplicate FTS entries when the
        // v8 step re-runs its idempotent repair.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("healthy.sqlite3");
        let item = crate::coala::MemoryItem::new(
            crate::coala::MemoryLayer::Semantic,
            "healthy layout note".to_string(),
        );
        {
            let store = MemoryStore::open(&path).expect("open");
            store.put_memory_item(&item).expect("put");
            // Roll back to 7 without touching the FTS table: the next open
            // exercises the v8 repair on a layout that already has the index.
            store
                .conn
                .execute_batch("PRAGMA user_version = 7;")
                .expect("roll back version");
        }
        let reopened = MemoryStore::open(&path).expect("reopen");
        assert_eq!(reopened.schema_version().expect("version"), SCHEMA_VERSION);
        let indexed: i64 = reopened
            .conn
            .query_row("SELECT COUNT(*) FROM memory_items_fts", [], |row| {
                row.get(0)
            })
            .expect("fts count");
        assert_eq!(
            indexed, 1,
            "the v8 repair must not backfill an existing table"
        );
    }

    #[test]
    fn delete_session_removes_events_search_and_vector_projections() {
        let (_dir, store) = temp_store();
        let summary = new_summary("doomed", "/repo", "mock-provider/model");
        store.upsert_session(&summary).expect("session");
        let event = user_event(summary.id, 1, "find the memory leak");
        store.append_event(&event).expect("event");
        store
            .upsert_embedding(event.id, &unit_vector(0))
            .expect("embedding");
        assert_eq!(store.search("memory", 10).expect("search").len(), 1);

        store.delete_session(summary.id).expect("delete");
        assert!(matches!(
            store.session(summary.id),
            Err(MemoryError::SessionNotFound(_))
        ));
        assert!(
            store
                .load_events(summary.id, 0, 10)
                .expect("events")
                .is_empty()
        );
        assert!(store.search("memory", 10).expect("search").is_empty());
        assert!(
            store
                .vector_search(&unit_vector(0), 2)
                .expect("vectors")
                .is_empty()
        );
        assert!(matches!(
            store.delete_session(summary.id),
            Err(MemoryError::SessionNotFound(_))
        ));
    }
    fn unit_vector(index: usize) -> Vec<f32> {
        let mut embedding = vec![0.0; EMBEDDING_DIM];
        embedding[index] = 1.0;
        embedding
    }

    #[test]
    fn insert_session_event_and_options_is_atomic() {
        let (_dir, store) = temp_store();
        let summary = new_summary("atomic", "/repo", "mock-provider/model");
        let event = user_event(summary.id, 1, "hello");
        store
            .insert_session_event_and_options(
                &summary,
                &event,
                Some(r#"{"remote_workspace":true}"#),
            )
            .expect("insert");
        let loaded = store.session(summary.id).expect("session");
        assert_eq!(loaded.id, summary.id);
        let events = store.load_events(summary.id, 0, 10).expect("events");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, event.id);
        assert_eq!(
            store.session_options_json(summary.id).expect("options"),
            Some(r#"{"remote_workspace":true}"#.to_string())
        );

        // A failed insert (mismatched event) must not leave a partial session/options row behind.
        let dup = new_summary("dup", "/repo", "mock-provider/model");
        let bad_event = user_event(SessionId::new(), 1, "mismatch");
        let err = store
            .insert_session_event_and_options(&dup, &bad_event, Some(r#"{"x":1}"#))
            .expect_err("mismatch must fail");
        assert!(matches!(err, MemoryError::InvalidData(_)));
        assert!(matches!(
            store.session(dup.id),
            Err(MemoryError::SessionNotFound(_))
        ));
        assert_eq!(store.session_options_json(dup.id).expect("options"), None);
    }

    #[test]
    fn vector_index_returns_nearest_event_and_rejects_wrong_dimensions() {
        let (_dir, store) = temp_store();
        let summary = new_summary("vectors", "/repo", "mock-provider/model");
        store.upsert_session(&summary).expect("session");
        let first = user_event(summary.id, 1, "first memory");
        let second = user_event(summary.id, 2, "second memory");
        store.append_event(&first).expect("first");
        store.append_event(&second).expect("second");
        store
            .upsert_embedding(first.id, &unit_vector(0))
            .expect("first embedding");
        store
            .upsert_embedding(second.id, &unit_vector(1))
            .expect("second embedding");
        // Replacing the same event must not duplicate it.
        store
            .upsert_embedding(second.id, &unit_vector(1))
            .expect("replace embedding");

        let hits = store.vector_search(&unit_vector(0), 2).expect("search");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].event_id, first.id);
        assert_eq!(hits[1].event_id, second.id);
        assert!(matches!(
            store.upsert_embedding(first.id, &[1.0, 0.0]),
            Err(MemoryError::InvalidData(_))
        ));
        assert!(matches!(
            store.vector_search(&[1.0], 2),
            Err(MemoryError::InvalidData(_))
        ));
    }

    #[test]
    fn rrf_fusion_scores_overlap_higher_and_respects_limit() {
        let a = EventId::new();
        let b = EventId::new();
        let c = EventId::new();
        let fused = rrf_fuse(&[a, b], &[b, c], 60, 10);
        assert_eq!(fused.len(), 3);
        assert_eq!(fused[0].event_id, b);
        assert_eq!(fused[0].fts_rank, Some(2));
        assert_eq!(fused[0].vector_rank, Some(1));
        assert_eq!(fused[1].event_id, a);
        assert_eq!(fused[2].event_id, c);
        let limited = rrf_fuse(&[a, b], &[b, c], 60, 1);
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].event_id, b);
    }

    #[test]
    fn hybrid_search_combines_fts_and_vector_ranks() {
        let (_dir, store) = temp_store();
        let summary = new_summary("hybrid", "/repo", "mock-provider/model");
        store.upsert_session(&summary).expect("session");
        let first = user_event(summary.id, 1, "memory leak in the allocator");
        let second = user_event(summary.id, 2, "valgrind shows heap growth");
        store.append_event(&first).expect("first");
        store.append_event(&second).expect("second");
        store
            .upsert_embedding(first.id, &unit_vector(0))
            .expect("first embedding");
        store
            .upsert_embedding(second.id, &unit_vector(1))
            .expect("second embedding");

        let hits = store
            .hybrid_search("memory", &unit_vector(0), 10)
            .expect("hybrid");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].event.id, first.id);
        assert_eq!(hits[0].fts_rank, Some(1));
        assert_eq!(hits[0].vector_rank, Some(1));
        assert_eq!(hits[1].event.id, second.id);
        assert!(hits[0].score > hits[1].score);
    }

    #[test]
    fn reopen_persists_events_and_search_index() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("fcode.sqlite3");
        let session_id;
        {
            let store = MemoryStore::open(&path).expect("open");
            let summary = new_summary("persist", "/repo", "mock-provider/model");
            session_id = summary.id;
            store.upsert_session(&summary).expect("session");
            store
                .append_event(&user_event(summary.id, 1, "durable wal memory"))
                .expect("event");
            store.checkpoint().expect("checkpoint");
        }
        let store = MemoryStore::open(&path).expect("reopen");
        assert_eq!(
            store.load_events(session_id, 0, 10).expect("events").len(),
            1
        );
        assert_eq!(store.search("durable", 10).expect("search")[0].event.seq, 1);
    }

    #[test]
    fn assistant_message_reasoning_is_searchable_and_round_trips() {
        let (_dir, store) = temp_store();
        let summary = new_summary("reasoning", "/repo", "mock-provider/mock-model");
        store.upsert_session(&summary).expect("session");
        let event = SessionEvent::new(
            summary.id,
            1,
            fcode_protocol::SessionEventKind::AssistantMessage {
                turn_id: TurnId::new(),
                text: "answer".to_string(),
                reasoning: Some("hidden chain".to_string()),
                model: "mock-provider/mock-model".to_string(),
                usage: None,
            },
        );
        store.append_event(&event).expect("event");
        assert_eq!(store.search("hidden", 10).expect("search")[0].event, event);
        let loaded = store.load_events(summary.id, 0, 1).expect("load");
        assert_eq!(loaded[0], event);
    }

    #[test]
    fn session_notes_crud_validation_and_cascade() {
        let (_dir, store) = temp_store();
        let summary = new_summary("notes", "/repo", "mock/model");
        store.upsert_session(&summary).expect("session");
        let note = store
            .add_session_note(summary.id, "Stopped here", "Continue with tests")
            .expect("add note");
        assert_eq!(note.title, "Stopped here");
        assert_eq!(note.body, "Continue with tests");
        assert!(store.add_session_note(summary.id, "  ", "  ").is_err());
        let notes = store.list_session_notes(summary.id, 10).expect("list");
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].id, note.id);
        assert_eq!(store.list_all_session_notes(10).expect("all").len(), 1);
        assert!(
            !store
                .delete_session_note(summary.id, "missing")
                .expect("missing")
        );
        assert!(
            store
                .delete_session_note(summary.id, &note.id)
                .expect("delete")
        );
        store
            .add_session_note(summary.id, "Second", "body")
            .expect("second");
        store.delete_session(summary.id).expect("delete session");
        assert!(matches!(
            store.list_session_notes(summary.id, 10),
            Err(MemoryError::SessionNotFound(_))
        ));
        let remaining: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM session_notes", [], |row| row.get(0))
            .expect("count");
        assert_eq!(remaining, 0, "deleting a session must cascade its notes");
    }
}
