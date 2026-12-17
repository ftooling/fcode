// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Dynamic capability-based swarm routing.
//!
//! Maps [`AgentRole`]s to [`SwarmRole`]s and resolves concrete model routes
//! from the built-in capability registry using a [`SwarmRoutingPolicy`].

use crate::event::AgentRole;
use crate::orchestrator::SwarmConfig;
use fcode_provider::ModelCapabilityProfile;
use fcode_provider::{SwarmRole, all_profiles};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Mapping from [`AgentRole`] to [`SwarmRole`].
///
/// These mappings are used by the auto-routing logic to determine which
/// capability profile a given agent role should use.
fn agent_role_to_swarm_role(role: AgentRole) -> SwarmRole {
    match role {
        AgentRole::Orchestrator | AgentRole::Planner | AgentRole::Architect => {
            SwarmRole::Orchestrator
        }
        AgentRole::Coder => SwarmRole::ParallelCoder,
        AgentRole::Critic | AgentRole::Reviewer => SwarmRole::StrictReviewer,
        AgentRole::Tester => SwarmRole::SecurityRedTeam,
        AgentRole::Scout => SwarmRole::FastScout,
        AgentRole::Researcher => SwarmRole::DocsI18n,
    }
}

fn provider_of(route: &str) -> &str {
    let base = strip_effort(route);
    base.split_once('/').map_or(base, |(provider, _)| provider)
}

fn preferred_candidate<'a>(
    candidates: &[&'a ModelCapabilityProfile],
    target: SwarmRole,
) -> Option<&'a ModelCapabilityProfile> {
    candidates
        .iter()
        .copied()
        .find(|profile| profile.recommended_roles.contains(&target))
        .or_else(|| candidates.first().copied())
}

fn preferred_cross_provider_candidate<'a>(
    candidates: &[&'a ModelCapabilityProfile],
    target: SwarmRole,
    exclude_provider: Option<&str>,
) -> (Option<&'a ModelCapabilityProfile>, bool) {
    let filtered: Vec<&ModelCapabilityProfile> = candidates
        .iter()
        .copied()
        .filter(|profile| exclude_provider.is_none_or(|excluded| profile.provider != excluded))
        .collect();
    let pool: &[&ModelCapabilityProfile] = if filtered.is_empty() {
        candidates
    } else {
        &filtered
    };
    let selected = pool
        .iter()
        .copied()
        .find(|profile| profile.recommended_roles.contains(&target))
        .or_else(|| pool.first().copied());
    let is_cross_family = selected.is_some_and(|profile| {
        exclude_provider.is_some_and(|excluded| profile.provider != excluded)
    });
    (selected, is_cross_family)
}

fn fallback_route(policy: &SwarmRoutingPolicy) -> String {
    policy.ready_models.first().cloned().unwrap_or_default()
}

fn default_true() -> bool {
    true
}

/// Swarm routing policy configured by the user.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwarmRoutingPolicy {
    /// When true, automatically select a model route based on the agent role
    /// and the built-in capability registry. When false, only `role_overrides`
    /// are respected.
    #[serde(default = "default_true")]
    pub auto_routing: bool,

    /// If non-empty, model selection is restricted to profiles whose `route`
    /// appears in this list. An empty list means "all built-in capability models
    /// are candidates".
    #[serde(default)]
    pub ready_models: Vec<String>,

    /// Per-role explicit route overrides. Keys are lower-case agent role strings
    /// (e.g. `"coder"`, `"planner"`). Values are full `provider/model` routes,
    /// optionally followed by `#effort` (e.g. `"mock-alpha/model-coder#high"`).
    #[serde(default)]
    pub role_overrides: BTreeMap<String, String>,
}

impl Default for SwarmRoutingPolicy {
    fn default() -> Self {
        Self {
            auto_routing: true,
            ready_models: Vec::new(),
            role_overrides: BTreeMap::new(),
        }
    }
}

fn strip_effort(route: &str) -> &str {
    route.split_once('#').map_or(route, |(base, _)| base)
}

/// A resolved model route for a given agent role, with the reason it was chosen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedRoute {
    /// The agent role this route resolves for.
    pub role: AgentRole,
    /// The concrete `provider/model` route string.
    pub route: String,
    /// Why this route was chosen: user override, auto-capability, cross-family
    /// critic, or fallback.
    pub reason: ResolvedReason,
}

/// The reason a route was resolved, used in [`ResolvedRoute::reason`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResolvedReason {
    /// The user explicitly provided a route via `role_overrides`.
    UserOverride,
    /// The route was selected by auto-routing based on capability profiles.
    CapabilityAuto,
    /// The critic route was chosen from a different provider family than the
    /// planner (cross-family review).
    CrossFamilyCritic,
    /// No suitable model was found; a default fallback was used.
    #[default]
    Fallback,
}

/// Resolve a concrete model route for a given [`AgentRole`] according to the
/// [`SwarmRoutingPolicy`].
///
/// Priority:
///  1. Explicit `policy.role_overrides` entry for the role.
///  2. Auto-routing from `ready_models` (using built-in capability metadata when
///     available, but never hardcoding provider/model names).
///  3. Fallback to the first ready model, or empty when no route is configured.
pub fn resolve_role_route(
    role: AgentRole,
    policy: &SwarmRoutingPolicy,
    exclude_provider: Option<&str>,
) -> ResolvedRoute {
    let target_swarm_role = agent_role_to_swarm_role(role);
    let role_str = role.as_str();

    // --- Priority 1: explicit user override ---
    if let Some(override_route) = policy.role_overrides.get(role_str) {
        return ResolvedRoute {
            role,
            route: override_route.clone(),
            reason: ResolvedReason::UserOverride,
        };
    }

    // --- Priority 2: auto-routing ---
    if !policy.auto_routing {
        return ResolvedRoute {
            role,
            route: fallback_route(policy),
            reason: ResolvedReason::Fallback,
        };
    }

    if policy.ready_models.is_empty() {
        return ResolvedRoute {
            role,
            route: String::new(),
            reason: ResolvedReason::Fallback,
        };
    }

    // Prefer known capability profiles that are present in ready_models.
    let all = all_profiles();
    let known: Vec<&ModelCapabilityProfile> = all
        .iter()
        .filter(|profile| {
            policy
                .ready_models
                .iter()
                .any(|r| strip_effort(r) == profile.route)
        })
        .collect();

    let (selected_route, is_cross_family) = if !known.is_empty() {
        match target_swarm_role {
            SwarmRole::StrictReviewer => {
                let (selected, cross) =
                    preferred_cross_provider_candidate(&known, target_swarm_role, exclude_provider);
                (
                    selected
                        .map(|p| p.route.to_string())
                        .unwrap_or_else(|| fallback_route(policy)),
                    cross,
                )
            }
            _ => (
                preferred_candidate(&known, target_swarm_role)
                    .map(|p| p.route.to_string())
                    .unwrap_or_else(|| fallback_route(policy)),
                false,
            ),
        }
    } else {
        // No known profile metadata: resolve from ready_models directly.
        match target_swarm_role {
            SwarmRole::StrictReviewer => {
                let filtered: Vec<&String> = policy
                    .ready_models
                    .iter()
                    .filter(|route| {
                        exclude_provider.is_none_or(|excluded| provider_of(route) != excluded)
                    })
                    .collect();
                if let Some(route) = filtered.first() {
                    let cross =
                        exclude_provider.is_some_and(|excluded| provider_of(route) != excluded);
                    ((*route).clone(), cross)
                } else {
                    (fallback_route(policy), false)
                }
            }
            _ => (fallback_route(policy), false),
        }
    };

    if selected_route.is_empty() {
        return ResolvedRoute {
            role,
            route: String::new(),
            reason: ResolvedReason::Fallback,
        };
    }

    let reason = if target_swarm_role == SwarmRole::StrictReviewer && is_cross_family {
        ResolvedReason::CrossFamilyCritic
    } else {
        ResolvedReason::CapabilityAuto
    };

    ResolvedRoute {
        role,
        route: selected_route,
        reason,
    }
}

/// Resolve the full [`SwarmConfig`] based on a base config and a routing policy.
///
/// - `plan_model` is resolved via `resolve_role_route` for `Orchestrator/Planner/Architect`.
/// - `critic_model` is resolved via `resolve_role_route` for `Critic`, with
///   cross-family enforcement (excluding the planner's provider when possible).
/// - `critic_fallback` is taken from the policy if set, otherwise from the base config.
/// - `worker_model` is resolved via `resolve_role_route` for `Coder`.
pub fn resolve_swarm_config(base: SwarmConfig, policy: &SwarmRoutingPolicy) -> SwarmConfig {
    let plan = resolve_role_route(AgentRole::Planner, policy, None);
    let plan_provider = provider_of(&plan.route);
    let exclude = if plan_provider.is_empty() {
        None
    } else {
        Some(plan_provider)
    };
    let critic = resolve_role_route(AgentRole::Critic, policy, exclude);
    let worker = resolve_role_route(AgentRole::Coder, policy, None);

    let plan_model = if plan.route.is_empty() {
        base.plan_model
    } else {
        plan.route
    };
    let critic_model = if critic.route.is_empty() {
        base.critic_model
    } else {
        critic.route
    };
    let worker_model = if worker.route.is_empty() {
        base.worker_model
    } else {
        worker.route
    };

    let critic_fallback = policy
        .role_overrides
        .get("critic_fallback")
        .cloned()
        .or_else(|| policy.role_overrides.get("critic").cloned())
        .or_else(|| base.critic_fallback.clone());

    SwarmConfig {
        plan_model,
        critic_model,
        critic_fallback,
        worker_model,
        max_parallel: base.max_parallel,
        max_tasks: base.max_tasks,
        use_worktrees: base.use_worktrees,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::SwarmConfig;

    fn policy_with_ready_models() -> SwarmRoutingPolicy {
        SwarmRoutingPolicy {
            auto_routing: true,
            ready_models: vec![
                "mock-alpha/model-coder".to_string(),
                "mock-beta/model-planner".to_string(),
                "mock-gamma/model-critic".to_string(),
                "mock-alpha/model-fast".to_string(),
            ],
            role_overrides: BTreeMap::new(),
        }
    }

    #[test]
    fn default_auto_routing_uses_ready_models_not_hardcoded_provider() {
        let policy = policy_with_ready_models();
        let coder = resolve_role_route(AgentRole::Coder, &policy, None);
        let planner = resolve_role_route(AgentRole::Planner, &policy, None);
        assert_eq!(coder.reason, ResolvedReason::CapabilityAuto);
        assert_eq!(planner.reason, ResolvedReason::CapabilityAuto);
        assert!(
            policy
                .ready_models
                .iter()
                .any(|route| strip_effort(route) == coder.route),
            "coder route must come from ready models: {}",
            coder.route
        );
        assert!(
            policy
                .ready_models
                .iter()
                .any(|route| strip_effort(route) == planner.route),
            "planner route must come from ready models: {}",
            planner.route
        );
    }

    #[test]
    fn critic_prefers_cross_provider_when_available() {
        let policy = policy_with_ready_models();
        let planner = resolve_role_route(AgentRole::Planner, &policy, None);
        let planner_provider = provider_of(&planner.route);
        let critic = resolve_role_route(AgentRole::Critic, &policy, Some(planner_provider));
        assert_eq!(critic.reason, ResolvedReason::CrossFamilyCritic);
        assert_ne!(provider_of(&critic.route), planner_provider);
    }

    #[test]
    fn manual_role_overrides_beats_auto_routing() {
        let mut policy = policy_with_ready_models();
        policy.role_overrides.insert(
            "coder".to_string(),
            "mock-beta/model-planner#high".to_string(),
        );
        let route = resolve_role_route(AgentRole::Coder, &policy, None);
        assert_eq!(route.reason, ResolvedReason::UserOverride);
        assert_eq!(route.route, "mock-beta/model-planner#high");
    }

    #[test]
    fn ready_models_filtering_prevents_unready_models() {
        let policy = SwarmRoutingPolicy {
            auto_routing: true,
            ready_models: vec!["mock-alpha/model-fast".to_string()],
            role_overrides: BTreeMap::new(),
        };
        let route = resolve_role_route(AgentRole::Researcher, &policy, None);
        assert_eq!(route.route, "mock-alpha/model-fast");
        assert_eq!(route.reason, ResolvedReason::CapabilityAuto);
    }

    #[test]
    fn auto_routing_off_falls_back_to_first_ready_model() {
        let policy = SwarmRoutingPolicy {
            auto_routing: false,
            ready_models: vec!["mock-alpha/model-fast".to_string()],
            role_overrides: BTreeMap::new(),
        };
        let route = resolve_role_route(AgentRole::Coder, &policy, None);
        assert_eq!(route.route, "mock-alpha/model-fast");
        assert_eq!(route.reason, ResolvedReason::Fallback);
    }

    #[test]
    fn resolve_swarm_config_uses_policy_and_preserves_base_when_empty() {
        let base = SwarmConfig {
            plan_model: "base/plan".to_string(),
            critic_model: "base/critic".to_string(),
            critic_fallback: Some("base/fallback".to_string()),
            worker_model: "base/worker".to_string(),
            max_parallel: 4,
            max_tasks: 10,
            use_worktrees: true,
        };

        let empty = SwarmRoutingPolicy::default();
        let resolved_empty = resolve_swarm_config(base.clone(), &empty);
        assert_eq!(resolved_empty.plan_model, "base/plan");
        assert_eq!(resolved_empty.critic_model, "base/critic");
        assert_eq!(resolved_empty.worker_model, "base/worker");
        assert_eq!(
            resolved_empty.critic_fallback,
            Some("base/fallback".to_string())
        );
        assert_eq!(resolved_empty.max_parallel, 4);
        assert_eq!(resolved_empty.max_tasks, 10);
        assert!(resolved_empty.use_worktrees);

        let mut policy = policy_with_ready_models();
        policy.role_overrides.insert(
            "critic_fallback".to_string(),
            "mock-gamma/model-critic#high".to_string(),
        );
        let resolved = resolve_swarm_config(base, &policy);
        assert!(
            policy
                .ready_models
                .iter()
                .any(|r| strip_effort(r) == resolved.plan_model)
        );
        assert!(
            policy
                .ready_models
                .iter()
                .any(|r| strip_effort(r) == resolved.worker_model)
        );
        assert_ne!(
            provider_of(&resolved.critic_model),
            provider_of(&resolved.plan_model)
        );
        assert_eq!(
            resolved.critic_fallback,
            Some("mock-gamma/model-critic#high".to_string())
        );
    }

    #[test]
    fn resolve_swarm_config_critic_override_is_used_as_fallback() {
        let base = SwarmConfig {
            plan_model: "base/plan".to_string(),
            critic_model: "base/critic".to_string(),
            critic_fallback: None,
            worker_model: "base/worker".to_string(),
            max_parallel: 2,
            max_tasks: 8,
            use_worktrees: false,
        };
        let mut policy = SwarmRoutingPolicy::default();
        policy.role_overrides.insert(
            "critic".to_string(),
            "mock-gamma/model-critic#high".to_string(),
        );
        let resolved = resolve_swarm_config(base, &policy);
        assert_eq!(resolved.critic_model, "mock-gamma/model-critic#high");
        assert_eq!(
            resolved.critic_fallback,
            Some("mock-gamma/model-critic#high".to_string())
        );
        assert!(!resolved.use_worktrees);
    }
}
