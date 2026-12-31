// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Remote access audit event types and a small JSON lines log helper.

use std::collections::HashMap;
use std::fs::{File, Metadata, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use fs2::FileExt;
use serde::{Deserialize, Serialize};

use crate::error::RemoteError;
use crate::scopes::RemoteScope;

#[derive(Debug, Clone, Copy)]
struct CachedTip {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
    #[cfg(unix)]
    ctime: i64,
    #[cfg(unix)]
    ctime_nsec: i64,
}

impl CachedTip {
    fn from_metadata(metadata: &Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            dev: metadata.dev(),
            #[cfg(unix)]
            ino: metadata.ino(),
            #[cfg(unix)]
            ctime: metadata.ctime(),
            #[cfg(unix)]
            ctime_nsec: metadata.ctime_nsec(),
        }
    }

    fn matches(&self, metadata: &Metadata) -> bool {
        self.len == metadata.len()
            && self.modified == metadata.modified().ok()
            && unix_metadata_matches(self, metadata)
    }
}

#[cfg(unix)]
fn unix_metadata_matches(cached: &CachedTip, metadata: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    cached.dev == metadata.dev()
        && cached.ino == metadata.ino()
        && cached.ctime == metadata.ctime()
        && cached.ctime_nsec == metadata.ctime_nsec()
}

#[cfg(not(unix))]
fn unix_metadata_matches(_cached: &CachedTip, _metadata: &Metadata) -> bool {
    true
}

static AUDIT_WRITE_STATE: LazyLock<Mutex<HashMap<PathBuf, CachedTip>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[cfg(test)]
mod analyze_probe {
    use std::cell::Cell;

    thread_local! {
        static CALLS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn record_call() {
        CALLS.with(|calls| calls.set(calls.get().saturating_add(1)));
    }

    pub(super) fn call_count() -> usize {
        CALLS.with(Cell::get)
    }
}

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
    QueuedPromptDropped {
        device_id: String,
        session_id: String,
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
            Self::QueuedPromptDropped { .. } => "queued_prompt_dropped",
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
            | Self::QueuedPromptDropped { at_ms, .. }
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
    ///
    /// Once the file tail has been validated, later appends use the cached
    /// file fingerprint and append directly in O(1) without reparsing the
    /// whole log. Any external change invalidates the cache and triggers a
    /// fresh integrity scan before the new record is written.
    pub fn append(&self, event: &RemoteAuditEvent) -> Result<(), RemoteError> {
        let mut line = serde_json::to_vec(event)?;
        line.push(b'\n');
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let mut tips = AUDIT_WRITE_STATE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cached = tips.get(&self.path).copied();
        let lock_path = lock_path_for(&self.path);
        let _lock = acquire_audit_lock(&lock_path)?;

        let mut options = OpenOptions::new();
        options.create(true).append(true).read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&self.path)?;
        let metadata = file.metadata()?;
        let needs_newline = if cached.is_some_and(|tip| tip.matches(&metadata)) {
            false
        } else {
            let mut existing = Vec::new();
            file.read_to_end(&mut existing)?;
            match analyze_existing(&existing) {
                ExistingAnalysis::Clean { needs_newline } => needs_newline,
                ExistingAnalysis::CorruptTail {
                    clean_len,
                    corrupt_start,
                } => {
                    quarantine_corrupt_tail(&self.path, &existing[corrupt_start..])?;
                    drop(file);
                    let mut truncate_options = OpenOptions::new();
                    truncate_options.write(true);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::OpenOptionsExt;
                        truncate_options.mode(0o600);
                    }
                    let truncate_file = truncate_options.open(&self.path)?;
                    truncate_file.set_len(clean_len as u64)?;
                    drop(truncate_file);
                    file = options.open(&self.path)?;
                    false
                }
                ExistingAnalysis::CorruptMiddle { offset } => {
                    tips.remove(&self.path);
                    return Err(RemoteError::AuditLogCorrupt { offset });
                }
            }
        };
        let mut record = Vec::with_capacity(line.len() + 1);
        if needs_newline {
            record.push(b'\n');
        }
        record.extend_from_slice(&line);
        if let Err(error) = file.write_all(&record).and_then(|()| file.sync_all()) {
            tips.remove(&self.path);
            return Err(error.into());
        }
        let updated = file.metadata()?;
        tips.insert(self.path.clone(), CachedTip::from_metadata(&updated));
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
            let trimmed = trim_audit_whitespace(line.as_bytes());
            if trimmed.is_empty() {
                continue;
            }
            events.push(serde_json::from_slice(trimmed)?);
        }
        Ok(events)
    }
}

enum ExistingAnalysis {
    Clean {
        needs_newline: bool,
    },
    CorruptTail {
        clean_len: usize,
        corrupt_start: usize,
    },
    CorruptMiddle {
        offset: usize,
    },
}

fn is_valid_audit_line(line: &[u8]) -> bool {
    let trimmed = trim_audit_whitespace(line);
    trimmed.is_empty() || serde_json::from_slice::<RemoteAuditEvent>(trimmed).is_ok()
}

fn trim_audit_whitespace(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if !matches!(first, b' ' | b'\t' | b'\r' | b'\n') {
            break;
        }
        bytes = rest;
    }
    while let Some((&last, rest)) = bytes.split_last() {
        if !matches!(last, b' ' | b'\t' | b'\r' | b'\n') {
            break;
        }
        bytes = rest;
    }
    bytes
}

fn analyze_existing(existing: &[u8]) -> ExistingAnalysis {
    #[cfg(test)]
    analyze_probe::record_call();
    let mut offset = 0usize;
    while offset < existing.len() {
        if let Some(relative_end) = existing[offset..].iter().position(|byte| *byte == b'\n') {
            let line_end = offset + relative_end;
            if is_valid_audit_line(&existing[offset..line_end]) {
                offset = line_end + 1;
                continue;
            }
            if line_end + 1 < existing.len() {
                return ExistingAnalysis::CorruptMiddle { offset };
            }
            return ExistingAnalysis::CorruptTail {
                clean_len: offset,
                corrupt_start: offset,
            };
        }
        let tail = &existing[offset..];
        if is_valid_audit_line(tail) {
            return ExistingAnalysis::Clean {
                needs_newline: true,
            };
        }
        return ExistingAnalysis::CorruptTail {
            clean_len: offset,
            corrupt_start: offset,
        };
    }
    ExistingAnalysis::Clean {
        needs_newline: false,
    }
}

fn quarantine_corrupt_tail(path: &Path, bytes: &[u8]) -> Result<(), RemoteError> {
    let mut index = 1u64;
    loop {
        let mut raw = path.as_os_str().to_os_string();
        raw.push(format!(".corrupt-{index}"));
        let candidate = PathBuf::from(raw);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&candidate) {
            Ok(mut file) => {
                let result = (|| -> Result<(), std::io::Error> {
                    file.write_all(bytes)?;
                    file.sync_all()?;
                    Ok(())
                })();
                if let Err(error) = result {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(error.into());
                }
                return Ok(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                index = index.saturating_add(1);
            }
            Err(error) => return Err(error.into()),
        }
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
            RemoteAuditEvent::QueuedPromptDropped {
                device_id: "dev-1".to_string(),
                session_id: "session-1".to_string(),
                at_ms: 45,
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
                "queued_prompt_dropped",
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

    #[test]
    fn audit_log_quarantines_truncated_trailing_record_before_append() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-audit.jsonl");
        let first = RemoteAuditEvent::Revoked {
            device_id: "dev-1".to_string(),
            at_ms: 10,
        };
        let truncated = b"{\"event\":\"authenticated\",\"device_id\":\"dev-1\",\"at_ms\":";
        let mut seeded = serde_json::to_vec(&first).expect("serialize first event");
        seeded.push(b'\n');
        seeded.extend_from_slice(truncated);
        std::fs::write(&path, &seeded).expect("seed log with truncated tail");

        let log = RemoteAuditLog::new(&path);
        let second = RemoteAuditEvent::Authenticated {
            device_id: "dev-1".to_string(),
            at_ms: 20,
        };
        log.append(&second)
            .expect("append after truncated trailing record");
        assert_eq!(log.events().expect("events"), vec![first, second]);
        let bytes = std::fs::read(&path).expect("read repaired log");
        assert_eq!(bytes.iter().filter(|byte| **byte == b'\n').count(), 2);

        let mut corrupt_path = path.as_os_str().to_os_string();
        corrupt_path.push(".corrupt-1");
        let preserved = std::fs::read(PathBuf::from(corrupt_path)).expect("corrupt tail preserved");
        assert_eq!(preserved, truncated);
    }

    #[test]
    fn audit_validation_and_reader_agree_on_whitespace() {
        let event = RemoteAuditEvent::Authenticated {
            device_id: "dev-1".to_string(),
            at_ms: 10,
        };
        let json = serde_json::to_string(&event).expect("serialize event");
        let padded = format!(" \t\r{json}\t ");
        assert!(is_valid_audit_line(padded.as_bytes()));

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-audit.jsonl");
        std::fs::write(&path, format!("{padded}\n")).expect("seed padded line");
        let log = RemoteAuditLog::new(&path);
        assert_eq!(log.events().expect("read padded line"), vec![event]);

        let form_feed = format!("\u{000c}{json}");
        assert!(!is_valid_audit_line(form_feed.as_bytes()));
        let form_feed_path = dir.path().join("remote-audit-form-feed.jsonl");
        std::fs::write(&form_feed_path, format!("{form_feed}\n")).expect("seed form feed line");
        let form_feed_log = RemoteAuditLog::new(&form_feed_path);
        assert!(form_feed_log.events().is_err());
    }

    #[test]
    fn audit_log_rejects_middle_corruption_without_truncating_later_events() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-audit.jsonl");
        let first = RemoteAuditEvent::Revoked {
            device_id: "dev-1".to_string(),
            at_ms: 10,
        };
        let last = RemoteAuditEvent::Authenticated {
            device_id: "dev-2".to_string(),
            at_ms: 30,
        };
        let mut seeded = serde_json::to_vec(&first).expect("serialize first event");
        seeded.push(b'\n');
        seeded.extend_from_slice(b"{\"event\":\"authenticated\",\"truncated\":\n");
        seeded.extend_from_slice(&serde_json::to_vec(&last).expect("serialize last event"));
        seeded.push(b'\n');
        std::fs::write(&path, &seeded).expect("seed log with middle corruption");

        let log = RemoteAuditLog::new(&path);
        let next = RemoteAuditEvent::Authenticated {
            device_id: "dev-3".to_string(),
            at_ms: 40,
        };
        let error = log
            .append(&next)
            .expect_err("middle corruption must be rejected");
        assert!(
            matches!(error, RemoteError::AuditLogCorrupt { .. }),
            "unexpected error: {error:?}"
        );
        assert_eq!(std::fs::read(&path).expect("read unchanged log"), seeded);

        let mut corrupt_path = path.as_os_str().to_os_string();
        corrupt_path.push(".corrupt-1");
        assert!(!PathBuf::from(corrupt_path).exists());
    }

    #[test]
    fn audit_log_append_uses_cached_tip_without_reparsing_full_log() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-audit.jsonl");
        let mut seeded = String::new();
        for index in 0..2000u64 {
            let event = RemoteAuditEvent::Authenticated {
                device_id: format!("dev-{index}"),
                at_ms: index,
            };
            seeded.push_str(&serde_json::to_string(&event).expect("serialize seed event"));
            seeded.push('\n');
        }
        std::fs::write(&path, seeded).expect("seed large log");

        let log = RemoteAuditLog::new(&path);
        let before = analyze_probe::call_count();
        log.append(&RemoteAuditEvent::Authenticated {
            device_id: "dev-first".to_string(),
            at_ms: 2000,
        })
        .expect("first append");
        let after_initial = analyze_probe::call_count();
        assert_eq!(
            after_initial,
            before + 1,
            "first append must validate an existing log once"
        );

        for index in 0..5u64 {
            log.append(&RemoteAuditEvent::Authenticated {
                device_id: format!("dev-cached-{index}"),
                at_ms: 3000 + index,
            })
            .expect("cached append");
        }
        assert_eq!(
            analyze_probe::call_count(),
            after_initial,
            "steady-state appends must not reparse the full log"
        );

        let mut external = OpenOptions::new()
            .append(true)
            .open(&path)
            .expect("open external writer");
        let external_event = RemoteAuditEvent::Authenticated {
            device_id: "dev-external".to_string(),
            at_ms: 4000,
        };
        let mut external_line =
            serde_json::to_vec(&external_event).expect("serialize external event");
        external_line.push(b'\n');
        external.write_all(&external_line).expect("external append");
        external.sync_all().expect("sync external append");

        let before_external = analyze_probe::call_count();
        log.append(&RemoteAuditEvent::Authenticated {
            device_id: "dev-after-external".to_string(),
            at_ms: 4001,
        })
        .expect("append after external change");
        assert_eq!(
            analyze_probe::call_count(),
            before_external + 1,
            "external file changes must trigger a fresh validation"
        );
        let events = log.events().expect("events");
        assert_eq!(events.len(), 2000 + 1 + 5 + 1 + 1);
        assert_eq!(
            events.last(),
            Some(&RemoteAuditEvent::Authenticated {
                device_id: "dev-after-external".to_string(),
                at_ms: 4001,
            })
        );
    }
}
