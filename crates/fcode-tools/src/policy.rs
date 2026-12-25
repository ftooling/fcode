// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Repository policy gate and AppContainer-safe path resolution.

use std::path::{Path, PathBuf};

use crate::error::ToolsError;

/// Filesystem access being requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Read-only.
    Read,
    /// Mutation.
    Write,
}

/// Workspace policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    root: PathBuf,
    allow_write: bool,
    allow_shell: bool,
}

impl Policy {
    /// Build a policy rooted at a canonical workspace path.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the root cannot be resolved.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, ToolsError> {
        // AppContainer can deny `canonicalize` on a path that exists but is not
        // readable yet; the shared resolver falls back to `absolute` and
        // reconstructs missing leaf components from the deepest existing
        // ancestor.
        let root = resolve_path(root.as_ref())?;
        Ok(Self {
            root,
            allow_write: true,
            allow_shell: false,
        })
    }

    /// Enable or disable writes.
    #[must_use]
    pub fn with_write(mut self, allow: bool) -> Self {
        self.allow_write = allow;
        self
    }

    /// Enable or disable shell execution.
    #[must_use]
    pub fn with_shell(mut self, allow: bool) -> Self {
        self.allow_shell = allow;
        self
    }

    /// Canonical workspace root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Authorize a filesystem path.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::PolicyDenied`] for escapes or disabled writes.
    pub fn authorize_path(
        &self,
        path: impl AsRef<Path>,
        access: Access,
    ) -> Result<PathBuf, ToolsError> {
        if access == Access::Write && !self.allow_write {
            return Err(ToolsError::PolicyDenied("writes are disabled".to_string()));
        }
        let resolved = resolve_path(path.as_ref())?;
        let normalized = normalize_under_root(&self.root, &resolved).ok_or_else(|| {
            ToolsError::PolicyDenied(format!(
                "{} escapes {}",
                resolved.display(),
                self.root.display()
            ))
        })?;
        Ok(normalized)
    }

    /// Authorize shell execution.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::PolicyDenied`] when shell is disabled or a
    /// dangerous command is requested.
    pub fn authorize_command(&self, program: &str, args: &[&str]) -> Result<(), ToolsError> {
        self.authorize_command_with_approval(program, args, false)
    }

    /// Authorize shell execution with the interactive approval signal.
    ///
    /// `approved` is true only after a human approved this exact invocation
    /// through the engine approval gate (or granted session approval). It
    /// permits the interactive Python interpreters to run inside the existing
    /// OS sandbox without widening the default raw allowlist. Shell wrappers,
    /// network fetchers, destructive patterns, and the operator allowlist
    /// boundary remain unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::PolicyDenied`] when shell is disabled or a
    /// command is outside the allowlist.
    pub fn authorize_command_with_approval(
        &self,
        program: &str,
        args: &[&str],
        approved: bool,
    ) -> Result<(), ToolsError> {
        if !self.allow_shell {
            return Err(ToolsError::PolicyDenied("shell is disabled".to_string()));
        }
        // A bounded allowlist, not a denylist. Bare program names only, so a
        // workspace binary or an absolute path cannot masquerade as a trusted
        // tool. Operators can extend the list explicitly with
        // FCODE_SHELL_ALLOWLIST (comma separated).
        if program.is_empty()
            || program.contains('/')
            || program.contains('\\')
            || program.starts_with('.')
        {
            return Err(ToolsError::PolicyDenied(format!(
                "command `{program}` must be a bare allowlisted program name"
            )));
        }
        let default_allowed = [
            "cargo",
            "rustc",
            "rustfmt",
            "clippy-driver",
            "git",
            "gh",
            "just",
            "make",
            "cmake",
            "ninja",
            "ls",
            "pwd",
            "cat",
            "head",
            "tail",
            "wc",
            "od",
            "grep",
            "rg",
            "find",
            "diff",
            "echo",
            "printf",
            "true",
            "false",
            "test",
            "pnpm",
            "npm",
            "tsc",
            "vite",
            "pytest",
            "go",
            "sqlite3",
        ];
        let extra = std::env::var("FCODE_SHELL_ALLOWLIST")
            .ok()
            .map(|value| {
                value
                    .split(',')
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let explicitly_allowlisted = extra.iter().any(|name| name == program);
        let default_allowed_name = default_allowed
            .iter()
            .any(|name| program.eq_ignore_ascii_case(name));
        let interactive_approved =
            approved && matches!(program.to_ascii_lowercase().as_str(), "python" | "python3");
        if !default_allowed_name && !explicitly_allowlisted && !interactive_approved {
            return Err(ToolsError::PolicyDenied(format!(
                "command `{program}` is not on the shell allowlist"
            )));
        }
        let dangerous = [
            "sudo",
            "shutdown",
            "reboot",
            "mkfs",
            "format",
            "fdisk",
            "diskpart",
            "bash",
            "sh",
            "zsh",
            "cmd",
            "powershell",
            "pwsh",
            "python",
            "python3",
            "perl",
            "ruby",
            "php",
            "curl",
            "wget",
        ];
        if dangerous
            .iter()
            .any(|name| program.eq_ignore_ascii_case(name))
            && !interactive_approved
            && !explicitly_allowlisted
        {
            return Err(ToolsError::PolicyDenied(format!(
                "command `{program}` is denied"
            )));
        }
        let joined = format!("{program} {}", args.join(" "));
        if joined.contains("rm -rf /") || joined.contains("git reset --hard") {
            return Err(ToolsError::PolicyDenied(
                "destructive command is denied".to_string(),
            ));
        }
        Ok(())
    }
}

/// Resolve a path with the AppContainer-safe fallback.
///
/// Existing paths are canonicalized (so symlink escapes are visible). Missing
/// paths reuse the deepest existing ancestor and append the remaining
/// components; the final base case uses exactly
/// `canonicalize().or_else(|_| std::path::absolute(&p))`.
///
/// # Errors
///
/// Returns an I/O error when neither resolution strategy works.
pub fn resolve_path(path: &Path) -> Result<PathBuf, ToolsError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => {
            // The path exists (possibly as a symlink). A canonicalization
            // failure here is a permission or reparse-point failure; fail
            // closed instead of degrading to an unresolved lexical path.
            return std::fs::canonicalize(path).map_err(|_| {
                ToolsError::PolicyDenied(format!(
                    "cannot canonically resolve existing path {}",
                    path.display()
                ))
            });
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(ToolsError::Io(error)),
    }
    if let Some(parent) = path.parent()
        && let Some(name) = path.file_name()
    {
        if name == ".." || name == "." {
            return normalize_lexical(path);
        }
        let parent = resolve_path(parent)?;
        return Ok(parent.join(name));
    }
    normalize_lexical(path)
}

fn normalize_lexical(path: &Path) -> Result<PathBuf, ToolsError> {
    let absolute = std::path::absolute(path)?;
    let mut stack: Vec<std::ffi::OsString> = Vec::new();
    let mut prefix = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {
                prefix.push(component.as_os_str());
            }
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if stack.pop().is_none() {
                    return Err(ToolsError::PolicyDenied(format!(
                        "{} escapes the filesystem root",
                        path.display()
                    )));
                }
            }
            std::path::Component::Normal(value) => stack.push(value.to_os_string()),
        }
    }
    let mut normalized = prefix;
    for value in stack {
        normalized.push(value);
    }
    Ok(normalized)
}

fn normalize_under_root(root: &Path, resolved: &Path) -> Option<PathBuf> {
    let relative = resolved.strip_prefix(root).ok()?;
    let mut stack: Vec<std::ffi::OsString> = Vec::new();
    for component in relative.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                stack.pop()?;
            }
            std::path::Component::Normal(value) => stack.push(value.to_os_string()),
            std::path::Component::Prefix(_) | std::path::Component::RootDir => return None,
        }
    }
    let mut normalized = root.to_path_buf();
    for value in stack {
        normalized.push(value);
    }
    Some(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_inside_the_root_are_allowed_and_escapes_are_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("src")).expect("src");
        std::fs::write(dir.path().join("src/main.rs"), "hi").expect("file");
        let policy = Policy::new(dir.path()).expect("policy");
        policy
            .authorize_path(dir.path().join("src/main.rs"), Access::Read)
            .expect("inside");
        policy
            .authorize_path(dir.path().join("src/new.rs"), Access::Write)
            .expect("new inside");

        let missing = dir.path().join("new/workspace/root");
        let policy = Policy::new(&missing).expect("missing root resolves absolutely");
        assert!(policy.root().is_absolute());
        assert!(policy.root().ends_with("new/workspace/root"));

        let outside = dir.path().parent().expect("parent").join("outside.txt");
        assert!(matches!(
            policy.authorize_path(outside, Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));
        assert!(matches!(
            policy.authorize_path(dir.path().join("..").join("escape"), Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn writes_and_shell_can_be_disabled_and_dangerous_commands_denied() {
        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Policy::new(dir.path()).expect("policy").with_write(false);
        assert!(matches!(
            policy.authorize_path(dir.path().join("new"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
        assert!(matches!(
            policy.authorize_command("echo", &["hello"]),
            Err(ToolsError::PolicyDenied(_))
        ));

        let shell = policy.with_shell(true);
        shell.authorize_command("cargo", &["test"]).expect("cargo");
        shell
            .authorize_command("gh", &["pr", "status"])
            .expect("gh is allowlisted for remote project workflows");
        assert!(matches!(
            shell.authorize_command("sudo", &["rm", "-rf", "/"]),
            Err(ToolsError::PolicyDenied(_))
        ));
        assert!(matches!(
            shell.authorize_command("bash", &["-c", "id"]),
            Err(ToolsError::PolicyDenied(_))
        ));
        assert!(matches!(
            shell.authorize_command("./cargo", &["test"]),
            Err(ToolsError::PolicyDenied(_))
        ));
        assert!(matches!(
            shell.authorize_command("curl", &["https://example.com"]),
            Err(ToolsError::PolicyDenied(_))
        ));
        // Interactive approval permits only the Python dev interpreters; the
        // default unapproved policy still denies them.
        assert!(matches!(
            shell.authorize_command("python3", &["-V"]),
            Err(ToolsError::PolicyDenied(_))
        ));
        shell
            .authorize_command_with_approval("python3", &["-V"], true)
            .expect("approved python3 runs inside the sandbox");
        assert!(matches!(
            shell.authorize_command_with_approval("bash", &["-c", "id"], true),
            Err(ToolsError::PolicyDenied(_))
        ));
        assert!(matches!(
            shell.authorize_command_with_approval("curl", &["https://example.com"], true),
            Err(ToolsError::PolicyDenied(_))
        ));
        assert!(matches!(
            shell.authorize_command_with_approval("git", &["reset", "--hard"], true),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn missing_intermediate_parent_cannot_escape_with_dotdot() {
        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Policy::new(dir.path()).expect("policy");
        let attack = dir.path().join("not-yet/../../outside.txt");
        let error = policy
            .authorize_path(attack, Access::Write)
            .expect_err("traversal must be rejected");
        assert!(matches!(error, ToolsError::PolicyDenied(_)));
        let attack = Path::new("not-yet/../../outside.txt");
        assert!(policy.authorize_path(attack, Access::Write).is_err());
    }

    #[test]
    fn broken_symlink_cannot_be_used_as_a_write_escape() {
        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().expect("tempdir");
            let policy = Policy::new(dir.path()).expect("policy");
            let link = dir.path().join("broken-link");
            std::os::unix::fs::symlink(dir.path().parent().unwrap().join("nope"), &link)
                .expect("symlink");
            assert!(policy.authorize_path(&link, Access::Write).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_is_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        let outside = tempfile::tempdir().expect("outside");
        std::fs::write(outside.path().join("secret.txt"), "secret").expect("secret");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).expect("symlink");
        let policy = Policy::new(dir.path()).expect("policy");
        assert!(matches!(
            policy.authorize_path(dir.path().join("link/secret.txt"), Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));
    }
}
