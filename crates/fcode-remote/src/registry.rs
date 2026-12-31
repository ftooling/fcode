// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Persistent per-device registry storing public keys, scopes, and revocation.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use fs2::FileExt;
use ring::hmac;
use serde::{Deserialize, Serialize};

use crate::error::RemoteError;
use crate::keys::{normalize_public_key_hex, verify_reconnect_challenge};
use crate::scopes::{RemoteScope, action_required_scope};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static REGISTRY_WRITE_LOCK: Mutex<()> = Mutex::new(());
const ENROLLMENT_MAC_DOMAIN: &[u8] = b"fcode-remote-enrollment-v1";

struct RegistryLock {
    file: File,
}

impl Drop for RegistryLock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.file);
    }
}

enum SaveFailure {
    BeforeRename(RemoteError),
    #[cfg(unix)]
    AfterRename(RemoteError),
}

impl SaveFailure {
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

    fn into_register_failure(self) -> RegisterFailure {
        match self {
            Self::BeforeRename(error) => RegisterFailure::BeforeRename(error),
            #[cfg(unix)]
            Self::AfterRename(error) => RegisterFailure::AfterRename(error),
        }
    }

    fn into_revoke_failure(self) -> RevokeFailure {
        match self {
            Self::BeforeRename(error) => RevokeFailure::BeforeRename(error),
            #[cfg(unix)]
            Self::AfterRename(error) => RevokeFailure::AfterRename(error),
        }
    }
}

/// Registration failure together with whether the registry file was already
/// replaced before the error occurred.
pub(crate) enum RegisterFailure {
    BeforeRename(RemoteError),
    #[cfg(unix)]
    AfterRename(RemoteError),
}

impl RegisterFailure {
    pub(crate) fn replaced_file(&self) -> bool {
        match self {
            Self::BeforeRename(_) => false,
            #[cfg(unix)]
            Self::AfterRename(_) => true,
        }
    }

    pub(crate) fn into_error(self) -> RemoteError {
        match self {
            Self::BeforeRename(error) => error,
            #[cfg(unix)]
            Self::AfterRename(error) => error,
        }
    }
}

/// Revocation failure together with whether the registry file was already
/// replaced before the error occurred.
pub enum RevokeFailure {
    BeforeRename(RemoteError),
    #[cfg(unix)]
    AfterRename(RemoteError),
}

impl RevokeFailure {
    /// Whether the registry file was already replaced before the error
    /// occurred, meaning the revocation is persisted on disk.
    #[must_use]
    pub fn replaced_file(&self) -> bool {
        match self {
            Self::BeforeRename(_) => false,
            #[cfg(unix)]
            Self::AfterRename(_) => true,
        }
    }

    /// Convert into the underlying error.
    #[must_use]
    pub fn into_error(self) -> RemoteError {
        match self {
            Self::BeforeRename(error) => error,
            #[cfg(unix)]
            Self::AfterRename(error) => error,
        }
    }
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

fn acquire_registry_lock(path: &Path) -> Result<RegistryLock, RemoteError> {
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
    Ok(RegistryLock { file })
}

/// Path of the daemon device registry under the shared config directory.
#[must_use]
pub fn default_registry_path() -> PathBuf {
    fcode_protocol::paths::config_dir().join("remote-devices.json")
}

/// One paired remote device. Private keys are never stored here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteDeviceRecord {
    pub device_id: String,
    pub label: String,
    pub public_key_hex: String,
    pub scope: RemoteScope,
    pub created_at_ms: u64,
    pub last_seen_at_ms: u64,
    pub revoked: bool,
}

impl RemoteDeviceRecord {
    /// Whether this device is active and may still authenticate.
    #[must_use]
    pub fn is_active(&self) -> bool {
        !self.revoked
    }

    /// Whether this device's scope permits the named remote action.
    #[must_use]
    pub fn permits_action(&self, action: &str) -> bool {
        self.is_active() && self.scope.permits_action(action) == Some(true)
    }
}

/// Enrollment data supplied by a remote device after the SPAKE2 exchange.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceEnrollment {
    pub device_id: String,
    pub label: String,
    pub public_key_hex: String,
    pub enrollment_tag: [u8; 32],
}

impl DeviceEnrollment {
    /// Construct enrollment data from device metadata without an
    /// authentication tag. Pairing confirmation rejects untagged enrollments.
    #[must_use]
    pub fn new(
        device_id: impl Into<String>,
        label: impl Into<String>,
        public_key_hex: impl Into<String>,
    ) -> Self {
        Self {
            device_id: device_id.into(),
            label: label.into(),
            public_key_hex: public_key_hex.into(),
            enrollment_tag: [0u8; 32],
        }
    }

    /// Construct enrollment data authenticated with the SPAKE2 pairing key.
    pub fn signed(
        pairing_key: &[u8],
        pairing_id: &str,
        device_id: impl Into<String>,
        label: impl Into<String>,
        public_key_hex: impl Into<String>,
    ) -> Result<Self, RemoteError> {
        let device_id = validate_device_id(&device_id.into())?;
        let label = normalize_label(&label.into())?;
        let public_key_hex = normalize_public_key_hex(&public_key_hex.into())?;
        let transcript = enrollment_transcript(pairing_id, &device_id, &label, &public_key_hex);
        let key = hmac::Key::new(hmac::HMAC_SHA256, pairing_key);
        let enrollment_tag: [u8; 32] = hmac::sign(&key, &transcript)
            .as_ref()
            .try_into()
            .map_err(|_| RemoteError::Crypto("unexpected enrollment tag length".to_string()))?;
        Ok(Self {
            device_id,
            label,
            public_key_hex,
            enrollment_tag,
        })
    }

    pub(crate) fn verify_enrollment(
        &self,
        pairing_key: &[u8],
        pairing_id: &str,
    ) -> Result<(), RemoteError> {
        let device_id = validate_device_id(&self.device_id)?;
        let label = normalize_label(&self.label)?;
        let public_key_hex = normalize_public_key_hex(&self.public_key_hex)?;
        let transcript = enrollment_transcript(pairing_id, &device_id, &label, &public_key_hex);
        let key = hmac::Key::new(hmac::HMAC_SHA256, pairing_key);
        hmac::verify(&key, &transcript, &self.enrollment_tag)
            .map_err(|_| RemoteError::PairingConfirmationFailed)
    }
}

fn append_length_prefixed(transcript: &mut Vec<u8>, value: &[u8]) {
    transcript.extend_from_slice(&(value.len() as u64).to_be_bytes());
    transcript.extend_from_slice(value);
}

fn enrollment_transcript(
    pairing_id: &str,
    device_id: &str,
    normalized_label: &str,
    normalized_public_key_hex: &str,
) -> Vec<u8> {
    let mut transcript = Vec::with_capacity(
        ENROLLMENT_MAC_DOMAIN.len()
            + 32
            + pairing_id.len()
            + device_id.len()
            + normalized_label.len()
            + normalized_public_key_hex.len(),
    );
    transcript.extend_from_slice(ENROLLMENT_MAC_DOMAIN);
    append_length_prefixed(&mut transcript, pairing_id.as_bytes());
    append_length_prefixed(&mut transcript, device_id.as_bytes());
    append_length_prefixed(&mut transcript, normalized_label.as_bytes());
    append_length_prefixed(&mut transcript, normalized_public_key_hex.as_bytes());
    transcript
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct RegistryDocument {
    devices: BTreeMap<String, RemoteDeviceRecord>,
}

/// Device registry persisted atomically as `remote-devices.json` with mode
/// `0600` on Unix.
#[derive(Debug, Clone)]
pub struct DeviceRegistry {
    path: PathBuf,
    devices: BTreeMap<String, RemoteDeviceRecord>,
}

impl DeviceRegistry {
    /// Load the registry at `path`, returning an empty registry when the file
    /// does not exist yet.
    pub fn load(path: impl Into<PathBuf>) -> Result<Self, RemoteError> {
        let path = path.into();
        if !path.exists() {
            return Ok(Self {
                path,
                devices: BTreeMap::new(),
            });
        }
        let text = std::fs::read_to_string(&path)?;
        if text.trim().is_empty() {
            return Ok(Self {
                path,
                devices: BTreeMap::new(),
            });
        }
        let document: RegistryDocument = serde_json::from_str(&text)?;
        Ok(Self {
            path,
            devices: document.devices,
        })
    }

    /// Load the registry from the shared config directory.
    pub fn load_default() -> Result<Self, RemoteError> {
        Self::load(default_registry_path())
    }

    /// Registry file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Number of stored device records, including revoked records.
    #[must_use]
    pub fn len(&self) -> usize {
        self.devices.len()
    }

    /// Whether the registry has no device records.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.devices.is_empty()
    }

    /// All device records ordered by device id.
    #[must_use]
    pub fn devices(&self) -> Vec<RemoteDeviceRecord> {
        self.devices.values().cloned().collect()
    }

    /// Look up one device record by id.
    #[must_use]
    pub fn get(&self, device_id: &str) -> Option<&RemoteDeviceRecord> {
        self.devices.get(device_id)
    }

    /// Persist the registry atomically. On Unix the temporary file is created
    /// with mode `0600` before rename so the public keys never have broad
    /// permissions, and the parent directory is synced after the rename.
    pub fn save(&self) -> Result<(), RemoteError> {
        let _process_guard = REGISTRY_WRITE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _lock = acquire_registry_lock(&self.path)?;
        self.save_classified().map_err(SaveFailure::into_error)
    }

    fn save_classified(&self) -> Result<(), SaveFailure> {
        let parent = parent_dir(&self.path);
        std::fs::create_dir_all(parent).map_err(|error| SaveFailure::BeforeRename(error.into()))?;
        let file_name = self
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("remote-devices.json");
        let document = RegistryDocument {
            devices: self.devices.clone(),
        };
        let mut bytes = serde_json::to_vec_pretty(&document)
            .map_err(|error| SaveFailure::BeforeRename(error.into()))?;
        bytes.push(b'\n');

        let temp_path = parent.join(format!(
            ".{file_name}.tmp-{}-{}",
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
            std::fs::rename(&temp_path, &self.path)?;
            Ok(())
        })();
        if let Err(error) = write_result {
            let _ = std::fs::remove_file(&temp_path);
            return Err(SaveFailure::BeforeRename(error));
        }

        #[cfg(unix)]
        {
            let directory =
                File::open(parent).map_err(|error| SaveFailure::AfterRename(error.into()))?;
            directory
                .sync_all()
                .map_err(|error| SaveFailure::AfterRename(error.into()))?;
        }
        Ok(())
    }

    fn reload_from_disk(&mut self) -> Result<(), RemoteError> {
        let latest = Self::load(&self.path)?;
        self.devices = latest.devices;
        Ok(())
    }

    /// Register a newly paired device. Existing device ids and existing public
    /// keys are rejected so key rotation always requires a fresh pairing with a
    /// new device identity instead of a silent key replacement.
    pub fn register_device(
        &mut self,
        device_id: &str,
        label: &str,
        public_key_hex: &str,
        scope: RemoteScope,
        now_ms: u64,
    ) -> Result<RemoteDeviceRecord, RemoteError> {
        self.register_device_classified(device_id, label, public_key_hex, scope, now_ms)
            .map_err(RegisterFailure::into_error)
    }

    pub(crate) fn register_device_classified(
        &mut self,
        device_id: &str,
        label: &str,
        public_key_hex: &str,
        scope: RemoteScope,
        now_ms: u64,
    ) -> Result<RemoteDeviceRecord, RegisterFailure> {
        let device_id = validate_device_id(device_id).map_err(RegisterFailure::BeforeRename)?;
        let public_key_hex =
            normalize_public_key_hex(public_key_hex).map_err(RegisterFailure::BeforeRename)?;
        let label = normalize_label(label).map_err(RegisterFailure::BeforeRename)?;
        let _process_guard = REGISTRY_WRITE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _lock = acquire_registry_lock(&self.path).map_err(RegisterFailure::BeforeRename)?;
        self.reload_from_disk()
            .map_err(RegisterFailure::BeforeRename)?;
        if self.devices.contains_key(&device_id) {
            return Err(RegisterFailure::BeforeRename(
                RemoteError::DeviceAlreadyRegistered(device_id),
            ));
        }
        if let Some(existing) = self
            .devices
            .values()
            .find(|record| record.public_key_hex == public_key_hex)
        {
            return Err(RegisterFailure::BeforeRename(
                RemoteError::PublicKeyAlreadyRegistered(existing.device_id.clone()),
            ));
        }
        let record = RemoteDeviceRecord {
            device_id: device_id.clone(),
            label,
            public_key_hex,
            scope,
            created_at_ms: now_ms,
            last_seen_at_ms: 0,
            revoked: false,
        };
        let previous = self.devices.clone();
        self.devices.insert(device_id, record.clone());
        match self.save_classified() {
            Ok(()) => Ok(record),
            Err(error) => {
                if !error.replaced_file() {
                    self.devices = previous;
                }
                Err(error.into_register_failure())
            }
        }
    }

    /// Revoke a device immediately. Revocation is persisted and blocks every
    /// later reconnect challenge, scope check, and handshake for that id.
    pub fn revoke_device(&mut self, device_id: &str) -> Result<RemoteDeviceRecord, RemoteError> {
        self.revoke_device_classified(device_id)
            .map_err(RevokeFailure::into_error)
    }

    /// Revoke a device and report whether a save error happened after the
    /// registry file was already replaced on disk.
    pub fn revoke_device_classified(
        &mut self,
        device_id: &str,
    ) -> Result<RemoteDeviceRecord, RevokeFailure> {
        let _process_guard = REGISTRY_WRITE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _lock = acquire_registry_lock(&self.path).map_err(RevokeFailure::BeforeRename)?;
        self.reload_from_disk()
            .map_err(RevokeFailure::BeforeRename)?;
        let was_revoked = self
            .devices
            .get(device_id)
            .ok_or_else(|| RemoteError::DeviceNotFound(device_id.to_string()))
            .map_err(RevokeFailure::BeforeRename)?
            .revoked;
        let updated = if let Some(record) = self.devices.get_mut(device_id) {
            record.revoked = true;
            record.clone()
        } else {
            return Err(RevokeFailure::BeforeRename(RemoteError::DeviceNotFound(
                device_id.to_string(),
            )));
        };
        match self.save_classified() {
            Ok(()) => Ok(updated),
            Err(error) => {
                if !error.replaced_file()
                    && let Some(restored) = self.devices.get_mut(device_id)
                {
                    restored.revoked = was_revoked;
                }
                Err(error.into_revoke_failure())
            }
        }
    }

    /// Verify an Ed25519 reconnect challenge for `device_id` and update
    /// `last_seen_at_ms`. Revoked devices fail before the signature check.
    pub fn verify_reconnect(
        &mut self,
        device_id: &str,
        challenge: &[u8],
        signature: &[u8],
        now_ms: u64,
    ) -> Result<RemoteDeviceRecord, RemoteError> {
        let _process_guard = REGISTRY_WRITE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _lock = acquire_registry_lock(&self.path)?;
        self.reload_from_disk()?;
        let record = self
            .devices
            .get(device_id)
            .ok_or_else(|| RemoteError::DeviceNotFound(device_id.to_string()))?;
        if record.revoked {
            return Err(RemoteError::DeviceRevoked(device_id.to_string()));
        }
        verify_reconnect_challenge(&record.public_key_hex, challenge, signature)?;
        let previous_last_seen = record.last_seen_at_ms;
        if let Some(record) = self.devices.get_mut(device_id) {
            record.last_seen_at_ms = now_ms;
        }
        match self.save_classified() {
            Ok(()) => self
                .devices
                .get(device_id)
                .cloned()
                .ok_or_else(|| RemoteError::DeviceNotFound(device_id.to_string())),
            Err(error) => {
                if !error.replaced_file()
                    && let Some(restored) = self.devices.get_mut(device_id)
                {
                    restored.last_seen_at_ms = previous_last_seen;
                }
                Err(error.into_error())
            }
        }
    }

    /// Authorize a named remote action for an active device.
    pub fn authorize_action(
        &self,
        device_id: &str,
        action: &str,
    ) -> Result<RemoteScope, RemoteError> {
        let required = action_required_scope(action)
            .ok_or_else(|| RemoteError::UnknownAction(action.to_string()))?;
        self.authorize_scope(device_id, required)?;
        Ok(required)
    }

    fn load_latest_under_lock(&self) -> Result<Self, RemoteError> {
        let _process_guard = REGISTRY_WRITE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let _lock = acquire_registry_lock(&self.path)?;
        Self::load(&self.path)
    }

    /// Reload device records from disk under the registry file lock, replacing
    /// the in-memory snapshot with the latest persisted state.
    pub fn refresh_from_disk(&mut self) -> Result<(), RemoteError> {
        let latest = self.load_latest_under_lock()?;
        self.devices = latest.devices;
        Ok(())
    }

    /// Authorize a required scope for an active device.
    pub fn authorize_scope(
        &self,
        device_id: &str,
        required: RemoteScope,
    ) -> Result<RemoteScope, RemoteError> {
        let latest = self.load_latest_under_lock()?;
        let record = latest
            .devices
            .get(device_id)
            .ok_or_else(|| RemoteError::DeviceNotFound(device_id.to_string()))?;
        if record.revoked {
            return Err(RemoteError::DeviceRevoked(device_id.to_string()));
        }
        if !record.scope.permits(required) {
            return Err(RemoteError::ScopeDenied {
                required,
                granted: record.scope,
            });
        }
        Ok(required)
    }
}

fn validate_device_id(raw: &str) -> Result<String, RemoteError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return Err(RemoteError::InvalidDeviceId);
    }
    if !trimmed
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Err(RemoteError::InvalidDeviceId);
    }
    Ok(trimmed.to_string())
}

pub(crate) fn normalize_label(raw: &str) -> Result<String, RemoteError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok("remote device".to_string());
    }
    if trimmed.chars().count() > 64 || trimmed.chars().any(char::is_control) {
        return Err(RemoteError::InvalidLabel);
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{
        generate_device_keypair, sign_reconnect_challenge, verify_reconnect_challenge,
    };

    #[test]
    fn registry_persists_atomically_and_reloads_records() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-devices.json");
        let keypair = generate_device_keypair().expect("keypair");
        let mut registry = DeviceRegistry::load(&path).expect("load");
        assert!(registry.is_empty());
        let record = registry
            .register_device(
                "dev-1",
                "laptop",
                &keypair.public_key_hex(),
                RemoteScope::Prompt,
                1_000,
            )
            .expect("register");
        assert_eq!(record.device_id, "dev-1");
        assert!(!record.revoked);
        assert_eq!(record.created_at_ms, 1_000);
        assert_eq!(record.last_seen_at_ms, 0);
        assert!(path.exists());

        let text = std::fs::read_to_string(&path).expect("read");
        assert!(text.contains("dev-1"));
        assert!(text.contains("public_key_hex"));
        assert!(!text.contains("private"));
        assert!(!text.contains("pkcs8"));

        let mut reloaded = DeviceRegistry::load(&path).expect("reload");
        assert_eq!(reloaded.len(), 1);
        assert_eq!(
            reloaded.get("dev-1").expect("record").scope,
            RemoteScope::Prompt
        );

        let revoked = reloaded.revoke_device("dev-1").expect("revoke");
        assert!(revoked.revoked);
        let after = DeviceRegistry::load(&path).expect("reload revoked");
        assert!(after.get("dev-1").expect("record").revoked);
        assert!(matches!(
            after.authorize_scope("dev-1", RemoteScope::Read),
            Err(RemoteError::DeviceRevoked(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn registry_file_uses_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-devices.json");
        let keypair = generate_device_keypair().expect("keypair");
        let mut registry = DeviceRegistry::load(&path).expect("load");
        registry
            .register_device(
                "dev-1",
                "laptop",
                &keypair.public_key_hex(),
                RemoteScope::Read,
                1,
            )
            .expect("register");
        let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn reconnect_challenge_verifies_then_fails_after_revocation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-devices.json");
        let keypair = generate_device_keypair().expect("keypair");
        let mut registry = DeviceRegistry::load(&path).expect("load");
        registry
            .register_device(
                "dev-1",
                "phone",
                &keypair.public_key_hex(),
                RemoteScope::Read,
                1_000,
            )
            .expect("register");
        let challenge = b"host reconnect challenge";
        let signature = sign_reconnect_challenge(&keypair, challenge);

        let verified = registry
            .verify_reconnect("dev-1", challenge, &signature, 2_000)
            .expect("valid reconnect");
        assert_eq!(verified.last_seen_at_ms, 2_000);
        verify_reconnect_challenge(&keypair.public_key_hex(), challenge, &signature)
            .expect("direct verify");

        registry.revoke_device("dev-1").expect("revoke");
        assert!(matches!(
            registry.verify_reconnect("dev-1", challenge, &signature, 3_000),
            Err(RemoteError::DeviceRevoked(_))
        ));
        let reloaded = DeviceRegistry::load(&path).expect("reload");
        assert!(reloaded.get("dev-1").expect("record").revoked);
        assert!(!reloaded.get("dev-1").expect("record").is_active());
    }

    #[test]
    fn silent_key_replacement_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-devices.json");
        let first = generate_device_keypair().expect("first");
        let second = generate_device_keypair().expect("second");
        let mut registry = DeviceRegistry::load(&path).expect("load");
        registry
            .register_device(
                "dev-1",
                "laptop",
                &first.public_key_hex(),
                RemoteScope::Read,
                10,
            )
            .expect("register first");

        assert!(matches!(
            registry.register_device(
                "dev-1",
                "laptop",
                &second.public_key_hex(),
                RemoteScope::Prompt,
                20,
            ),
            Err(RemoteError::DeviceAlreadyRegistered(_))
        ));
        assert!(matches!(
            registry.register_device(
                "dev-2",
                "other",
                &first.public_key_hex(),
                RemoteScope::Prompt,
                20,
            ),
            Err(RemoteError::PublicKeyAlreadyRegistered(_))
        ));
        registry.revoke_device("dev-1").expect("revoke");
        assert!(matches!(
            registry.register_device(
                "dev-1",
                "laptop",
                &second.public_key_hex(),
                RemoteScope::Prompt,
                30,
            ),
            Err(RemoteError::DeviceAlreadyRegistered(_))
        ));
        assert_eq!(registry.len(), 1);
        assert_eq!(
            registry.get("dev-1").expect("record").public_key_hex,
            first.public_key_hex()
        );
    }

    #[test]
    fn concurrent_revocations_preserve_every_device() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-devices.json");
        let mut registry = DeviceRegistry::load(&path).expect("load");
        let mut device_ids = Vec::new();
        for index in 0..8u64 {
            let keypair = generate_device_keypair().expect("keypair");
            let device_id = format!("dev-{index}");
            registry
                .register_device(
                    &device_id,
                    "device",
                    &keypair.public_key_hex(),
                    RemoteScope::Read,
                    100 + index,
                )
                .expect("register");
            device_ids.push(device_id);
        }

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(device_ids.len()));
        let mut handles = Vec::new();
        for device_id in device_ids.clone() {
            let path = path.clone();
            let barrier = std::sync::Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                let mut registry = DeviceRegistry::load(&path).expect("load stale snapshot");
                barrier.wait();
                let record = registry.revoke_device(&device_id).expect("revoke");
                assert!(record.revoked);
            }));
        }
        for handle in handles {
            handle.join().expect("join revoker");
        }

        let reloaded = DeviceRegistry::load(&path).expect("reload");
        for device_id in device_ids {
            assert!(
                reloaded.get(&device_id).expect("record").revoked,
                "{device_id} must remain revoked"
            );
        }
    }

    #[test]
    fn stale_registry_instances_see_revocation_on_authorization() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-devices.json");
        let keypair = generate_device_keypair().expect("keypair");
        let mut first = DeviceRegistry::load(&path).expect("load first");
        first
            .register_device(
                "dev-1",
                "phone",
                &keypair.public_key_hex(),
                RemoteScope::Prompt,
                1_000,
            )
            .expect("register");
        let second = DeviceRegistry::load(&path).expect("load stale snapshot");

        first.revoke_device("dev-1").expect("revoke through first");

        assert!(matches!(
            second.authorize_scope("dev-1", RemoteScope::Read),
            Err(RemoteError::DeviceRevoked(_))
        ));
        assert!(matches!(
            second.authorize_action("dev-1", "sessions.list"),
            Err(RemoteError::DeviceRevoked(_))
        ));
    }

    #[test]
    fn registry_enforces_scope_and_revocation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-devices.json");
        let keypair = generate_device_keypair().expect("keypair");
        let mut registry = DeviceRegistry::load(&path).expect("load");
        registry
            .register_device(
                "dev-1",
                "browser",
                &keypair.public_key_hex(),
                RemoteScope::Prompt,
                10,
            )
            .expect("register");
        assert_eq!(
            registry
                .authorize_action("dev-1", "prompt.submit")
                .expect("prompt allowed"),
            RemoteScope::Prompt
        );
        assert!(matches!(
            registry.authorize_action("dev-1", "approval.resolve"),
            Err(RemoteError::ScopeDenied {
                required: RemoteScope::Approval,
                granted: RemoteScope::Prompt
            })
        ));
        assert!(matches!(
            registry.authorize_action("dev-1", "daemon.shutdown"),
            Err(RemoteError::UnknownAction(_))
        ));
        registry.revoke_device("dev-1").expect("revoke");
        assert!(matches!(
            registry.authorize_action("dev-1", "sessions.list"),
            Err(RemoteError::DeviceRevoked(_))
        ));
    }
}
