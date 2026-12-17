// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Credential-free native MCP presets.
//!
//! Each preset is a deliberately small, workspace-scoped capability surface.
//! No preset reads provider credentials, opens a proxy, or executes an arbitrary
//! shell command. Operators can run one with `fcode mcp --preset <name>` or
//! `fcode-mcp --preset <name>`.

use std::str::FromStr;

/// One native MCP preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// Anchored read, edit, search, and policy tools.
    Filesystem,
    /// Read-only git status/diff plus managed worktrees.
    Git,
    /// Workspace-local CoALA memory.
    Memory,
    /// SSRF-guarded public HTTPS fetch.
    Web,
    /// Workspace and toolchain diagnostics.
    Diagnostics,
    /// Embedded fcode documentation and configuration reference.
    Docs,
}

impl Preset {
    /// Stable CLI name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Filesystem => "fcode-filesystem",
            Self::Git => "fcode-git",
            Self::Memory => "fcode-memory",
            Self::Web => "fcode-web",
            Self::Diagnostics => "fcode-diagnostics",
            Self::Docs => "fcode-docs",
        }
    }

    /// All presets in documentation order.
    #[must_use]
    pub const fn all() -> [Self; 6] {
        [
            Self::Filesystem,
            Self::Git,
            Self::Memory,
            Self::Web,
            Self::Diagnostics,
            Self::Docs,
        ]
    }

    /// One-line description.
    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Filesystem => "workspace files: anchored read, edit, search, policy",
            Self::Git => "git status, diff, and managed worktrees",
            Self::Memory => "workspace-local CoALA memory in .fcode/memory.jsonl",
            Self::Web => "public HTTPS fetch through the SSRF guard",
            Self::Diagnostics => "workspace and toolchain diagnostics",
            Self::Docs => {
                "embedded fcode documentation, config schemas, CLI reference, and recipes"
            }
        }
    }
}

impl std::fmt::Display for Preset {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for Preset {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let normalized = value.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "filesystem" | "fcode-filesystem" => Ok(Self::Filesystem),
            "git" | "fcode-git" => Ok(Self::Git),
            "memory" | "fcode-memory" => Ok(Self::Memory),
            "web" | "fcode-web" => Ok(Self::Web),
            "diagnostics" | "fcode-diagnostics" => Ok(Self::Diagnostics),
            "docs" | "fcode-docs" => Ok(Self::Docs),
            other => Err(format!(
                "unknown MCP preset `{other}`; use fcode-filesystem, fcode-git, fcode-memory, fcode-web, fcode-diagnostics, or fcode-docs"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_round_trips_and_is_distinct() {
        let mut names = std::collections::BTreeSet::new();
        for preset in Preset::all() {
            assert_eq!(preset.as_str().parse::<Preset>(), Ok(preset));
            assert!(names.insert(preset.as_str()));
            assert!(!preset.description().is_empty());
        }
        assert_eq!("docs".parse::<Preset>(), Ok(Preset::Docs));
        assert_eq!("fcode-docs".parse::<Preset>(), Ok(Preset::Docs));
        assert!("fcode-everything".parse::<Preset>().is_err());
    }
}
