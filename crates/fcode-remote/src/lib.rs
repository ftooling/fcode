// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Serverless zero-data remote pairing for fcode (ADR 0024 Phase 1).
//!
//! This crate implements the one-time SPAKE2 pairing flow, per-device Ed25519
//! identity helpers, the atomic device registry with immediate revocation,
//! remote scopes, and audit event types. Private device keys stay on the
//! remote device; the daemon stores only public keys and metadata.

pub mod audit;
pub mod error;
pub mod keys;
pub mod pairing;
pub mod registry;
pub mod scopes;

pub use audit::{RemoteAuditEvent, RemoteAuditLog};
pub use error::RemoteError;
pub use keys::{
    DeviceKeyPair, generate_device_keypair, generate_reconnect_challenge, sign_reconnect_challenge,
    verify_reconnect_challenge,
};
pub use pairing::{
    DEFAULT_MAX_PAIRING_ATTEMPTS, DEFAULT_PAIRING_TTL, HostVerification, MAX_PAIRING_TTL,
    MIN_PAIRING_TTL, PairingChallenge, PairingOffer, PairingStore, RemoteExchange,
    RemoteVerification, default_pairing_path, pairing_link, start_remote,
};
pub use registry::{
    DeviceEnrollment, DeviceRegistry, RemoteDeviceRecord, RevokeFailure, default_registry_path,
};
pub use scopes::{RemoteScope, action_required_scope};
