// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Deferred-tool catalog and checked-in JSON-Schema SHA-256 lock.
//!
//! Every MCP tool schema is hashed with SHA-256 over canonical JSON. The
//! checked-in [`SCHEMA_LOCK_JSON`] manifest is the only accepted hash set, so a
//! dependency, refactor, or malicious patch cannot silently widen a tool
//! contract: `FcodeMcpServer::validate` fails closed with
//! [`McpServerError::Registry`] until the lock file is regenerated and
//! reviewed.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::error::McpServerError;
use crate::tools::{ToolCatalogEntry, ToolSpec};

/// Current lock format version.
pub const SCHEMA_LOCK_VERSION: u32 = 1;

/// Checked-in tool schema hashes.
pub const SCHEMA_LOCK_JSON: &str = include_str!("../schema-lock.json");

/// The checked-in lock file shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SchemaLockFile {
    /// Lock format version.
    pub lock_version: u32,
    /// Tool name to lowercase SHA-256 hex.
    pub tools: BTreeMap<String, String>,
}

impl SchemaLockFile {
    /// Parse the embedded manifest.
    ///
    /// # Errors
    ///
    /// Returns [`McpServerError::Registry`] when the manifest is not valid JSON
    /// or uses an unsupported format version.
    pub fn embedded() -> Result<Self, McpServerError> {
        let lock: Self = serde_json::from_str(SCHEMA_LOCK_JSON).map_err(|error| {
            McpServerError::Registry(format!("schema lock is invalid: {error}"))
        })?;
        if lock.lock_version != SCHEMA_LOCK_VERSION {
            return Err(McpServerError::Registry(format!(
                "schema lock version {} is unsupported",
                lock.lock_version
            )));
        }
        Ok(lock)
    }
}

/// Recursively sort object keys so the hash does not depend on the
/// `serde_json` feature set (`preserve_order` is unified across the workspace)
/// or on `HashMap` iteration order in `schemars`.
fn canonical_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut sorted = Map::new();
            for key in keys {
                sorted.insert(key.clone(), canonical_json(&map[key]));
            }
            Value::Object(sorted)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical_json).collect()),
        other => other.clone(),
    }
}

/// Canonical SHA-256 of one tool JSON schema.
#[must_use]
pub fn schema_sha256(schema: &Map<String, Value>) -> String {
    let bytes = serde_json::to_vec(&canonical_json(&Value::Object(schema.clone())))
        .expect("JSON schema values always serialize");
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// Validate that every registered schema has exactly the locked hash.
///
/// # Errors
///
/// Returns [`McpServerError::Registry`] on a missing, extra, or mismatched
/// tool entry.
pub fn validate_schema_lock(
    specs: &[ToolSpec],
    lock: &SchemaLockFile,
) -> Result<(), McpServerError> {
    if specs.len() != lock.tools.len() {
        return Err(McpServerError::Registry(format!(
            "schema lock has {} tools but {} are registered",
            lock.tools.len(),
            specs.len()
        )));
    }
    for spec in specs {
        let expected = lock.tools.get(spec.name).ok_or_else(|| {
            McpServerError::Registry(format!(
                "tool `{}` is missing from the schema lock",
                spec.name
            ))
        })?;
        let actual = schema_sha256(&spec.schema);
        if actual != *expected {
            return Err(McpServerError::Registry(format!(
                "tool `{}` schema hash mismatch: locked {expected}, got {actual}",
                spec.name
            )));
        }
    }
    Ok(())
}

/// Validate a preset subset: every registered spec must match the reviewed
/// lock, and the subset may not invent a tool. A preset intentionally exposes
/// fewer tools than the full registry.
///
/// # Errors
///
/// Returns [`McpServerError::Registry`] on a missing or mismatched entry.
pub fn validate_schema_lock_subset(
    specs: &[ToolSpec],
    lock: &SchemaLockFile,
) -> Result<(), McpServerError> {
    for spec in specs {
        let expected = lock.tools.get(spec.name).ok_or_else(|| {
            McpServerError::Registry(format!(
                "tool `{}` is missing from the schema lock",
                spec.name
            ))
        })?;
        let actual = schema_sha256(&spec.schema);
        if actual != *expected {
            return Err(McpServerError::Registry(format!(
                "tool `{}` schema hash mismatch: locked {expected}, got {actual}",
                spec.name
            )));
        }
    }
    Ok(())
}

/// Build the catalog exposed to the deferred-tool search meta-tool.
#[must_use]
pub fn catalog(specs: &[ToolSpec]) -> Vec<ToolCatalogEntry> {
    specs
        .iter()
        .map(|spec| ToolCatalogEntry {
            name: spec.name,
            description: spec.description,
            kind: spec.kind,
            schema_sha256: schema_sha256(&spec.schema),
        })
        .collect()
}

/// Render the current lock manifest. Used by `examples/schema-lock.rs`.
#[must_use]
pub fn render_lock(specs: &[ToolSpec]) -> String {
    let mut tools = BTreeMap::new();
    for spec in specs {
        tools.insert(spec.name.to_string(), schema_sha256(&spec.schema));
    }
    let lock = SchemaLockFile {
        lock_version: SCHEMA_LOCK_VERSION,
        tools,
    };
    format!(
        "{}\n",
        serde_json::to_string_pretty(&lock).expect("schema lock serializes")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::tool_specs;

    #[test]
    fn embedded_lock_matches_every_registered_schema() {
        let specs = tool_specs();
        let lock = SchemaLockFile::embedded().expect("lock");
        validate_schema_lock(&specs, &lock).expect("schema lock must match");
        assert_eq!(lock.tools.len(), specs.len());
    }

    #[test]
    fn tampered_lock_and_extra_schema_are_rejected() {
        let specs = tool_specs();
        let mut lock = SchemaLockFile::embedded().expect("lock");
        let name = specs[0].name.to_string();
        lock.tools.insert(name.clone(), "0".repeat(64));
        assert!(validate_schema_lock(&specs, &lock).is_err());

        let mut lock = SchemaLockFile::embedded().expect("lock");
        lock.tools.remove(&name);
        assert!(validate_schema_lock(&specs, &lock).is_err());
        assert!(
            lock.tools.values().all(|hash| hash.len() == 64),
            "hashes are full SHA-256 hex"
        );
    }

    #[test]
    fn hashes_are_stable_and_canonical() {
        let mut schema = Map::new();
        schema.insert("type".to_string(), Value::String("object".to_string()));
        schema.insert("title".to_string(), Value::String("X".to_string()));
        let first = schema_sha256(&schema);
        let mut reordered = Map::new();
        reordered.insert("title".to_string(), Value::String("X".to_string()));
        reordered.insert("type".to_string(), Value::String("object".to_string()));
        assert_eq!(first, schema_sha256(&reordered));

        let mut nested_a = Map::new();
        let mut inner_a = Map::new();
        inner_a.insert("z".to_string(), Value::from(1));
        inner_a.insert("a".to_string(), Value::from(2));
        nested_a.insert("properties".to_string(), Value::Object(inner_a));
        let mut nested_b = Map::new();
        let mut inner_b = Map::new();
        inner_b.insert("a".to_string(), Value::from(2));
        inner_b.insert("z".to_string(), Value::from(1));
        nested_b.insert("properties".to_string(), Value::Object(inner_b));
        assert_eq!(schema_sha256(&nested_a), schema_sha256(&nested_b));
        assert_eq!(first.len(), 64);
        assert!(first.chars().all(|ch| ch.is_ascii_hexdigit()));
    }
}
