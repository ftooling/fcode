// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Explicit model routes. There is no silent fallback: every switch is a
//! configured route with a visible label.

use std::fmt;
use std::str::FromStr;

use crate::error::ProviderError;
use crate::policy::{ModelCapability, ModelPolicy, ProviderId};

/// Role a route serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRole {
    /// Primary builder.
    Builder,
    /// Fast read-only exploration.
    Scout,
    /// Cross-family reviewer.
    Reviewer,
    /// Explicit reviewer fallback.
    ReviewerFallback,
}

impl ModelRole {
    /// Stable label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Builder => "builder",
            Self::Scout => "scout",
            Self::Reviewer => "reviewer",
            Self::ReviewerFallback => "reviewer_fallback",
        }
    }
}

/// One explicit provider/model/variant route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// Provider.
    pub provider: ProviderId,
    /// Model identifier.
    pub model: String,
    /// Optional variant such as `ultra` or `high`.
    pub variant: Option<String>,
}

impl Route {
    /// Build a route.
    #[must_use]
    pub fn new(
        provider: ProviderId,
        model: impl Into<String>,
        variant: Option<impl Into<String>>,
    ) -> Self {
        Self {
            provider,
            model: model.into(),
            variant: variant.map(Into::into),
        }
    }

    /// Stable `provider/model#variant` label.
    #[must_use]
    pub fn label(&self) -> String {
        match &self.variant {
            Some(variant) => format!("{}/{}#{variant}", self.provider, self.model),
            None => format!("{}/{}", self.provider, self.model),
        }
    }

    /// Authorize this route against the strict allowlist.
    ///
    /// # Errors
    ///
    /// Returns [`ProviderError::ModelNotAllowed`] for unlisted models.
    pub fn authorize(&self) -> Result<(), ProviderError> {
        ModelPolicy::builtin(self.provider.clone())?.authorize(&self.model, ModelCapability::Chat)
    }
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

impl FromStr for Route {
    type Err = ProviderError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (provider, rest) = value.split_once('/').ok_or_else(|| {
            ProviderError::InvalidConfig(format!("route `{value}` is missing a provider"))
        })?;
        let (model, variant) = match rest.rsplit_once('#') {
            Some((model, variant)) if !variant.is_empty() => (model, Some(variant.to_string())),
            _ => (rest, None),
        };
        if provider.is_empty() || model.is_empty() {
            return Err(ProviderError::InvalidConfig(format!(
                "route `{value}` is incomplete"
            )));
        }
        Ok(Self {
            provider: provider.parse().map_err(|_| {
                ProviderError::InvalidConfig(format!("invalid provider `{provider}`"))
            })?,
            model: model.to_string(),
            variant,
        })
    }
}

/// The explicit route for a role.
#[must_use]
pub fn route(role: ModelRole) -> Route {
    match role {
        ModelRole::Builder => Route::new(
            ProviderId::Vultr,
            "deepseek-v4.1-flash-1214:free",
            Some("ultra"),
        ),
        ModelRole::Scout => Route::new(ProviderId::Vultr, "qwen3.8-flash-next:free", Some("low")),
        ModelRole::Reviewer => Route::new(
            ProviderId::Vultr,
            "deepseek-v4.1-flash-1214:free",
            Some("high"),
        ),
        ModelRole::ReviewerFallback => {
            Route::new(ProviderId::Vultr, "qwen3.8-flash-next:free", Some("high"))
        }
    }
}

/// The one explicitly allowed fallback, or `None`. Builder and scout never
/// fall back silently.
#[must_use]
pub fn fallback(role: ModelRole) -> Option<Route> {
    match role {
        ModelRole::Reviewer => Some(route(ModelRole::ReviewerFallback)),
        ModelRole::Builder | ModelRole::Scout | ModelRole::ReviewerFallback => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_routes_have_stable_labels_and_variants() {
        let builder = route(ModelRole::Builder);
        let scout = route(ModelRole::Scout);
        let reviewer = route(ModelRole::Reviewer);
        let reviewer_fallback = route(ModelRole::ReviewerFallback);

        assert!(builder.provider.is_builtin());
        assert!(!builder.model.is_empty());
        assert_eq!(builder.variant.as_deref(), Some("ultra"));

        assert!(scout.provider.is_builtin());
        assert!(!scout.model.is_empty());
        assert_eq!(scout.variant.as_deref(), Some("low"));

        assert!(reviewer.provider.is_builtin());
        assert!(!reviewer.model.is_empty());
        assert_eq!(reviewer.variant.as_deref(), Some("high"));

        assert!(reviewer_fallback.provider.is_builtin());
        assert!(!reviewer_fallback.model.is_empty());
        assert_eq!(reviewer_fallback.variant.as_deref(), Some("high"));

        // Label formatting is stable.
        assert_eq!(
            builder.label(),
            format!("{}/{}#ultra", builder.provider, builder.model)
        );
        assert_eq!(
            scout.label(),
            format!("{}/{}#low", scout.provider, scout.model)
        );
        assert_eq!(
            reviewer.label(),
            format!("{}/{}#high", reviewer.provider, reviewer.model)
        );
    }

    #[test]
    fn every_builtin_route_is_on_the_strict_allowlist() {
        for role in [
            ModelRole::Builder,
            ModelRole::Scout,
            ModelRole::Reviewer,
            ModelRole::ReviewerFallback,
        ] {
            route(role).authorize().expect("allowed route");
        }
    }

    #[test]
    fn labels_round_trip_and_unlisted_routes_fail_authorization() {
        let parsed: Route = "mock-provider/mock-model#high"
            .parse()
            .expect("parse route");
        assert_eq!(
            parsed.provider,
            ProviderId::Custom("mock-provider".to_string())
        );
        assert_eq!(parsed.model, "mock-model");
        assert_eq!(parsed.variant.as_deref(), Some("high"));
        assert_eq!(parsed.label(), "mock-provider/mock-model#high");

        // A built-in route that is not on the allowlist must be rejected.
        let denied_provider = ProviderId::BUILTINS[0].clone();
        let denied: Route = format!("{denied_provider}/definitely-not-allowed")
            .parse()
            .expect("parse denied route");
        assert!(matches!(
            denied.authorize(),
            Err(ProviderError::ModelNotAllowed { .. })
        ));
        assert!("incomplete".parse::<Route>().is_err());
    }

    #[test]
    fn only_the_reviewer_has_an_explicit_fallback() {
        let reviewer_fallback = fallback(ModelRole::Reviewer).expect("reviewer fallback");
        assert!(reviewer_fallback.provider.is_builtin());
        assert!(!reviewer_fallback.model.is_empty());
        assert_eq!(reviewer_fallback.variant.as_deref(), Some("high"));
        assert_eq!(
            reviewer_fallback.label(),
            route(ModelRole::ReviewerFallback).label()
        );
        assert!(fallback(ModelRole::Builder).is_none());
        assert!(fallback(ModelRole::Scout).is_none());
        assert!(fallback(ModelRole::ReviewerFallback).is_none());
    }
}
