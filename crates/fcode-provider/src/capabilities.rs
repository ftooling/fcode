// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Model capability registry used by swarm role routing.
//!
//! The registry is descriptive, never authoritative: it cannot widen the strict
//! allowlist in [`crate::policy`]. Every profile describes a route that the
//! allowlist already authorizes, and [`profile_for`] only resolves those routes.
//!
//! `context_window` and the rate numbers are planning defaults taken from the
//! live-verified matrix in `docs/PROVIDER_MATRIX.md` and the provider governor.
//! They are advisory: the hard request budget stays in
//! [`crate::governor::Governor`], and the hard model gate stays in
//! [`crate::policy::ModelPolicy`].

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Swarm role a model is recommended for.
///
/// The labels are stable and appear in `settings.toml` /
/// `workspaces.toml` role overrides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwarmRole {
    /// Plans the task and decomposes the work.
    Orchestrator,
    /// Writes code in parallel worktrees.
    ParallelCoder,
    /// Blocks a change that fails review.
    StrictReviewer,
    /// Hunts deadlocks, races, and panic paths.
    ConcurrencyAuditor,
    /// Adversarial security and red-team testing.
    SecurityRedTeam,
    /// Desktop, TUI, and accessibility polish.
    UiUx,
    /// Documentation, localization, and link hygiene.
    DocsI18n,
    /// Fast read-only exploration.
    FastScout,
}

impl SwarmRole {
    /// Every role, in the order they appear in the swarm plan.
    pub const ALL: [Self; 8] = [
        Self::Orchestrator,
        Self::ParallelCoder,
        Self::StrictReviewer,
        Self::ConcurrencyAuditor,
        Self::SecurityRedTeam,
        Self::UiUx,
        Self::DocsI18n,
        Self::FastScout,
    ];

    /// Stable lowercase label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Orchestrator => "orchestrator",
            Self::ParallelCoder => "parallel_coder",
            Self::StrictReviewer => "strict_reviewer",
            Self::ConcurrencyAuditor => "concurrency_auditor",
            Self::SecurityRedTeam => "security_red_team",
            Self::UiUx => "ui_ux",
            Self::DocsI18n => "docs_i18n",
            Self::FastScout => "fast_scout",
        }
    }

    /// Parse a stable label. Unknown labels are rejected; there is no default.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|role| role.as_str() == value.trim())
    }
}

impl fmt::Display for SwarmRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SwarmRole {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value).ok_or_else(|| format!("unknown swarm role `{value}`"))
    }
}

/// One model's advisory capability profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ModelCapabilityProfile {
    /// Canonical `provider/model` route.
    pub route: &'static str,
    /// Provider id: the `provider` segment of the route, built-in or custom.
    pub provider: &'static str,
    /// Model id exactly as sent on the wire.
    pub model: &'static str,
    /// Advisory context window in tokens.
    pub context_window: u32,
    /// Requests per rolling minute allowed by the provider governor.
    pub rpm_limit: u32,
    /// In-flight requests allowed at once.
    pub max_concurrent: u32,
    /// Whether the model accepts tool definitions.
    pub supports_tools: bool,
    /// Whether the model accepts image content.
    pub supports_vision: bool,
    /// Short machine-readable strengths.
    pub strengths: &'static [&'static str],
    /// Roles this model is recommended for.
    pub recommended_roles: &'static [SwarmRole],
}

impl ModelCapabilityProfile {
    /// Whether this model is recommended for `role`.
    #[must_use]
    pub fn allows_role(&self, role: SwarmRole) -> bool {
        self.recommended_roles.contains(&role)
    }
}

impl fmt::Display for ModelCapabilityProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.route)
    }
}

/// Canonical route identifier for DeepSeek v4.1 Flash (1214).
pub const VULTR_1214: &str = "vultr/deepseek-v4.1-flash-1214:free";
/// Canonical route identifier for Qwen 3.8 Flash Next.
pub const VULTR_QWEN: &str = "vultr/qwen3.8-flash-next:free";
/// Canonical route identifier for SubQ Savant 1.4.
pub const ARCEHUB_SAVANT: &str = "arcehub/opencode/subq-savant-1.4-free";
/// Canonical route identifier for Iceman.
pub const ARCEHUB_ICEMAN: &str = "arcehub/opencode/iceman-free";
/// Canonical route identifier for Big Pickle.
pub const ARCEHUB_BIG_PICKLE: &str = "arcehub/opencode/big-pickle";
/// Canonical route identifier for HY4 Flash.
pub const ARCEHUB_HY4: &str = "arcehub/opencode/hy4-flash-free";
/// Canonical route identifier for Muse Ember 1.1.
pub const ARCEHUB_MUSE: &str = "arcehub/opencode/muse-ember-1.1-free";
/// Canonical route identifier for MiMo v2.6 Flash.
pub const ARCEHUB_MIMO: &str = "arcehub/opencode/mimo-v2.6-flash-free";
/// Canonical route identifier for Nemotron 3.5 Super VL.
pub const ARCEHUB_NEMOTRON_VL: &str = "arcehub/opencode/nemotron-3.5-super-vl-free";
/// Canonical route identifier for Nemotron 3.5 Lightning.
pub const ARCEHUB_NEMOTRON_LIGHTNING: &str = "arcehub/opencode/nemotron-3.5-lightning-free";
/// Canonical route identifier for DeepSeek v4.1 Flash.
pub const ARCEHUB_DEEPSEEK: &str = "arcehub/opencode/deepseek-v4.1-flash-free";
/// Canonical route identifier for GPT-6.3 Astra.
pub const XINGCHI_ASTRA: &str = "xingchi/gpt-6.3-astra";

/// Built-in capability registry: one profile per allowlisted built-in chat
/// model route.
pub const BUILTIN_CAPABILITIES: &[ModelCapabilityProfile] = &[
    ModelCapabilityProfile {
        route: VULTR_1214,
        provider: "vultr",
        model: "deepseek-v4.1-flash-1214:free",
        context_window: 1_000_000,
        rpm_limit: 30,
        max_concurrent: 4,
        supports_tools: true,
        supports_vision: false,
        strengths: &["long-context", "parallel-coding", "tool-calling"],
        recommended_roles: &[SwarmRole::ParallelCoder],
    },
    ModelCapabilityProfile {
        route: VULTR_QWEN,
        provider: "vultr",
        model: "qwen3.8-flash-next:free",
        context_window: 262_144,
        rpm_limit: 30,
        max_concurrent: 4,
        supports_tools: true,
        supports_vision: false,
        strengths: &["fast-prefill", "low-latency", "file-scanning"],
        recommended_roles: &[SwarmRole::FastScout],
    },
    ModelCapabilityProfile {
        route: ARCEHUB_SAVANT,
        provider: "arcehub",
        model: "opencode/subq-savant-1.4-free",
        context_window: 200_000,
        rpm_limit: 20,
        max_concurrent: 2,
        supports_tools: true,
        supports_vision: false,
        strengths: &["architecture", "protocol-review", "final-audit"],
        recommended_roles: &[SwarmRole::Orchestrator, SwarmRole::StrictReviewer],
    },
    ModelCapabilityProfile {
        route: ARCEHUB_ICEMAN,
        provider: "arcehub",
        model: "opencode/iceman-free",
        context_window: 200_000,
        rpm_limit: 20,
        max_concurrent: 2,
        supports_tools: true,
        supports_vision: false,
        strengths: &["concurrency", "panic-paths", "deadlock-detection"],
        recommended_roles: &[SwarmRole::ConcurrencyAuditor, SwarmRole::StrictReviewer],
    },
    ModelCapabilityProfile {
        route: ARCEHUB_BIG_PICKLE,
        provider: "arcehub",
        model: "opencode/big-pickle",
        context_window: 200_000,
        rpm_limit: 20,
        max_concurrent: 2,
        supports_tools: true,
        supports_vision: false,
        strengths: &["adversarial-testing", "fuzzing", "edge-cases"],
        recommended_roles: &[SwarmRole::SecurityRedTeam],
    },
    ModelCapabilityProfile {
        route: ARCEHUB_HY4,
        provider: "arcehub",
        model: "opencode/hy4-flash-free",
        context_window: 128_000,
        rpm_limit: 20,
        max_concurrent: 2,
        supports_tools: true,
        supports_vision: false,
        strengths: &["cross-platform", "portability", "ssrf"],
        recommended_roles: &[SwarmRole::SecurityRedTeam],
    },
    ModelCapabilityProfile {
        route: ARCEHUB_MUSE,
        provider: "arcehub",
        model: "opencode/muse-ember-1.1-free",
        context_window: 128_000,
        rpm_limit: 20,
        max_concurrent: 2,
        supports_tools: true,
        supports_vision: false,
        strengths: &["css", "accessibility", "tui-layout"],
        recommended_roles: &[SwarmRole::UiUx],
    },
    ModelCapabilityProfile {
        route: ARCEHUB_MIMO,
        provider: "arcehub",
        model: "opencode/mimo-v2.6-flash-free",
        context_window: 256_000,
        rpm_limit: 20,
        max_concurrent: 2,
        supports_tools: true,
        supports_vision: false,
        strengths: &["documentation", "link-audit", "i18n"],
        recommended_roles: &[SwarmRole::DocsI18n],
    },
    ModelCapabilityProfile {
        route: ARCEHUB_NEMOTRON_VL,
        provider: "arcehub",
        model: "opencode/nemotron-3.5-super-vl-free",
        context_window: 128_000,
        rpm_limit: 20,
        max_concurrent: 2,
        supports_tools: true,
        supports_vision: true,
        strengths: &["visual-qa", "screenshot-diff", "contrast-audit"],
        recommended_roles: &[SwarmRole::UiUx],
    },
    ModelCapabilityProfile {
        route: ARCEHUB_NEMOTRON_LIGHTNING,
        provider: "arcehub",
        model: "opencode/nemotron-3.5-lightning-free",
        context_window: 128_000,
        rpm_limit: 20,
        max_concurrent: 2,
        supports_tools: true,
        supports_vision: false,
        strengths: &["fast-triage", "navigation", "snippet-search"],
        recommended_roles: &[SwarmRole::FastScout],
    },
    ModelCapabilityProfile {
        route: ARCEHUB_DEEPSEEK,
        provider: "arcehub",
        model: "opencode/deepseek-v4.1-flash-free",
        context_window: 128_000,
        rpm_limit: 20,
        max_concurrent: 2,
        supports_tools: true,
        supports_vision: false,
        strengths: &["parallel-coding", "refactors", "test-writing"],
        recommended_roles: &[SwarmRole::ParallelCoder],
    },
    ModelCapabilityProfile {
        route: XINGCHI_ASTRA,
        provider: "xingchi",
        model: "gpt-6.3-astra",
        context_window: 200_000,
        rpm_limit: 20,
        max_concurrent: 2,
        supports_tools: true,
        supports_vision: false,
        strengths: &["cross-family-review", "strict-critique"],
        recommended_roles: &[SwarmRole::StrictReviewer],
    },
];

/// The whole built-in registry.
#[must_use]
pub fn all_profiles() -> &'static [ModelCapabilityProfile] {
    BUILTIN_CAPABILITIES
}

/// Look up a profile by canonical `provider/model` route.
///
/// A trailing `#variant` (for example `#ultra`) is ignored because the variant
/// never reaches the wire; it only selects a reasoning budget.
#[must_use]
pub fn profile_for(route: &str) -> Option<&'static ModelCapabilityProfile> {
    let route = route.trim();
    let route = route.split_once('#').map_or(route, |(head, _)| head);
    BUILTIN_CAPABILITIES
        .iter()
        .find(|profile| profile.route == route)
}

/// Every profile recommended for `role`, in registry order.
#[must_use]
pub fn profiles_for_role(role: SwarmRole) -> Vec<&'static ModelCapabilityProfile> {
    BUILTIN_CAPABILITIES
        .iter()
        .filter(|profile| profile.allows_role(role))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{ModelCapability, ModelPolicy};

    #[test]
    fn registry_covers_every_builtin_chat_model_exactly_once() {
        let mut expected = 0usize;
        for provider in crate::policy::ProviderId::BUILTINS {
            let policy = ModelPolicy::builtin(provider.clone()).expect("policy");
            expected += policy.allowed_models(ModelCapability::Chat).len();
        }
        assert_eq!(all_profiles().len(), expected);

        let mut routes: Vec<&str> = all_profiles().iter().map(|profile| profile.route).collect();
        routes.sort_unstable();
        let unique = routes.len();
        routes.dedup();
        assert_eq!(unique, routes.len(), "duplicate route in the registry");

        for profile in all_profiles() {
            assert_eq!(
                profile.route,
                format!("{}/{}", profile.provider, profile.model),
                "route must be provider/model"
            );
            assert!(
                !profile.recommended_roles.is_empty(),
                "{} has no recommended role",
                profile.route
            );
            let provider: crate::policy::ProviderId =
                profile.provider.parse().expect("provider id");
            let policy = ModelPolicy::builtin(provider).expect("builtin policy");
            policy
                .authorize(profile.model, ModelCapability::Chat)
                .unwrap_or_else(|error| panic!("{} not allowlisted: {error}", profile.route));
        }
        for provider in crate::policy::ProviderId::BUILTINS {
            assert!(
                all_profiles()
                    .iter()
                    .any(|profile| profile.provider == provider.as_str()),
                "missing {provider} in the registry"
            );
        }
    }

    #[test]
    fn recommended_roles_cover_every_swarm_role() {
        for role in SwarmRole::ALL {
            let matching = profiles_for_role(role);
            assert!(
                !matching.is_empty(),
                "swarm role {role} must have at least one profile"
            );
            for profile in matching {
                assert!(profile.allows_role(role));
                assert!(profile_for(profile.route).is_some());
            }
        }
    }

    #[test]
    fn vision_profiles_are_strictly_flagged() {
        let vision: Vec<&str> = all_profiles()
            .iter()
            .filter(|profile| profile.supports_vision)
            .map(|profile| profile.route)
            .collect();
        assert!(
            !vision.is_empty(),
            "at least one profile must accept images"
        );
        assert!(vision.len() < all_profiles().len());
    }

    #[test]
    fn variant_suffixes_resolve_to_the_base_route() {
        for profile in BUILTIN_CAPABILITIES {
            let with_variant = format!("{}#ultra", profile.route);
            assert_eq!(
                profile_for(&with_variant).map(|resolved| resolved.route),
                Some(profile.route)
            );
            let padded = format!("  {}  ", profile.route);
            assert_eq!(
                profile_for(&padded).map(|resolved| resolved.route),
                Some(profile.route)
            );
        }
    }

    #[test]
    fn unknown_routes_have_no_profile() {
        for route in ["not-a-route", "", "mock-provider/mock-model"] {
            assert!(profile_for(route).is_none(), "{route} must not resolve");
        }
        // An unlisted model on a known built-in provider must not resolve.
        for provider in crate::policy::ProviderId::BUILTINS {
            let route = format!("{provider}/definitely-not-allowlisted");
            assert!(profile_for(&route).is_none(), "{route} must not resolve");
        }
    }

    #[test]
    fn role_lookup_returns_strict_reviewers() {
        let reviewers = profiles_for_role(SwarmRole::StrictReviewer);
        assert!(!reviewers.is_empty());
        assert!(
            reviewers
                .iter()
                .all(|profile| profile.allows_role(SwarmRole::StrictReviewer))
        );
    }

    #[test]
    fn every_role_has_at_least_one_profile() {
        for role in SwarmRole::ALL {
            assert!(
                !profiles_for_role(role).is_empty(),
                "role {role} has no profile"
            );
        }
    }

    #[test]
    fn role_labels_round_trip() {
        for role in SwarmRole::ALL {
            assert_eq!(SwarmRole::parse(role.as_str()), Some(role));
            assert_eq!(role.as_str().parse::<SwarmRole>(), Ok(role));
            assert_eq!(role.to_string(), role.as_str());
        }
        assert_eq!(
            "nope".parse::<SwarmRole>(),
            Err("unknown swarm role `nope`".to_string())
        );
    }
}
