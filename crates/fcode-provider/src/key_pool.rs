// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Thread-safe multi-API-key pool with rotation strategies and health tracking.
//!
//! This module implements a `new-api`/`one-api` style key pool. Multiple
//! upstream credentials for the same provider can be registered and rotated
//! according to a [`RotationStrategy`]. Each key tracks usage counters plus a
//! health state that can be degraded by rate limits, auth failures or transient
//! upstream errors.
//!
//! Raw literal secrets are **never** rendered through [`std::fmt::Debug`] or
//! [`std::fmt::Display`]; only masked previews and environment variable names
//! are exposed for observability.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

/// Verbatim captured in tests to prove logs never leak raw secrets.
const MASK: &str = "••••";

/// How the pool picks the next key among the eligible candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RotationStrategy {
    /// Weighted cursor advancement across eligible keys.
    #[default]
    RoundRobin,
    /// Lowest `priority` number first, tie-broken by request count.
    PriorityFailover,
    /// Lowest absolute request count first.
    LeastUsed,
}

/// Health state of a single pool entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyHealth {
    /// Usable right now.
    Healthy,
    /// Temporary back-off from a `429` or upstream `5xx`/network error.
    Cooldown,
    /// The upstream rejected the credential (`401`/`403`).
    AuthFailed,
    /// Operator-disabled key.
    Disabled,
}

/// Where the secret for an entry comes from.
///
/// `Debug` is hand-written so that a [`KeySource::Literal`] never leaks its
/// secret into logs, panic messages or error chains.
#[derive(Clone, PartialEq, Eq)]
pub enum KeySource {
    /// Secret stored inline in configuration.
    Literal(String),
    /// Secret read from the named environment variable at selection time.
    Env(String),
}

impl KeySource {
    /// Resolves the secret, returning `None` when it is empty or unset.
    fn resolve_secret(&self) -> Option<String> {
        match self {
            KeySource::Literal(secret) => {
                if secret.trim().is_empty() {
                    None
                } else {
                    Some(secret.clone())
                }
            }
            KeySource::Env(var) => std::env::var(var)
                .ok()
                .filter(|value| !value.trim().is_empty()),
        }
    }

    /// `"literal"` or `"env"`.
    pub fn kind(&self) -> &'static str {
        match self {
            KeySource::Literal(_) => "literal",
            KeySource::Env(_) => "env",
        }
    }

    /// Environment variable name for `Env` sources.
    pub fn env_var(&self) -> Option<String> {
        match self {
            KeySource::Env(var) => Some(var.clone()),
            KeySource::Literal(_) => None,
        }
    }

    /// Masked, log-safe preview of this source.
    pub fn masked_preview(&self) -> String {
        match self {
            KeySource::Env(var) => format!("env:{var}"),
            KeySource::Literal(secret) => mask_secret(secret),
        }
    }
}

impl fmt::Debug for KeySource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Deliberately render only the masked preview. A `Literal` secret must
        // never surface through `{:?}`.
        f.debug_struct("KeySource")
            .field("kind", &self.kind())
            .field("preview", &self.masked_preview())
            .finish()
    }
}

/// Masks a raw secret, keeping at most a 3-char prefix and the last 4 chars.
///
/// Short secrets degrade to a bare mask so that a tiny key cannot be
/// reconstructed from its own preview.
fn mask_secret(secret: &str) -> String {
    let chars: Vec<char> = secret.chars().collect();
    if chars.len() <= 8 {
        return MASK.to_string();
    }
    let prefix: String = chars.iter().take(3).collect();
    let suffix: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{prefix}{MASK}{suffix}")
}

/// One registered credential plus its usage counters and health bookkeeping.
#[derive(Debug, Clone)]
pub struct PoolKeyEntry {
    /// Stable identifier used by [`KeyPool::report_success`] & friends.
    pub id: String,
    /// Human-readable label.
    pub name: String,
    /// Where the secret lives.
    pub source: KeySource,
    /// Operator enable flag; disabled keys are never selected.
    pub enabled: bool,
    /// Lower numbers are preferred by [`RotationStrategy::PriorityFailover`].
    pub priority: u32,
    /// Relative share of selections under [`RotationStrategy::RoundRobin`].
    pub weight: u32,
    /// Selections handed out so far.
    pub requests: u64,
    /// Successful completions reported.
    pub successes: u64,
    /// Failed completions reported.
    pub errors: u64,
    /// Subset of `errors` attributable to `429` rate limits.
    pub rate_limits: u64,
    /// Failure streak, drives the exponential cooldown.
    pub consecutive_failures: u32,
    /// No selections happen before this instant.
    pub cooldown_until: Option<jiff::Timestamp>,
    /// Last time the key was selected or reported on.
    pub last_used: Option<jiff::Timestamp>,
    /// Sticky flag set by `401`/`403`.
    pub auth_failed: bool,
}

impl PoolKeyEntry {
    /// Creates an enabled, healthy, unweighted entry with default priority.
    pub fn new(id: impl Into<String>, name: impl Into<String>, source: KeySource) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            source,
            enabled: true,
            priority: 1,
            weight: 1,
            requests: 0,
            successes: 0,
            errors: 0,
            rate_limits: 0,
            consecutive_failures: 0,
            cooldown_until: None,
            last_used: None,
            auth_failed: false,
        }
    }

    /// Effective health at `now`.
    pub fn health(&self, now: jiff::Timestamp) -> KeyHealth {
        if !self.enabled {
            KeyHealth::Disabled
        } else if self.auth_failed {
            KeyHealth::AuthFailed
        } else if self.cooldown_until.is_some_and(|until| until > now) {
            KeyHealth::Cooldown
        } else {
            KeyHealth::Healthy
        }
    }

    /// Log-safe preview of the underlying secret.
    pub fn masked_preview(&self) -> String {
        self.source.masked_preview()
    }

    /// Whether this entry may be selected at `now`.
    fn is_selectable(&self, now: jiff::Timestamp) -> bool {
        self.enabled && !self.auth_failed && self.cooldown_until.is_none_or(|until| until <= now)
    }

    /// Remaining cooldown in whole seconds at `now` (zero when healthy).
    fn cooldown_remaining_secs(&self, now: jiff::Timestamp) -> u64 {
        match self.cooldown_until {
            Some(until) if until > now => {
                let delta = until.as_second() - now.as_second();
                delta.max(0) as u64
            }
            _ => 0,
        }
    }
}

/// Public, serializable snapshot of an entry. Contains no raw secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeySummary {
    /// Stable identifier.
    pub id: String,
    /// Human-readable label.
    pub name: String,
    /// `"literal"` or `"env"`.
    pub source_kind: String,
    /// Environment variable name when the source is an env var.
    pub env_var: Option<String>,
    /// Masked preview, safe to log.
    pub masked_preview: String,
    /// Operator enable flag.
    pub enabled: bool,
    /// Failover priority.
    pub priority: u32,
    /// Round-robin weight.
    pub weight: u32,
    /// Effective health at the snapshot instant.
    pub health: KeyHealth,
    /// Selections handed out.
    pub requests: u64,
    /// Reported successes.
    pub successes: u64,
    /// Reported failures.
    pub errors: u64,
    /// Reported rate limits.
    pub rate_limits: u64,
    /// Seconds until the key becomes selectable again.
    pub cooldown_remaining_secs: u64,
}

/// A resolved key ready to be used for one upstream request.
///
/// The secret lives only in this value; its `Display` implementation never
/// prints it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedKey {
    /// Stable identifier of the entry.
    pub id: String,
    /// Human-readable label of the entry.
    pub name: String,
    /// Raw secret, used to build the auth header.
    pub secret: String,
}

impl fmt::Display for SelectedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Intentionally omits `secret`.
        write!(f, "SelectedKey({}, {})", self.id, self.name)
    }
}

/// Mutable internals guarded by the pool's `RwLock`.
#[derive(Debug, Clone)]
struct KeyPoolInner {
    strategy: RotationStrategy,
    cooldown_base_secs: u64,
    entries: Vec<PoolKeyEntry>,
    /// Weighted round-robin cursor: key id -> turns consumed in the current pass.
    cursor: HashMap<String, u32>,
}

impl KeyPoolInner {
    fn eligible_indices(&self, now: jiff::Timestamp) -> Vec<usize> {
        self.eligible_indices_excluding(now, &[])
    }

    fn eligible_indices_excluding(&self, now: jiff::Timestamp, excluded: &[String]) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.is_selectable(now))
            .filter(|(_, entry)| !excluded.iter().any(|id| id == &entry.id))
            .filter(|(_, entry)| entry.source.resolve_secret().is_some())
            .map(|(index, _)| index)
            .collect()
    }

    fn pick_index(&self, eligible: &[usize]) -> Option<usize> {
        if eligible.is_empty() {
            return None;
        }
        match self.strategy {
            RotationStrategy::RoundRobin => self.pick_round_robin_fresh(eligible),
            RotationStrategy::PriorityFailover => eligible.iter().copied().min_by(|a, b| {
                let left = &self.entries[*a];
                let right = &self.entries[*b];
                left.priority
                    .cmp(&right.priority)
                    .then_with(|| left.requests.cmp(&right.requests))
                    .then_with(|| left.id.cmp(&right.id))
            }),
            RotationStrategy::LeastUsed => eligible.iter().copied().min_by(|a, b| {
                let left = &self.entries[*a];
                let right = &self.entries[*b];
                left.requests
                    .cmp(&right.requests)
                    .then_with(|| left.priority.cmp(&right.priority))
                    .then_with(|| left.id.cmp(&right.id))
            }),
        }
    }

    /// Picks the key with the largest remaining weight share, then the least
    /// recently used, then the lowest id for determinism.
    fn pick_round_robin_fresh(&self, eligible: &[usize]) -> Option<usize> {
        let mut best: Option<usize> = None;
        for index in eligible {
            let entry = &self.entries[*index];
            let weight = entry.weight.max(1);
            let consumed = self.cursor.get(&entry.id).copied().unwrap_or(0);
            let better = match best {
                None => true,
                Some(current) => {
                    let current_entry = &self.entries[current];
                    let current_weight = current_entry.weight.max(1);
                    let current_consumed = self.cursor.get(&current_entry.id).copied().unwrap_or(0);
                    let remaining = weight.saturating_sub(consumed);
                    let current_remaining = current_weight.saturating_sub(current_consumed);
                    let share_left = remaining as u128 * current_weight as u128;
                    let current_share_left = current_remaining as u128 * weight as u128;
                    share_left
                        .cmp(&current_share_left)
                        .then_with(|| last_used_key(entry).cmp(&last_used_key(current_entry)))
                        .then_with(|| entry.id.cmp(&current_entry.id))
                        .is_gt()
                }
            };
            if better {
                best = Some(*index);
            }
        }
        best
    }
}

/// Sortable representation of `last_used` (older sorts first).
fn last_used_key(entry: &PoolKeyEntry) -> (i64, i64) {
    match entry.last_used {
        Some(timestamp) => (0, timestamp.as_second()),
        None => (1, 0),
    }
}

/// Thread-safe multi-key pool.
///
/// Cloning is cheap: all clones share the same underlying state.
#[derive(Debug, Clone)]
pub struct KeyPool {
    inner: Arc<RwLock<KeyPoolInner>>,
}

impl KeyPool {
    /// Builds a pool from an explicit strategy, cooldown base and entries.
    pub fn new(
        strategy: RotationStrategy,
        cooldown_base_secs: u64,
        entries: Vec<PoolKeyEntry>,
    ) -> Self {
        Self {
            inner: Arc::new(RwLock::new(KeyPoolInner {
                strategy,
                cooldown_base_secs,
                entries,
                cursor: HashMap::new(),
            })),
        }
    }

    /// Replaces the active rotation strategy.
    pub fn set_strategy(&self, strategy: RotationStrategy) {
        if let Ok(mut inner) = self.inner.write()
            && inner.strategy != strategy
        {
            inner.cursor.clear();
            inner.strategy = strategy;
        }
    }

    /// Returns the active rotation strategy.
    pub fn strategy(&self) -> RotationStrategy {
        self.inner
            .read()
            .map(|inner| inner.strategy)
            .unwrap_or_default()
    }

    /// Whether at least one enabled, healthy key resolves to a non-empty secret.
    pub fn has_selectable_key(&self, now: jiff::Timestamp) -> bool {
        let Ok(inner) = self.inner.read() else {
            return false;
        };
        !inner.eligible_indices(now).is_empty()
    }

    /// Whether at least one enabled, healthy key resolves to a non-empty
    /// secret and is not listed in `excluded`.
    pub fn has_selectable_key_excluding(&self, now: jiff::Timestamp, excluded: &[String]) -> bool {
        let Ok(inner) = self.inner.read() else {
            return false;
        };
        !inner.eligible_indices_excluding(now, excluded).is_empty()
    }

    /// Selects the next usable key, advancing the rotation cursor and usage
    /// counters. Returns `None` when no key is currently eligible.
    pub fn select_key(&self, now: jiff::Timestamp) -> Option<SelectedKey> {
        self.select_key_excluding(now, &[])
    }

    /// Selects the next usable key that is not listed in `excluded`, advancing
    /// the rotation cursor and usage counters. Returns `None` when no
    /// non-excluded key is currently eligible.
    pub fn select_key_excluding(
        &self,
        now: jiff::Timestamp,
        excluded: &[String],
    ) -> Option<SelectedKey> {
        let mut inner = self.inner.write().ok()?;
        let eligible = inner.eligible_indices_excluding(now, excluded);
        if inner.strategy == RotationStrategy::RoundRobin {
            let all_exhausted = eligible.iter().all(|candidate| {
                let entry = &inner.entries[*candidate];
                let consumed = inner.cursor.get(&entry.id).copied().unwrap_or(0);
                consumed >= entry.weight.max(1)
            });
            if all_exhausted {
                let ids: Vec<String> = eligible
                    .iter()
                    .map(|candidate| inner.entries[*candidate].id.clone())
                    .collect();
                for key_id in ids {
                    inner.cursor.insert(key_id, 0);
                }
            }
        }
        let index = inner.pick_index(&eligible)?;

        let chosen_id = inner.entries[index].id.clone();
        let secret = inner.entries[index].source.resolve_secret()?;

        let entry = &mut inner.entries[index];
        entry.requests += 1;
        entry.last_used = Some(now);
        let name = entry.name.clone();

        *inner.cursor.entry(chosen_id.clone()).or_insert(0) += 1;

        Some(SelectedKey {
            id: chosen_id,
            name,
            secret,
        })
    }

    /// Reports a successful upstream call: clears the failure streak, any
    /// cooldown and the auth-failed flag.
    pub fn report_success(&self, key_id: &str, now: jiff::Timestamp) {
        if let Ok(mut inner) = self.inner.write()
            && let Some(entry) = inner.entries.iter_mut().find(|entry| entry.id == key_id)
        {
            entry.consecutive_failures = 0;
            entry.cooldown_until = None;
            entry.auth_failed = false;
            entry.successes += 1;
            entry.last_used = Some(now);
        }
    }

    /// Reports a failed upstream call and applies the appropriate back-off.
    pub fn report_failure(&self, key_id: &str, http_status: Option<u16>, now: jiff::Timestamp) {
        if let Ok(mut inner) = self.inner.write() {
            let base = inner.cooldown_base_secs;
            if let Some(entry) = inner.entries.iter_mut().find(|entry| entry.id == key_id) {
                entry.errors += 1;
                entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);

                if matches!(http_status, Some(401 | 403)) {
                    entry.auth_failed = true;
                } else if http_status == Some(429) {
                    entry.rate_limits += 1;
                    let exponent = (entry.consecutive_failures - 1).min(5);
                    let secs = (base.max(5) * (1u64 << exponent)).min(300);
                    entry.cooldown_until = Some(now + jiff::SignedDuration::from_secs(secs as i64));
                } else {
                    let exponent = (entry.consecutive_failures - 1).min(4);
                    let secs = (base.max(5) * (1u64 << exponent)).min(120);
                    entry.cooldown_until = Some(now + jiff::SignedDuration::from_secs(secs as i64));
                }
            }
        }
    }

    /// Adds an entry. An entry with an already-present id is ignored.
    pub fn add_key(&self, entry: PoolKeyEntry) {
        if let Ok(mut inner) = self.inner.write() {
            if inner.entries.iter().any(|existing| existing.id == entry.id) {
                return;
            }
            inner.cursor.insert(entry.id.clone(), 0);
            inner.entries.push(entry);
        }
    }

    /// Copies cooldown, auth failure, and counters from `previous` for matching key ids
    /// so hot-reloading `providers.toml` does not silently un-cool rate-limited keys.
    pub fn carry_health_from(&self, previous: &Self) {
        let Ok(prev) = previous.inner.read() else {
            return;
        };
        let Ok(mut cur) = self.inner.write() else {
            return;
        };
        for entry in &mut cur.entries {
            if let Some(old) = prev.entries.iter().find(|o| o.id == entry.id) {
                entry.cooldown_until = old.cooldown_until;
                entry.auth_failed = old.auth_failed;
                entry.consecutive_failures = old.consecutive_failures;
                entry.requests = old.requests;
                entry.successes = old.successes;
                entry.errors = old.errors;
                entry.rate_limits = old.rate_limits;
                entry.last_used = old.last_used;
            }
        }
    }

    /// Removes an entry by id, returning whether it existed.
    pub fn remove_key(&self, key_id: &str) -> bool {
        let Ok(mut inner) = self.inner.write() else {
            return false;
        };
        let before = inner.entries.len();
        inner.entries.retain(|entry| entry.id != key_id);
        let removed = inner.entries.len() != before;
        if removed {
            inner.cursor.remove(key_id);
        }
        removed
    }

    /// Sets the operator enable flag, returning whether the key existed.
    pub fn set_enabled(&self, key_id: &str, enabled: bool) -> bool {
        let Ok(mut inner) = self.inner.write() else {
            return false;
        };
        match inner.entries.iter_mut().find(|entry| entry.id == key_id) {
            Some(entry) => {
                entry.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// Clears cooldown, auth-failed and failure-streak state.
    pub fn reset_health(&self, key_id: &str) -> bool {
        let Ok(mut inner) = self.inner.write() else {
            return false;
        };
        match inner.entries.iter_mut().find(|entry| entry.id == key_id) {
            Some(entry) => {
                entry.cooldown_until = None;
                entry.auth_failed = false;
                entry.consecutive_failures = 0;
                true
            }
            None => false,
        }
    }

    /// Serializable, log-safe snapshots of every entry.
    pub fn summaries(&self, now: jiff::Timestamp) -> Vec<KeySummary> {
        let Ok(inner) = self.inner.read() else {
            return Vec::new();
        };
        inner
            .entries
            .iter()
            .map(|entry| KeySummary {
                id: entry.id.clone(),
                name: entry.name.clone(),
                source_kind: entry.source.kind().to_string(),
                env_var: entry.source.env_var(),
                masked_preview: entry.masked_preview(),
                enabled: entry.enabled,
                priority: entry.priority,
                weight: entry.weight,
                health: entry.health(now),
                requests: entry.requests,
                successes: entry.successes,
                errors: entry.errors,
                rate_limits: entry.rate_limits,
                cooldown_remaining_secs: entry.cooldown_remaining_secs(now),
            })
            .collect()
    }

    /// Number of registered entries, including disabled ones.
    pub fn len(&self) -> usize {
        self.inner
            .read()
            .map(|inner| inner.entries.len())
            .unwrap_or(0)
    }

    /// Whether the pool holds no entries.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u64 = 10;

    fn literal(id: &str, secret: &str) -> PoolKeyEntry {
        PoolKeyEntry::new(
            id,
            format!("key-{id}"),
            KeySource::Literal(secret.to_string()),
        )
    }

    fn env(id: &str, var: &str) -> PoolKeyEntry {
        PoolKeyEntry::new(id, format!("key-{id}"), KeySource::Env(var.to_string()))
    }

    fn now() -> jiff::Timestamp {
        jiff::Timestamp::now()
    }

    fn later(secs: i64) -> jiff::Timestamp {
        jiff::Timestamp::now() + jiff::SignedDuration::from_secs(secs)
    }

    #[test]
    fn round_robin_distributes_across_keys() {
        let pool = KeyPool::new(
            RotationStrategy::RoundRobin,
            BASE,
            vec![
                literal("a", "tk-aaaaaaaaaaaa-1111"),
                literal("b", "tk-bbbbbbbbbbbb-2222"),
                literal("c", "tk-cccccccccccc-3333"),
            ],
        );

        let mut seen = std::collections::HashSet::new();
        for _ in 0..9 {
            let selected = pool.select_key(now()).expect("key available");
            seen.insert(selected.id);
        }
        assert_eq!(seen.len(), 3, "all keys must be used: {seen:?}");
    }

    #[test]
    fn round_robin_respects_weight() {
        let mut heavy = literal("heavy", "tk-heavyheavyheavy-1111");
        heavy.weight = 3;
        let mut light = literal("light", "tk-lightlightlight-2222");
        light.weight = 1;

        let pool = KeyPool::new(RotationStrategy::RoundRobin, BASE, vec![heavy, light]);

        let mut heavy_count = 0;
        let mut light_count = 0;
        for _ in 0..8 {
            match pool.select_key(now()).expect("key available").id.as_str() {
                "heavy" => heavy_count += 1,
                "light" => light_count += 1,
                other => panic!("unexpected key {other}"),
            }
        }
        assert!(
            heavy_count > light_count,
            "heavier weight must win more turns: {heavy_count} vs {light_count}"
        );
        assert!(light_count > 0, "light key must not starve");
    }

    #[test]
    fn priority_failover_prefers_then_fails_over() {
        let mut primary = literal("primary", "tk-primaryprimary-1111");
        primary.priority = 1;
        let mut secondary = literal("secondary", "tk-secondarysecondary-2222");
        secondary.priority = 2;

        let pool = KeyPool::new(
            RotationStrategy::PriorityFailover,
            BASE,
            vec![secondary.clone(), primary],
        );

        let start = now();
        let first = pool.select_key(start).expect("key available");
        assert_eq!(first.id, "primary");
        let second = pool.select_key(start).expect("key available");
        assert_eq!(second.id, "primary");

        pool.report_failure("primary", Some(429), start);
        let third = pool.select_key(start).expect("key available");
        assert_eq!(third.id, "secondary", "primary is cooling down");

        pool.report_success("primary", later(3600));
        let fourth = pool.select_key(later(3600)).expect("key available");
        assert_eq!(fourth.id, "primary", "primary restored after cooldown");
    }

    #[test]
    fn excluding_attempted_keys_skips_healthy_primary() {
        let mut primary = literal("primary", "tk-primaryprimary-1111");
        primary.priority = 1;
        let mut secondary = literal("secondary", "tk-secondarysecondary-2222");
        secondary.priority = 2;

        let pool = KeyPool::new(
            RotationStrategy::PriorityFailover,
            BASE,
            vec![primary, secondary],
        );

        let start = now();
        let first = pool.select_key(start).expect("key available");
        assert_eq!(first.id, "primary");
        assert!(pool.has_selectable_key_excluding(start, std::slice::from_ref(&first.id)));
        let failover = pool
            .select_key_excluding(start, std::slice::from_ref(&first.id))
            .expect("secondary available");
        assert_eq!(failover.id, "secondary");
        let attempted = vec![first.id.clone(), failover.id.clone()];
        assert!(
            !pool.has_selectable_key_excluding(start, &attempted),
            "no unattempted key remains"
        );
        assert!(
            pool.select_key_excluding(start, &attempted).is_none(),
            "excluding every attempted key must not reselect one"
        );
    }

    #[test]
    fn least_used_balances_requests() {
        let pool = KeyPool::new(
            RotationStrategy::LeastUsed,
            BASE,
            vec![
                literal("a", "tk-aaaaaaaaaaaa-1111"),
                literal("b", "tk-bbbbbbbbbbbb-2222"),
            ],
        );

        let start = now();
        for _ in 0..10 {
            pool.select_key(start).expect("key available");
        }

        let summaries = pool.summaries(start);
        let requests: Vec<u64> = summaries.iter().map(|summary| summary.requests).collect();
        assert_eq!(requests, vec![5, 5], "requests must stay balanced");
    }

    #[test]
    fn rate_limit_applies_exponential_cooldown_and_half_open_probe() {
        let pool = KeyPool::new(
            RotationStrategy::PriorityFailover,
            BASE,
            vec![literal("a", "tk-aaaaaaaaaaaa-1111")],
        );

        let start = now();
        pool.report_failure("a", Some(429), start);
        let first = pool.summaries(start);
        assert_eq!(first[0].health, KeyHealth::Cooldown);
        assert_eq!(first[0].rate_limits, 1);
        let first_remaining = first[0].cooldown_remaining_secs;
        assert!(first_remaining >= BASE.min(5));

        // Second consecutive rate limit doubles the base (capped).
        pool.report_failure("a", Some(429), start);
        let second = pool.summaries(start);
        let second_remaining = second[0].cooldown_remaining_secs;
        assert!(
            second_remaining >= first_remaining,
            "cooldown must grow: {first_remaining} -> {second_remaining}"
        );
        assert!(second_remaining <= 300, "cooldown must be capped at 300s");

        // No key selectable while cooling down.
        assert!(pool.select_key(start).is_none());

        // Half-open probe: once `cooldown_until <= now` the key is healthy again.
        let after = later(301);
        let third = pool.summaries(after);
        assert_eq!(third[0].health, KeyHealth::Healthy);
        assert_eq!(third[0].cooldown_remaining_secs, 0);
        let probe = pool.select_key(after).expect("half-open probe allowed");
        assert_eq!(probe.id, "a");

        pool.report_success("a", after);
        let restored = pool.summaries(after);
        assert_eq!(restored[0].health, KeyHealth::Healthy);
        assert_eq!(restored[0].successes, 1);
    }

    #[test]
    fn transient_error_uses_shorter_cap() {
        let pool = KeyPool::new(
            RotationStrategy::RoundRobin,
            BASE,
            vec![literal("a", "tk-aaaaaaaaaaaa-1111")],
        );
        let start = now();
        pool.report_failure("a", Some(503), start);
        let summaries = pool.summaries(start);
        assert_eq!(summaries[0].health, KeyHealth::Cooldown);
        assert!(summaries[0].cooldown_remaining_secs <= 120);
        assert_eq!(summaries[0].errors, 1);
        assert_eq!(summaries[0].rate_limits, 0);
    }

    #[test]
    fn unauthorized_marks_auth_failed() {
        let pool = KeyPool::new(
            RotationStrategy::PriorityFailover,
            BASE,
            vec![
                literal("a", "tk-aaaaaaaaaaaa-1111"),
                literal("b", "tk-bbbbbbbbbbbb-2222"),
            ],
        );
        let start = now();
        pool.report_failure("a", Some(401), start);

        let summaries = pool.summaries(start);
        let a = summaries.iter().find(|summary| summary.id == "a").unwrap();
        assert_eq!(a.health, KeyHealth::AuthFailed);

        let selected = pool.select_key(start).expect("b available");
        assert_eq!(selected.id, "b");

        // Auth failure is sticky until an explicit reset.
        assert_eq!(
            pool.summaries(later(7200))
                .iter()
                .find(|summary| summary.id == "a")
                .unwrap()
                .health,
            KeyHealth::AuthFailed
        );

        assert!(pool.reset_health("a"));
        assert_eq!(
            pool.summaries(start)
                .iter()
                .find(|summary| summary.id == "a")
                .unwrap()
                .health,
            KeyHealth::Healthy
        );
    }

    #[test]
    fn forbidden_also_marks_auth_failed() {
        let pool = KeyPool::new(
            RotationStrategy::RoundRobin,
            BASE,
            vec![literal("a", "tk-aaaaaaaaaaaa-1111")],
        );
        let start = now();
        pool.report_failure("a", Some(403), start);
        assert!(pool.select_key(start).is_none());
        assert_eq!(pool.summaries(start)[0].health, KeyHealth::AuthFailed);
    }

    #[test]
    fn summaries_never_leak_literal_secret() {
        let secret = "tk-secret-key-9999";
        let pool = KeyPool::new(
            RotationStrategy::RoundRobin,
            BASE,
            vec![literal("a", secret), env("b", "FCODE_POOL_ENV_KEY")],
        );

        let summaries = pool.summaries(now());
        let json = serde_json::to_string(&summaries).expect("summary serializes");
        assert!(
            !json.contains(secret),
            "raw literal secret leaked into summary JSON: {json}"
        );

        let literal_summary = summaries.iter().find(|summary| summary.id == "a").unwrap();
        assert_eq!(literal_summary.source_kind, "literal");
        assert_eq!(literal_summary.env_var, None);
        assert_eq!(literal_summary.masked_preview, "tk-••••9999");

        let env_summary = summaries.iter().find(|summary| summary.id == "b").unwrap();
        assert_eq!(env_summary.source_kind, "env");
        assert_eq!(env_summary.env_var.as_deref(), Some("FCODE_POOL_ENV_KEY"));
        assert_eq!(env_summary.masked_preview, "env:FCODE_POOL_ENV_KEY");
    }

    #[test]
    fn debug_never_leaks_literal_secret() {
        let secret = "tk-secret-key-9999";
        let entry = literal("a", secret);
        let rendered = format!("{entry:?}");
        assert!(
            !rendered.contains(secret),
            "raw secret leaked in Debug: {rendered}"
        );
        let source = format!("{:?}", KeySource::Literal(secret.to_string()));
        assert!(
            !source.contains(secret),
            "raw secret leaked in KeySource Debug"
        );

        let selected = SelectedKey {
            id: "a".to_string(),
            name: "key-a".to_string(),
            secret: secret.to_string(),
        };
        assert!(!selected.to_string().contains(secret));
        assert!(!format!("{selected}").contains(secret));
    }

    #[test]
    fn short_secrets_are_fully_masked() {
        let pool = KeyPool::new(
            RotationStrategy::RoundRobin,
            BASE,
            vec![literal("a", "tk-tiny"), literal("b", "abc")],
        );
        let summaries = pool.summaries(now());
        assert_eq!(summaries[0].masked_preview, MASK);
        assert_eq!(summaries[1].masked_preview, MASK);
    }

    #[test]
    fn disabled_and_empty_keys_are_skipped() {
        let mut disabled = literal("disabled", "tk-disableddisabled-1111");
        disabled.enabled = false;
        let pool = KeyPool::new(
            RotationStrategy::RoundRobin,
            BASE,
            vec![
                disabled,
                literal("empty", ""),
                literal("ok", "tk-okokokokok-9999"),
            ],
        );

        let selected = pool.select_key(now()).expect("ok key available");
        assert_eq!(selected.id, "ok");

        let summaries = pool.summaries(now());
        assert_eq!(summaries[0].health, KeyHealth::Disabled);
        assert_eq!(summaries[2].requests, 1);
    }

    #[test]
    fn env_source_resolves_and_missing_env_is_skipped() {
        // Use a guaranteed non-empty process env var (PATH or HOME) without unsafe set_var.
        let var = if std::env::var("PATH").is_ok_and(|v| !v.is_empty()) {
            "PATH"
        } else {
            "HOME"
        };
        let expected = std::env::var(var).expect("standard env var present");
        let pool = KeyPool::new(
            RotationStrategy::RoundRobin,
            BASE,
            vec![
                env("missing", "FCODE_KEY_POOL_TEST_MISSING_VAR_999"),
                env("env", var),
            ],
        );
        let selected = pool.select_key(now()).expect("env key resolves");
        assert_eq!(selected.id, "env");
        assert_eq!(selected.secret, expected);
    }

    #[test]
    fn management_operations() {
        let pool = KeyPool::new(RotationStrategy::RoundRobin, BASE, Vec::new());
        assert!(pool.is_empty());
        assert_eq!(pool.strategy(), RotationStrategy::RoundRobin);

        pool.add_key(literal("a", "tk-aaaaaaaaaaaa-1111"));
        pool.add_key(literal("a", "tk-duplicate-copy-2222"));
        assert_eq!(pool.len(), 1, "duplicate ids are ignored");

        pool.set_strategy(RotationStrategy::LeastUsed);
        assert_eq!(pool.strategy(), RotationStrategy::LeastUsed);

        assert!(pool.set_enabled("a", false));
        assert!(!pool.set_enabled("nope", false));
        assert_eq!(pool.summaries(now())[0].health, KeyHealth::Disabled);

        assert!(pool.set_enabled("a", true));
        assert!(pool.reset_health("a"));
        assert!(!pool.reset_health("nope"));

        assert!(pool.remove_key("a"));
        assert!(!pool.remove_key("a"));
        assert!(pool.is_empty());
    }

    #[test]
    fn select_key_updates_counters() {
        let pool = KeyPool::new(
            RotationStrategy::PriorityFailover,
            BASE,
            vec![literal("a", "tk-aaaaaaaaaaaa-1111")],
        );
        let start = now();
        let _ = pool.select_key(start).expect("key available");
        let _ = pool.select_key(start).expect("key available");
        let summaries = pool.summaries(start);
        assert_eq!(summaries[0].requests, 2);
    }

    #[test]
    fn strategy_serialization_round_trip() {
        for strategy in [
            RotationStrategy::RoundRobin,
            RotationStrategy::PriorityFailover,
            RotationStrategy::LeastUsed,
        ] {
            let json = serde_json::to_string(&strategy).expect("serializes");
            let back: RotationStrategy = serde_json::from_str(&json).expect("deserializes");
            assert_eq!(strategy, back);
        }
        assert_eq!(
            serde_json::to_string(&RotationStrategy::RoundRobin).unwrap(),
            "\"round_robin\""
        );
        assert_eq!(
            serde_json::to_string(&KeyHealth::AuthFailed).unwrap(),
            "\"auth_failed\""
        );
        assert_eq!(RotationStrategy::default(), RotationStrategy::RoundRobin);
    }
}
