// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Device Ed25519 identity keys and reconnect challenge signatures.

use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};

use crate::error::RemoteError;

/// Per-device Ed25519 keypair. Private key material stays on the device and is
/// never stored in the daemon device registry.
pub struct DeviceKeyPair {
    key_pair: Ed25519KeyPair,
    pkcs8: Vec<u8>,
}

impl DeviceKeyPair {
    /// Generate a fresh device keypair using the system random source.
    pub fn generate() -> Result<Self, RemoteError> {
        let rng = SystemRandom::new();
        let document = Ed25519KeyPair::generate_pkcs8(&rng)
            .map_err(|error| RemoteError::Crypto(error.to_string()))?;
        let pkcs8 = document.as_ref().to_vec();
        let key_pair = Ed25519KeyPair::from_pkcs8(&pkcs8)
            .map_err(|error| RemoteError::Crypto(error.to_string()))?;
        Ok(Self { key_pair, pkcs8 })
    }

    /// Restore a locally stored device keypair from PKCS#8 bytes.
    pub fn from_pkcs8(pkcs8: &[u8]) -> Result<Self, RemoteError> {
        let key_pair = Ed25519KeyPair::from_pkcs8(pkcs8)
            .map_err(|error| RemoteError::Crypto(error.to_string()))?;
        Ok(Self {
            key_pair,
            pkcs8: pkcs8.to_vec(),
        })
    }

    /// PKCS#8 bytes for local device storage only.
    #[must_use]
    pub fn pkcs8_bytes(&self) -> &[u8] {
        &self.pkcs8
    }

    /// Raw 32-byte Ed25519 public key.
    #[must_use]
    pub fn public_key_bytes(&self) -> Vec<u8> {
        self.key_pair.public_key().as_ref().to_vec()
    }

    /// Lowercase hex encoding of the 32-byte Ed25519 public key.
    #[must_use]
    pub fn public_key_hex(&self) -> String {
        hex_encode(self.key_pair.public_key().as_ref())
    }
}

/// Generate a fresh per-device Ed25519 identity keypair.
pub fn generate_device_keypair() -> Result<DeviceKeyPair, RemoteError> {
    DeviceKeyPair::generate()
}

/// Sign a reconnect challenge with the device's Ed25519 key.
#[must_use]
pub fn sign_reconnect_challenge(keypair: &DeviceKeyPair, challenge: &[u8]) -> Vec<u8> {
    keypair.key_pair.sign(challenge).as_ref().to_vec()
}

/// Verify a reconnect challenge signature against a stored hex public key.
pub fn verify_reconnect_challenge(
    public_key_hex: &str,
    challenge: &[u8],
    signature: &[u8],
) -> Result<(), RemoteError> {
    let public_key = hex_decode(public_key_hex).ok_or(RemoteError::InvalidDeviceKey)?;
    if public_key.len() != 32 {
        return Err(RemoteError::InvalidDeviceKey);
    }
    let verifier = UnparsedPublicKey::new(&ED25519, public_key);
    verifier
        .verify(challenge, signature)
        .map_err(|_| RemoteError::InvalidSignature)
}

/// Generate random reconnect challenge bytes from the system random source.
pub fn generate_reconnect_challenge() -> Result<[u8; 32], RemoteError> {
    let rng = SystemRandom::new();
    let mut challenge = [0u8; 32];
    rng.fill(&mut challenge)
        .map_err(|_| RemoteError::Crypto("system random unavailable".to_string()))?;
    Ok(challenge)
}

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

pub(crate) fn hex_decode(input: &str) -> Option<Vec<u8>> {
    let trimmed = input.trim();
    if !trimmed.len().is_multiple_of(2) {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.as_chunks::<2>().0 {
        let high = hex_nibble(pair[0])?;
        let low = hex_nibble(pair[1])?;
        out.push((high << 4) | low);
    }
    Some(out)
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn normalize_public_key_hex(public_key_hex: &str) -> Result<String, RemoteError> {
    let decoded = hex_decode(public_key_hex).ok_or(RemoteError::InvalidDeviceKey)?;
    if decoded.len() != 32 {
        return Err(RemoteError::InvalidDeviceKey);
    }
    Ok(hex_encode(&decoded))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_keypair_signs_and_verifies_reconnect_challenge() {
        let keypair = generate_device_keypair().expect("keypair");
        let public_hex = keypair.public_key_hex();
        assert_eq!(public_hex.len(), 64);
        assert!(public_hex.chars().all(|ch| ch.is_ascii_hexdigit()));

        let challenge = b"reconnect-challenge-bytes";
        let signature = sign_reconnect_challenge(&keypair, challenge);
        assert_eq!(signature.len(), 64);
        verify_reconnect_challenge(&public_hex, challenge, &signature).expect("valid signature");

        let other = generate_device_keypair().expect("other keypair");
        assert!(matches!(
            verify_reconnect_challenge(&other.public_key_hex(), challenge, &signature),
            Err(RemoteError::InvalidSignature)
        ));
        assert!(matches!(
            verify_reconnect_challenge(&public_hex, b"different challenge", &signature),
            Err(RemoteError::InvalidSignature)
        ));
        let mut tampered = signature.clone();
        tampered[0] ^= 0xff;
        assert!(matches!(
            verify_reconnect_challenge(&public_hex, challenge, &tampered),
            Err(RemoteError::InvalidSignature)
        ));
    }

    #[test]
    fn pkcs8_roundtrip_keeps_same_public_key() {
        let keypair = generate_device_keypair().expect("keypair");
        let restored = DeviceKeyPair::from_pkcs8(keypair.pkcs8_bytes()).expect("restore");
        assert_eq!(restored.public_key_hex(), keypair.public_key_hex());
    }

    #[test]
    fn invalid_public_key_hex_is_rejected() {
        assert!(matches!(
            verify_reconnect_challenge("not-hex", b"challenge", b"signature"),
            Err(RemoteError::InvalidDeviceKey)
        ));
        assert!(matches!(
            normalize_public_key_hex("abcd"),
            Err(RemoteError::InvalidDeviceKey)
        ));
    }
}
