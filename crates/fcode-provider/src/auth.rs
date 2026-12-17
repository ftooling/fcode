// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Credential wrapper that never renders the secret.

use std::fmt;

use crate::error::ProviderError;
use crate::policy::ProviderId;

/// A provider API key.
///
/// `Debug` is redacted and the value is never serialized. The only accessor is
/// crate-private so callers cannot accidentally log it.
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(String);

impl ApiKey {
    /// Wrap a non-empty key.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::MissingCredential`] for an empty or whitespace
    /// key.
    pub fn new(provider: &ProviderId, value: impl Into<String>) -> Result<Self, ProviderError> {
        let value = value.into();
        if value.trim().is_empty() {
            return Err(ProviderError::MissingCredential(provider.clone()));
        }
        Ok(Self(value))
    }

    /// Expose the secret to the transport layer.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_is_redacted() {
        let key = ApiKey::new(&ProviderId::Vultr, "super-secret").expect("key");
        let debug = format!("{key:?}");
        assert!(!debug.contains("super-secret"));
        assert!(debug.contains("<redacted>"));
    }

    #[test]
    fn empty_keys_are_rejected() {
        assert!(matches!(
            ApiKey::new(&ProviderId::Vultr, "   "),
            Err(ProviderError::MissingCredential(ProviderId::Vultr))
        ));
    }
}
