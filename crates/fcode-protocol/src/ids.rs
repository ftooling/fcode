// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Strongly typed identifiers shared by every fcode process.

use std::fmt;
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! uuid_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
            JsonSchema,
        )]
        #[serde(transparent)]
        pub struct $name(
            #[schemars(schema_with = "crate::schema::uuid_schema")]
            pub Uuid,
        );

        impl $name {
            /// Generate a time-ordered UUIDv7 identifier.
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }

            /// Wrap an existing UUID.
            #[must_use]
            pub const fn from_uuid(uuid: Uuid) -> Self {
                Self(uuid)
            }

            /// Return the inner UUID.
            #[must_use]
            pub const fn as_uuid(self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Uuid::from_str(value).map(Self)
            }
        }
    };
}

uuid_id! {
    /// Identifies one conversation/session owned by the daemon.
    SessionId
}

uuid_id! {
    /// Identifies one immutable event in a session journal.
    EventId
}

uuid_id! {
    /// Identifies one user turn inside a session.
    TurnId
}

uuid_id! {
    /// Identifies one tool call requested by the model.
    ToolCallId
}

uuid_id! {
    /// Identifies one human approval request.
    ApprovalId
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_time_ordered_and_display_round_trip() {
        let first = SessionId::new();
        let second = SessionId::new();
        assert!(first.as_uuid() < second.as_uuid());
        let text = first.to_string();
        let parsed: SessionId = text.parse().expect("parse session id");
        assert_eq!(parsed, first);
    }

    #[test]
    fn ids_serialize_transparently_as_strings() {
        let turn = TurnId::new();
        let json = serde_json::to_value(turn).expect("serialize turn id");
        assert_eq!(json, serde_json::Value::String(turn.to_string()));
        let decoded: TurnId = serde_json::from_value(json).expect("deserialize turn id");
        assert_eq!(decoded, turn);
    }
}
