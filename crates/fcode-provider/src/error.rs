// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Provider failures. No variant carries a credential.

use crate::policy::ProviderId;

/// Errors surfaced by wire drivers, the policy gate, and the router.
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    /// The model is not on the strict built-in allowlist, or is absent from a
    /// custom provider's explicit list. No HTTP request may be sent.
    #[error("model `{model}` is not allowed for provider `{provider}`")]
    ModelNotAllowed {
        /// Provider whose policy rejected the model.
        provider: ProviderId,
        /// Rejected model identifier.
        model: String,
    },
    /// A built-in provider returned a different model than requested. The
    /// untrusted upstream value is deliberately not retained or formatted.
    #[error("provider `{provider}` did not echo the requested model `{requested}`")]
    ModelMismatch {
        /// Provider that answered.
        provider: ProviderId,
        /// Model sent in the request.
        requested: String,
    },
    /// The transport could not complete the request.
    #[error("provider transport failed: {0}")]
    Transport(String),
    /// The provider returned a non-success status.
    #[error("provider `{provider}` returned HTTP {status}: {message}")]
    Http {
        /// Provider that answered.
        provider: ProviderId,
        /// HTTP status code.
        status: u16,
        /// Body text, truncated by the driver.
        message: String,
        /// Parsed `Retry-After` delay in seconds, when present.
        retry_after_secs: Option<u64>,
    },
    /// The response body did not match the expected wire schema.
    #[error("invalid provider response: {0}")]
    InvalidResponse(String),
    /// A required credential was empty or missing.
    #[error("missing credential for provider `{0}`")]
    MissingCredential(ProviderId),
    /// The provider configuration is invalid.
    #[error("invalid provider configuration: {0}")]
    InvalidConfig(String),
}

impl ProviderError {
    /// Safe, credential-free reason suitable for a retry status event.
    #[must_use]
    pub fn retry_reason(&self) -> String {
        match self {
            Self::Http { status: 429, .. } => "rate limited (HTTP 429)".to_string(),
            Self::Http { status, .. } => format!("HTTP {status}"),
            Self::Transport(_) => "transport error".to_string(),
            Self::ModelNotAllowed { .. } => "model not allowed".to_string(),
            Self::ModelMismatch { .. } => "model mismatch".to_string(),
            Self::InvalidResponse(_) => "invalid response".to_string(),
            Self::MissingCredential(_) => "missing credential".to_string(),
            Self::InvalidConfig(_) => "invalid configuration".to_string(),
        }
    }

    /// Whether the caller may retry the same request unchanged.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Http { status, .. } => matches!(status, 429 | 502 | 503 | 504),
            Self::Transport(_) => true,
            Self::ModelNotAllowed { .. }
            | Self::ModelMismatch { .. }
            | Self::InvalidResponse(_)
            | Self::MissingCredential(_)
            | Self::InvalidConfig(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retryable_classification_matches_the_rate_limit_policy() {
        assert!(
            ProviderError::Http {
                provider: ProviderId::Vultr,
                status: 429,
                message: "slow down".to_string(),
                retry_after_secs: Some(5),
            }
            .is_retryable()
        );
        assert!(
            !ProviderError::Http {
                provider: ProviderId::Vultr,
                status: 401,
                message: "bad key".to_string(),
                retry_after_secs: None,
            }
            .is_retryable()
        );
        assert!(
            !ProviderError::ModelNotAllowed {
                provider: ProviderId::Vultr,
                model: "other".to_string()
            }
            .is_retryable()
        );
    }

    #[test]
    fn retry_reason_never_echoes_upstream_detail() {
        let unlikely = "super-secret-upstream-detail";
        assert_eq!(
            ProviderError::InvalidResponse(unlikely.to_string()).retry_reason(),
            "invalid response"
        );
        assert_eq!(
            ProviderError::Transport(unlikely.to_string()).retry_reason(),
            "transport error"
        );
        assert_eq!(
            ProviderError::InvalidConfig(unlikely.to_string()).retry_reason(),
            "invalid configuration"
        );
        assert_eq!(
            ProviderError::Http {
                provider: ProviderId::Vultr,
                status: 503,
                message: unlikely.to_string(),
                retry_after_secs: None,
            }
            .retry_reason(),
            "HTTP 503"
        );
    }
}
