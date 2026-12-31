// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Remote access audit event types and a small JSON lines log helper.

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::RemoteError;
use crate::scopes::RemoteScope;

/// Audit events emitted by remote pairing and device authorization code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum RemoteAuditEvent {
    Paired {
        device_id: String,
        scope: RemoteScope,
        at_ms: u64,
    },
    Authenticated {
        device_id: String,
        at_ms: u64,
    },
    ScopeDenied {
        device_id: String,
        action: String,
        required: RemoteScope,
        granted: RemoteScope,
        at_ms: u64,
    },
    Revoked {
        device_id: String,
        at_ms: u64,
    },
    PairingFailed {
        pairing_id: String,
        reason: String,
        at_ms: u64,
    },
}

impl RemoteAuditEvent {
    /// Stable event name for logs and filters.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Paired { .. } => "paired",
            Self::Authenticated { .. } => "authenticated",
            Self::ScopeDenied { .. } => "scope_denied",
            Self::Revoked { .. } => "revoked",
            Self::PairingFailed { .. } => "pairing_failed",
        }
    }

    /// Event timestamp in Unix milliseconds.
    #[must_use]
    pub fn at_ms(&self) -> u64 {
        match self {
            Self::Paired { at_ms, .. }
            | Self::Authenticated { at_ms, .. }
            | Self::ScopeDenied { at_ms, .. }
            | Self::Revoked { at_ms, .. }
            | Self::PairingFailed { at_ms, .. } => *at_ms,
        }
    }
}

/// Append-only JSON lines audit log for remote access events.
#[derive(Debug, Clone)]
pub struct RemoteAuditLog {
    path: PathBuf,
}

impl RemoteAuditLog {
    /// Create a log handle for `path`. The file is created on first append.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Log file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Append one event as a single JSON line.
    pub fn append(&self, event: &RemoteAuditEvent) -> Result<(), RemoteError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let line = serde_json::to_string(event)?;
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&self.path)?;
        file.write_all(line.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    }

    /// Read all events from the log, returning an empty list when missing.
    pub fn events(&self) -> Result<Vec<RemoteAuditEvent>, RemoteError> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let file = std::fs::File::open(&self.path)?;
        let mut events = Vec::new();
        for line in BufReader::new(file).lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            events.push(serde_json::from_str(&line)?);
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_log_roundtrips_all_event_kinds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let log = RemoteAuditLog::new(dir.path().join("remote-audit.jsonl"));
        let events = vec![
            RemoteAuditEvent::Paired {
                device_id: "dev-1".to_string(),
                scope: RemoteScope::Prompt,
                at_ms: 10,
            },
            RemoteAuditEvent::Authenticated {
                device_id: "dev-1".to_string(),
                at_ms: 20,
            },
            RemoteAuditEvent::ScopeDenied {
                device_id: "dev-1".to_string(),
                action: "approval.resolve".to_string(),
                required: RemoteScope::Approval,
                granted: RemoteScope::Prompt,
                at_ms: 30,
            },
            RemoteAuditEvent::Revoked {
                device_id: "dev-1".to_string(),
                at_ms: 40,
            },
            RemoteAuditEvent::PairingFailed {
                pairing_id: "pair-1".to_string(),
                reason: "wrong code".to_string(),
                at_ms: 50,
            },
        ];
        for event in &events {
            log.append(event).expect("append");
        }
        let loaded = log.events().expect("events");
        assert_eq!(loaded, events);
        let kinds: Vec<&str> = events.iter().map(RemoteAuditEvent::kind).collect();
        assert_eq!(
            kinds,
            vec![
                "paired",
                "authenticated",
                "scope_denied",
                "revoked",
                "pairing_failed"
            ]
        );
        assert_eq!(events[2].at_ms(), 30);
    }
}
