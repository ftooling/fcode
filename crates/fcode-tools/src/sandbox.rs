// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Operating-system sandbox selection.
//!
//! Linux uses Landlock to restrict filesystem writes to the workspace and
//! read-only system roots. Sandboxing is irreversible for the calling process,
//! so callers apply it to a worker/child, never to the daemon process. macOS
//! uses a Seatbelt profile executed through `/usr/bin/sandbox-exec`, and
//! Windows launches the child inside a per-workspace AppContainer profile
//! through the safe `fcode-winjob` FFI wrapper. Unsupported hosts fail closed.

use std::fmt;
use std::path::{Path, PathBuf};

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

impl fmt::Display for SandboxKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SandboxKind::Landlock => write!(f, "Landlock"),
            SandboxKind::AppContainer => write!(f, "AppContainer"),
            SandboxKind::Seatbelt => write!(f, "Seatbelt"),
        }
    }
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
    #[cfg(windows)]
    let mut roots = Vec::new();
    #[cfg(not(windows))]
    let mut roots = [
        "/bin", "/usr", "/lib", "/lib64", "/etc", "/sys", "/run", "/opt",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect::<Vec<_>>();
    #[cfg(windows)]
    {
        for key in ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(path) = std::env::var_os(key).map(PathBuf::from)
                && path.exists()
            {
                roots.push(path);
            }
        }
    }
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
    if let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
    {
        for relative in [
            ".cargo/bin",
            ".cargo/registry",
            ".cargo/git/db",
            ".cargo/git/checkouts",
            ".rustup",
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

fn sbpl_literal(path: &Path) -> Result<String, ToolsError> {
    let text = path.to_str().ok_or_else(|| {
        ToolsError::Sandbox(format!(
            "non-UTF-8 path cannot be represented in SBPL: {path:?}"
        ))
    })?;
    if text.is_empty()
        || text
            .chars()
            .any(|ch| matches!(ch, '"' | '\\' | '\n' | '\r' | '\0'))
    {
        return Err(ToolsError::Sandbox(
            "path contains characters forbidden in a Seatbelt profile literal".to_string(),
        ));
    }
    Ok(format!("\"{text}\""))
}

/// Build the macOS Seatbelt SBPL profile for `policy`.
///
/// Reads stay permissive for system toolchains, while writes are denied
/// globally and re-allowed only inside the workspace, the scoped
/// `.fcode-tmp` directory, and the standard null/terminal devices. Sensitive
/// credential and fcode config stores under `$HOME` are explicitly denied
/// last, because Seatbelt is last-match-wins. Outbound networking is denied
/// unless `policy.allow_network` is true.
///
/// # Errors
///
/// Returns [`ToolsError::Sandbox`] if the workspace or any sensitive/read-only
/// path cannot be canonicalized or encoded safely.
pub fn seatbelt_profile(policy: &SandboxPolicy) -> Result<String, ToolsError> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    build_seatbelt_profile(policy, home.as_deref())
}

fn build_seatbelt_profile(
    policy: &SandboxPolicy,
    home: Option<&Path>,
) -> Result<String, ToolsError> {
    let canonical_workspace = std::fs::canonicalize(&policy.workspace).map_err(|error| {
        ToolsError::Sandbox(format!(
            "cannot canonicalize workspace {}: {error}",
            policy.workspace.display()
        ))
    })?;
    let workspace = sbpl_literal(&canonical_workspace)?;
    let temp = sbpl_literal(&canonical_workspace.join(".fcode-tmp"))?;
    let mut profile = String::from("(version 1)\n(allow default)\n");
    if !policy.allow_network {
        profile.push_str("(deny network*)\n");
    }
    profile.push_str("(deny file-write*)\n");
    profile.push_str(&format!(
        "(allow file-write* (subpath {workspace}) (subpath {temp})"
    ));
    for device in [
        "/dev/null",
        "/dev/zero",
        "/dev/tty",
        "/dev/urandom",
        "/dev/random",
    ] {
        profile.push_str(&format!(" (literal \"{device}\")"));
    }
    profile.push_str(")\n");
    for root in &policy.read_only {
        if root.exists() && !canonical_workspace.starts_with(root) {
            let literal = sbpl_literal(root)?;
            profile.push_str(&format!("(allow file-read* (subpath {literal}))\n"));
        }
    }
    // Seatbelt evaluates rules in order with last match winning, so the
    // credential denies must stay after every allow rule.
    if let Some(home) = home {
        for relative in [
            ".ssh",
            ".aws",
            ".gnupg",
            ".config/fcode",
            ".config/fcode-dev",
            ".config/fcode-rc",
            ".git-credentials",
            ".npmrc",
            ".netrc",
            ".pypirc",
            ".kube",
            ".config/gh",
            ".docker",
        ] {
            let sensitive = home.join(relative);
            if canonical_workspace.starts_with(&sensitive) {
                continue;
            }
            let literal = sbpl_literal(&sensitive)?;
            profile.push_str(&format!("(deny file-read* (subpath {literal}))\n"));
        }
    }
    Ok(profile)
}

/// Build a command that runs `program` under `/usr/bin/sandbox-exec` with the
/// Seatbelt profile for `policy`.
///
/// # Errors
///
/// Returns [`ToolsError::Sandbox`] when the profile cannot be built.
pub fn seatbelt_command(
    policy: &SandboxPolicy,
    program: &str,
    args: &[String],
) -> Result<std::process::Command, ToolsError> {
    let profile = seatbelt_profile(policy)?;
    let mut command = std::process::Command::new("/usr/bin/sandbox-exec");
    command.arg("-p").arg(profile).arg(program).args(args);
    Ok(command)
}

/// Run a program inside a Windows AppContainer scoped to `policy`.
///
/// # Errors
///
/// Returns [`ToolsError::SandboxUnavailable`] on non-Windows hosts and
/// [`ToolsError::Sandbox`] when profile/ACL/process setup fails.
pub fn run_windows_sandboxed(
    policy: &SandboxPolicy,
    program: &str,
    args: &[String],
    cwd: &Path,
    extra_env: &[(&str, String)],
) -> Result<i32, ToolsError> {
    #[cfg(target_os = "windows")]
    {
        let temp = policy.workspace.join(".fcode-tmp");
        fcode_winjob::appcontainer::run(fcode_winjob::appcontainer::SandboxRequest {
            program,
            args,
            workspace: &policy.workspace,
            cwd,
            temp_dir: &temp,
            read_only: &policy.read_only,
            allow_network: policy.allow_network,
            extra_env,
        })
        .map_err(|error| ToolsError::Sandbox(error.to_string()))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (policy, program, args, cwd, extra_env);
        Err(ToolsError::SandboxUnavailable(
            "Windows AppContainer is only available on Windows".to_string(),
        ))
    }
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
            "AppContainer wraps the child via run_windows_sandboxed / fcode-daemon sandbox-exec"
                .to_string(),
        ))
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = policy;
        Err(ToolsError::SandboxUnavailable(
            "Seatbelt wraps the child via seatbelt_command / fcode-daemon sandbox-exec".to_string(),
        ))
    }
}

#[cfg(target_os = "linux")]
fn apply_landlock(policy: &SandboxPolicy) -> Result<(), ToolsError> {
    use landlock::{
        ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr,
        RulesetCreatedAttr, RulesetError, path_beneath_rules,
    };

    let abi = ABI::V5;
    let mut ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(abi))
        .map_err(|error: RulesetError| ToolsError::Sandbox(error.to_string()))?;
    if !policy.allow_network {
        ruleset = ruleset
            .handle_access(AccessNet::from_all(ABI::V4))
            .map_err(|error: RulesetError| ToolsError::Sandbox(error.to_string()))?;
    }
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

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
    use super::*;

    #[test]
    fn seatbelt_profile_restricts_writes_and_network() {
        let workspace = tempfile::tempdir().expect("workspace");
        let canonical = std::fs::canonicalize(workspace.path()).expect("canonical");
        let mut policy = SandboxPolicy::workspace(workspace.path());
        policy.allow_network = false;
        let profile = seatbelt_profile(&policy).expect("profile");
        assert!(profile.contains("(version 1)"));
        assert!(profile.contains("(deny file-write*)"));
        assert!(profile.contains(&format!(
            "(allow file-write* (subpath \"{}\")",
            canonical.display()
        )));
        assert!(profile.contains("(literal \"/dev/null\")"));
        assert!(profile.contains("(deny network*)"));
        policy.allow_network = true;
        let network_profile = seatbelt_profile(&policy).expect("profile");
        assert!(!network_profile.contains("(deny network*)"));
    }

    #[test]
    fn seatbelt_profile_applies_credential_denies_after_allows() {
        let workspace = tempfile::tempdir().expect("workspace");
        let home = tempfile::tempdir().expect("home");
        let mut policy = SandboxPolicy::workspace(workspace.path());
        policy.read_only.push(home.path().to_path_buf());
        let profile = build_seatbelt_profile(&policy, Some(home.path())).expect("profile");
        let last_allow = profile
            .rfind("(allow file-read*")
            .expect("read allow present");
        let last_deny = profile
            .rfind("(deny file-read* (subpath")
            .expect("credential deny present");
        assert!(last_deny > last_allow, "denies must follow allows");
        for expected in [
            ".ssh",
            ".aws",
            ".gnupg",
            ".config/fcode",
            ".git-credentials",
            ".npmrc",
            ".netrc",
            ".kube",
        ] {
            assert!(
                profile.contains(&format!("/{expected}\"")),
                "missing credential deny for {expected}: {profile}"
            );
        }
    }

    #[test]
    fn seatbelt_profile_rejects_unsafe_path_quotes() {
        let mut policy = SandboxPolicy::workspace("/tmp/bad\"path");
        policy.read_only.clear();
        assert!(matches!(
            seatbelt_profile(&policy),
            Err(ToolsError::Sandbox(_))
        ));
    }

    #[test]
    fn seatbelt_profile_fails_closed_for_unsafe_home() {
        let workspace = tempfile::tempdir().expect("workspace");
        let mut policy = SandboxPolicy::workspace(workspace.path());
        policy.read_only.clear();
        let bad_home = Path::new("/tmp/bad\"home");
        assert!(matches!(
            build_seatbelt_profile(&policy, Some(bad_home)),
            Err(ToolsError::Sandbox(_))
        ));
    }
}
