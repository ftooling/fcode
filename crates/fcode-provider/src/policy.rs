// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Strict built-in model allowlists.
//!
//! `docs/PROVIDER_MATRIX.md` is the human-readable source of truth. These
//! constants mirror it; a mismatch is a release blocker covered by tests.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use crate::error::ProviderError;

/// Built-in provider identifiers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProviderId {
    /// Serverless inference endpoint.
    Vultr,
    /// OpenAI-compatible gateway.
    ArceHub,
    /// Responses API gateway.
    Xingchi,
    /// A user-declared provider from `providers.toml`.
    Custom(String),
}

impl ProviderId {
    /// Built-in providers in routing order.
    pub const BUILTINS: [Self; 3] = [Self::Vultr, Self::ArceHub, Self::Xingchi];

    /// Stable lowercase identifier used in config and IPC payloads.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Vultr => "vultr",
            Self::ArceHub => "arcehub",
            Self::Xingchi => "xingchi",
            Self::Custom(name) => name,
        }
    }

    /// Whether the provider is one of the three built-ins covered by the strict
    /// allowlist.
    #[must_use]
    pub fn is_builtin(&self) -> bool {
        matches!(self, Self::Vultr | Self::ArceHub | Self::Xingchi)
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProviderId {
    type Err = std::convert::Infallible;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Ok(match value {
            "vultr" => Self::Vultr,
            "arcehub" => Self::ArceHub,
            "xingchi" => Self::Xingchi,
            other => Self::Custom(other.to_string()),
        })
    }
}

/// Capability a model is being authorized for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelCapability {
    /// OpenAI-compatible chat completions.
    Chat,
    /// Image generation (`/v1/images/generations`).
    Image,
}

/// Chat allowlist for the serverless inference provider.
pub const VULTR_CHAT_MODELS: &[&str] =
    &["deepseek-v4.1-flash-1214:free", "qwen3.8-flash-next:free"];

/// Image allowlist for the serverless inference provider; only
/// `/v1/images/generations`.
pub const VULTR_IMAGE_MODELS: &[&str] = &["qwen-image-2.1"];

/// Chat allowlist for the OpenAI-compatible gateway, live-verified on
/// 2026-12-14.
pub const ARCEHUB_CHAT_MODELS: &[&str] = &[
    "opencode/big-pickle",
    "opencode/deepseek-v4.1-flash-free",
    "opencode/hy4-flash-free",
    "opencode/iceman-free",
    "opencode/mimo-v2.6-flash-free",
    "opencode/muse-ember-1.1-free",
    "opencode/nemotron-3.5-lightning-free",
    "opencode/nemotron-3.5-super-vl-free",
    "opencode/subq-savant-1.4-free",
];

/// Models of the OpenAI-compatible gateway that must never be requested,
/// including the three that failed live validation and the one not tested.
pub const ARCEHUB_DENIED_MODELS: &[&str] = &[
    "opencode/beam-free",
    "opencode/flint-40b-free",
    "opencode/seaglass-alpha-free",
    "opencode/tidepool-alpha-free",
];

/// Chat allowlist for the Responses API gateway; only the model listed here
/// was live-verified.
pub const XINGCHI_CHAT_MODELS: &[&str] = &["gpt-6.3-astra"];

/// Return the built-in allowlist for a provider and capability.
#[must_use]
pub fn builtin_models(
    provider: &ProviderId,
    capability: ModelCapability,
) -> Option<&'static [&'static str]> {
    match (provider, capability) {
        (ProviderId::Vultr, ModelCapability::Chat) => Some(VULTR_CHAT_MODELS),
        (ProviderId::Vultr, ModelCapability::Image) => Some(VULTR_IMAGE_MODELS),
        (ProviderId::ArceHub, ModelCapability::Chat) => Some(ARCEHUB_CHAT_MODELS),
        (ProviderId::ArceHub, ModelCapability::Image) => Some(&[]),
        (ProviderId::Xingchi, ModelCapability::Chat) => Some(XINGCHI_CHAT_MODELS),
        (ProviderId::Xingchi, ModelCapability::Image) => Some(&[]),
        (ProviderId::Custom(_), _) => None,
    }
}

/// Provider-scoped allowlist used as both a configuration gate and a
/// pre-request gate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPolicy {
    provider: ProviderId,
    chat: BTreeSet<String>,
    image: BTreeSet<String>,
}

impl ModelPolicy {
    /// Build the strict built-in policy for one of the three providers.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ModelNotAllowed`] when `provider` is not a
    /// built-in provider, because custom providers must declare their own list.
    pub fn builtin(provider: ProviderId) -> Result<Self, ProviderError> {
        let chat = builtin_models(&provider, ModelCapability::Chat).ok_or_else(|| {
            ProviderError::ModelNotAllowed {
                provider: provider.clone(),
                model: "*".to_string(),
            }
        })?;
        let image = builtin_models(&provider, ModelCapability::Image).ok_or_else(|| {
            ProviderError::ModelNotAllowed {
                provider: provider.clone(),
                model: "*".to_string(),
            }
        })?;
        Ok(Self {
            provider,
            chat: chat.iter().map(|model| (*model).to_string()).collect(),
            image: image.iter().map(|model| (*model).to_string()).collect(),
        })
    }

    /// Build a restricted policy for a built-in provider from a validated
    /// configuration. Every requested model must be on the canonical list; the
    /// returned policy authorizes only the configured subset.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::InvalidConfig`] for a custom provider or an
    /// empty chat list, and [`ProviderError::ModelNotAllowed`] for any model
    /// outside the canonical allowlist.
    pub fn builtin_subset(
        provider: ProviderId,
        chat_models: impl IntoIterator<Item = String>,
        image_models: impl IntoIterator<Item = String>,
    ) -> Result<Self, ProviderError> {
        if !provider.is_builtin() {
            return Err(ProviderError::InvalidConfig(format!(
                "provider `{provider}` is not built-in"
            )));
        }
        let chat_canonical = builtin_models(&provider, ModelCapability::Chat).ok_or_else(|| {
            ProviderError::ModelNotAllowed {
                provider: provider.clone(),
                model: "*".to_string(),
            }
        })?;
        let image_canonical =
            builtin_models(&provider, ModelCapability::Image).ok_or_else(|| {
                ProviderError::ModelNotAllowed {
                    provider: provider.clone(),
                    model: "*".to_string(),
                }
            })?;
        let chat: BTreeSet<String> = chat_models.into_iter().collect();
        let image: BTreeSet<String> = image_models.into_iter().collect();
        if chat.is_empty() {
            return Err(ProviderError::InvalidConfig(format!(
                "provider `{provider}` must configure at least one chat model"
            )));
        }
        for model in &chat {
            if !chat_canonical.contains(&model.as_str()) {
                return Err(ProviderError::ModelNotAllowed {
                    provider: provider.clone(),
                    model: model.clone(),
                });
            }
        }
        for model in &image {
            if !image_canonical.contains(&model.as_str()) {
                return Err(ProviderError::ModelNotAllowed {
                    provider: provider.clone(),
                    model: model.clone(),
                });
            }
        }
        Ok(Self {
            provider,
            chat,
            image,
        })
    }

    /// Build an explicit policy for a user-declared provider.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::InvalidConfig`] when `provider` is one of the
    /// three built-ins; built-in policies must come from [`Self::builtin`] or
    /// [`Self::builtin_subset`] so the canonical list cannot be bypassed.
    pub fn custom(
        provider: ProviderId,
        chat_models: impl IntoIterator<Item = String>,
        image_models: impl IntoIterator<Item = String>,
    ) -> Result<Self, ProviderError> {
        if provider.is_builtin() {
            return Err(ProviderError::InvalidConfig(format!(
                "built-in provider `{provider}` cannot use a custom policy"
            )));
        }
        Ok(Self {
            provider,
            chat: chat_models.into_iter().collect(),
            image: image_models.into_iter().collect(),
        })
    }

    /// Provider covered by this policy.
    #[must_use]
    pub fn provider(&self) -> &ProviderId {
        &self.provider
    }

    /// Whether a model may be used for the given capability.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ModelNotAllowed`] when the model is absent.
    pub fn authorize(&self, model: &str, capability: ModelCapability) -> Result<(), ProviderError> {
        let allowed = match capability {
            ModelCapability::Chat => &self.chat,
            ModelCapability::Image => &self.image,
        };
        if allowed.contains(model) {
            Ok(())
        } else {
            Err(ProviderError::ModelNotAllowed {
                provider: self.provider.clone(),
                model: model.to_string(),
            })
        }
    }

    /// Sorted allowed models for the capability.
    #[must_use]
    pub fn allowed_models(&self, capability: ModelCapability) -> Vec<&str> {
        let allowed = match capability {
            ModelCapability::Chat => &self.chat,
            ModelCapability::Image => &self.image,
        };
        allowed.iter().map(String::as_str).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ProviderError;

    #[test]
    fn builtin_lists_are_non_empty_and_stable() {
        for provider in ProviderId::BUILTINS {
            let chat = builtin_models(&provider, ModelCapability::Chat).expect("chat list");
            assert!(!chat.is_empty(), "builtin {provider} must have chat models");
            // no duplicates
            let mut seen = std::collections::BTreeSet::new();
            for model in chat {
                assert!(
                    seen.insert(*model),
                    "duplicate model {model} for {provider}"
                );
                assert!(!model.trim().is_empty());
            }
            let image = builtin_models(&provider, ModelCapability::Image).expect("image list");
            let mut seen_img = std::collections::BTreeSet::new();
            for model in image {
                assert!(seen_img.insert(*model), "duplicate image model {model}");
            }
        }
    }

    #[test]
    fn builtin_policy_authorizes_each_listed_model() {
        for provider in ProviderId::BUILTINS {
            let policy = ModelPolicy::builtin(provider.clone()).expect("builtin policy");
            let chat_models = policy.allowed_models(ModelCapability::Chat);
            assert!(!chat_models.is_empty());
            for model in chat_models {
                policy
                    .authorize(model, ModelCapability::Chat)
                    .unwrap_or_else(|error| panic!("{provider}/{model} rejected: {error}"));
                // A chat-only model must not be implicitly authorized for image.
                if !policy
                    .allowed_models(ModelCapability::Image)
                    .contains(&model)
                {
                    assert!(matches!(
                        policy.authorize(model, ModelCapability::Image),
                        Err(ProviderError::ModelNotAllowed { .. })
                    ));
                }
            }
            for model in policy.allowed_models(ModelCapability::Image) {
                policy
                    .authorize(model, ModelCapability::Image)
                    .unwrap_or_else(|error| panic!("{provider}/{model} image rejected: {error}"));
            }
        }
    }

    #[test]
    fn builtin_policy_rejects_unknown_models() {
        for provider in ProviderId::BUILTINS {
            let policy = ModelPolicy::builtin(provider.clone()).expect("builtin policy");
            let error = policy
                .authorize("definitely-not-a-listed-model", ModelCapability::Chat)
                .expect_err("unknown model must be rejected");
            assert!(matches!(
                error,
                ProviderError::ModelNotAllowed { provider: ref err_provider, .. } if err_provider == &provider
            ));
        }
    }

    #[test]
    fn capabilities_do_not_leak_across_chat_and_image() {
        for provider in ProviderId::BUILTINS {
            let policy = ModelPolicy::builtin(provider.clone()).expect("builtin policy");
            let chat = policy.allowed_models(ModelCapability::Chat);
            let image = policy.allowed_models(ModelCapability::Image);
            for model in &chat {
                if !image.contains(model) {
                    assert!(matches!(
                        policy.authorize(model, ModelCapability::Image),
                        Err(ProviderError::ModelNotAllowed { .. })
                    ));
                }
            }
            for model in &image {
                if !chat.contains(model) {
                    assert!(matches!(
                        policy.authorize(model, ModelCapability::Chat),
                        Err(ProviderError::ModelNotAllowed { .. })
                    ));
                }
            }
        }
    }

    #[test]
    fn custom_policy_only_allows_its_explicit_list() {
        let policy = ModelPolicy::custom(
            ProviderId::Custom("mock-provider".to_string()),
            ["mock-model-a".to_string()],
            ["mock-image-a".to_string()],
        )
        .expect("custom policy");
        policy
            .authorize("mock-model-a", ModelCapability::Chat)
            .expect("custom model");
        policy
            .authorize("mock-image-a", ModelCapability::Image)
            .expect("custom image");
        assert!(matches!(
            policy.authorize("mock-model-b", ModelCapability::Chat),
            Err(ProviderError::ModelNotAllowed { .. })
        ));
        assert!(matches!(
            ModelPolicy::builtin(ProviderId::Custom("mock-provider".to_string())),
            Err(ProviderError::ModelNotAllowed { .. })
        ));
    }

    #[test]
    fn custom_policy_cannot_bypass_a_builtin_allowlist() {
        for provider in ProviderId::BUILTINS {
            let error = ModelPolicy::custom(
                provider.clone(),
                ["some-model".to_string()],
                ["some-image".to_string()],
            )
            .expect_err("built-in custom policy must fail");
            assert!(matches!(error, ProviderError::InvalidConfig(_)));
        }
    }

    #[test]
    fn builtin_subset_restricts_and_rejects_unlisted_models() {
        let provider = ProviderId::BUILTINS[0].clone();
        let policy = ModelPolicy::builtin(provider.clone()).expect("builtin policy");
        let allowed: Vec<String> = policy
            .allowed_models(ModelCapability::Chat)
            .into_iter()
            .map(str::to_string)
            .collect();
        assert!(!allowed.is_empty());
        let first = allowed[0].clone();

        let subset =
            ModelPolicy::builtin_subset(provider.clone(), [first.clone()], []).expect("subset");
        subset
            .authorize(&first, ModelCapability::Chat)
            .expect("configured model");
        // Another model from the same provider (if any) is not in the subset.
        if let Some(other) = allowed.iter().find(|m| *m != &first) {
            assert!(matches!(
                subset.authorize(other, ModelCapability::Chat),
                Err(ProviderError::ModelNotAllowed { .. })
            ));
        }

        assert!(matches!(
            ModelPolicy::builtin_subset(
                provider.clone(),
                ["definitely-not-allowed".to_string()],
                []
            ),
            Err(ProviderError::ModelNotAllowed { .. })
        ));
        assert!(matches!(
            ModelPolicy::builtin_subset(provider, Vec::<String>::new(), Vec::<String>::new()),
            Err(ProviderError::InvalidConfig(_))
        ));
    }

    #[test]
    fn provider_ids_parse_and_display_stably() {
        for provider in ProviderId::BUILTINS {
            let name = provider.to_string();
            let parsed: ProviderId = name.parse().expect("parse");
            assert_eq!(parsed, provider);
            assert!(provider.is_builtin());
        }
        let custom = "mock-provider".parse::<ProviderId>().expect("custom parse");
        assert_eq!(custom, ProviderId::Custom("mock-provider".to_string()));
        assert_eq!(custom.to_string(), "mock-provider");
        assert!(!custom.is_builtin());
    }
}
