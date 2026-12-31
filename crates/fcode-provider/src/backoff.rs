// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Bounded exponential retry delays with jitter.
//!
//! The provider layer computes retry delays so every surface observes the same
//! growth curve, cap, and `Retry-After` override. Randomness is injectable so
//! tests can assert exact bounds without sleeping.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Default first-retry delay in milliseconds.
pub const DEFAULT_BASE_DELAY_MS: u64 = 500;
/// Default upper bound for computed retry delays in milliseconds.
pub const DEFAULT_MAX_DELAY_MS: u64 = 15_000;
/// Default relative jitter applied around the exponential delay.
pub const DEFAULT_JITTER_RATIO: f64 = 0.2;
/// Absolute upper bound for a provider `Retry-After` delay in milliseconds.
pub const MAX_RETRY_AFTER_MS: u64 = 60_000;
/// Absolute upper bound for a provider `Retry-After` delay in seconds.
pub const MAX_RETRY_AFTER_SECS: u64 = MAX_RETRY_AFTER_MS / 1_000;

/// Policy for bounded exponential retry delays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackoffPolicy {
    /// Base delay for the first retry, in milliseconds.
    pub base_delay_ms: u64,
    /// Absolute upper bound for computed delays, in milliseconds.
    pub max_delay_ms: u64,
    /// Fractional jitter applied around the capped exponential delay.
    pub jitter_ratio: f64,
}

impl Default for BackoffPolicy {
    fn default() -> Self {
        Self {
            base_delay_ms: DEFAULT_BASE_DELAY_MS,
            max_delay_ms: DEFAULT_MAX_DELAY_MS,
            jitter_ratio: DEFAULT_JITTER_RATIO,
        }
    }
}

impl BackoffPolicy {
    /// Build a custom policy. Values are clamped when used:
    /// `jitter_ratio` stays inside `0.0..=1.0`.
    #[must_use]
    pub const fn new(base_delay_ms: u64, max_delay_ms: u64, jitter_ratio: f64) -> Self {
        Self {
            base_delay_ms,
            max_delay_ms,
            jitter_ratio,
        }
    }

    /// Delay for one retry with an explicit jitter sample in `0.0..=1.0`.
    ///
    /// `retry` is one-based: `1` is the wait before the second attempt. A
    /// provider `Retry-After` value always wins and is returned without
    /// jitter, capped at [`MAX_RETRY_AFTER_MS`] so a hostile or buggy upstream
    /// cannot stall a turn indefinitely. Otherwise the exponential delay
    /// `base * 2^(retry - 1)` is capped at `max_delay_ms` and moved by up to
    /// `jitter_ratio` around that cap, never exceeding `max_delay_ms`.
    #[must_use]
    pub fn delay_ms(&self, retry: u32, retry_after_secs: Option<u64>, jitter_sample: f64) -> u64 {
        if let Some(seconds) = retry_after_secs {
            return seconds.saturating_mul(1_000).min(MAX_RETRY_AFTER_MS);
        }
        let retry = retry.max(1);
        let exponential = if retry >= 64 {
            u64::MAX
        } else {
            self.base_delay_ms.saturating_mul(1_u64 << (retry - 1))
        };
        let capped = exponential.min(self.max_delay_ms);
        let ratio = if self.jitter_ratio.is_finite() {
            self.jitter_ratio.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let sample = if jitter_sample.is_finite() {
            jitter_sample.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let factor = 1.0 + ratio * (2.0 * sample - 1.0);
        let jittered = (capped as f64 * factor).round();
        if !jittered.is_finite() || jittered <= 0.0 {
            return 0;
        }
        (jittered as u64).min(self.max_delay_ms)
    }

    /// Delay for one retry using a fresh random jitter sample.
    #[must_use]
    pub fn delay(&self, retry: u32, retry_after_secs: Option<u64>) -> u64 {
        self.delay_ms(retry, retry_after_secs, jitter_sample())
    }
}

/// Retry progress reported before the driver waits for the next attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryNotice {
    /// Upcoming attempt number, starting at 2 after the first failure.
    pub attempt: u32,
    /// Maximum attempts allowed for this request.
    pub max_attempts: u32,
    /// Wait before the upcoming attempt, in milliseconds.
    pub delay_ms: u64,
    /// Safe, credential-free reason for the retry.
    pub reason: String,
}

/// Optional callback receiving each retry notice.
pub type RetryObserver = Arc<dyn Fn(RetryNotice) + Send + Sync>;

/// Build a fresh jitter sample in `0.0..1.0`.
///
/// The source is a time and counter seeded xorshift, sufficient for spreading
/// retries without adding a dependency.
#[must_use]
pub fn jitter_sample() -> f64 {
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut state = nanos ^ sequence.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    if state == 0 {
        state = 0x2545_F491_4F6C_DD1D;
    }
    state ^= state >> 12;
    state ^= state << 25;
    state ^= state >> 27;
    let value = state.wrapping_mul(0x2545_F491_4F6C_DD1D);
    (value >> 11) as f64 / (1_u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_exponentially_and_caps_without_jitter() {
        let policy = BackoffPolicy::new(500, 3_000, 0.0);
        assert_eq!(policy.delay_ms(1, None, 0.5), 500);
        assert_eq!(policy.delay_ms(2, None, 0.5), 1_000);
        assert_eq!(policy.delay_ms(3, None, 0.5), 2_000);
        assert_eq!(policy.delay_ms(4, None, 0.5), 3_000);
        assert_eq!(policy.delay_ms(20, None, 0.5), 3_000);
    }

    #[test]
    fn jitter_stays_within_bounds_and_never_exceeds_the_cap() {
        let policy = BackoffPolicy::new(500, 1_000, 0.2);
        // First retry: 500 ms with +/-20% jitter gives 400..=600.
        assert_eq!(policy.delay_ms(1, None, 0.0), 400);
        assert_eq!(policy.delay_ms(1, None, 0.5), 500);
        assert_eq!(policy.delay_ms(1, None, 1.0), 600);
        // At the cap, jitter can lower the delay but never exceed the cap.
        assert_eq!(policy.delay_ms(4, None, 0.0), 800);
        assert_eq!(policy.delay_ms(4, None, 0.5), 1_000);
        assert_eq!(policy.delay_ms(4, None, 1.0), 1_000);
        for step in 0..100 {
            let sample = f64::from(step) / 99.0;
            let delay = policy.delay_ms(3, None, sample);
            assert!((800..=1_000).contains(&delay), "delay {delay}");
        }
    }

    #[test]
    fn retry_after_overrides_backoff_and_jitter() {
        let policy = BackoffPolicy::new(500, 1_000, 0.2);
        assert_eq!(policy.delay_ms(1, Some(7), 0.0), 7_000);
        assert_eq!(policy.delay_ms(4, Some(7), 1.0), 7_000);
        assert_eq!(policy.delay_ms(1, Some(0), 0.5), 0);
        assert_eq!(policy.delay_ms(1, Some(u64::MAX), 0.5), MAX_RETRY_AFTER_MS);
    }

    #[test]
    fn hostile_retry_after_is_capped() {
        let policy = BackoffPolicy::default();
        assert_eq!(policy.delay_ms(1, Some(60), 0.5), MAX_RETRY_AFTER_MS);
        assert_eq!(policy.delay_ms(1, Some(61), 0.5), MAX_RETRY_AFTER_MS);
        assert_eq!(
            policy.delay_ms(1, Some(86_400), 0.5),
            MAX_RETRY_AFTER_MS,
            "a day-long Retry-After must not stall a turn"
        );
        assert_eq!(MAX_RETRY_AFTER_SECS, 60);
    }

    #[test]
    fn sampled_jitter_is_bounded_and_varies() {
        let samples: Vec<f64> = (0..16).map(|_| jitter_sample()).collect();
        assert!(samples.iter().all(|sample| (0.0..1.0).contains(sample)));
        assert!(samples.windows(2).any(|pair| pair[0] != pair[1]));
    }
}
