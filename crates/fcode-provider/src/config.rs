// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Provider configuration validation.
//!
//! Built-in providers must stay inside the strict allowlist at load time, not
//! only at request time. Custom providers carry their own explicit lists.

use crate::error::ProviderError;
use crate::policy::{ModelCapability, ModelPolicy, ProviderId, builtin_models};

/// One provider entry after parsing `providers.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderConfig {
    provider: ProviderId,
    base_url: String,
    chat_models: Vec<String>,
    image_models: Vec<String>,
}

impl ProviderConfig {
    /// Build a config with the exact built-in allowlist.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ModelNotAllowed`] for a custom provider.
    pub fn builtin(
        provider: ProviderId,
        base_url: impl Into<String>,
    ) -> Result<Self, ProviderError> {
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
            base_url: base_url.into(),
            chat_models: chat.iter().map(|model| (*model).to_string()).collect(),
            image_models: image.iter().map(|model| (*model).to_string()).collect(),
        })
    }

    /// Build a config from parsed values.
    #[must_use]
    pub fn new(
        provider: ProviderId,
        base_url: impl Into<String>,
        chat_models: Vec<String>,
        image_models: Vec<String>,
    ) -> Self {
        Self {
            provider,
            base_url: base_url.into(),
            chat_models,
            image_models,
        }
    }

    /// Provider id.
    #[must_use]
    pub fn provider(&self) -> &ProviderId {
        &self.provider
    }

    /// Base URL.
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Configured chat models.
    #[must_use]
    pub fn chat_models(&self) -> &[String] {
        &self.chat_models
    }

    /// Configured image models.
    #[must_use]
    pub fn image_models(&self) -> &[String] {
        &self.image_models
    }

    /// Validate the config and produce its request-time policy.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ModelNotAllowed`] when a built-in config names
    /// an unlisted model, and [`ProviderError::InvalidConfig`] for an empty
    /// model list or a non-HTTPS built-in endpoint.
    pub fn validate(&self) -> Result<ModelPolicy, ProviderError> {
        if self.chat_models.is_empty() {
            return Err(ProviderError::InvalidConfig(format!(
                "provider `{}` declares no chat models",
                self.provider
            )));
        }
        let policy = if self.provider.is_builtin() {
            if !self.base_url.starts_with("https://") {
                return Err(ProviderError::InvalidConfig(format!(
                    "built-in provider `{}` requires an https:// base URL",
                    self.provider
                )));
            }
            ModelPolicy::builtin_subset(
                self.provider.clone(),
                self.chat_models.clone(),
                self.image_models.clone(),
            )?
        } else {
            ModelPolicy::custom(
                self.provider.clone(),
                self.chat_models.clone(),
                self.image_models.clone(),
            )?
        };
        Ok(policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::VULTR_CHAT_MODELS;

    #[test]
    fn builtin_config_matches_the_allowlist_and_validates() {
        let config =
            ProviderConfig::builtin(ProviderId::Vultr, "https://api.vultrinference.com/v1")
                .expect("vultr config");
        assert_eq!(config.chat_models().len(), VULTR_CHAT_MODELS.len());
        let policy = config.validate().expect("valid config");
        for model in VULTR_CHAT_MODELS {
            policy
                .authorize(model, ModelCapability::Chat)
                .expect("allowed model");
        }
    }

    #[test]
    fn builtin_config_policy_is_restricted_to_the_configured_subset() {
        let config = ProviderConfig::new(
            ProviderId::Vultr,
            "https://api.vultrinference.com/v1",
            vec!["deepseek-v4.1-flash-1214:free".to_string()],
            Vec::new(),
        );
        let policy = config.validate().expect("valid subset");
        policy
            .authorize("deepseek-v4.1-flash-1214:free", ModelCapability::Chat)
            .expect("configured model");
        assert!(matches!(
            policy.authorize("qwen3.8-flash-next:free", ModelCapability::Chat),
            Err(ProviderError::ModelNotAllowed { .. })
        ));
    }

    #[test]
    fn builtin_config_with_an_unlisted_model_is_rejected_at_load_time() {
        let config = ProviderConfig::new(
            ProviderId::Vultr,
            "https://mock-provider.local/v1",
            vec![
                VULTR_CHAT_MODELS[0].to_string(),
                "mock/unlisted-model".to_string(),
            ],
            Vec::new(),
        );
        assert!(matches!(
            config.validate(),
            Err(ProviderError::ModelNotAllowed { .. })
        ));
    }

    #[test]
    fn builtin_config_requires_https_and_a_nonempty_model_list() {
        let http = ProviderConfig::new(
            ProviderId::Vultr,
            "http://mock-provider.local/v1",
            vec![VULTR_CHAT_MODELS[0].to_string()],
            Vec::new(),
        );
        assert!(matches!(
            http.validate(),
            Err(ProviderError::InvalidConfig(_))
        ));

        let empty = ProviderConfig::new(
            ProviderId::Vultr,
            "https://mock-provider.local/v1",
            Vec::new(),
            Vec::new(),
        );
        assert!(matches!(
            empty.validate(),
            Err(ProviderError::InvalidConfig(_))
        ));
    }

    #[test]
    fn custom_config_accepts_only_its_explicit_models() {
        let config = ProviderConfig::new(
            ProviderId::Custom("ollama".to_string()),
            "http://localhost:11434/v1",
            vec!["llama3.2:3b".to_string()],
            Vec::new(),
        );
        let policy = config.validate().expect("custom config");
        policy
            .authorize("llama3.2:3b", ModelCapability::Chat)
            .expect("explicit model");
        assert!(matches!(
            policy.authorize("qwen3:8b", ModelCapability::Chat),
            Err(ProviderError::ModelNotAllowed { .. })
        ));
    }
}
