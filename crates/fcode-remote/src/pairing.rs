// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! One-time SPAKE2 pairing challenges, links, and host confirmation.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use fs2::FileExt;
use ring::hkdf::{self, HKDF_SHA256};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use spake2::{Ed25519Group, Identity, Password, Spake2};

use crate::error::RemoteError;
use crate::keys::hex_encode;
use crate::registry::{DeviceEnrollment, DeviceRegistry, RemoteDeviceRecord};
use crate::scopes::RemoteScope;

/// Default pairing lifetime in seconds.
pub const DEFAULT_PAIRING_TTL: Duration = Duration::from_secs(300);
/// Shortest accepted pairing lifetime.
pub const MIN_PAIRING_TTL: Duration = Duration::from_secs(30);
/// Longest accepted pairing lifetime.
pub const MAX_PAIRING_TTL: Duration = Duration::from_secs(900);
/// Default attempt budget before a pairing record is locked out.
pub const DEFAULT_MAX_PAIRING_ATTEMPTS: u32 = 5;

const BACKOFF_BASE_MS: u64 = 1_000;
const BACKOFF_MAX_MS: u64 = 30_000;
const CONFIRM_DOMAIN: &[u8] = b"fcode-remote-confirm-v1";
const PAIRING_HKDF_SALT: &[u8] = b"fcode-remote-pairing-v1";
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static PAIRING_WRITE_LOCK: Mutex<()> = Mutex::new(());

enum PairingSaveFailure {
    BeforeRename(RemoteError),
    #[cfg(unix)]
    AfterRename(RemoteError),
}

impl PairingSaveFailure {
    fn replaced_file(&self) -> bool {
        match self {
            Self::BeforeRename(_) => false,
            #[cfg(unix)]
            Self::AfterRename(_) => true,
        }
    }

    fn into_error(self) -> RemoteError {
        match self {
            Self::BeforeRename(error) => error,
            #[cfg(unix)]
            Self::AfterRename(error) => error,
        }
    }
}

struct PairingLock {
    file: File,
}

impl Drop for PairingLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}

struct PairingMutationGuard {
    _process: std::sync::MutexGuard<'static, ()>,
    _file: PairingLock,
}

/// Path of the persistent pending-pairing store under the shared config folder.
#[must_use]
pub fn default_pairing_path() -> PathBuf {
    fcode_protocol::paths::config_dir().join("remote-pairings.json")
}

/// One-time pairing offer shown on the host. The link carries only endpoint
/// and pairing id; the 8-digit code is displayed separately.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingOffer {
    pub pairing_id: String,
    pub endpoint: String,
    pub link: String,
    pub code: String,
    pub scope: RemoteScope,
    pub label: String,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
}

impl PairingOffer {
    /// Copyable contact link without the pairing code or any secret.
    #[must_use]
    pub fn link(&self) -> &str {
        &self.link
    }
}

/// Build a one-time pairing link containing only the endpoint and pairing id.
pub fn pairing_link(endpoint: &str, pairing_id: &str) -> Result<String, RemoteError> {
    let endpoint = normalize_endpoint(endpoint)?;
    let pairing_id = validate_pairing_id(pairing_id)?;
    Ok(format!("fcode://{endpoint}?pairing={pairing_id}"))
}

fn normalize_endpoint(raw: &str) -> Result<String, RemoteError> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .unwrap_or(trimmed);
    let normalized = stripped.trim_end_matches('/');
    if normalized.is_empty()
        || normalized.chars().any(|ch| {
            ch.is_whitespace() || ch.is_control() || matches!(ch, '/' | '?' | '#' | '@' | '\\')
        })
    {
        return Err(RemoteError::InvalidEndpoint);
    }
    Ok(normalized.to_string())
}

fn validate_pairing_id(raw: &str) -> Result<String, RemoteError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(RemoteError::InvalidPairingId);
    }
    if !trimmed
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
    {
        return Err(RemoteError::InvalidPairingId);
    }
    Ok(trimmed.to_string())
}

fn random_bytes<const N: usize>() -> Result<[u8; N], RemoteError> {
    let rng = SystemRandom::new();
    let mut bytes = [0u8; N];
    rng.fill(&mut bytes)
        .map_err(|_| RemoteError::Crypto("system random unavailable".to_string()))?;
    Ok(bytes)
}

fn random_pairing_id() -> Result<String, RemoteError> {
    let bytes: [u8; 16] = random_bytes()?;
    Ok(hex_encode(&bytes))
}

fn random_pairing_code() -> Result<String, RemoteError> {
    const RANGE: u32 = 100_000_000;
    let zone = (u32::MAX / RANGE) * RANGE;
    loop {
        let raw = u32::from_le_bytes(random_bytes::<4>()?);
        if raw < zone {
            return Ok(format!("{:08}", raw % RANGE));
        }
    }
}

/// State of a pending pairing record.
enum PairingStatus {
    AwaitingRemote,
    HostStarted {
        spake: Spake2<Ed25519Group>,
        host_message: Vec<u8>,
    },
    Verified {
        pairing_key: [u8; 32],
    },
    VerifiedReloaded,
    VerifiedPending {
        verification: HostVerification,
    },
}

impl PairingStatus {
    fn is_verified(&self) -> bool {
        matches!(self, Self::Verified { .. } | Self::VerifiedReloaded)
    }
}

/// One pending pairing record owned by the host daemon.
pub struct PairingChallenge {
    pairing_id: String,
    code: String,
    scope: RemoteScope,
    label: String,
    created_at_ms: u64,
    expires_at_ms: u64,
    attempts: u32,
    max_attempts: u32,
    backoff_until_ms: u64,
    locked_out: bool,
    status: PairingStatus,
}

impl PairingChallenge {
    #[must_use]
    pub fn pairing_id(&self) -> &str {
        &self.pairing_id
    }

    #[must_use]
    pub fn scope(&self) -> RemoteScope {
        self.scope
    }

    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    #[must_use]
    pub fn created_at_ms(&self) -> u64 {
        self.created_at_ms
    }

    #[must_use]
    pub fn expires_at_ms(&self) -> u64 {
        self.expires_at_ms
    }

    #[must_use]
    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    #[must_use]
    pub fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    #[must_use]
    pub fn is_locked_out(&self) -> bool {
        self.locked_out
    }

    fn is_expired(&self, now_ms: u64) -> bool {
        now_ms >= self.expires_at_ms
    }

    fn check_usable(&self, now_ms: u64) -> Result<(), RemoteError> {
        if self.is_expired(now_ms) {
            return Err(RemoteError::PairingExpired);
        }
        if self.locked_out {
            return Err(RemoteError::PairingLockedOut);
        }
        if now_ms < self.backoff_until_ms {
            return Err(RemoteError::PairingThrottled {
                retry_after_ms: self.backoff_until_ms - now_ms,
            });
        }
        Ok(())
    }

    fn register_failure(&mut self, now_ms: u64) {
        self.attempts = self.attempts.saturating_add(1);
        self.status = PairingStatus::AwaitingRemote;
        if self.attempts >= self.max_attempts {
            self.locked_out = true;
            self.code.clear();
            self.backoff_until_ms = u64::MAX;
            return;
        }
        let shift = (self.attempts.saturating_sub(1)).min(5);
        let delay = BACKOFF_BASE_MS
            .saturating_mul(1u64 << shift)
            .min(BACKOFF_MAX_MS);
        self.backoff_until_ms = now_ms.saturating_add(delay);
    }
}

/// Result of a verified remote SPAKE2 exchange before host confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteVerification {
    pub pairing_id: String,
    pub sas: String,
    pub pairing_key: Vec<u8>,
    pub confirm_tag: Vec<u8>,
}

/// Result of a verified host SPAKE2 exchange awaiting host confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostVerification {
    pub pairing_id: String,
    pub sas: String,
    pub pairing_key: Vec<u8>,
    pub scope: RemoteScope,
    pub label: String,
}

/// Remote-side SPAKE2 exchange state.
pub struct RemoteExchange {
    pairing_id: String,
    outbound_message: Vec<u8>,
    spake: Spake2<Ed25519Group>,
}

impl RemoteExchange {
    /// First SPAKE2 message to send to the host.
    #[must_use]
    pub fn outbound_message(&self) -> &[u8] {
        &self.outbound_message
    }

    /// Finish the exchange with the host message, deriving the pairing key,
    /// 6-digit SAS, and host confirmation tag.
    pub fn finish(self, host_message: &[u8]) -> Result<RemoteVerification, RemoteError> {
        let spake_key = self
            .spake
            .finish(host_message)
            .map_err(|error| RemoteError::Spake2(error.to_string()))?;
        let (pairing_key, sas) = derive_pairing_material(
            &self.pairing_id,
            &spake_key,
            &self.outbound_message,
            host_message,
        )?;
        let confirm_tag = confirmation_tag(
            &pairing_key,
            &self.pairing_id,
            &self.outbound_message,
            host_message,
        );
        Ok(RemoteVerification {
            pairing_id: self.pairing_id,
            sas,
            pairing_key: pairing_key.to_vec(),
            confirm_tag,
        })
    }
}

fn identities(pairing_id: &str) -> (Identity, Identity) {
    let id_a = format!("fcode-remote/device/{pairing_id}");
    let id_b = format!("fcode-remote/host/{pairing_id}");
    (
        Identity::new(id_a.as_bytes()),
        Identity::new(id_b.as_bytes()),
    )
}

/// Start the remote side of a SPAKE2 pairing exchange for `pairing_id` using
/// the 8-digit code displayed by the host.
pub fn start_remote(
    pairing_id: &str,
    code: &str,
) -> Result<(RemoteExchange, Vec<u8>), RemoteError> {
    let pairing_id = validate_pairing_id(pairing_id)?;
    if code.len() != 8 || !code.chars().all(|ch| ch.is_ascii_digit()) {
        return Err(RemoteError::InvalidPairingCode);
    }
    let (id_a, id_b) = identities(&pairing_id);
    let (spake, outbound_message) =
        Spake2::<Ed25519Group>::start_a(&Password::new(code.as_bytes()), &id_a, &id_b);
    let exchange = RemoteExchange {
        pairing_id,
        outbound_message: outbound_message.clone(),
        spake,
    };
    Ok((exchange, outbound_message))
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredPairingRecord {
    pairing_id: String,
    code: String,
    scope: RemoteScope,
    label: String,
    created_at_ms: u64,
    expires_at_ms: u64,
    attempts: u32,
    max_attempts: u32,
    backoff_until_ms: u64,
    locked_out: bool,
    verified: bool,
}

impl From<&PairingChallenge> for StoredPairingRecord {
    fn from(challenge: &PairingChallenge) -> Self {
        Self {
            pairing_id: challenge.pairing_id.clone(),
            code: challenge.code.clone(),
            scope: challenge.scope,
            label: challenge.label.clone(),
            created_at_ms: challenge.created_at_ms,
            expires_at_ms: challenge.expires_at_ms,
            attempts: challenge.attempts,
            max_attempts: challenge.max_attempts,
            backoff_until_ms: challenge.backoff_until_ms,
            locked_out: challenge.locked_out,
            verified: challenge.status.is_verified(),
        }
    }
}

impl From<StoredPairingRecord> for PairingChallenge {
    fn from(stored: StoredPairingRecord) -> Self {
        Self {
            pairing_id: stored.pairing_id,
            code: stored.code,
            scope: stored.scope,
            label: stored.label,
            created_at_ms: stored.created_at_ms,
            expires_at_ms: stored.expires_at_ms,
            attempts: stored.attempts,
            max_attempts: stored.max_attempts,
            backoff_until_ms: stored.backoff_until_ms,
            locked_out: stored.locked_out,
            status: if stored.verified {
                PairingStatus::VerifiedReloaded
            } else {
                PairingStatus::AwaitingRemote
            },
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PairingDocument {
    records: BTreeMap<String, StoredPairingRecord>,
    #[serde(default = "default_max_attempts")]
    max_attempts: u32,
}

fn default_max_attempts() -> u32 {
    DEFAULT_MAX_PAIRING_ATTEMPTS
}

fn parent_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

fn lock_path_for(path: &Path) -> PathBuf {
    let mut raw = path.as_os_str().to_os_string();
    raw.push(".lock");
    PathBuf::from(raw)
}

fn acquire_pairing_lock(path: &Path) -> Result<PairingLock, RemoteError> {
    let lock_path = lock_path_for(path);
    std::fs::create_dir_all(parent_dir(&lock_path))?;
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&lock_path)?;
    FileExt::lock_exclusive(&file)?;
    Ok(PairingLock { file })
}

fn load_pairing_document(path: &Path) -> Result<PairingDocument, RemoteError> {
    if !path.exists() {
        return Ok(PairingDocument {
            records: BTreeMap::new(),
            max_attempts: DEFAULT_MAX_PAIRING_ATTEMPTS,
        });
    }
    let text = std::fs::read_to_string(path)?;
    if text.trim().is_empty() {
        return Ok(PairingDocument {
            records: BTreeMap::new(),
            max_attempts: DEFAULT_MAX_PAIRING_ATTEMPTS,
        });
    }
    let mut document: PairingDocument = serde_json::from_str(&text)?;
    if document.max_attempts == 0 {
        document.max_attempts = DEFAULT_MAX_PAIRING_ATTEMPTS;
    }
    Ok(document)
}

/// Pending one-time pairing records, optionally persisted to disk so a later
/// daemon process can complete the exchange and host confirmation.
pub struct PairingStore {
    records: BTreeMap<String, PairingChallenge>,
    max_attempts: u32,
    path: Option<PathBuf>,
}

impl Default for PairingStore {
    fn default() -> Self {
        Self::new()
    }
}

impl PairingStore {
    /// New empty store with the default 5-attempt budget.
    #[must_use]
    pub fn new() -> Self {
        Self {
            records: BTreeMap::new(),
            max_attempts: DEFAULT_MAX_PAIRING_ATTEMPTS,
            path: None,
        }
    }

    /// Open a store backed by `path`, loading any pending records.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, RemoteError> {
        let path = path.into();
        let document = load_pairing_document(&path)?;
        let PairingDocument {
            records,
            max_attempts,
        } = document;
        Ok(Self {
            records: records
                .into_iter()
                .map(|(pairing_id, record)| (pairing_id, record.into()))
                .collect(),
            max_attempts,
            path: Some(path),
        })
    }

    fn lock_and_reload(&mut self) -> Result<Option<PairingMutationGuard>, RemoteError> {
        let Some(path) = self.path.clone() else {
            return Ok(None);
        };
        let process_guard = PAIRING_WRITE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let file_lock = acquire_pairing_lock(&path)?;
        let guard = PairingMutationGuard {
            _process: process_guard,
            _file: file_lock,
        };
        self.reload_from_disk_preserving_transient()?;
        Ok(Some(guard))
    }

    fn reload_from_disk_preserving_transient(&mut self) -> Result<(), RemoteError> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let document = load_pairing_document(&path)?;
        let max_attempts = document.max_attempts;
        let mut records: BTreeMap<String, PairingChallenge> = document
            .records
            .into_iter()
            .map(|(pairing_id, record)| (pairing_id, record.into()))
            .collect();
        for (pairing_id, local) in std::mem::take(&mut self.records) {
            let Some(disk) = records.get_mut(&pairing_id) else {
                continue;
            };
            disk.attempts = disk.attempts.max(local.attempts);
            disk.backoff_until_ms = disk.backoff_until_ms.max(local.backoff_until_ms);
            if local.locked_out {
                disk.locked_out = true;
            }
            if disk.locked_out {
                disk.code.clear();
                disk.backoff_until_ms = u64::MAX;
            }
            let preserve = matches!(
                &local.status,
                PairingStatus::HostStarted { .. } | PairingStatus::VerifiedPending { .. }
            );
            if preserve && !disk.locked_out && !disk.status.is_verified() {
                disk.status = local.status;
            } else if !disk.locked_out
                && matches!(disk.status, PairingStatus::VerifiedReloaded)
                && let PairingStatus::Verified { pairing_key } = &local.status
            {
                // Keep the live SPAKE2 key in memory across disk reloads while
                // never persisting it. A fresh process still loads a verified
                // record as VerifiedReloaded and must repeat the live exchange.
                disk.status = PairingStatus::Verified {
                    pairing_key: *pairing_key,
                };
            }
        }
        self.records = records;
        self.max_attempts = max_attempts;
        Ok(())
    }

    fn persist(&self) -> Result<(), PairingSaveFailure> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let parent = parent_dir(path);
        std::fs::create_dir_all(parent)
            .map_err(|error| PairingSaveFailure::BeforeRename(error.into()))?;
        let document = PairingDocument {
            records: self
                .records
                .iter()
                .map(|(pairing_id, record)| (pairing_id.clone(), record.into()))
                .collect(),
            max_attempts: self.max_attempts,
        };
        let mut bytes = serde_json::to_vec_pretty(&document)
            .map_err(|error| PairingSaveFailure::BeforeRename(error.into()))?;
        bytes.push(b'\n');
        let temp_path = parent.join(format!(
            ".remote-pairings.tmp-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let write_result = (|| -> Result<(), RemoteError> {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temp_path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            std::fs::rename(&temp_path, path)?;
            Ok(())
        })();
        if let Err(error) = write_result {
            let _ = std::fs::remove_file(&temp_path);
            return Err(PairingSaveFailure::BeforeRename(error));
        }
        #[cfg(unix)]
        {
            let directory = File::open(parent)
                .map_err(|error| PairingSaveFailure::AfterRename(error.into()))?;
            directory
                .sync_all()
                .map_err(|error| PairingSaveFailure::AfterRename(error.into()))?;
        }
        Ok(())
    }

    /// Validate pairing offer inputs without touching storage or initializing
    /// remote state.
    pub fn validate_offer_inputs(
        endpoint: &str,
        label: Option<&str>,
        ttl: Duration,
    ) -> Result<(), RemoteError> {
        if ttl < MIN_PAIRING_TTL || ttl > MAX_PAIRING_TTL {
            return Err(RemoteError::InvalidTtl);
        }
        normalize_endpoint(endpoint)?;
        crate::registry::normalize_label(label.unwrap_or(""))?;
        Ok(())
    }

    /// Create a pending pairing record and return the host-facing offer.
    pub fn create_pairing(
        &mut self,
        endpoint: &str,
        scope: RemoteScope,
        label: Option<&str>,
        ttl: Duration,
        now_ms: u64,
    ) -> Result<PairingOffer, RemoteError> {
        Self::validate_offer_inputs(endpoint, label, ttl)?;
        let endpoint = normalize_endpoint(endpoint)?;
        let label = crate::registry::normalize_label(label.unwrap_or(""))?;
        let ttl_ms = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX);
        let expires_at_ms = now_ms.saturating_add(ttl_ms);
        let _guard = self.lock_and_reload()?;

        for _ in 0..4 {
            let pairing_id = random_pairing_id()?;
            if self.records.contains_key(&pairing_id) {
                continue;
            }
            let code = random_pairing_code()?;
            let link = pairing_link(&endpoint, &pairing_id)?;
            let pruned = self.prune_expired(now_ms);
            let challenge = PairingChallenge {
                pairing_id: pairing_id.clone(),
                code: code.clone(),
                scope,
                label: label.clone(),
                created_at_ms: now_ms,
                expires_at_ms,
                attempts: 0,
                max_attempts: self.max_attempts,
                backoff_until_ms: 0,
                locked_out: false,
                status: PairingStatus::AwaitingRemote,
            };
            self.records.insert(pairing_id.clone(), challenge);
            if let Err(error) = self.persist() {
                if !error.replaced_file() {
                    self.records.remove(&pairing_id);
                    self.restore_records(pruned);
                }
                return Err(error.into_error());
            }
            return Ok(PairingOffer {
                pairing_id,
                endpoint,
                link,
                code,
                scope,
                label,
                created_at_ms: now_ms,
                expires_at_ms,
            });
        }
        Err(RemoteError::Crypto(
            "could not allocate a unique pairing id".to_string(),
        ))
    }

    /// Number of pending records, including locked-out records.
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.records.len()
    }

    /// Whether a pairing record with this id is still present.
    #[must_use]
    pub fn contains(&self, pairing_id: &str) -> bool {
        self.records.contains_key(pairing_id)
    }

    /// Inspect a pending record without consuming it.
    #[must_use]
    pub fn challenge(&self, pairing_id: &str) -> Option<&PairingChallenge> {
        self.records.get(pairing_id)
    }

    fn prune_expired(&mut self, now_ms: u64) -> Vec<(String, PairingChallenge)> {
        let expired_ids: Vec<String> = self
            .records
            .iter()
            .filter(|(_, record)| record.is_expired(now_ms))
            .map(|(pairing_id, _)| pairing_id.clone())
            .collect();
        expired_ids
            .into_iter()
            .filter_map(|pairing_id| {
                self.records
                    .remove(&pairing_id)
                    .map(|record| (pairing_id, record))
            })
            .collect()
    }

    fn restore_records(&mut self, records: Vec<(String, PairingChallenge)>) {
        for (pairing_id, record) in records {
            self.records.insert(pairing_id, record);
        }
    }

    fn remove_if_expired(&mut self, pairing_id: &str, now_ms: u64) -> Result<bool, RemoteError> {
        let expired = match self.records.get(pairing_id) {
            None => return Err(RemoteError::PairingNotFound),
            Some(record) => record.is_expired(now_ms),
        };
        if !expired {
            return Ok(false);
        }
        let removed = self.records.remove(pairing_id);
        if let Err(error) = self.persist() {
            if !error.replaced_file()
                && let Some(record) = removed
            {
                self.records.insert(pairing_id.to_string(), record);
            }
            return Err(error.into_error());
        }
        Ok(true)
    }

    fn prepare(&mut self, pairing_id: &str, now_ms: u64) -> Result<(), RemoteError> {
        if self.remove_if_expired(pairing_id, now_ms)? {
            return Err(RemoteError::PairingExpired);
        }
        let record = self
            .records
            .get(pairing_id)
            .ok_or(RemoteError::PairingNotFound)?;
        record.check_usable(now_ms)
    }

    /// Start the host side of the SPAKE2 exchange for a pending pairing.
    pub fn start_host(&mut self, pairing_id: &str, now_ms: u64) -> Result<Vec<u8>, RemoteError> {
        let _guard = self.lock_and_reload()?;
        self.prepare(pairing_id, now_ms)?;
        let record = self
            .records
            .get_mut(pairing_id)
            .ok_or(RemoteError::PairingNotFound)?;
        if !matches!(record.status, PairingStatus::AwaitingRemote) {
            return Err(RemoteError::PairingInvalidState);
        }
        let (id_a, id_b) = identities(pairing_id);
        let (spake, outbound) =
            Spake2::<Ed25519Group>::start_b(&Password::new(record.code.as_bytes()), &id_a, &id_b);
        record.status = PairingStatus::HostStarted {
            spake,
            host_message: outbound.clone(),
        };
        Ok(outbound)
    }

    /// Cancel an abandoned host SPAKE2 exchange so the pairing can be started
    /// again. Attempts, backoff, and expiry are left untouched. Verified,
    /// pending, locked-out, and expired records are never reset.
    pub fn cancel_host(&mut self, pairing_id: &str, now_ms: u64) -> Result<(), RemoteError> {
        let _guard = self.lock_and_reload()?;
        if self.remove_if_expired(pairing_id, now_ms)? {
            return Err(RemoteError::PairingExpired);
        }
        let record = self
            .records
            .get_mut(pairing_id)
            .ok_or(RemoteError::PairingNotFound)?;
        if record.locked_out {
            return Err(RemoteError::PairingLockedOut);
        }
        if !matches!(record.status, PairingStatus::HostStarted { .. }) {
            return Err(RemoteError::PairingInvalidState);
        }
        record.status = PairingStatus::AwaitingRemote;
        Ok(())
    }

    /// Verify the remote SPAKE2 message and confirmation tag. A wrong code or
    /// malformed confirmation consumes an attempt and applies exponential
    /// backoff; reaching the attempt budget locks the record out.
    pub fn finish_host(
        &mut self,
        pairing_id: &str,
        remote_message: &[u8],
        remote_confirm_tag: &[u8],
        now_ms: u64,
    ) -> Result<HostVerification, RemoteError> {
        let _guard = self.lock_and_reload()?;
        self.prepare(pairing_id, now_ms)?;
        let pending = {
            let record = self
                .records
                .get_mut(pairing_id)
                .ok_or(RemoteError::PairingNotFound)?;
            match std::mem::replace(&mut record.status, PairingStatus::AwaitingRemote) {
                PairingStatus::VerifiedPending { verification } => {
                    let pairing_key =
                        match <[u8; 32]>::try_from(verification.pairing_key.as_slice()) {
                            Ok(pairing_key) => pairing_key,
                            Err(_) => {
                                record.status = PairingStatus::VerifiedPending { verification };
                                return Err(RemoteError::Crypto(
                                    "invalid pairing key length".to_string(),
                                ));
                            }
                        };
                    record.status = PairingStatus::Verified { pairing_key };
                    Some(verification)
                }
                other => {
                    record.status = other;
                    None
                }
            }
        };
        if let Some(verification) = pending {
            return match self.persist() {
                Ok(()) => Ok(verification),
                Err(error) => {
                    if !error.replaced_file()
                        && let Some(record) = self.records.get_mut(pairing_id)
                    {
                        record.status = PairingStatus::VerifiedPending { verification };
                    }
                    Err(error.into_error())
                }
            };
        }

        let record = self
            .records
            .get_mut(pairing_id)
            .ok_or(RemoteError::PairingNotFound)?;
        let status = std::mem::replace(&mut record.status, PairingStatus::AwaitingRemote);
        let (spake, host_message) = match status {
            PairingStatus::HostStarted {
                spake,
                host_message,
            } => (spake, host_message),
            other => {
                record.status = other;
                return Err(RemoteError::PairingInvalidState);
            }
        };
        let spake_key = match spake.finish(remote_message) {
            Ok(key) => key,
            Err(error) => {
                record.register_failure(now_ms);
                self.persist().map_err(PairingSaveFailure::into_error)?;
                return Err(RemoteError::Spake2(error.to_string()));
            }
        };
        let (pairing_key, sas) =
            derive_pairing_material(pairing_id, &spake_key, remote_message, &host_message)?;
        let transcript = confirmation_transcript(pairing_id, remote_message, &host_message);
        let hmac_key = hmac::Key::new(hmac::HMAC_SHA256, &pairing_key);
        if hmac::verify(&hmac_key, &transcript, remote_confirm_tag).is_err() {
            record.register_failure(now_ms);
            self.persist().map_err(PairingSaveFailure::into_error)?;
            return Err(RemoteError::PairingConfirmationFailed);
        }
        record.status = PairingStatus::Verified { pairing_key };
        let verification = HostVerification {
            pairing_id: record.pairing_id.clone(),
            sas,
            pairing_key: pairing_key.to_vec(),
            scope: record.scope,
            label: record.label.clone(),
        };
        match self.persist() {
            Ok(()) => Ok(verification),
            Err(error) => {
                if !error.replaced_file()
                    && let Some(record) = self.records.get_mut(pairing_id)
                {
                    record.status = PairingStatus::VerifiedPending { verification };
                }
                Err(error.into_error())
            }
        }
    }

    /// Host confirmation gate. The device public key is persisted only after
    /// the host explicitly confirms the pairing. A confirmed or rejected
    /// record is consumed so the one-time code cannot be replayed.
    pub fn confirm_pairing(
        &mut self,
        pairing_id: &str,
        host_confirmed: bool,
        enrollment: DeviceEnrollment,
        registry: &mut DeviceRegistry,
        now_ms: u64,
    ) -> Result<RemoteDeviceRecord, RemoteError> {
        let _guard = self.lock_and_reload()?;
        self.prepare(pairing_id, now_ms)?;
        let pairing_key = match &self
            .records
            .get(pairing_id)
            .ok_or(RemoteError::PairingNotFound)?
            .status
        {
            PairingStatus::Verified { pairing_key } => *pairing_key,
            PairingStatus::VerifiedReloaded => return Err(RemoteError::PairingInvalidState),
            _ => return Err(RemoteError::PairingNotVerified),
        };
        if !host_confirmed {
            let removed = self.records.remove(pairing_id);
            if let Err(error) = self.persist() {
                if !error.replaced_file()
                    && let Some(record) = removed
                {
                    self.records.insert(pairing_id.to_string(), record);
                }
                return Err(error.into_error());
            }
            return Err(RemoteError::PairingRejected);
        }
        // Authenticate the enrollment against the live SPAKE2 pairing key
        // before consuming the pairing or touching the device registry.
        enrollment.verify_enrollment(&pairing_key, pairing_id)?;
        let record = self
            .records
            .get(pairing_id)
            .ok_or(RemoteError::PairingNotFound)?;
        let scope = record.scope;
        let record_label = record.label.clone();
        let label = if enrollment.label.trim().is_empty() {
            record_label
        } else {
            enrollment.label.trim().to_string()
        };
        let device_id = enrollment.device_id;
        let public_key_hex = enrollment.public_key_hex;
        let consumed = self
            .records
            .remove(pairing_id)
            .ok_or(RemoteError::PairingNotFound)?;
        if let Err(error) = self.persist()
            && !error.replaced_file()
        {
            self.records.insert(pairing_id.to_string(), consumed);
            return Err(error.into_error());
        }
        match registry.register_device_classified(
            &device_id,
            &label,
            &public_key_hex,
            scope,
            now_ms,
        ) {
            Ok(registered) => Ok(registered),
            Err(error) => {
                if !error.replaced_file() {
                    self.records.insert(pairing_id.to_string(), consumed);
                    // Best effort restore: registration failed before the
                    // registry file was replaced, so keep the verified pairing
                    // recoverable for a retry instead of dropping it.
                    let _ = self.persist();
                }
                Err(error.into_error())
            }
        }
    }
}

fn derive_pairing_material(
    pairing_id: &str,
    spake_key: &[u8],
    remote_message: &[u8],
    host_message: &[u8],
) -> Result<([u8; 32], String), RemoteError> {
    let salt = hkdf::Salt::new(HKDF_SHA256, PAIRING_HKDF_SALT);
    let prk = salt.extract(spake_key);

    let key_info: [&[u8]; 4] = [b"key", pairing_id.as_bytes(), remote_message, host_message];
    let mut key_bytes = [0u8; 32];
    prk.expand(&key_info, HKDF_SHA256)
        .map_err(|error| RemoteError::Crypto(error.to_string()))?
        .fill(&mut key_bytes)
        .map_err(|error| RemoteError::Crypto(error.to_string()))?;

    let sas_info: [&[u8]; 4] = [b"sas", pairing_id.as_bytes(), remote_message, host_message];
    let mut sas_bytes = [0u8; 32];
    prk.expand(&sas_info, HKDF_SHA256)
        .map_err(|error| RemoteError::Crypto(error.to_string()))?
        .fill(&mut sas_bytes)
        .map_err(|error| RemoteError::Crypto(error.to_string()))?;

    let sas_value =
        u32::from_be_bytes([sas_bytes[0], sas_bytes[1], sas_bytes[2], sas_bytes[3]]) % 1_000_000;
    Ok((key_bytes, format!("{sas_value:06}")))
}

fn confirmation_transcript(
    pairing_id: &str,
    remote_message: &[u8],
    host_message: &[u8],
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(CONFIRM_DOMAIN.len() + 1 + pairing_id.len() + 64 + 2);
    transcript.extend_from_slice(CONFIRM_DOMAIN);
    transcript.push(0);
    transcript.extend_from_slice(pairing_id.as_bytes());
    transcript.push(0);
    transcript.extend_from_slice(remote_message);
    transcript.extend_from_slice(host_message);
    transcript
}

fn confirmation_tag(
    pairing_key: &[u8],
    pairing_id: &str,
    remote_message: &[u8],
    host_message: &[u8],
) -> Vec<u8> {
    let key = hmac::Key::new(hmac::HMAC_SHA256, pairing_key);
    let transcript = confirmation_transcript(pairing_id, remote_message, host_message);
    hmac::sign(&key, &transcript).as_ref().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::generate_device_keypair;

    fn complete_successful_exchange(
        store: &mut PairingStore,
        offer: &PairingOffer,
        now_ms: u64,
    ) -> (HostVerification, RemoteVerification) {
        let (remote, remote_message) =
            start_remote(&offer.pairing_id, &offer.code).expect("start remote");
        let host_message = store
            .start_host(&offer.pairing_id, now_ms)
            .expect("start host");
        let remote_done = remote.finish(&host_message).expect("remote finish");
        let host_done = store
            .finish_host(
                &offer.pairing_id,
                &remote_message,
                &remote_done.confirm_tag,
                now_ms,
            )
            .expect("host finish");
        (host_done, remote_done)
    }

    #[test]
    fn spake2_pairing_roundtrip_matches_six_digit_sas_and_key() {
        let mut store = PairingStore::new();
        let offer = store
            .create_pairing(
                "daemon.example.ts.net:8899",
                RemoteScope::Prompt,
                Some("laptop"),
                DEFAULT_PAIRING_TTL,
                1_000,
            )
            .expect("offer");
        assert_eq!(offer.pairing_id.len(), 32);
        assert!(offer.pairing_id.chars().all(|ch| ch.is_ascii_hexdigit()));
        assert_eq!(offer.code.len(), 8);
        assert!(offer.code.chars().all(|ch| ch.is_ascii_digit()));
        assert_eq!(offer.expires_at_ms, 1_000 + 300_000);

        let (host_done, remote_done) = complete_successful_exchange(&mut store, &offer, 2_000);
        assert_eq!(host_done.sas, remote_done.sas);
        assert_eq!(host_done.sas.len(), 6);
        assert!(host_done.sas.chars().all(|ch| ch.is_ascii_digit()));
        assert_eq!(host_done.pairing_key, remote_done.pairing_key);
        assert_eq!(host_done.pairing_id, offer.pairing_id);
        assert_eq!(host_done.scope, RemoteScope::Prompt);
        assert_eq!(host_done.label, "laptop");
    }

    #[test]
    fn pairing_link_contains_only_endpoint_and_id() {
        let mut store = PairingStore::new();
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                Some("phone"),
                DEFAULT_PAIRING_TTL,
                100,
            )
            .expect("offer");
        assert!(offer.link.starts_with("fcode://127.0.0.1:8899?pairing="));
        assert!(offer.link.contains(&offer.pairing_id));
        assert!(!offer.link.contains(&offer.code));
        assert!(!offer.link.contains("token"));
        assert_eq!(
            offer.link,
            pairing_link("http://127.0.0.1:8899/", &offer.pairing_id).expect("link")
        );
        assert!(matches!(
            pairing_link("bad endpoint with spaces", &offer.pairing_id),
            Err(RemoteError::InvalidEndpoint)
        ));
        assert!(matches!(
            pairing_link("127.0.0.1:8899", "bad/id"),
            Err(RemoteError::InvalidPairingId)
        ));
    }

    #[test]
    fn pairing_ttl_is_bounded() {
        let mut store = PairingStore::new();
        assert!(matches!(
            store.create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                None,
                Duration::from_secs(1),
                0
            ),
            Err(RemoteError::InvalidTtl)
        ));
        assert!(matches!(
            store.create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                None,
                Duration::from_secs(901),
                0
            ),
            Err(RemoteError::InvalidTtl)
        ));
        assert!(
            store
                .create_pairing(
                    "127.0.0.1:8899",
                    RemoteScope::Read,
                    None,
                    Duration::from_secs(60),
                    0
                )
                .is_ok()
        );
    }

    #[test]
    fn expired_pairing_fails_and_is_removed() {
        let mut store = PairingStore::new();
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                None,
                Duration::from_secs(60),
                1_000,
            )
            .expect("offer");
        assert!(matches!(
            store.start_host(&offer.pairing_id, 61_000),
            Err(RemoteError::PairingExpired)
        ));
        assert!(!store.contains(&offer.pairing_id));
        assert!(matches!(
            store.start_host(&offer.pairing_id, 61_001),
            Err(RemoteError::PairingNotFound)
        ));
    }

    #[test]
    fn create_pairing_prunes_expired_offers_from_memory_and_disk() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-pairings.json");
        let mut store = PairingStore::open(&path).expect("open store");
        let first = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                None,
                Duration::from_secs(60),
                1_000,
            )
            .expect("first offer");
        assert_eq!(first.expires_at_ms, 61_000);

        let second = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Prompt,
                None,
                Duration::from_secs(60),
                60_999,
            )
            .expect("second offer");
        assert!(store.contains(&first.pairing_id));
        assert!(store.contains(&second.pairing_id));
        assert_eq!(store.pending_count(), 2);

        let third = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Approval,
                None,
                Duration::from_secs(60),
                61_000,
            )
            .expect("third offer");
        assert!(!store.contains(&first.pairing_id));
        assert!(store.contains(&second.pairing_id));
        assert!(store.contains(&third.pairing_id));
        assert_eq!(store.pending_count(), 2);

        let reopened = PairingStore::open(&path).expect("reopen store");
        assert!(!reopened.contains(&first.pairing_id));
        assert!(reopened.contains(&second.pairing_id));
        assert!(reopened.contains(&third.pairing_id));
        assert_eq!(reopened.pending_count(), 2);
        let document = load_pairing_document(&path).expect("load document");
        assert_eq!(document.records.len(), 2);
        assert!(!document.records.contains_key(&first.pairing_id));
    }

    #[test]
    fn abandoned_host_exchange_can_be_cancelled_and_restarted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-pairings.json");
        let mut store = PairingStore::open(&path).expect("open store");
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Prompt,
                Some("laptop"),
                DEFAULT_PAIRING_TTL,
                1_000,
            )
            .expect("offer");
        let wrong_code = if offer.code == "00000000" {
            "00000001"
        } else {
            "00000000"
        };
        let (remote, remote_message) =
            start_remote(&offer.pairing_id, wrong_code).expect("start wrong remote");
        let host_message = store
            .start_host(&offer.pairing_id, 2_000)
            .expect("start host");
        let remote_done = remote.finish(&host_message).expect("remote finish");
        assert!(matches!(
            store.finish_host(
                &offer.pairing_id,
                &remote_message,
                &remote_done.confirm_tag,
                2_000,
            ),
            Err(RemoteError::PairingConfirmationFailed)
        ));
        let failed = store.challenge(&offer.pairing_id).expect("challenge");
        assert_eq!(failed.attempts(), 1);
        let backoff_until_ms = failed.backoff_until_ms;
        assert!(backoff_until_ms > 2_000);

        let host_message = store
            .start_host(&offer.pairing_id, backoff_until_ms)
            .expect("start host after backoff");
        assert!(!host_message.is_empty());
        store
            .cancel_host(&offer.pairing_id, backoff_until_ms + 1)
            .expect("cancel abandoned host exchange");

        let cancelled = store.challenge(&offer.pairing_id).expect("challenge");
        assert!(matches!(cancelled.status, PairingStatus::AwaitingRemote));
        assert_eq!(cancelled.attempts(), 1);
        assert_eq!(cancelled.backoff_until_ms, backoff_until_ms);
        assert_eq!(cancelled.expires_at_ms(), offer.expires_at_ms);
        assert_eq!(cancelled.created_at_ms(), offer.created_at_ms);

        let reopened = PairingStore::open(&path).expect("reopen store");
        let persisted = reopened
            .challenge(&offer.pairing_id)
            .expect("persisted challenge");
        assert_eq!(persisted.attempts(), 1);
        assert_eq!(persisted.backoff_until_ms, backoff_until_ms);
        assert_eq!(persisted.expires_at_ms(), offer.expires_at_ms);

        let restarted = backoff_until_ms + 2;
        let host_message = store
            .start_host(&offer.pairing_id, restarted)
            .expect("restart host exchange");
        let (remote, remote_message) =
            start_remote(&offer.pairing_id, &offer.code).expect("start correct remote");
        let remote_done = remote.finish(&host_message).expect("remote finish");
        let host_done = store
            .finish_host(
                &offer.pairing_id,
                &remote_message,
                &remote_done.confirm_tag,
                restarted,
            )
            .expect("finish restarted host exchange");
        assert_eq!(host_done.sas, remote_done.sas);
        assert_eq!(host_done.pairing_key, remote_done.pairing_key);
    }

    #[test]
    fn cancel_host_refuses_verified_and_expired_records() {
        let mut store = PairingStore::new();
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                None,
                DEFAULT_PAIRING_TTL,
                1_000,
            )
            .expect("offer");
        let _ = complete_successful_exchange(&mut store, &offer, 2_000);
        assert!(matches!(
            store.cancel_host(&offer.pairing_id, 2_001),
            Err(RemoteError::PairingInvalidState)
        ));
        assert!(matches!(
            store
                .challenge(&offer.pairing_id)
                .expect("challenge")
                .status,
            PairingStatus::Verified { .. }
        ));

        let expiring = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                None,
                Duration::from_secs(60),
                100_000,
            )
            .expect("expiring offer");
        store
            .start_host(&expiring.pairing_id, 100_001)
            .expect("start host");
        assert!(matches!(
            store.cancel_host(&expiring.pairing_id, 160_000),
            Err(RemoteError::PairingExpired)
        ));
        assert!(!store.contains(&expiring.pairing_id));
    }

    #[test]
    fn wrong_code_fails_with_backoff_and_locks_out() {
        let mut store = PairingStore::new();
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                None,
                DEFAULT_PAIRING_TTL,
                0,
            )
            .expect("offer");
        let wrong_code = if offer.code == "00000000" {
            "00000001"
        } else {
            "00000000"
        };
        let mut now_ms = 10_000;
        for attempt in 1..=DEFAULT_MAX_PAIRING_ATTEMPTS {
            let (remote, remote_message) =
                start_remote(&offer.pairing_id, wrong_code).expect("start remote");
            let host_message = store
                .start_host(&offer.pairing_id, now_ms)
                .expect("start host");
            let remote_done = remote.finish(&host_message).expect("remote finish");
            assert_ne!(remote_done.confirm_tag.len(), 0);
            let failure = store
                .finish_host(
                    &offer.pairing_id,
                    &remote_message,
                    &remote_done.confirm_tag,
                    now_ms,
                )
                .expect_err("wrong code must fail");
            assert!(matches!(failure, RemoteError::PairingConfirmationFailed));
            let challenge = store.challenge(&offer.pairing_id).expect("challenge");
            assert_eq!(challenge.attempts(), attempt);
            if attempt < DEFAULT_MAX_PAIRING_ATTEMPTS {
                assert!(!challenge.is_locked_out());
                assert!(matches!(
                    store.start_host(&offer.pairing_id, now_ms + 1),
                    Err(RemoteError::PairingThrottled { .. })
                ));
                now_ms += BACKOFF_MAX_MS;
            } else {
                assert!(challenge.is_locked_out());
            }
        }
        assert!(matches!(
            store.start_host(&offer.pairing_id, now_ms + BACKOFF_MAX_MS),
            Err(RemoteError::PairingLockedOut)
        ));
        assert!(matches!(
            store.start_host(&offer.pairing_id, now_ms + BACKOFF_MAX_MS),
            Err(RemoteError::PairingLockedOut)
        ));
    }

    #[test]
    fn host_confirmation_gate_is_required_and_single_use() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut registry =
            DeviceRegistry::load(dir.path().join("remote-devices.json")).expect("registry");
        let mut store = PairingStore::new();
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Approval,
                Some("tablet"),
                DEFAULT_PAIRING_TTL,
                100,
            )
            .expect("offer");
        let (host_done, remote_done) = complete_successful_exchange(&mut store, &offer, 200);
        assert_eq!(host_done.sas.len(), 6);

        let keypair = generate_device_keypair().expect("keypair");
        let enrollment = DeviceEnrollment::signed(
            &remote_done.pairing_key,
            &offer.pairing_id,
            "device-1",
            "tablet",
            keypair.public_key_hex(),
        )
        .expect("sign enrollment");
        let rejected = store
            .confirm_pairing(
                &offer.pairing_id,
                false,
                enrollment.clone(),
                &mut registry,
                300,
            )
            .expect_err("host rejection must fail");
        assert!(matches!(rejected, RemoteError::PairingRejected));
        assert!(registry.is_empty());
        assert!(!store.contains(&offer.pairing_id));

        let mut second_store = PairingStore::new();
        let second = second_store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Approval,
                Some("tablet"),
                DEFAULT_PAIRING_TTL,
                400,
            )
            .expect("offer");
        let (_, second_remote_done) = complete_successful_exchange(&mut second_store, &second, 500);
        let signed = DeviceEnrollment::signed(
            &second_remote_done.pairing_key,
            &second.pairing_id,
            "device-1",
            "tablet",
            keypair.public_key_hex(),
        )
        .expect("sign second enrollment");
        let record = second_store
            .confirm_pairing(&second.pairing_id, true, signed, &mut registry, 600)
            .expect("host confirmed");
        assert_eq!(record.device_id, "device-1");
        assert_eq!(record.scope, RemoteScope::Approval);
        assert_eq!(record.label, "tablet");
        assert_eq!(registry.len(), 1);
        assert!(!second_store.contains(&second.pairing_id));
        assert!(matches!(
            second_store.start_host(&second.pairing_id, 700),
            Err(RemoteError::PairingNotFound)
        ));
    }

    #[test]
    fn confirm_before_finish_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut registry =
            DeviceRegistry::load(dir.path().join("remote-devices.json")).expect("registry");
        let mut store = PairingStore::new();
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                None,
                DEFAULT_PAIRING_TTL,
                100,
            )
            .expect("offer");
        let keypair = generate_device_keypair().expect("keypair");
        let enrollment = DeviceEnrollment::new("device-1", "phone", keypair.public_key_hex());
        let error = store
            .confirm_pairing(&offer.pairing_id, true, enrollment, &mut registry, 150)
            .expect_err("must verify spake2 first");
        assert!(matches!(error, RemoteError::PairingNotVerified));
        assert!(registry.is_empty());
        assert!(store.contains(&offer.pairing_id));
    }

    #[cfg(unix)]
    struct PermissionGuard {
        path: PathBuf,
        original_mode: u32,
    }

    #[cfg(unix)]
    impl PermissionGuard {
        fn set(path: &Path, mode: u32) -> Self {
            use std::os::unix::fs::PermissionsExt;

            let original_mode = std::fs::metadata(path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
                .expect("set permissions");
            Self {
                path: path.to_path_buf(),
                original_mode,
            }
        }
    }

    #[cfg(unix)]
    impl Drop for PermissionGuard {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;

            let _ = std::fs::set_permissions(
                &self.path,
                std::fs::Permissions::from_mode(self.original_mode),
            );
        }
    }

    #[test]
    fn concurrent_create_pairing_persists_every_offer() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-pairings.json");
        let writers = 8usize;
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(writers));
        let mut handles = Vec::new();
        for index in 0..writers {
            let path = path.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                let mut store = PairingStore::open(&path).expect("open store");
                barrier.wait();
                store
                    .create_pairing(
                        "127.0.0.1:8899",
                        RemoteScope::Read,
                        Some("device"),
                        DEFAULT_PAIRING_TTL,
                        1_000 + index as u64,
                    )
                    .expect("create pairing")
                    .pairing_id
            }));
        }
        let mut ids = Vec::new();
        for handle in handles {
            ids.push(handle.join().expect("join creator"));
        }
        let reopened = PairingStore::open(&path).expect("reopen store");
        assert_eq!(reopened.pending_count(), ids.len());
        for id in ids {
            assert!(reopened.contains(&id), "missing pairing {id}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn finish_host_retries_after_before_rename_persist_failure() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-pairings.json");
        let mut store = PairingStore::open(&path).expect("open store");
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                None,
                DEFAULT_PAIRING_TTL,
                1_000,
            )
            .expect("offer");
        let (remote, remote_message) =
            start_remote(&offer.pairing_id, &offer.code).expect("start remote");
        let host_message = store
            .start_host(&offer.pairing_id, 2_000)
            .expect("start host");
        let remote_done = remote.finish(&host_message).expect("remote finish");

        let permissions = PermissionGuard::set(dir.path(), 0o500);
        let error = store
            .finish_host(
                &offer.pairing_id,
                &remote_message,
                &remote_done.confirm_tag,
                2_000,
            )
            .expect_err("persist must fail");
        assert!(
            matches!(&error, RemoteError::Io(_)),
            "unexpected error: {error:?}"
        );
        assert!(store.contains(&offer.pairing_id));
        drop(permissions);

        let retried = store
            .finish_host(
                &offer.pairing_id,
                &remote_message,
                &remote_done.confirm_tag,
                2_000,
            )
            .expect("retry finish host");
        assert_eq!(retried.sas, remote_done.sas);
        assert_eq!(retried.pairing_key, remote_done.pairing_key);
        assert_eq!(retried.scope, RemoteScope::Read);
        let reopened = PairingStore::open(&path).expect("reopen store");
        assert!(reopened.contains(&offer.pairing_id));
    }

    #[cfg(unix)]
    #[test]
    fn confirm_pairing_is_one_time_after_persist_failure_and_reopen() {
        let pairing_dir = tempfile::tempdir().expect("pairing tempdir");
        let registry_dir = tempfile::tempdir().expect("registry tempdir");
        let pairing_path = pairing_dir.path().join("remote-pairings.json");
        let registry_path = registry_dir.path().join("remote-devices.json");
        let mut store = PairingStore::open(&pairing_path).expect("open store");
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Prompt,
                Some("laptop"),
                DEFAULT_PAIRING_TTL,
                1_000,
            )
            .expect("offer");
        let (_, remote_done) = complete_successful_exchange(&mut store, &offer, 2_000);

        let first_key = generate_device_keypair().expect("keypair").public_key_hex();
        let first = DeviceEnrollment::signed(
            &remote_done.pairing_key,
            &offer.pairing_id,
            "device-1",
            "laptop",
            first_key,
        )
        .expect("sign first enrollment");
        let mut registry = DeviceRegistry::load(&registry_path).expect("registry");
        let permissions = PermissionGuard::set(pairing_dir.path(), 0o500);
        let error = store
            .confirm_pairing(&offer.pairing_id, true, first.clone(), &mut registry, 3_000)
            .expect_err("pairing persist must fail before enrollment");
        assert!(
            matches!(&error, RemoteError::Io(_)),
            "unexpected error: {error:?}"
        );
        assert!(registry.is_empty());
        assert!(store.contains(&offer.pairing_id));
        drop(permissions);

        let registered = store
            .confirm_pairing(&offer.pairing_id, true, first, &mut registry, 3_000)
            .expect("retry confirm");
        assert_eq!(registered.device_id, "device-1");
        assert_eq!(registered.scope, RemoteScope::Prompt);
        assert_eq!(registry.len(), 1);

        let mut reopened_store = PairingStore::open(&pairing_path).expect("reopen pairing store");
        assert!(!reopened_store.contains(&offer.pairing_id));
        let mut reopened_registry = DeviceRegistry::load(&registry_path).expect("reopen registry");
        let second_key = generate_device_keypair()
            .expect("second keypair")
            .public_key_hex();
        let second = DeviceEnrollment::signed(
            &remote_done.pairing_key,
            &offer.pairing_id,
            "device-2",
            "laptop",
            second_key,
        )
        .expect("sign second enrollment");
        let error = reopened_store
            .confirm_pairing(
                &offer.pairing_id,
                true,
                second,
                &mut reopened_registry,
                3_100,
            )
            .expect_err("reused pairing must fail");
        assert!(matches!(error, RemoteError::PairingNotFound));
        assert_eq!(reopened_registry.len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn finish_host_failure_metadata_survives_persist_failure_and_reload() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-pairings.json");
        let mut store = PairingStore::open(&path).expect("open store");
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                None,
                DEFAULT_PAIRING_TTL,
                1_000,
            )
            .expect("offer");
        let wrong_code = if offer.code == "00000000" {
            "00000001"
        } else {
            "00000000"
        };
        let (remote, remote_message) =
            start_remote(&offer.pairing_id, wrong_code).expect("start remote");
        let host_message = store
            .start_host(&offer.pairing_id, 2_000)
            .expect("start host");
        let remote_done = remote.finish(&host_message).expect("remote finish");

        let permissions = PermissionGuard::set(dir.path(), 0o500);
        let error = store
            .finish_host(
                &offer.pairing_id,
                &remote_message,
                &remote_done.confirm_tag,
                2_000,
            )
            .expect_err("persist after failure must fail");
        assert!(
            matches!(&error, RemoteError::Io(_)),
            "unexpected error: {error:?}"
        );
        assert_eq!(
            store
                .challenge(&offer.pairing_id)
                .expect("challenge")
                .attempts(),
            1
        );
        drop(permissions);

        let throttled = store
            .start_host(&offer.pairing_id, 2_001)
            .expect_err("backoff must survive reload");
        assert!(
            matches!(throttled, RemoteError::PairingThrottled { .. }),
            "unexpected error: {throttled:?}"
        );
        assert_eq!(
            store
                .challenge(&offer.pairing_id)
                .expect("challenge")
                .attempts(),
            1
        );

        let second_now = 2_000 + BACKOFF_MAX_MS;
        let (remote, remote_message) =
            start_remote(&offer.pairing_id, wrong_code).expect("start second remote");
        let host_message = store
            .start_host(&offer.pairing_id, second_now)
            .expect("start host after backoff");
        let remote_done = remote.finish(&host_message).expect("remote finish");
        let error = store
            .finish_host(
                &offer.pairing_id,
                &remote_message,
                &remote_done.confirm_tag,
                second_now,
            )
            .expect_err("wrong code must still fail");
        assert!(matches!(error, RemoteError::PairingConfirmationFailed));
        let reopened = PairingStore::open(&path).expect("reopen store");
        assert_eq!(
            reopened
                .challenge(&offer.pairing_id)
                .expect("reopened challenge")
                .attempts(),
            2
        );
        assert!(
            !reopened
                .challenge(&offer.pairing_id)
                .expect("reopened challenge")
                .is_locked_out()
        );
    }

    #[cfg(unix)]
    #[test]
    fn confirm_pairing_restores_pairing_on_registry_failure_before_rename() {
        let pairing_dir = tempfile::tempdir().expect("pairing tempdir");
        let registry_dir = tempfile::tempdir().expect("registry tempdir");
        let pairing_path = pairing_dir.path().join("remote-pairings.json");
        let registry_path = registry_dir.path().join("remote-devices.json");
        let mut registry = DeviceRegistry::load(&registry_path).expect("registry");
        let existing_key = generate_device_keypair().expect("existing keypair");
        registry
            .register_device(
                "device-0",
                "existing",
                &existing_key.public_key_hex(),
                RemoteScope::Read,
                500,
            )
            .expect("register existing device");
        let mut store = PairingStore::open(&pairing_path).expect("open store");
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Prompt,
                Some("laptop"),
                DEFAULT_PAIRING_TTL,
                1_000,
            )
            .expect("offer");
        let (_, remote_done) = complete_successful_exchange(&mut store, &offer, 2_000);
        let enrollment = DeviceEnrollment::signed(
            &remote_done.pairing_key,
            &offer.pairing_id,
            "device-1",
            "laptop",
            generate_device_keypair().expect("keypair").public_key_hex(),
        )
        .expect("sign enrollment");

        let permissions = PermissionGuard::set(registry_dir.path(), 0o500);
        let error = store
            .confirm_pairing(
                &offer.pairing_id,
                true,
                enrollment.clone(),
                &mut registry,
                3_000,
            )
            .expect_err("registry write before rename must fail");
        assert!(
            matches!(&error, RemoteError::Io(_)),
            "unexpected error: {error:?}"
        );
        assert_eq!(registry.len(), 1);
        assert!(store.contains(&offer.pairing_id));
        let reopened = PairingStore::open(&pairing_path).expect("reopen pairing store");
        assert!(reopened.contains(&offer.pairing_id));
        drop(permissions);

        let registered = store
            .confirm_pairing(&offer.pairing_id, true, enrollment, &mut registry, 3_000)
            .expect("retry confirm after registry recovers");
        assert_eq!(registered.device_id, "device-1");
        assert_eq!(registry.len(), 2);
        assert!(!store.contains(&offer.pairing_id));
    }

    #[test]
    fn confirm_pairing_restores_pairing_on_duplicate_registration() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pairing_path = dir.path().join("remote-pairings.json");
        let registry_path = dir.path().join("remote-devices.json");
        let mut registry = DeviceRegistry::load(&registry_path).expect("registry");
        let existing_key = generate_device_keypair().expect("existing keypair");
        registry
            .register_device(
                "device-1",
                "existing",
                &existing_key.public_key_hex(),
                RemoteScope::Read,
                500,
            )
            .expect("register existing device");
        let mut store = PairingStore::open(&pairing_path).expect("open store");
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Prompt,
                Some("laptop"),
                DEFAULT_PAIRING_TTL,
                1_000,
            )
            .expect("offer");
        let (_, remote_done) = complete_successful_exchange(&mut store, &offer, 2_000);

        let duplicate_id = DeviceEnrollment::signed(
            &remote_done.pairing_key,
            &offer.pairing_id,
            "device-1",
            "laptop",
            generate_device_keypair().expect("keypair").public_key_hex(),
        )
        .expect("sign duplicate id");
        let error = store
            .confirm_pairing(&offer.pairing_id, true, duplicate_id, &mut registry, 3_000)
            .expect_err("duplicate device id must fail");
        assert!(matches!(error, RemoteError::DeviceAlreadyRegistered(_)));
        assert!(store.contains(&offer.pairing_id));
        assert_eq!(registry.len(), 1);

        let duplicate_key = DeviceEnrollment::signed(
            &remote_done.pairing_key,
            &offer.pairing_id,
            "device-2",
            "laptop",
            existing_key.public_key_hex(),
        )
        .expect("sign duplicate key");
        let error = store
            .confirm_pairing(&offer.pairing_id, true, duplicate_key, &mut registry, 3_000)
            .expect_err("duplicate public key must fail");
        assert!(matches!(error, RemoteError::PublicKeyAlreadyRegistered(_)));
        assert!(store.contains(&offer.pairing_id));
        assert_eq!(registry.len(), 1);

        let fresh = DeviceEnrollment::signed(
            &remote_done.pairing_key,
            &offer.pairing_id,
            "device-2",
            "laptop",
            generate_device_keypair().expect("keypair").public_key_hex(),
        )
        .expect("sign fresh");
        let registered = store
            .confirm_pairing(&offer.pairing_id, true, fresh, &mut registry, 3_000)
            .expect("confirm fresh enrollment");
        assert_eq!(registered.device_id, "device-2");
        assert_eq!(registry.len(), 2);
        assert!(!store.contains(&offer.pairing_id));
    }

    #[cfg(unix)]
    #[test]
    fn confirm_pairing_keeps_pairing_consumed_after_registry_rename_before_sync_failure() {
        let pairing_dir = tempfile::tempdir().expect("pairing tempdir");
        let registry_dir = tempfile::tempdir().expect("registry tempdir");
        let pairing_path = pairing_dir.path().join("remote-pairings.json");
        let registry_path = registry_dir.path().join("remote-devices.json");
        let mut store = PairingStore::open(&pairing_path).expect("open store");
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Prompt,
                Some("laptop"),
                DEFAULT_PAIRING_TTL,
                1_000,
            )
            .expect("offer");
        let (_, remote_done) = complete_successful_exchange(&mut store, &offer, 2_000);
        let enrollment = DeviceEnrollment::signed(
            &remote_done.pairing_key,
            &offer.pairing_id,
            "device-1",
            "laptop",
            generate_device_keypair().expect("keypair").public_key_hex(),
        )
        .expect("sign enrollment");
        let mut registry = DeviceRegistry::load(&registry_path).expect("registry");

        let permissions = PermissionGuard::set(registry_dir.path(), 0o300);
        let error = store
            .confirm_pairing(&offer.pairing_id, true, enrollment, &mut registry, 3_000)
            .expect_err("directory sync failure must surface");
        assert!(
            matches!(&error, RemoteError::Io(_)),
            "unexpected error: {error:?}"
        );
        assert!(!store.contains(&offer.pairing_id));
        let reopened = PairingStore::open(&pairing_path).expect("reopen pairing store");
        assert!(!reopened.contains(&offer.pairing_id));
        drop(permissions);

        let persisted = DeviceRegistry::load(&registry_path).expect("reload registry");
        assert_eq!(persisted.len(), 1);
        assert!(persisted.get("device-1").is_some());
    }

    #[cfg(unix)]
    #[test]
    fn cancel_host_refuses_verified_pending_record() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-pairings.json");
        let mut store = PairingStore::open(&path).expect("open store");
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Read,
                None,
                DEFAULT_PAIRING_TTL,
                1_000,
            )
            .expect("offer");
        let (remote, remote_message) =
            start_remote(&offer.pairing_id, &offer.code).expect("start remote");
        let host_message = store
            .start_host(&offer.pairing_id, 2_000)
            .expect("start host");
        let remote_done = remote.finish(&host_message).expect("remote finish");

        let permissions = PermissionGuard::set(dir.path(), 0o500);
        let error = store
            .finish_host(
                &offer.pairing_id,
                &remote_message,
                &remote_done.confirm_tag,
                2_000,
            )
            .expect_err("persist must fail");
        assert!(
            matches!(&error, RemoteError::Io(_)),
            "unexpected error: {error:?}"
        );
        assert!(matches!(
            store
                .challenge(&offer.pairing_id)
                .expect("challenge")
                .status,
            PairingStatus::VerifiedPending { .. }
        ));
        assert!(matches!(
            store.cancel_host(&offer.pairing_id, 2_000),
            Err(RemoteError::PairingInvalidState)
        ));
        assert!(matches!(
            store
                .challenge(&offer.pairing_id)
                .expect("challenge")
                .status,
            PairingStatus::VerifiedPending { .. }
        ));
        drop(permissions);

        let retried = store
            .finish_host(
                &offer.pairing_id,
                &remote_message,
                &remote_done.confirm_tag,
                2_000,
            )
            .expect("retry finish host");
        assert_eq!(retried.sas, remote_done.sas);
    }

    #[test]
    fn relay_enrollment_tampering_fails_and_registers_nothing() {
        let valid_key = generate_device_keypair().expect("keypair").public_key_hex();
        let other_key = generate_device_keypair()
            .expect("other keypair")
            .public_key_hex();

        enum Tamper {
            PublicKey,
            DeviceId,
            Label,
            PairingId,
            Tag,
        }

        let cases = [
            ("public_key_hex", Tamper::PublicKey, other_key),
            ("device_id", Tamper::DeviceId, "device-evil".to_string()),
            ("label", Tamper::Label, "evil".to_string()),
            (
                "pairing_id",
                Tamper::PairingId,
                "other-pairing-id".to_string(),
            ),
            ("enrollment_tag", Tamper::Tag, String::new()),
        ];
        for (name, tamper, value) in cases {
            let dir = tempfile::tempdir().expect("tempdir");
            let mut registry =
                DeviceRegistry::load(dir.path().join("remote-devices.json")).expect("registry");
            let mut store = PairingStore::new();
            let offer = store
                .create_pairing(
                    "127.0.0.1:8899",
                    RemoteScope::Prompt,
                    Some("laptop"),
                    DEFAULT_PAIRING_TTL,
                    1_000,
                )
                .expect("offer");
            let (_, remote_done) = complete_successful_exchange(&mut store, &offer, 2_000);
            let mut enrollment = DeviceEnrollment::signed(
                &remote_done.pairing_key,
                &offer.pairing_id,
                "device-1",
                "laptop",
                valid_key.clone(),
            )
            .expect("sign enrollment");
            match tamper {
                Tamper::PublicKey => enrollment.public_key_hex = value,
                Tamper::DeviceId => enrollment.device_id = value,
                Tamper::Label => enrollment.label = value,
                Tamper::PairingId => {
                    enrollment = DeviceEnrollment::signed(
                        &remote_done.pairing_key,
                        &value,
                        "device-1",
                        "laptop",
                        valid_key.clone(),
                    )
                    .expect("sign wrong pairing");
                }
                Tamper::Tag => enrollment.enrollment_tag[0] ^= 0x80,
            }

            let error = store
                .confirm_pairing(&offer.pairing_id, true, enrollment, &mut registry, 3_000)
                .expect_err("tampered enrollment must be rejected");
            assert!(
                matches!(error, RemoteError::PairingConfirmationFailed),
                "{name}: unexpected error: {error:?}"
            );
            assert!(registry.is_empty(), "{name}: must register zero devices");
            assert!(
                store.contains(&offer.pairing_id),
                "{name}: failed authentication must not consume the pairing"
            );
        }
    }

    #[test]
    fn reloaded_verified_pairing_refuses_confirmation_without_live_key() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pairing_path = dir.path().join("remote-pairings.json");
        let registry_path = dir.path().join("remote-devices.json");
        let mut store = PairingStore::open(&pairing_path).expect("open store");
        let offer = store
            .create_pairing(
                "127.0.0.1:8899",
                RemoteScope::Prompt,
                Some("laptop"),
                DEFAULT_PAIRING_TTL,
                1_000,
            )
            .expect("offer");
        let (_, remote_done) = complete_successful_exchange(&mut store, &offer, 2_000);
        drop(store);

        let mut reloaded = PairingStore::open(&pairing_path).expect("reload store");
        assert!(matches!(
            reloaded
                .challenge(&offer.pairing_id)
                .expect("reloaded challenge")
                .status,
            PairingStatus::VerifiedReloaded
        ));
        let enrollment = DeviceEnrollment::signed(
            &remote_done.pairing_key,
            &offer.pairing_id,
            "device-1",
            "laptop",
            generate_device_keypair().expect("keypair").public_key_hex(),
        )
        .expect("sign enrollment");
        let mut registry = DeviceRegistry::load(&registry_path).expect("registry");
        let error = reloaded
            .confirm_pairing(&offer.pairing_id, true, enrollment, &mut registry, 3_000)
            .expect_err("reloaded verified pairing must require a live exchange");
        assert!(matches!(error, RemoteError::PairingInvalidState));
        assert!(registry.is_empty());
    }

    #[test]
    fn generated_codes_are_eight_digits_and_unique_ids() {
        let mut ids = std::collections::BTreeSet::new();
        let mut store = PairingStore::new();
        for index in 0..32u64 {
            let offer = store
                .create_pairing(
                    "127.0.0.1:8899",
                    RemoteScope::Read,
                    None,
                    DEFAULT_PAIRING_TTL,
                    index,
                )
                .expect("offer");
            assert_eq!(offer.code.len(), 8);
            assert!(offer.code.chars().all(|ch| ch.is_ascii_digit()));
            assert!(ids.insert(offer.pairing_id));
        }
    }
}
