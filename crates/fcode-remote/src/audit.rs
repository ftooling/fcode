// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Remote access audit event types and a small JSON lines log helper.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fs2::FileExt;
use serde::{Deserialize, Serialize};

use crate::error::RemoteError;
use crate::scopes::RemoteScope;

static AUDIT_WRITE_LOCK: Mutex<()> = Mutex::new(());

struct AuditLock {
    file: File,
}

impl Drop for AuditLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}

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
        let mut line = serde_json::to_vec(event)?;
        line.push(b'\n');
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let _process_guard = AUDIT_WRITE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let lock_path = lock_path_for(&self.path);
        let _lock = acquire_audit_lock(&lock_path)?;

        let mut options = OpenOptions::new();
        options.create(true).read(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&self.path)?;
        let mut existing = Vec::new();
        file.read_to_end(&mut existing)?;
        let mut record = Vec::with_capacity(line.len() + 1);
        if !existing.is_empty() && existing.last() != Some(&b'\n') {
            let tail = existing
                .rsplit(|byte| *byte == b'\n')
                .next()
                .unwrap_or_default();
            serde_json::from_slice::<RemoteAuditEvent>(tail)?;
            record.push(b'\n');
        }
        record.extend_from_slice(&line);
        file.write_all(&record)?;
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

fn lock_path_for(path: &Path) -> PathBuf {
    let mut raw = path.as_os_str().to_os_string();
    raw.push(".lock");
    PathBuf::from(raw)
}

fn acquire_audit_lock(path: &Path) -> Result<AuditLock, RemoteError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    FileExt::lock_exclusive(&file)?;
    Ok(AuditLock { file })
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

    #[test]
    fn audit_log_serializes_concurrent_writers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-audit.jsonl");
        let writers = 16;
        let per_writer = 20u64;
        let mut handles = Vec::new();
        for writer in 0..writers {
            let log = RemoteAuditLog::new(&path);
            handles.push(std::thread::spawn(move || {
                for index in 0..per_writer {
                    log.append(&RemoteAuditEvent::Authenticated {
                        device_id: format!("dev-{writer}-{index}"),
                        at_ms: index,
                    })
                    .expect("append");
                }
            }));
        }
        for handle in handles {
            handle.join().expect("join writer");
        }
        let log = RemoteAuditLog::new(&path);
        let events = log.events().expect("events");
        assert_eq!(events.len(), writers * per_writer as usize);
        assert!(
            events
                .iter()
                .all(|event| matches!(event, RemoteAuditEvent::Authenticated { .. }))
        );
    }

    #[test]
    fn audit_log_repairs_missing_trailing_newline_before_append() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-audit.jsonl");
        let first = RemoteAuditEvent::Revoked {
            device_id: "dev-1".to_string(),
            at_ms: 10,
        };
        let raw = serde_json::to_vec(&first).expect("serialize first event");
        std::fs::write(&path, raw).expect("seed log without newline");
        assert!(
            !std::fs::read_to_string(&path)
                .expect("read seed")
                .ends_with('\n')
        );

        let log = RemoteAuditLog::new(&path);
        let second = RemoteAuditEvent::Authenticated {
            device_id: "dev-1".to_string(),
            at_ms: 20,
        };
        log.append(&second).expect("append after missing newline");
        let bytes = std::fs::read(&path).expect("read log");
        assert_eq!(bytes.iter().filter(|byte| **byte == b'\n').count(), 2);
        assert_eq!(log.events().expect("events"), vec![first, second]);
    }
}
