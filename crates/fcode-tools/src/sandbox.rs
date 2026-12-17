// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Operating-system sandbox selection.
//!
//! Linux uses Landlock to restrict filesystem writes to the workspace and
//! read-only system roots. Sandboxing is irreversible for the calling process,
//! so callers apply it to a worker/child, never to the daemon process. Windows
//! AppContainer and macOS Seatbelt are explicit boundaries; unsupported hosts
//! fail closed.

use std::path::PathBuf;

use crate::error::ToolsError;

/// Which OS mechanism was applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxKind {
    /// Linux Landlock.
    Landlock,
    /// Windows AppContainer.
    AppContainer,
    /// macOS Seatbelt.
    Seatbelt,
}

/// Sandbox policy.
#[derive(Debug, Clone)]
pub struct SandboxPolicy {
    /// Writable workspace root.
    pub workspace: PathBuf,
    /// Read-only roots (typically language toolchains and system paths).
    pub read_only: Vec<PathBuf>,
    /// Allow outbound/inbound sockets.
    pub allow_network: bool,
}

impl SandboxPolicy {
    /// Build a default policy for a workspace.
    #[must_use]
    pub fn workspace(workspace: impl Into<PathBuf>) -> Self {
        Self {
            workspace: workspace.into(),
            read_only: default_read_only_roots(),
            allow_network: true,
        }
    }
}

fn default_read_only_roots() -> Vec<PathBuf> {
    let mut roots = [
        "/bin", "/usr", "/lib", "/lib64", "/etc", "/sys", "/run", "/opt",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect::<Vec<_>>();
    // Device nodes and toolchain caches are allowlisted individually. In
    // particular, /proc is not mounted into the sandbox (it exposes another
    // process's environment), and the cargo/git config roots are not exposed
    // wholesale because they can contain registry or URL credentials.
    for device in [
        "/dev/urandom",
        "/dev/random",
        "/dev/zero",
        "/dev/full",
        "/dev/tty",
    ] {
        let path = PathBuf::from(device);
        if path.exists() {
            roots.push(path);
        }
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for relative in [
            ".cargo/bin",
            ".cargo/registry",
            ".cargo/git/db",
            ".cargo/git/checkouts",
            ".rustup/settings.toml",
            ".rustup/toolchains",
            ".rustup/update-hashes",
        ] {
            let path = home.join(relative);
            if path.exists() {
                roots.push(path);
            }
        }
    }
    roots.into_iter().filter(|path| path.exists()).collect()
}

/// Apply the strongest available sandbox to the current process.
///
/// # Errors
///
/// Returns [`ToolsError::SandboxUnavailable`] when the host has no supported
/// mechanism and [`ToolsError::Sandbox`] when applying it fails.
pub fn apply(policy: &SandboxPolicy) -> Result<SandboxKind, ToolsError> {
    #[cfg(target_os = "linux")]
    {
        apply_landlock(policy)?;
        Ok(SandboxKind::Landlock)
    }
    #[cfg(target_os = "windows")]
    {
        let _ = policy;
        Err(ToolsError::SandboxUnavailable(
            "AppContainer requires a native Windows helper; use fcode-daemon sandbox host"
                .to_string(),
        ))
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = policy;
        Err(ToolsError::SandboxUnavailable(
            "Seatbelt sandbox is not available on this host".to_string(),
        ))
    }
}

#[cfg(target_os = "linux")]
fn apply_landlock(policy: &SandboxPolicy) -> Result<(), ToolsError> {
    use landlock::{
        ABI, Access, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetCreatedAttr,
        RulesetError, path_beneath_rules,
    };

    let abi = ABI::V5;
    let ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(abi))
        .map_err(|error: RulesetError| ToolsError::Sandbox(error.to_string()))?;
    let created = ruleset
        .create()
        .map_err(|error| ToolsError::SandboxUnavailable(error.to_string()))?;
    let created = created
        .add_rules(path_beneath_rules(
            [&policy.workspace],
            AccessFs::from_all(abi),
        ))
        .map_err(|error| ToolsError::Sandbox(error.to_string()))?;
    let created = created
        .add_rules(path_beneath_rules(
            policy.read_only.iter(),
            AccessFs::from_read(abi),
        ))
        .map_err(|error| ToolsError::Sandbox(error.to_string()))?;
    // Git and many language toolchains open /dev/null read-write. Grant that
    // one device path explicitly instead of widening all of /dev.
    if std::path::Path::new("/dev/null").exists() {
        let created = created
            .add_rules(path_beneath_rules(["/dev/null"], AccessFs::from_all(abi)))
            .map_err(|error| ToolsError::Sandbox(error.to_string()))?;
        created
            .restrict_self()
            .map_err(|error| ToolsError::SandboxUnavailable(error.to_string()))?;
        return Ok(());
    }
    created
        .restrict_self()
        .map_err(|error| ToolsError::SandboxUnavailable(error.to_string()))?;
    Ok(())
}

/// Whether a Landlock ruleset can be created on this kernel without applying it.
#[must_use]
pub fn landlock_supported() -> bool {
    #[cfg(target_os = "linux")]
    {
        use landlock::{ABI, Access, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr};
        let ruleset = Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .handle_access(AccessFs::from_all(ABI::V5));
        let Ok(ruleset) = ruleset else {
            return false;
        };
        ruleset.create().is_ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}
