// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Session verification checks, bounded outcomes, and status types.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Maximum number of verification checks stored on one session.
pub const MAX_VERIFICATION_CHECKS: usize = 8;
/// Default per-check timeout in milliseconds.
pub const DEFAULT_VERIFICATION_TIMEOUT_MS: u64 = 120_000;
/// Smallest accepted per-check timeout in milliseconds.
pub const MIN_VERIFICATION_TIMEOUT_MS: u64 = 1_000;
/// Largest accepted per-check timeout in milliseconds.
pub const MAX_VERIFICATION_TIMEOUT_MS: u64 = 300_000;
/// Default bounded output bytes retained per check.
pub const DEFAULT_VERIFICATION_OUTPUT_CAP: usize = 8 * 1024;
/// Smallest accepted per-check output cap in bytes.
pub const MIN_VERIFICATION_OUTPUT_CAP: usize = 256;
/// Largest accepted per-check output cap in bytes.
pub const MAX_VERIFICATION_OUTPUT_CAP: usize = 32 * 1024;
/// Default number of model retry attempts after a failed check run.
pub const DEFAULT_VERIFICATION_MAX_RETRIES: u32 = 2;
/// Largest accepted retry budget.
pub const MAX_VERIFICATION_MAX_RETRIES: u32 = 5;

/// One configured session verification check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerificationCheckSpec {
    /// Short human-readable check name.
    pub name: String,
    /// Bare program name passed to the workspace-scoped runner.
    pub program: String,
    /// Program arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Optional per-check timeout override in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Optional per-check bounded output cap in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_cap: Option<usize>,
}

/// Outcome of one verification check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VerificationCheckResult {
    /// Check name from the configured spec.
    pub name: String,
    /// Program that was executed.
    pub program: String,
    /// Arguments passed to the program.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Whether the check exited successfully within its bounds.
    pub passed: bool,
    /// Process exit code when one was observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
    /// Whether the per-check timeout ended the process.
    #[serde(default)]
    pub timed_out: bool,
    /// Bounded combined output captured from the check.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub output: String,
}

/// Verification state of the latest completed turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatus {
    /// No checks were configured or no turn has completed verification yet.
    #[default]
    NotChecked,
    /// Every configured check passed on the latest attempt.
    Passed,
    /// At least one check failed after the retry budget was exhausted.
    Failed,
}

impl VerificationStatus {
    /// Stable wire/display token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotChecked => "not_checked",
            Self::Passed => "passed",
            Self::Failed => "failed",
        }
    }

    /// Human-readable label with a space for the not-checked state.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::NotChecked => "not checked",
            Self::Passed => "passed",
            Self::Failed => "failed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_wire_names_are_explicit_and_default_is_not_checked() {
        assert_eq!(
            VerificationStatus::default(),
            VerificationStatus::NotChecked
        );
        assert_eq!(
            serde_json::to_string(&VerificationStatus::NotChecked).expect("serialize"),
            "\"not_checked\""
        );
        assert_eq!(VerificationStatus::NotChecked.as_str(), "not_checked");
        assert_eq!(VerificationStatus::NotChecked.label(), "not checked");
        assert_ne!(VerificationStatus::NotChecked, VerificationStatus::Passed);
    }

    #[test]
    fn check_spec_accepts_legacy_minimal_command() {
        let spec: VerificationCheckSpec =
            serde_json::from_str(r#"{"name":"tests","program":"cargo"}"#).expect("spec");
        assert!(spec.args.is_empty());
        assert_eq!(spec.timeout_ms, None);
        assert_eq!(spec.output_cap, None);
    }

    #[test]
    fn check_result_round_trips_bounded_fields() {
        let result = VerificationCheckResult {
            name: "tests".to_string(),
            program: "cargo".to_string(),
            args: vec!["test".to_string()],
            passed: false,
            exit_code: Some(101),
            duration_ms: 42,
            timed_out: false,
            output: "failed".to_string(),
        };
        let value = serde_json::to_value(&result).expect("serialize");
        let decoded: VerificationCheckResult = serde_json::from_value(value).expect("decode");
        assert_eq!(decoded, result);
    }
}
