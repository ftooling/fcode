// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! CoALA memory layers, append-only oplog, and frozen snapshots.

use std::str::FromStr;

use fcode_protocol::EventId;
use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::MemoryError;
use crate::store::MemoryStore;

/// CoALA memory layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryLayer {
    /// Scratch space for the current turn.
    Working,
    /// Past episodes and decisions.
    Episodic,
    /// Stable facts and repository knowledge.
    Semantic,
    /// Reusable procedures and skills.
    Procedural,
}

impl MemoryLayer {
    /// Stable database value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Episodic => "episodic",
            Self::Semantic => "semantic",
            Self::Procedural => "procedural",
        }
    }
}

impl FromStr for MemoryLayer {
    type Err = MemoryError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "working" => Ok(Self::Working),
            "episodic" => Ok(Self::Episodic),
            "semantic" => Ok(Self::Semantic),
            "procedural" => Ok(Self::Procedural),
            other => Err(MemoryError::InvalidData(format!(
                "unknown memory layer `{other}`"
            ))),
        }
    }
}

/// Strongly typed memory item identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MemoryId(pub Uuid);

impl MemoryId {
    /// Generate a time-ordered id.
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::now_v7())
    }
}

impl Default for MemoryId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for MemoryId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl FromStr for MemoryId {
    type Err = uuid::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(value).map(Self)
    }
}

/// One memory item in a CoALA layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryItem {
    /// Item id.
    pub id: MemoryId,
    /// CoALA layer.
    pub layer: MemoryLayer,
    /// Human-readable content.
    pub content: String,
    /// Journal event that produced the item, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_id: Option<EventId>,
    /// Arbitrary JSON metadata.
    #[serde(default)]
    pub metadata: serde_json::Value,
    /// Creation time.
    pub created_at: Timestamp,
    /// Last update time.
    pub updated_at: Timestamp,
}

impl MemoryItem {
    /// Build a new item in a layer.
    #[must_use]
    pub fn new(layer: MemoryLayer, content: impl Into<String>) -> Self {
        let now = Timestamp::now();
        Self {
            id: MemoryId::new(),
            layer,
            content: content.into(),
            source_event_id: None,
            metadata: serde_json::json!({}),
            created_at: now,
            updated_at: now,
        }
    }
}

/// One append-only oplog entry.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OplogEntry {
    /// Monotonic sequence.
    pub seq: i64,
    /// `put`, `delete`, or `freeze`.
    pub op: String,
    /// Item id, or `snapshot:<id>` for freeze.
    pub item_id: String,
    /// Layer when applicable.
    pub layer: Option<MemoryLayer>,
    /// Full item payload for replay.
    pub payload: serde_json::Value,
    /// Operation time.
    pub at: Timestamp,
}

/// A frozen snapshot of all memory items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemorySnapshot {
    /// Snapshot id.
    pub id: i64,
    /// Creation time.
    pub created_at: Timestamp,
    /// Oplog sequence covered by the snapshot.
    pub up_to_oplog_seq: i64,
    /// Number of items.
    pub item_count: u64,
    /// Items captured at freeze time.
    pub items: Vec<MemoryItem>,
}

impl MemoryStore {
    /// Insert or update a memory item and append a `put` oplog entry.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or JSON error.
    pub fn put_memory_item(&self, item: &MemoryItem) -> Result<(), MemoryError> {
        let metadata = serde_json::to_string(&item.metadata)?;
        let payload = serde_json::to_string(item)?;
        let transaction = self.conn.unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO memory_items
                (id, layer, content, source_event_id, metadata_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET
                layer = excluded.layer,
                content = excluded.content,
                source_event_id = excluded.source_event_id,
                metadata_json = excluded.metadata_json,
                updated_at = excluded.updated_at",
            params![
                item.id.to_string(),
                item.layer.as_str(),
                item.content,
                item.source_event_id.map(|id| id.to_string()),
                metadata,
                item.created_at.to_string(),
                item.updated_at.to_string(),
            ],
        )?;
        let seq: i64 = transaction.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM memory_oplog",
            [],
            |row| row.get(0),
        )?;
        transaction.execute(
            "INSERT INTO memory_oplog (seq, op, item_id, layer, payload_json, at)
             VALUES (?1, 'put', ?2, ?3, ?4, ?5)",
            params![
                seq,
                item.id.to_string(),
                item.layer.as_str(),
                payload,
                item.updated_at.to_string(),
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Load one memory item.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::InvalidData`] when the item is absent.
    pub fn memory_item(&self, id: MemoryId) -> Result<MemoryItem, MemoryError> {
        self.conn
            .query_row(
                "SELECT id, layer, content, source_event_id, metadata_json, created_at,
                        updated_at
                 FROM memory_items WHERE id = ?1",
                [id.to_string()],
                row_to_item,
            )
            .optional()?
            .ok_or_else(|| MemoryError::InvalidData(format!("memory item not found: {id}")))
    }

    /// List items in a layer, newest first.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or JSON error.
    pub fn list_memory(
        &self,
        layer: MemoryLayer,
        limit: u32,
    ) -> Result<Vec<MemoryItem>, MemoryError> {
        let mut statement = self.conn.prepare(
            "SELECT id, layer, content, source_event_id, metadata_json, created_at,
                    updated_at
             FROM memory_items WHERE layer = ?1
             ORDER BY updated_at DESC LIMIT ?2",
        )?;
        let rows =
            statement.query_map(params![layer.as_str(), limit.cast_signed()], row_to_item)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    /// Delete a memory item and append a `delete` oplog entry with the payload.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::InvalidData`] when the item is absent.
    pub fn delete_memory_item(&self, id: MemoryId) -> Result<(), MemoryError> {
        let item = self.memory_item(id)?;
        let payload = serde_json::to_string(&item)?;
        let transaction = self.conn.unchecked_transaction()?;
        transaction.execute("DELETE FROM memory_items WHERE id = ?1", [id.to_string()])?;
        let seq: i64 = transaction.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM memory_oplog",
            [],
            |row| row.get(0),
        )?;
        transaction.execute(
            "INSERT INTO memory_oplog (seq, op, item_id, layer, payload_json, at)
             VALUES (?1, 'delete', ?2, ?3, ?4, ?5)",
            params![
                seq,
                id.to_string(),
                item.layer.as_str(),
                payload,
                Timestamp::now().to_string(),
            ],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Read the append-only oplog.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or JSON error.
    pub fn oplog(&self, limit: u32) -> Result<Vec<OplogEntry>, MemoryError> {
        let mut statement = self.conn.prepare(
            "SELECT seq, op, item_id, layer, payload_json, at
             FROM memory_oplog ORDER BY seq ASC LIMIT ?1",
        )?;
        let rows = statement.query_map([limit.cast_signed()], |row| {
            let layer: Option<String> = row.get(3)?;
            let payload_json: String = row.get(4)?;
            let at: String = row.get(5)?;
            Ok(OplogEntry {
                seq: row.get(0)?,
                op: row.get(1)?,
                item_id: row.get(2)?,
                layer: layer
                    .map(|layer| layer.parse())
                    .transpose()
                    .map_err(|error| {
                        rusqlite::Error::FromSqlConversionFailure(
                            3,
                            rusqlite::types::Type::Text,
                            Box::new(error),
                        )
                    })?,
                payload: serde_json::from_str(&payload_json).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        4,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })?,
                at: at.parse().map_err(|error: jiff::Error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        5,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })?,
            })
        })?;
        let mut entries = Vec::new();
        for row in rows {
            entries.push(row?);
        }
        Ok(entries)
    }

    /// Freeze every memory item into an immutable snapshot.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or JSON error.
    pub fn freeze_snapshot(&self) -> Result<MemorySnapshot, MemoryError> {
        let items = self.all_memory_items()?;
        let last_seq: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM memory_oplog",
            [],
            |row| row.get(0),
        )?;
        let payload = serde_json::to_string(&items)?;
        let now = Timestamp::now();
        let transaction = self.conn.unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO memory_snapshots
                (created_at, up_to_oplog_seq, item_count, payload_json)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                now.to_string(),
                last_seq,
                items.len().cast_signed(),
                payload,
            ],
        )?;
        let id = transaction.last_insert_rowid();
        transaction.commit()?;
        let snapshot = MemorySnapshot {
            id,
            created_at: now,
            up_to_oplog_seq: last_seq,
            item_count: u64::try_from(items.len()).unwrap_or(u64::MAX),
            items,
        };
        // Append a freeze marker after the snapshot's covered sequence.
        let seq: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM memory_oplog",
            [],
            |row| row.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO memory_oplog (seq, op, item_id, layer, payload_json, at)
             VALUES (?1, 'freeze', ?2, NULL, ?3, ?4)",
            params![
                seq,
                format!("snapshot:{id}"),
                serde_json::to_string(&snapshot)?,
                now.to_string(),
            ],
        )?;
        Ok(snapshot)
    }

    /// Load one frozen snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`MemoryError::InvalidData`] when the snapshot is absent.
    pub fn snapshot(&self, id: i64) -> Result<MemorySnapshot, MemoryError> {
        self.conn
            .query_row(
                "SELECT id, created_at, up_to_oplog_seq, item_count, payload_json
                 FROM memory_snapshots WHERE id = ?1",
                [id],
                row_to_snapshot,
            )
            .optional()?
            .ok_or_else(|| MemoryError::InvalidData(format!("snapshot not found: {id}")))
    }

    /// List frozen snapshots, newest first.
    ///
    /// # Errors
    ///
    /// Returns a SQLite or JSON error.
    pub fn list_snapshots(&self, limit: u32) -> Result<Vec<MemorySnapshot>, MemoryError> {
        let mut statement = self.conn.prepare(
            "SELECT id, created_at, up_to_oplog_seq, item_count, payload_json
             FROM memory_snapshots ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([limit.cast_signed()], row_to_snapshot)?;
        let mut snapshots = Vec::new();
        for row in rows {
            snapshots.push(row?);
        }
        Ok(snapshots)
    }

    fn all_memory_items(&self) -> Result<Vec<MemoryItem>, MemoryError> {
        let mut statement = self.conn.prepare(
            "SELECT id, layer, content, source_event_id, metadata_json, created_at,
                    updated_at
             FROM memory_items ORDER BY layer, id",
        )?;
        let rows = statement.query_map([], row_to_item)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }
}

fn row_to_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryItem> {
    let layer: String = row.get(1)?;
    let source_event_id: Option<String> = row.get(3)?;
    let metadata_json: String = row.get(4)?;
    let created_at: String = row.get(5)?;
    let updated_at: String = row.get(6)?;
    Ok(MemoryItem {
        id: parse_column(row, 0)?,
        layer: layer.parse().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        content: row.get(2)?,
        source_event_id: source_event_id
            .map(|id| id.parse())
            .transpose()
            .map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    3,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })?,
        metadata: serde_json::from_str(&metadata_json).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        created_at: created_at.parse().map_err(|error: jiff::Error| {
            rusqlite::Error::FromSqlConversionFailure(
                5,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        updated_at: updated_at.parse().map_err(|error: jiff::Error| {
            rusqlite::Error::FromSqlConversionFailure(
                6,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
    })
}

fn row_to_snapshot(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemorySnapshot> {
    let created_at: String = row.get(1)?;
    let payload_json: String = row.get(4)?;
    Ok(MemorySnapshot {
        id: row.get(0)?,
        created_at: created_at.parse().map_err(|error: jiff::Error| {
            rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        up_to_oplog_seq: row.get(2)?,
        item_count: row.get::<_, i64>(3)?.cast_unsigned(),
        items: serde_json::from_str(&payload_json).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                4,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
    })
}

fn parse_column<T: FromStr>(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<T>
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_round_trip_and_items_are_scoped() {
        let store = MemoryStore::open_in_memory().expect("store");
        let working = MemoryItem::new(MemoryLayer::Working, "current hypothesis");
        let semantic = MemoryItem::new(MemoryLayer::Semantic, "rusqlite uses WAL");
        let procedural = MemoryItem::new(MemoryLayer::Procedural, "run just ci");
        store.put_memory_item(&working).expect("working");
        store.put_memory_item(&semantic).expect("semantic");
        store.put_memory_item(&procedural).expect("procedural");

        assert_eq!(store.memory_item(working.id).expect("load"), working);
        let episodic = store
            .list_memory(MemoryLayer::Episodic, 10)
            .expect("episodic");
        assert!(episodic.is_empty());
        let semantic_items = store.list_memory(MemoryLayer::Semantic, 10).expect("list");
        assert_eq!(semantic_items.len(), 1);
        assert_eq!(semantic_items[0].content, "rusqlite uses WAL");

        let mut updated = working.clone();
        updated.content = "revised".to_string();
        updated.updated_at = Timestamp::now() + jiff::SignedDuration::from_secs(1);
        store.put_memory_item(&updated).expect("update");
        assert_eq!(
            store.memory_item(working.id).expect("reload").content,
            "revised"
        );
        store.delete_memory_item(procedural.id).expect("delete");
        assert!(store.memory_item(procedural.id).is_err());
        for layer in [
            MemoryLayer::Working,
            MemoryLayer::Episodic,
            MemoryLayer::Semantic,
            MemoryLayer::Procedural,
        ] {
            assert_eq!(layer.as_str().parse::<MemoryLayer>().expect("parse"), layer);
        }
    }

    #[test]
    fn oplog_records_put_delete_and_rejects_mutation() {
        let store = MemoryStore::open_in_memory().expect("store");
        let item = MemoryItem::new(MemoryLayer::Semantic, "fact");
        store.put_memory_item(&item).expect("put");
        store.delete_memory_item(item.id).expect("delete");
        let entries = store.oplog(10).expect("oplog");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].op, "put");
        assert_eq!(entries[1].op, "delete");
        assert_eq!(entries[1].item_id, item.id.to_string());

        assert!(
            store
                .conn
                .execute("UPDATE memory_oplog SET op = 'tampered' WHERE seq = 1", [])
                .is_err()
        );
        assert!(
            store
                .conn
                .execute("DELETE FROM memory_oplog WHERE seq = 1", [])
                .is_err()
        );
        let reloaded = store.oplog(10).expect("oplog reloaded");
        assert_eq!(reloaded, entries);
    }

    #[test]
    fn frozen_snapshot_captures_items_and_is_immutable() {
        let store = MemoryStore::open_in_memory().expect("store");
        let first = MemoryItem::new(MemoryLayer::Episodic, "tried a fix");
        let second = MemoryItem::new(MemoryLayer::Semantic, "the fix works");
        store.put_memory_item(&first).expect("first");
        store.put_memory_item(&second).expect("second");
        let snapshot = store.freeze_snapshot().expect("freeze");
        assert_eq!(snapshot.item_count, 2);
        assert_eq!(snapshot.items.len(), 2);
        assert!(snapshot.up_to_oplog_seq >= 2);

        // Items added after the freeze must not appear in it.
        let third = MemoryItem::new(MemoryLayer::Working, "later");
        store.put_memory_item(&third).expect("third");
        let reloaded = store.snapshot(snapshot.id).expect("snapshot");
        assert_eq!(reloaded, snapshot);
        assert_eq!(reloaded.items.len(), 2);
        let snapshots = store.list_snapshots(10).expect("list");
        assert_eq!(snapshots.len(), 1);
        assert!(
            store
                .conn
                .execute(
                    "UPDATE memory_snapshots SET item_count = 0 WHERE id = ?1",
                    [snapshot.id]
                )
                .is_err()
        );
        assert!(store.snapshot(999).is_err());
    }
}
