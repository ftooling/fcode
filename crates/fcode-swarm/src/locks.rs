// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Logical file-lock and conflict bus shared by parallel swarm workers.
//!
//! Locks are keyed by repository-relative logical paths, so two workers editing
//! the same file in different git worktrees still collide. A conflicting worker
//! is failed rather than allowed to overwrite another worker's result.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use crate::event::AgentId;

/// Result of claiming one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockOutcome {
    /// The claim is now held by this agent.
    Acquired,
    /// Another agent already owns the claim.
    Conflict(AgentId),
}

/// In-process file claim registry.
#[derive(Debug, Clone, Default)]
pub struct FileLockBus {
    claims: Arc<Mutex<BTreeMap<String, AgentId>>>,
}

impl FileLockBus {
    /// Empty bus.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Claim a normalized logical path for one agent.
    pub fn touch(&self, path: impl Into<String>, agent: AgentId) -> LockOutcome {
        let path = normalize(&path.into());
        let mut claims = self
            .claims
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match claims.get(&path).copied() {
            Some(holder) if holder != agent => LockOutcome::Conflict(holder),
            Some(_) => LockOutcome::Acquired,
            None => {
                claims.insert(path, agent);
                LockOutcome::Acquired
            }
        }
    }

    /// Holder of a path, if any.
    #[must_use]
    pub fn holder(&self, path: &str) -> Option<AgentId> {
        self.claims
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&normalize(path))
            .copied()
    }

    /// Release every claim held by an agent.
    pub fn release_agent(&self, agent: AgentId) {
        let mut claims = self
            .claims
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        claims.retain(|_, holder| *holder != agent);
    }

    /// Number of active claims.
    #[must_use]
    pub fn len(&self) -> usize {
        self.claims
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// Whether no claims are held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn normalize(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut parts = Vec::new();
    for component in normalized.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_paths_collide_across_worktrees_and_are_released() {
        let bus = FileLockBus::new();
        let first = AgentId::new();
        let second = AgentId::new();
        assert_eq!(
            bus.touch("crates/a/src/lib.rs", first),
            LockOutcome::Acquired
        );
        assert_eq!(
            bus.touch("crates/a/src/lib.rs", second),
            LockOutcome::Conflict(first)
        );
        assert_eq!(
            bus.touch("./crates//a/src/../src/lib.rs", second),
            LockOutcome::Conflict(first)
        );
        bus.release_agent(first);
        assert_eq!(
            bus.touch("crates/a/src/lib.rs", second),
            LockOutcome::Acquired
        );
    }
}
