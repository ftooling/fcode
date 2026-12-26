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

/// Structured escalation request emitted when the OS sandbox denies access.
///
/// A denial can be escalated as a one-time approval or as a session-scoped
/// approval. Paths protected by the built-in hard deny set are a permanent
/// denial with no interactive escalation option.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EscalationRequest {
    /// User should be asked for one-time approval.
    OneTime {
        /// Operation that was denied.
        operation: String,
        /// Path that was denied.
        path: PathBuf,
        /// Suggested approval message.
        message: String,
    },
    /// User should be asked for session-scoped approval (valid for this session only).
    ScopedSession {
        /// Operation that was denied.
        operation: String,
        /// Path that was denied.
        path: PathBuf,
        /// Suggested approval message.
        message: String,
    },
    /// The denial is permanent and no escalation is available.
    PermanentDenial {
        /// Operation that was denied.
        operation: String,
        /// Path that was denied.
        path: PathBuf,
    },
}

impl EscalationRequest {
    /// Operation that was denied.
    #[must_use]
    pub fn operation(&self) -> &str {
        match self {
            Self::OneTime { operation, .. }
            | Self::ScopedSession { operation, .. }
            | Self::PermanentDenial { operation, .. } => operation,
        }
    }

    /// Path that was denied.
    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            Self::OneTime { path, .. }
            | Self::ScopedSession { path, .. }
            | Self::PermanentDenial { path, .. } => path,
        }
    }

    /// Suggested user-facing message when escalation is available.
    #[must_use]
    pub fn message(&self) -> Option<&str> {
        match self {
            Self::OneTime { message, .. } | Self::ScopedSession { message, .. } => Some(message),
            Self::PermanentDenial { .. } => None,
        }
    }

    /// Whether this denial can be escalated interactively.
    #[must_use]
    pub fn is_escalatable(&self) -> bool {
        !matches!(self, Self::PermanentDenial { .. })
    }

    /// Whether this request grants only a single operation.
    #[must_use]
    pub fn is_one_time(&self) -> bool {
        matches!(self, Self::OneTime { .. })
    }

    /// Whether this request is scoped to the current session.
    #[must_use]
    pub fn is_session_scoped(&self) -> bool {
        matches!(self, Self::ScopedSession { .. })
    }
}

impl fmt::Display for EscalationRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EscalationRequest::OneTime {
                operation,
                path,
                message,
            } => {
                write!(
                    formatter,
                    "one-time escalation requested for {operation} on {}: {message} (allow once only)",
                    path.display()
                )
            }
            EscalationRequest::ScopedSession {
                operation,
                path,
                message,
            } => {
                write!(
                    formatter,
                    "session escalation requested for {operation} on {}: {message} (allow for this session only)",
                    path.display()
                )
            }
            EscalationRequest::PermanentDenial { operation, path } => {
                write!(
                    formatter,
                    "permanent denial for {operation} on {}: protected path cannot be escalated",
                    path.display()
                )
            }
        }
    }
}

/// Build a structured escalation request for a sandbox denial.
///
/// Protected hard deny paths produce [`EscalationRequest::PermanentDenial`] so
/// the UI cannot offer an allow button for credential stores or key material.
/// Other workspace-adjacent denials are offered as session-scoped escalation,
/// with a one-time option available through [`escalate_denial_once`].
///
/// # Errors
///
/// Returns [`ToolsError::Sandbox`] when the operation description is empty.
pub fn escalate_denial(
    sandbox_kind: SandboxKind,
    operation: &str,
    path: &Path,
) -> Result<EscalationRequest, ToolsError> {
    let operation = operation.trim();
    if operation.is_empty() {
        return Err(ToolsError::Sandbox(
            "sandbox escalation needs an operation name".to_string(),
        ));
    }
    if crate::policy::builtin_hard_deny_denies(path) {
        return Ok(EscalationRequest::PermanentDenial {
            operation: operation.to_string(),
            path: path.to_path_buf(),
        });
    }
    let message = format!(
        "{sandbox_kind} sandbox denied {operation} access to {}",
        path.display()
    );
    Ok(EscalationRequest::ScopedSession {
        operation: operation.to_string(),
        path: path.to_path_buf(),
        message,
    })
}

/// Build a one-time escalation request for a sandbox denial.
///
/// # Errors
///
/// Returns [`ToolsError::Sandbox`] when the operation description is empty.
pub fn escalate_denial_once(
    sandbox_kind: SandboxKind,
    operation: &str,
    path: &Path,
) -> Result<EscalationRequest, ToolsError> {
    let operation = operation.trim();
    if operation.is_empty() {
        return Err(ToolsError::Sandbox(
            "sandbox escalation needs an operation name".to_string(),
        ));
    }
    if crate::policy::builtin_hard_deny_denies(path) {
        return Ok(EscalationRequest::PermanentDenial {
            operation: operation.to_string(),
            path: path.to_path_buf(),
        });
    }
    let message = format!(
        "{sandbox_kind} sandbox denied {operation} access to {}",
        path.display()
    );
    Ok(EscalationRequest::OneTime {
        operation: operation.to_string(),
        path: path.to_path_buf(),
        message,
    })
}

/// Run a program inside the OS sandbox, surfacing an escalation request when
/// execution is denied.
///
/// On Linux this applies Landlock to the calling process before spawning the
/// child, exactly like [`apply`]. Callers must invoke it from a dedicated
/// worker or helper process, never from the long-lived daemon process.
///
/// # Errors
///
/// Returns [`ToolsError::SandboxUnavailable`] on unsupported hosts,
/// [`ToolsError::Sandbox`] when setup fails or the child is denied, and
/// [`ToolsError::Io`] when spawning fails for another reason.
pub fn run_with_escalation(
    policy: &SandboxPolicy,
    program: &str,
    args: &[String],
    cwd: &Path,
) -> Result<i32, ToolsError> {
    #[cfg(target_os = "linux")]
    {
        apply(policy)?;

        let mut command = std::process::Command::new(program);
        command.args(args).current_dir(cwd);
        match command.status() {
            Ok(status) => Ok(status.code().unwrap_or(1)),
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                let denial_path = args
                    .first()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| cwd.to_path_buf());
                let escalation = escalate_denial(SandboxKind::Landlock, program, &denial_path)?;
                Err(ToolsError::Sandbox(escalation.to_string()))
            }
            Err(error) => Err(ToolsError::Io(error)),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let mut command = seatbelt_command(policy, program, args)?;
        command.current_dir(cwd);
        match command.status() {
            Ok(status) => Ok(status.code().unwrap_or(1)),
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                let denial_path = args
                    .first()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| cwd.to_path_buf());
                let escalation = escalate_denial(SandboxKind::Seatbelt, program, &denial_path)?;
                Err(ToolsError::Sandbox(escalation.to_string()))
            }
            Err(error) => Err(ToolsError::Io(error)),
        }
    }
    #[cfg(target_os = "windows")]
    {
        run_windows_sandboxed(policy, program, args, cwd, &[])
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (policy, program, args, cwd);
        Err(ToolsError::SandboxUnavailable(
            "no operating-system sandbox is available on this host".to_string(),
        ))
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

    #[test]
    fn sandbox_denial_escalation_is_structured_and_blocked_for_hard_deny() {
        let workspace = tempfile::tempdir().expect("workspace");
        let allowed_path = workspace.path().join("generated/out.txt");
        let session = escalate_denial(SandboxKind::Landlock, "write", &allowed_path)
            .expect("session escalation");
        assert!(session.is_escalatable());
        assert!(session.is_session_scoped());
        assert!(!session.is_one_time());
        assert_eq!(session.operation(), "write");
        assert_eq!(session.path(), allowed_path.as_path());
        let message = session.message().expect("message");
        assert!(message.contains("Landlock"), "{message}");
        assert!(message.contains("write"), "{message}");
        let rendered = session.to_string();
        assert!(rendered.contains("session escalation"), "{rendered}");
        assert!(
            rendered.contains(&allowed_path.display().to_string()),
            "{rendered}"
        );

        let one_time = escalate_denial_once(SandboxKind::Seatbelt, "read", &allowed_path)
            .expect("one-time escalation");
        assert!(one_time.is_one_time());
        assert!(one_time.is_escalatable());

        let protected = Path::new("/tmp/keys/.ssh/id_rsa");
        let permanent = escalate_denial(SandboxKind::AppContainer, "read", protected)
            .expect("permanent denial");
        assert!(!permanent.is_escalatable());
        assert!(permanent.message().is_none());
        assert!(matches!(
            permanent,
            EscalationRequest::PermanentDenial { .. }
        ));
        assert!(permanent.to_string().contains("permanent denial"));

        let env_file = workspace.path().join(".env");
        assert!(matches!(
            escalate_denial(SandboxKind::Landlock, "read", &env_file),
            Ok(EscalationRequest::PermanentDenial { .. })
        ));
        assert!(escalate_denial(SandboxKind::Landlock, "  ", &allowed_path).is_err());
    }
}
