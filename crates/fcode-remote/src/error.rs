// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Error types for the remote pairing, registry, and authorization layer.

use thiserror::Error;

use crate::scopes::RemoteScope;

/// Errors returned by remote pairing, device registry, and scope checks.
#[derive(Debug, Error)]
pub enum RemoteError {
    #[error("invalid pairing endpoint")]
    InvalidEndpoint,
    #[error("invalid pairing id")]
    InvalidPairingId,
    #[error("invalid pairing code")]
    InvalidPairingCode,
    #[error("invalid pairing ttl")]
    InvalidTtl,
    #[error("invalid label")]
    InvalidLabel,
    #[error("pairing not found or already used")]
    PairingNotFound,
    #[error("pairing expired")]
    PairingExpired,
    #[error("pairing throttled, retry after {retry_after_ms} ms")]
    PairingThrottled { retry_after_ms: u64 },
    #[error("pairing locked out after repeated failures")]
    PairingLockedOut,
    #[error("pairing is not in the expected state")]
    PairingInvalidState,
    #[error("pairing confirmation failed")]
    PairingConfirmationFailed,
    #[error("pairing is not awaiting host confirmation")]
    PairingNotVerified,
    #[error("host rejected pairing")]
    PairingRejected,
    #[error("invalid spake2 message: {0}")]
    Spake2(String),
    #[error("invalid device id")]
    InvalidDeviceId,
    #[error("invalid device public key")]
    InvalidDeviceKey,
    #[error("device already registered: {0}")]
    DeviceAlreadyRegistered(String),
    #[error("public key already registered to device {0}")]
    PublicKeyAlreadyRegistered(String),
    #[error("device not found: {0}")]
    DeviceNotFound(String),
    #[error("device revoked: {0}")]
    DeviceRevoked(String),
    #[error("unknown remote action: {0}")]
    UnknownAction(String),
    #[error("scope denied: requires {required}, device has {granted}")]
    ScopeDenied {
        required: RemoteScope,
        granted: RemoteScope,
    },
    #[error("invalid signature")]
    InvalidSignature,
    #[error("crypto failure: {0}")]
    Crypto(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("registry json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("audit log has a corrupt record at byte offset {offset}")]
    AuditLogCorrupt { offset: usize },
}
