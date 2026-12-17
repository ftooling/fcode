// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Schema fragments for identifiers and timestamps.
//!
//! `schemars` does not know about `jiff` 1.x or our UUID newtypes, so the
//! aggregate schema declares explicit `format` constraints instead of falling
//! back to unconstrained strings.

use schemars::{Schema, SchemaGenerator};

/// JSON Schema for a canonical UUID string.
pub(crate) fn uuid_schema(_generator: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({
        "type": "string",
        "format": "uuid",
        "description": "Canonical UUID string"
    })
}

/// JSON Schema for an RFC 3339 date-time string.
pub(crate) fn timestamp_schema(_generator: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({
        "type": "string",
        "format": "date-time",
        "description": "RFC 3339 timestamp in UTC"
    })
}
