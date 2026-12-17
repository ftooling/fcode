// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Per-provider rate governor and circuit breaker.
//!
//! The governor is deterministic: callers pass the current `jiff::Timestamp`,
//! so unit tests never sleep. A successful acquisition returns a RAII permit
//! that releases the concurrency slot on drop.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Mutex, MutexGuard};

use crate::policy::ProviderId;

/// Sliding window used for request-rate accounting.
pub const RATE_WINDOW_SECS: u64 = 60;
/// Consecutive failures before the circuit opens.
pub const DEFAULT_FAILURE_THRESHOLD: u32 = 3;
/// How long the circuit stays open before a half-open probe.
pub const DEFAULT_OPEN_FOR_SECS: u64 = 30;

/// Per-provider limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimitPolicy {
    /// Requests allowed in a rolling minute.
    pub requests_per_minute: u32,
    /// Requests allowed in flight at once.
    pub max_concurrent: u32,
    /// Consecutive failures that open the circuit.
    pub failure_threshold: u32,
    /// Open duration in seconds.
    pub open_for_secs: u64,
}

impl RateLimitPolicy {
    /// The policy for a built-in provider.
    #[must_use]
    pub const fn for_provider(provider: &ProviderId) -> Self {
        match provider {
            ProviderId::Vultr => Self {
                requests_per_minute: 30,
                max_concurrent: 4,
                failure_threshold: DEFAULT_FAILURE_THRESHOLD,
                open_for_secs: DEFAULT_OPEN_FOR_SECS,
            },
            ProviderId::ArceHub | ProviderId::Xingchi => Self {
                requests_per_minute: 20,
                max_concurrent: 2,
                failure_threshold: DEFAULT_FAILURE_THRESHOLD,
                open_for_secs: DEFAULT_OPEN_FOR_SECS,
            },
            ProviderId::Custom(_) => Self {
                requests_per_minute: 10,
                max_concurrent: 2,
                failure_threshold: DEFAULT_FAILURE_THRESHOLD,
                open_for_secs: DEFAULT_OPEN_FOR_SECS,
            },
        }
    }
}

/// Circuit state exposed for diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BreakerStatus {
    /// Requests flow normally.
    Closed,
    /// Requests are rejected until the retry time.
    Open,
    /// One probe request is allowed.
    HalfOpen,
}

/// Why a request was not admitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GovernorError {
    /// The circuit is open; retry after the timestamp.
    CircuitOpen {
        /// Earliest retry time.
        retry_at: jiff::Timestamp,
    },
    /// The rolling-minute request budget is exhausted.
    RateLimited {
        /// Seconds until the oldest slot expires.
        retry_after_secs: u64,
    },
    /// The concurrency budget is exhausted.
    ConcurrencyLimited {
        /// Suggested retry delay in seconds.
        retry_after_secs: u64,
    },
}

impl fmt::Display for GovernorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CircuitOpen { retry_at } => {
                write!(f, "circuit open until {retry_at}")
            }
            Self::RateLimited { retry_after_secs } => {
                write!(f, "rate limited; retry in {retry_after_secs}s")
            }
            Self::ConcurrencyLimited { retry_after_secs } => {
                write!(f, "concurrency limited; retry in {retry_after_secs}s")
            }
        }
    }
}

impl std::error::Error for GovernorError {}

#[derive(Debug)]
enum Breaker {
    Closed { failures: u32 },
    Open { until: jiff::Timestamp },
    HalfOpen { probe_in_flight: bool },
}

#[derive(Debug)]
struct Inner {
    breaker: Breaker,
    timestamps: VecDeque<jiff::Timestamp>,
    in_flight: u32,
}

/// Per-provider admission controller.
#[derive(Debug)]
pub struct Governor {
    policy: RateLimitPolicy,
    inner: Mutex<Inner>,
}

impl Governor {
    /// Build a governor with the provider's default limits.
    #[must_use]
    pub fn for_provider(provider: &ProviderId) -> Self {
        Self::new(RateLimitPolicy::for_provider(provider))
    }

    /// Build a governor with explicit limits.
    #[must_use]
    pub fn new(policy: RateLimitPolicy) -> Self {
        Self {
            policy,
            inner: Mutex::new(Inner {
                breaker: Breaker::Closed { failures: 0 },
                timestamps: VecDeque::new(),
                in_flight: 0,
            }),
        }
    }

    /// Configured limits.
    #[must_use]
    pub const fn policy(&self) -> RateLimitPolicy {
        self.policy
    }

    /// Try to admit one request.
    ///
    /// # Errors
    ///
    /// Returns [`GovernorError`] when the circuit, rolling-minute budget, or
    /// concurrency budget rejects the request.
    pub fn acquire(&self, now: jiff::Timestamp) -> Result<Permit<'_>, GovernorError> {
        let mut inner = self.lock();
        let was_open_before = matches!(
            inner.breaker,
            Breaker::Open { .. } | Breaker::HalfOpen { .. }
        );
        if !allow(&mut inner.breaker, now) {
            let retry_at = match &inner.breaker {
                Breaker::Open { until } => *until,
                _ => now,
            };
            return Err(GovernorError::CircuitOpen { retry_at });
        }
        let is_half_open_probe = was_open_before
            && matches!(
                inner.breaker,
                Breaker::HalfOpen {
                    probe_in_flight: true
                }
            );
        while let Some(oldest) = inner.timestamps.front() {
            if now.duration_since(*oldest).as_secs() >= RATE_WINDOW_SECS as i64 {
                inner.timestamps.pop_front();
            } else {
                break;
            }
        }
        if inner.timestamps.len() >= self.policy.requests_per_minute as usize {
            let oldest = inner.timestamps.front().copied().unwrap_or(now);
            let elapsed = now.duration_since(oldest).as_secs().max(0);
            return Err(GovernorError::RateLimited {
                retry_after_secs: (RATE_WINDOW_SECS as i64 - elapsed).max(1) as u64,
            });
        }
        if inner.in_flight >= self.policy.max_concurrent {
            return Err(GovernorError::ConcurrencyLimited {
                retry_after_secs: 1,
            });
        }
        inner.timestamps.push_back(now);
        inner.in_flight += 1;
        Ok(Permit {
            governor: self,
            is_half_open_probe,
        })
    }

    /// Record a completed request.
    pub fn record_success(&self) {
        let mut inner = self.lock();
        inner.breaker = Breaker::Closed { failures: 0 };
    }

    /// Record a failed request, opening the circuit at the threshold.
    pub fn record_failure(&self, now: jiff::Timestamp) {
        let mut inner = self.lock();
        let next = match &inner.breaker {
            Breaker::Closed { failures } => {
                let failures = failures.saturating_add(1);
                if failures >= self.policy.failure_threshold {
                    Breaker::Open {
                        until: retry_at(now, self.policy.open_for_secs),
                    }
                } else {
                    Breaker::Closed { failures }
                }
            }
            Breaker::HalfOpen { .. } | Breaker::Open { .. } => Breaker::Open {
                until: retry_at(now, self.policy.open_for_secs),
            },
        };
        inner.breaker = next;
    }

    /// Record an explicit rate-limit response, honoring `Retry-After`.
    pub fn record_rate_limit(&self, now: jiff::Timestamp, retry_after_secs: Option<u64>) {
        let delay = retry_after_secs.unwrap_or(self.policy.open_for_secs).max(1);
        self.lock().breaker = Breaker::Open {
            until: retry_at(now, delay),
        };
    }

    /// Current circuit status.
    #[must_use]
    pub fn status(&self, now: jiff::Timestamp) -> BreakerStatus {
        match &self.lock().breaker {
            Breaker::Closed { .. } => BreakerStatus::Closed,
            Breaker::Open { until } if now >= *until => BreakerStatus::HalfOpen,
            Breaker::Open { .. } => BreakerStatus::Open,
            Breaker::HalfOpen { .. } => BreakerStatus::HalfOpen,
        }
    }

    /// In-flight request count.
    #[must_use]
    pub fn in_flight(&self) -> u32 {
        self.lock().in_flight
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// RAII concurrency permit.
#[derive(Debug)]
pub struct Permit<'a> {
    governor: &'a Governor,
    is_half_open_probe: bool,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut inner = self.governor.lock();
        inner.in_flight = inner.in_flight.saturating_sub(1);
        if self.is_half_open_probe
            && let Breaker::HalfOpen { probe_in_flight } = &mut inner.breaker
        {
            *probe_in_flight = false;
        }
    }
}

fn allow(breaker: &mut Breaker, now: jiff::Timestamp) -> bool {
    match breaker {
        Breaker::Closed { .. } => true,
        Breaker::Open { until } => {
            if now >= *until {
                *breaker = Breaker::HalfOpen {
                    probe_in_flight: true,
                };
                true
            } else {
                false
            }
        }
        Breaker::HalfOpen { probe_in_flight } => {
            if *probe_in_flight {
                false
            } else {
                *probe_in_flight = true;
                true
            }
        }
    }
}

fn retry_at(now: jiff::Timestamp, seconds: u64) -> jiff::Timestamp {
    now.checked_add(jiff::SignedDuration::from_secs(seconds.cast_signed()))
        .unwrap_or(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(seconds: i64) -> jiff::Timestamp {
        jiff::Timestamp::from_second(seconds).expect("timestamp")
    }

    const T0: i64 = 1_766_000_000;

    #[test]
    fn vultr_budget_is_thirty_per_minute_and_four_concurrent() {
        let governor = Governor::for_provider(&ProviderId::Vultr);
        assert_eq!(governor.policy().requests_per_minute, 30);
        assert_eq!(governor.policy().max_concurrent, 4);
        let mut permits = Vec::new();
        for _ in 0..4 {
            permits.push(governor.acquire(ts(T0)).expect("permit"));
        }
        assert!(matches!(
            governor.acquire(ts(T0)),
            Err(GovernorError::ConcurrencyLimited { .. })
        ));
        permits.clear();
        assert_eq!(governor.in_flight(), 0);
        let governor = Governor::for_provider(&ProviderId::Vultr);
        for _ in 0..30 {
            drop(governor.acquire(ts(T0)).expect("permit"));
        }
        assert!(matches!(
            governor.acquire(ts(T0 + 1)),
            Err(GovernorError::RateLimited {
                retry_after_secs: 59
            })
        ));
        governor
            .acquire(ts(T0 + RATE_WINDOW_SECS as i64))
            .expect("window expired");
    }

    #[test]
    fn circuit_opens_after_threshold_and_half_opens_after_the_delay() {
        let governor = Governor::for_provider(&ProviderId::Vultr);
        for _ in 0..DEFAULT_FAILURE_THRESHOLD {
            governor.record_failure(ts(T0));
        }
        assert_eq!(governor.status(ts(T0)), BreakerStatus::Open);
        assert!(matches!(
            governor.acquire(ts(T0 + 1)),
            Err(GovernorError::CircuitOpen { .. })
        ));
        assert_eq!(
            governor.status(ts(T0 + DEFAULT_OPEN_FOR_SECS as i64)),
            BreakerStatus::HalfOpen
        );
        let permit = governor
            .acquire(ts(T0 + DEFAULT_OPEN_FOR_SECS as i64))
            .expect("half-open probe");
        assert!(matches!(
            governor.acquire(ts(T0 + DEFAULT_OPEN_FOR_SECS as i64)),
            Err(GovernorError::CircuitOpen { .. })
        ));
        drop(permit);
        governor.record_success();
        assert_eq!(governor.status(ts(T0 + 100)), BreakerStatus::Closed);
    }

    #[test]
    fn failed_half_open_probe_reopens_the_circuit() {
        let governor = Governor::for_provider(&ProviderId::ArceHub);
        for _ in 0..DEFAULT_FAILURE_THRESHOLD {
            governor.record_failure(ts(T0));
        }
        let opened_at = ts(T0 + DEFAULT_OPEN_FOR_SECS as i64);
        let permit = governor.acquire(opened_at).expect("probe");
        drop(permit);
        governor.record_failure(opened_at);
        assert_eq!(governor.status(opened_at), BreakerStatus::Open);
        assert!(matches!(
            governor.acquire(opened_at + jiff::SignedDuration::from_secs(1)),
            Err(GovernorError::CircuitOpen { .. })
        ));
    }

    #[test]
    fn rate_limit_response_honors_retry_after() {
        let governor = Governor::for_provider(&ProviderId::Vultr);
        governor.record_rate_limit(ts(T0), Some(7));
        assert_eq!(governor.status(ts(T0 + 6)), BreakerStatus::Open);
        assert!(governor.acquire(ts(T0 + 7)).is_ok());
    }

    #[test]
    fn permit_drop_releases_the_concurrency_slot() {
        let governor = Governor::new(RateLimitPolicy {
            requests_per_minute: 10,
            max_concurrent: 1,
            failure_threshold: 3,
            open_for_secs: 30,
        });
        let permit = governor.acquire(ts(T0)).expect("permit");
        assert!(matches!(
            governor.acquire(ts(T0)),
            Err(GovernorError::ConcurrencyLimited { .. })
        ));
        drop(permit);
        governor.acquire(ts(T0)).expect("slot released");
    }

    #[test]
    fn aborted_half_open_probe_permit_does_not_latch_open_forever() {
        let governor = Governor::for_provider(&ProviderId::Vultr);
        for _ in 0..DEFAULT_FAILURE_THRESHOLD {
            governor.record_failure(ts(T0));
        }
        let probe_at = ts(T0 + DEFAULT_OPEN_FOR_SECS as i64);
        let permit = governor.acquire(probe_at).expect("first half-open probe");
        // Drop without recording success or failure (e.g. cancelled future)
        drop(permit);
        assert!(
            governor.acquire(probe_at).is_ok(),
            "half-open probe slot must unlock on permit drop"
        );
    }
}
