// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

pub mod case;
pub mod context;
pub mod mock;
pub mod report;
pub mod runner;

pub use runner::{BehavioralOptions, CommandOutcome, run_behavioral, run_regrade};

#[cfg(test)]
mod tests;
