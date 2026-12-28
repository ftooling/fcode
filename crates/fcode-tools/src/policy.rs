// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Repository policy gate and AppContainer-safe path resolution.
//!
//! A workspace may persist repo-scoped rules in `.fcode/policy.toml`. Repository
//! policy is untrusted workspace content: it may only tighten the boundary by
//! adding workspace-relative hard deny patterns and restricting writes to
//! workspace paths. It can never widen path access, remove built-in hard deny
//! patterns, or self-grant shell command execution beyond the built-in and
//! operator allowlists and explicit interactive approval. Hard deny paths are
//! always enforced first and cannot be removed or overridden by repository
//! policy, allowlist entries, symlinks, or parent traversal. An allowed shell
//! command can still read a hard-denied file inside the workspace, and a hard
//! link to a denied file is not detected.

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::ToolsError;

/// Filesystem access being requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Read-only.
    Read,
    /// Mutation.
    Write,
}

/// Repository policy allowlist entry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AllowlistEntry {
    /// Path glob relative to the workspace root, or a command name when
    /// `allow_shell` is set.
    pub pattern: PathBuf,
    /// Whether this entry allows write access.
    pub allow_write: bool,
    /// Whether this entry requests shell command allowlisting. Repository
    /// policy files cannot grant shell execution, so entries loaded from disk
    /// with this flag are discarded.
    pub allow_shell: bool,
}

impl AllowlistEntry {
    /// Build a path allowlist entry.
    #[must_use]
    pub fn path(pattern: impl Into<PathBuf>, allow_write: bool) -> Self {
        Self {
            pattern: pattern.into(),
            allow_write,
            allow_shell: false,
        }
    }

    /// Build a command allowlist entry.
    ///
    /// Repository policy files cannot grant shell commands; shell execution is
    /// restricted to the built-in allowlist and explicit operator configuration
    /// (`FCODE_SHELL_ALLOWLIST` or interactive approval).
    #[must_use]
    pub fn command(command: impl Into<PathBuf>) -> Self {
        Self {
            pattern: command.into(),
            allow_write: false,
            allow_shell: true,
        }
    }
}

/// Hard deny patterns that cannot be overridden by any allowlist entry.
///
/// Patterns support `~` expansion, absolute paths, workspace-relative paths,
/// path components at any depth, and `*`/`?`/`**` globs. Matching is case
/// insensitive so a differently cased credential path on a case-insensitive
/// filesystem cannot bypass the check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardDenySet {
    patterns: BTreeSet<PathBuf>,
    root: Option<PathBuf>,
}

impl HardDenySet {
    /// Default sensitive paths that are always enforced.
    #[must_use]
    pub fn builtin() -> Self {
        let patterns = [
            "~/.ssh",
            "~/.aws",
            "~/.gnupg",
            "~/.kube",
            "~/.docker",
            "~/Library/Keychains",
            "~/.config/gh",
            "~/.config/fcode",
            "~/.config/fcode-dev",
            "~/.config/fcode-rc",
            "~/.config/password-store",
            "~/.password-store",
            "~/.secrets",
            "~/.git-credentials",
            "~/.npmrc",
            "~/.netrc",
            "~/.pypirc",
            ".env*",
            "*.env",
            "*.env.*",
            ".git",
            ".fcode",
            "*.pem",
            "*.key",
            "*.ppk",
            "*.p12",
            "*.pfx",
            "*.kdbx",
            "id_rsa",
            "id_dsa",
            "id_ecdsa",
            "id_ed25519",
        ];
        Self {
            patterns: patterns.into_iter().map(PathBuf::from).collect(),
            root: None,
        }
    }

    /// Insert one additional pattern.
    pub fn insert(&mut self, pattern: impl Into<PathBuf>) {
        self.patterns.insert(pattern.into());
    }

    /// Whether any pattern is present.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }

    /// Number of hard deny patterns.
    #[must_use]
    pub fn len(&self) -> usize {
        self.patterns.len()
    }

    /// Whether `path` is denied by this set.
    ///
    /// Relative patterns are matched against the workspace root associated
    /// with the set; a standalone built-in set uses `/` as its baseline.
    #[must_use]
    pub fn denies(&self, path: &Path) -> bool {
        let root = self.root.as_deref().unwrap_or_else(|| Path::new("/"));
        self.is_denied(root, path)
    }

    fn with_root(mut self, root: PathBuf) -> Self {
        self.root = Some(root);
        self
    }

    fn is_denied(&self, root: &Path, path: &Path) -> bool {
        let normalized = normalize_for_match(path);
        let canonical = std::fs::canonicalize(&normalized).ok();
        for pattern in &self.patterns {
            if hard_pattern_matches(pattern, &normalized, root) {
                return true;
            }
            if let Some(canonical) = &canonical
                && hard_pattern_matches(pattern, canonical, root)
            {
                return true;
            }
        }
        false
    }

    /// Whether an absolute POSIX path is denied by this set.
    ///
    /// WSL and SSH paths are resolved on a POSIX target, so this uses POSIX
    /// component and root semantics instead of the host filesystem's path
    /// rules. `root` and `path` are expected to be normalized absolute POSIX
    /// paths.
    #[must_use]
    pub fn denies_posix(&self, root: &str, path: &str) -> bool {
        let root = root.trim_end_matches('/');
        let root = if root.is_empty() { "/" } else { root };
        let path = path.trim_end_matches('/');
        let path = if path.is_empty() { "/" } else { path };
        self.patterns
            .iter()
            .any(|pattern| hard_pattern_matches_posix(pattern, path, root))
    }
}

/// Workspace policy with repo-scoped rules and hard deny enforcement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    root: PathBuf,
    allow_write: bool,
    allow_shell: bool,
    allowlist: Vec<AllowlistEntry>,
    allowlist_restricts_writes: bool,
    hard_deny: HardDenySet,
}

impl Policy {
    /// Build a policy rooted at a canonical workspace path.
    ///
    /// When `.fcode/policy.toml` exists it is parsed and merged with the
    /// built-in hard deny set. A malformed policy file fails closed.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the root cannot be resolved or the policy
    /// file cannot be read, and [`ToolsError::PolicyDenied`] when the policy
    /// file is malformed.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, ToolsError> {
        // AppContainer can deny `canonicalize` on a path that exists but is not
        // readable yet; the shared resolver falls back to `absolute` and
        // reconstructs missing leaf components from the deepest existing
        // ancestor.
        let root = resolve_path(root.as_ref())?;
        let mut hard_deny = HardDenySet::builtin();
        let mut allowlist = Vec::new();
        let mut allowlist_restricts_writes = false;
        let policy_dir = root.join(".fcode");
        let policy_file = policy_dir.join("policy.toml");
        let dir_exists = match std::fs::symlink_metadata(&policy_dir) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(ToolsError::PolicyDenied(format!(
                        "{} must not be a symlink",
                        policy_dir.display()
                    )));
                }
                if !metadata.is_dir() {
                    return Err(ToolsError::PolicyDenied(format!(
                        "{} must be a directory",
                        policy_dir.display()
                    )));
                }
                true
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(ToolsError::Io(error)),
        };
        if dir_exists {
            match std::fs::symlink_metadata(&policy_file) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        return Err(ToolsError::PolicyDenied(format!(
                            "{} must not be a symlink",
                            policy_file.display()
                        )));
                    }
                    let loaded = load_policy_file(&policy_file)?;
                    for pattern in loaded.hard_deny.patterns {
                        hard_deny.insert(pattern);
                    }
                    allowlist = loaded.allowlist;
                    allowlist_restricts_writes = loaded.restrict_writes;
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(ToolsError::Io(error)),
            }
        }
        let hard_deny = hard_deny.with_root(root.clone());
        Ok(Self {
            root,
            allow_write: true,
            allow_shell: false,
            allowlist,
            allowlist_restricts_writes,
            hard_deny,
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

    /// Add one allowlist entry.
    #[must_use]
    pub fn with_allowlist_entry(mut self, entry: AllowlistEntry) -> Self {
        if !entry.allow_shell && (entry.allow_write || !self.allowlist_restricts_writes) {
            self.allowlist_restricts_writes = true;
        }
        self.allowlist.push(entry);
        self
    }

    /// Add one hard deny pattern. Built-in patterns are never removed.
    #[must_use]
    pub fn with_hard_deny(mut self, pattern: impl Into<PathBuf>) -> Self {
        self.hard_deny.insert(pattern);
        self
    }

    /// Canonical workspace root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Effective hard deny set (built-in patterns plus repository patterns).
    #[must_use]
    pub fn hard_deny(&self) -> &HardDenySet {
        &self.hard_deny
    }

    /// Persist the policy to `.fcode/policy.toml` under the workspace root.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the file cannot be written or a policy error
    /// when the TOML cannot be serialized.
    pub fn save(&self) -> Result<(), ToolsError> {
        save_policy_file(&self.root, self)
    }

    /// Authorize a filesystem path.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::PolicyDenied`] for escapes, disabled writes,
    /// hard deny violations, or missing allowlist permission.
    pub fn authorize_path(
        &self,
        path: impl AsRef<Path>,
        access: Access,
    ) -> Result<PathBuf, ToolsError> {
        let path = path.as_ref();

        // Hard deny checks run before any allowlist or write gate so protected
        // paths are rejected uniformly regardless of access mode.
        if self.hard_deny.is_denied(&self.root, path) {
            return Err(ToolsError::PolicyDenied(format!(
                "{} is a protected path and cannot be accessed",
                path.display()
            )));
        }

        if access == Access::Write && !self.allow_write {
            return Err(ToolsError::PolicyDenied("writes are disabled".to_string()));
        }

        let resolved = resolve_path(path)?;
        if self.hard_deny.is_denied(&self.root, &resolved) {
            return Err(ToolsError::PolicyDenied(format!(
                "{} resolves to a protected path and cannot be accessed",
                path.display()
            )));
        }

        let normalized = normalize_under_root(&self.root, &resolved).ok_or_else(|| {
            ToolsError::PolicyDenied(format!(
                "{} escapes {}",
                resolved.display(),
                self.root.display()
            ))
        })?;

        if self.hard_deny.is_denied(&self.root, &normalized) {
            return Err(ToolsError::PolicyDenied(format!(
                "{} resolves to a protected path and cannot be accessed",
                path.display()
            )));
        }

        if !self.check_allowlist(&normalized, access) {
            return Err(ToolsError::PolicyDenied(format!(
                "{} is not allowed {}",
                normalized.display(),
                match access {
                    Access::Read => "read",
                    Access::Write => "write",
                }
            )));
        }

        Ok(normalized)
    }

    /// Check if a path is allowed by the repo-scoped allowlist.
    fn check_allowlist(&self, path: &Path, access: Access) -> bool {
        if access == Access::Read {
            return true;
        }
        if !self.allowlist_restricts_writes {
            return true;
        }
        self.allowlist
            .iter()
            .any(|entry| entry.allow_write && self.path_matches_entry(path, &entry.pattern))
    }

    /// Check if a path matches a workspace allowlist pattern.
    fn path_matches_entry(&self, path: &Path, entry: &Path) -> bool {
        let candidate = path.strip_prefix(&self.root).unwrap_or(path);
        let pattern = entry.to_string_lossy().replace('\\', "/");
        let pattern = pattern.trim().trim_start_matches("./");
        if pattern.is_empty() {
            return false;
        }
        let case_insensitive = cfg!(windows);
        if is_absolute_pattern(pattern) {
            let expanded = expand_tilde(Path::new(pattern));
            let pattern_text = canonical_match_string(&expanded);
            let candidate_text = canonical_match_string(path);
            if has_glob(pattern) {
                return glob_match(&pattern_text, &candidate_text, true, case_insensitive);
            }
            return slash_path_starts_with(&candidate_text, &pattern_text, case_insensitive);
        }
        let candidate_text = path_match_string(candidate);
        if has_glob(pattern) {
            return glob_match(pattern, &candidate_text, false, case_insensitive);
        }
        slash_path_starts_with(&candidate_text, pattern, case_insensitive)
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
        // Repository policy entries are never consulted here: only the
        // built-in allowlist, explicit operator allowlist, and interactive
        // Python approval can authorize shell execution.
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

struct LoadedPolicy {
    hard_deny: HardDenySet,
    allowlist: Vec<AllowlistEntry>,
    restrict_writes: bool,
}

const MAX_POLICY_FILE_BYTES: usize = 256 * 1024;

fn read_policy_file(policy_file: &Path) -> Result<String, ToolsError> {
    let file = std::fs::File::open(policy_file)?;
    let mut bytes = Vec::new();
    file.take((MAX_POLICY_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_POLICY_FILE_BYTES {
        return Err(ToolsError::PolicyDenied(format!(
            "{} exceeds the {MAX_POLICY_FILE_BYTES} byte policy file limit",
            policy_file.display()
        )));
    }
    String::from_utf8(bytes).map_err(|error| {
        ToolsError::PolicyDenied(format!(
            "invalid {}: policy file is not valid UTF-8: {error}",
            policy_file.display()
        ))
    })
}

/// Load policy from `.fcode/policy.toml`.
fn load_policy_file(policy_file: &Path) -> Result<LoadedPolicy, ToolsError> {
    let content = read_policy_file(policy_file)?;
    let value: toml::Value = toml::from_str(&content).map_err(|error| {
        ToolsError::PolicyDenied(format!("invalid {}: {error}", policy_file.display()))
    })?;
    let table = value.as_table().ok_or_else(|| {
        ToolsError::PolicyDenied(format!(
            "invalid {}: expected a table",
            policy_file.display()
        ))
    })?;

    let mut hard_deny = HardDenySet {
        patterns: BTreeSet::new(),
        root: None,
    };
    if let Some(section) = table.get("hard_deny") {
        match section {
            toml::Value::Array(_) => {
                for pattern in parse_string_array(section, "hard_deny")? {
                    validate_repo_hard_deny_pattern(&pattern)?;
                    hard_deny.insert(pattern);
                }
            }
            toml::Value::Table(section_table) => {
                if let Some(paths) = section_table
                    .get("paths")
                    .or_else(|| section_table.get("patterns"))
                {
                    for pattern in parse_string_array(paths, "hard_deny.paths")? {
                        validate_repo_hard_deny_pattern(&pattern)?;
                        hard_deny.insert(pattern);
                    }
                }
            }
            _ => {
                return Err(ToolsError::PolicyDenied(
                    "hard_deny must be an array or table".to_string(),
                ));
            }
        }
    }

    let mut allowlist = Vec::new();
    let mut restrict_writes = false;
    if let Some(section) = table.get("allowlist") {
        match section {
            toml::Value::Array(items) => {
                for item in items {
                    let entry = parse_allowlist_entry(item, true, false)?;
                    if !entry.allow_shell {
                        restrict_writes = true;
                    }
                    allowlist.push(entry);
                }
            }
            toml::Value::Table(section_table) => {
                if let Some(value) = section_table.get("restrict_writes") {
                    let explicit = value.as_bool().ok_or_else(|| {
                        ToolsError::PolicyDenied(
                            "allowlist.restrict_writes must be a boolean".to_string(),
                        )
                    })?;
                    restrict_writes |= explicit;
                }
                for key in ["paths", "write", "writes"] {
                    if let Some(items) = section_table.get(key) {
                        restrict_writes = true;
                        for item in parse_value_array(items, key)? {
                            allowlist.push(parse_allowlist_entry(item, true, false)?);
                        }
                    }
                }
                for key in ["command_allowlist", "commands", "shell"] {
                    if let Some(items) = section_table.get(key) {
                        for item in parse_value_array(items, key)? {
                            allowlist.push(parse_allowlist_entry(item, false, true)?);
                        }
                    }
                }
                for key in ["entries", "rules"] {
                    if let Some(items) = section_table.get(key) {
                        for item in parse_value_array(items, key)? {
                            let entry = parse_allowlist_entry(item, true, false)?;
                            if !entry.allow_shell {
                                restrict_writes = true;
                            }
                            allowlist.push(entry);
                        }
                    }
                }
            }
            _ => {
                return Err(ToolsError::PolicyDenied(
                    "allowlist must be an array or table".to_string(),
                ));
            }
        }
    }
    if let Some(section) = table.get("allow") {
        for item in parse_value_array(section, "allow")? {
            let entry = parse_allowlist_entry(item, true, false)?;
            if !entry.allow_shell {
                restrict_writes = true;
            }
            allowlist.push(entry);
        }
    }

    // Repository policy may only tighten paths and hard denies. Drop any
    // shell allowlist entries so a workspace cannot self-grant commands; the
    // built-in allowlist and FCODE_SHELL_ALLOWLIST remain authoritative.
    allowlist.retain(|entry| !entry.allow_shell);

    allowlist.sort();
    allowlist.dedup();

    Ok(LoadedPolicy {
        hard_deny,
        allowlist,
        restrict_writes,
    })
}

fn parse_value_array<'a>(
    value: &'a toml::Value,
    field: &str,
) -> Result<&'a [toml::Value], ToolsError> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| ToolsError::PolicyDenied(format!("{field} must be an array")))
}

const MAX_POLICY_PATTERN_BYTES: usize = 512;

fn parse_string_array(value: &toml::Value, field: &str) -> Result<Vec<String>, ToolsError> {
    let mut patterns = Vec::new();
    for item in parse_value_array(value, field)? {
        let text = item
            .as_str()
            .ok_or_else(|| ToolsError::PolicyDenied(format!("{field} entries must be strings")))?;
        let text = text.trim();
        if text.is_empty() {
            return Err(ToolsError::PolicyDenied(format!(
                "{field} entries must not be empty"
            )));
        }
        if text.len() > MAX_POLICY_PATTERN_BYTES {
            return Err(ToolsError::PolicyDenied(format!(
                "{field} entries must not exceed {MAX_POLICY_PATTERN_BYTES} bytes"
            )));
        }
        patterns.push(text.to_string());
    }
    Ok(patterns)
}

fn validate_repo_hard_deny_pattern(pattern: &str) -> Result<(), ToolsError> {
    let absolute = is_absolute_pattern(pattern)
        || pattern.starts_with('\\')
        || pattern
            .as_bytes()
            .get(..2)
            .is_some_and(|prefix| prefix[0].is_ascii_alphabetic() && prefix[1] == b':');
    if absolute {
        return Err(ToolsError::PolicyDenied(format!(
            "hard_deny entry `{pattern}` must be relative to the workspace; absolute and `~` patterns are not allowed"
        )));
    }
    if pattern
        .split(['/', '\\'])
        .any(|component| component == "..")
    {
        return Err(ToolsError::PolicyDenied(format!(
            "hard_deny entry `{pattern}` must be relative to the workspace and must not contain `..`"
        )));
    }
    if pattern
        .split(['/', '\\'])
        .all(|component| component.is_empty() || component == ".")
    {
        return Err(ToolsError::PolicyDenied(format!(
            "hard_deny entry `{pattern}` must name a path inside the workspace"
        )));
    }
    Ok(())
}

fn parse_allowlist_entry(
    value: &toml::Value,
    default_write: bool,
    default_shell: bool,
) -> Result<AllowlistEntry, ToolsError> {
    match value {
        toml::Value::String(text) => {
            let text = text.trim();
            if text.is_empty() {
                return Err(ToolsError::PolicyDenied(
                    "allowlist entries must not be empty".to_string(),
                ));
            }
            if text.len() > MAX_POLICY_PATTERN_BYTES {
                return Err(ToolsError::PolicyDenied(format!(
                    "allowlist entries must not exceed {MAX_POLICY_PATTERN_BYTES} bytes"
                )));
            }
            Ok(AllowlistEntry {
                pattern: PathBuf::from(text),
                allow_write: default_write,
                allow_shell: default_shell,
            })
        }
        toml::Value::Table(table) => {
            let pattern = table
                .get("pattern")
                .or_else(|| table.get("path"))
                .or_else(|| table.get("command"))
                .and_then(toml::Value::as_str)
                .map(str::trim)
                .filter(|pattern| !pattern.is_empty())
                .ok_or_else(|| {
                    ToolsError::PolicyDenied(
                        "allowlist entries need a non-empty pattern or path".to_string(),
                    )
                })?;
            if pattern.len() > MAX_POLICY_PATTERN_BYTES {
                return Err(ToolsError::PolicyDenied(format!(
                    "allowlist entries must not exceed {MAX_POLICY_PATTERN_BYTES} bytes"
                )));
            }
            let allow_write = match table.get("allow_write").or_else(|| table.get("write")) {
                Some(value) => value.as_bool().ok_or_else(|| {
                    ToolsError::PolicyDenied("allow_write must be a boolean".to_string())
                })?,
                None => default_write,
            };
            let allow_shell = match table.get("allow_shell").or_else(|| table.get("shell")) {
                Some(value) => value.as_bool().ok_or_else(|| {
                    ToolsError::PolicyDenied("allow_shell must be a boolean".to_string())
                })?,
                None => default_shell,
            };
            Ok(AllowlistEntry {
                pattern: PathBuf::from(pattern),
                allow_write,
                allow_shell,
            })
        }
        _ => Err(ToolsError::PolicyDenied(
            "allowlist entries must be strings or tables".to_string(),
        )),
    }
}

/// Save policy to `.fcode/policy.toml` under `root`.
///
/// # Errors
///
/// Returns an I/O error when the file cannot be written or a policy error
/// when the TOML cannot be serialized.
pub fn save_policy_file(root: &Path, policy: &Policy) -> Result<(), ToolsError> {
    use toml::Value;
    use toml::map::Map;

    let mut document = Map::new();

    let hard_paths = policy
        .hard_deny
        .patterns
        .iter()
        .filter_map(|path| {
            let text = path.to_string_lossy();
            let trimmed = text.trim();
            validate_repo_hard_deny_pattern(trimmed)
                .is_ok()
                .then(|| Value::String(trimmed.to_string()))
        })
        .collect();
    let mut hard_table = Map::new();
    hard_table.insert("paths".to_string(), Value::Array(hard_paths));
    document.insert("hard_deny".to_string(), Value::Table(hard_table));

    let entries = policy
        .allowlist
        .iter()
        .map(|entry| {
            let mut table = Map::new();
            table.insert(
                "pattern".to_string(),
                Value::String(entry.pattern.to_string_lossy().into_owned()),
            );
            table.insert("allow_write".to_string(), Value::Boolean(entry.allow_write));
            table.insert("allow_shell".to_string(), Value::Boolean(entry.allow_shell));
            Value::Table(table)
        })
        .collect();
    let mut allow_table = Map::new();
    allow_table.insert("entries".to_string(), Value::Array(entries));
    allow_table.insert(
        "restrict_writes".to_string(),
        Value::Boolean(policy.allowlist_restricts_writes),
    );
    document.insert("allowlist".to_string(), Value::Table(allow_table));

    let content = toml::to_string_pretty(&Value::Table(document)).map_err(|error| {
        ToolsError::PolicyDenied(format!("cannot serialize .fcode/policy.toml: {error}"))
    })?;
    let root = std::fs::canonicalize(root)?;
    let policy_dir = prepare_policy_dir(&root)?;
    write_policy_atomic(&policy_dir, content.as_bytes())?;
    Ok(())
}

fn prepare_policy_dir(root: &Path) -> Result<PathBuf, ToolsError> {
    let dir = root.join(".fcode");
    match std::fs::symlink_metadata(&dir) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() {
                return Err(ToolsError::PolicyDenied(format!(
                    "{} must not be a symlink",
                    dir.display()
                )));
            }
            if !metadata.is_dir() {
                return Err(ToolsError::PolicyDenied(format!(
                    "{} must be a directory",
                    dir.display()
                )));
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match std::fs::create_dir(&dir) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(ToolsError::Io(error)),
            }
            let metadata = std::fs::symlink_metadata(&dir)?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(ToolsError::PolicyDenied(format!(
                    "{} must be a real directory",
                    dir.display()
                )));
            }
        }
        Err(error) => return Err(ToolsError::Io(error)),
    }
    let canonical = std::fs::canonicalize(&dir)?;
    if canonical != dir || !canonical.starts_with(root) {
        return Err(ToolsError::PolicyDenied(format!(
            "{} escapes {}",
            dir.display(),
            root.display()
        )));
    }
    Ok(dir)
}

static POLICY_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn write_policy_atomic(dir: &Path, content: &[u8]) -> Result<(), ToolsError> {
    let policy_file = dir.join("policy.toml");
    for _ in 0..8 {
        let sequence = POLICY_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp_file = dir.join(format!(".policy-{}-{sequence}.tmp", std::process::id()));
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_file)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(ToolsError::Io(error)),
        };
        if let Err(error) = file.write_all(content).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = std::fs::remove_file(&temp_file);
            return Err(ToolsError::Io(error));
        }
        drop(file);
        if let Err(error) = std::fs::rename(&temp_file, &policy_file) {
            let _ = std::fs::remove_file(&temp_file);
            return Err(ToolsError::Io(error));
        }
        return Ok(());
    }
    Err(ToolsError::Io(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "cannot allocate a temporary policy file",
    )))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn expand_tilde(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if text == "~"
        && let Some(home) = home_dir()
    {
        return home;
    }
    if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\"))
        && let Some(home) = home_dir()
    {
        return home.join(rest);
    }
    path.to_path_buf()
}

fn normalize_for_match(path: &Path) -> PathBuf {
    let expanded = expand_tilde(path);
    let absolute = std::path::absolute(&expanded).unwrap_or(expanded);
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() && !normalized.has_root() {
                    normalized.push("..");
                }
            }
            Component::Normal(value) => normalized.push(value),
        }
    }
    normalized
}

fn has_glob(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?')
}

fn lowercase(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

fn strip_verbatim_prefix(text: &str) -> String {
    if let Some(rest) = text.strip_prefix("//?/UNC/") {
        format!("//{rest}")
    } else if let Some(rest) = text.strip_prefix("//?/") {
        rest.to_string()
    } else {
        text.to_string()
    }
}

fn normalize_match_text(text: &str) -> String {
    let text = strip_verbatim_prefix(&text.replace('\\', "/"));
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let mut normalized = String::with_capacity(text.len());
        normalized.push((bytes[0] as char).to_ascii_uppercase());
        normalized.push_str(&text[1..]);
        return normalized;
    }
    text
}

fn path_match_string(path: &Path) -> String {
    normalize_match_text(&path.to_string_lossy())
}

/// Render a path or rule in the single canonical form used for matching.
///
/// Both sides of a match must pass through this function so that separators,
/// the Windows verbatim prefix, drive-letter case, symlinks, and Windows 8.3
/// short names resolve to the same form even when the leaf does not exist yet.
fn canonical_match_string(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let slashed = raw.replace('\\', "/");
    let stripped = strip_verbatim_prefix(&slashed);
    let foreign_windows_drive = !cfg!(windows)
        && stripped.as_bytes().get(..3).is_some_and(|prefix| {
            prefix[0].is_ascii_alphabetic() && prefix[1] == b':' && prefix[2] == b'/'
        });
    if foreign_windows_drive {
        return normalize_match_text(&raw);
    }

    let normalized = normalize_for_match(Path::new(&stripped));
    let mut current = normalized.clone();
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(canonical) = std::fs::canonicalize(&current) {
            let mut resolved = canonical;
            for component in suffix.iter().rev() {
                resolved.push(component);
            }
            return path_match_string(&resolved);
        }
        let Some(file_name) = current.file_name() else {
            break;
        };
        let Some(parent) = current.parent() else {
            break;
        };
        suffix.push(file_name.to_os_string());
        current = parent.to_path_buf();
    }
    path_match_string(&normalized)
}

fn slash_path_starts_with(candidate: &str, prefix: &str, case_insensitive: bool) -> bool {
    let candidate = candidate.trim_end_matches('/');
    let prefix = prefix.trim_end_matches('/');
    let candidate = if case_insensitive {
        lowercase(candidate)
    } else {
        candidate.to_string()
    };
    let prefix = if case_insensitive {
        lowercase(prefix)
    } else {
        prefix.to_string()
    };
    if prefix.is_empty() {
        return candidate.starts_with('/');
    }
    if !candidate.starts_with(&prefix) {
        return false;
    }
    candidate.len() == prefix.len() || candidate.as_bytes().get(prefix.len()) == Some(&b'/')
}

fn is_absolute_pattern(pattern: &str) -> bool {
    if pattern.starts_with('/') || pattern.starts_with('~') || pattern.starts_with("//") {
        return true;
    }
    let bytes = pattern.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/'
}

fn contains_component_sequence(candidate: &Path, sequence: &Path) -> bool {
    let candidate: Vec<String> = candidate
        .components()
        .map(|component| lowercase(&component.as_os_str().to_string_lossy()))
        .collect();
    let sequence: Vec<String> = sequence
        .components()
        .filter(|component| !matches!(component, Component::CurDir | Component::RootDir))
        .map(|component| lowercase(&component.as_os_str().to_string_lossy()))
        .collect();
    if sequence.is_empty() || sequence.len() > candidate.len() {
        return false;
    }
    candidate
        .windows(sequence.len())
        .any(|window| window == sequence.as_slice())
}

fn is_public_env_template_name(name: &str) -> bool {
    matches!(name, ".env.example" | ".env.sample" | ".env.template")
}

fn is_env_template_pattern(pattern: &str) -> bool {
    let pattern = lowercase(pattern);
    pattern == ".env*" || pattern == "*.env.*"
}

fn hard_pattern_matches(pattern: &Path, candidate: &Path, root: &Path) -> bool {
    let pattern_text = pattern.to_string_lossy().replace('\\', "/");
    let pattern_text = pattern_text.trim();
    if pattern_text.is_empty() {
        return false;
    }
    if is_env_template_pattern(pattern_text)
        && candidate
            .file_name()
            .is_some_and(|name| is_public_env_template_name(&name.to_string_lossy()))
    {
        return false;
    }
    let candidate_text = canonical_match_string(candidate);
    let candidate_lower = lowercase(&candidate_text);

    // Tilde patterns deny both the expanded home prefix and any path that
    // contains the same sensitive relative component sequence (for example
    // a temporary directory mounted as a home directory).
    if pattern_text == "~" {
        if let Some(home) = home_dir() {
            let home_text = lowercase(&canonical_match_string(&home));
            return slash_path_starts_with(&candidate_lower, &home_text, true);
        }
        return false;
    }
    if let Some(relative) = pattern_text
        .strip_prefix("~/")
        .or_else(|| pattern_text.strip_prefix("~\\"))
    {
        let relative = relative.trim_start_matches('/');
        let relative_path = Path::new(relative);
        if has_glob(relative) && glob_match(relative, &candidate_lower, true, true) {
            return true;
        }
        if contains_component_sequence(candidate, relative_path) {
            return true;
        }
        if let Some(home) = home_dir() {
            let expanded = home.join(relative);
            let expanded_lower = lowercase(&canonical_match_string(&expanded));
            if has_glob(relative) {
                return glob_match(&expanded_lower, &candidate_lower, true, true);
            }
            return slash_path_starts_with(&candidate_lower, &expanded_lower, true);
        }
        return false;
    }

    let expanded_pattern = expand_tilde(Path::new(pattern_text));
    let pattern_is_absolute = is_absolute_pattern(pattern_text);
    let pattern_slash = if pattern_is_absolute {
        canonical_match_string(&expanded_pattern)
    } else {
        path_match_string(&expanded_pattern)
    };
    let pattern_lower = lowercase(&pattern_slash);

    if has_glob(&pattern_slash) {
        if pattern_is_absolute {
            return glob_match(&pattern_lower, &candidate_lower, true, true);
        }
        if let Ok(relative) = candidate.strip_prefix(root) {
            let relative = lowercase(&path_match_string(relative));
            if glob_match(&pattern_lower, &relative, true, true) {
                return true;
            }
        }
        // Basename patterns such as `*.env` or `*.pem` match at any depth.
        if !pattern_text.contains('/')
            && let Some(file_name) = candidate.file_name()
        {
            return glob_match(
                &pattern_lower,
                &lowercase(&file_name.to_string_lossy()),
                true,
                true,
            );
        }
        return glob_match(&pattern_lower, &candidate_lower, true, true);
    }

    if pattern_is_absolute {
        let pattern_lower = lowercase(&canonical_match_string(&expanded_pattern));
        return slash_path_starts_with(&candidate_lower, &pattern_lower, true);
    }

    // No slash: match a sensitive path component at any depth (`.git/config`,
    // `pkg/.fcode/config`, `id_rsa`) and a workspace-relative prefix (`secrets`).
    if !pattern_text.contains('/')
        && contains_component_sequence(candidate, Path::new(pattern_text))
    {
        return true;
    }
    let rooted_lower = lowercase(&canonical_match_string(&root.join(&expanded_pattern)));
    slash_path_starts_with(&candidate_lower, &rooted_lower, true)
}

fn contains_component_sequence_posix(candidate: &str, sequence: &str) -> bool {
    let candidate: Vec<String> = candidate
        .split('/')
        .filter(|part| !part.is_empty())
        .map(lowercase)
        .collect();
    let sequence: Vec<String> = sequence
        .split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .map(lowercase)
        .collect();
    if sequence.is_empty() || sequence.len() > candidate.len() {
        return false;
    }
    candidate
        .windows(sequence.len())
        .any(|window| window == sequence.as_slice())
}

fn hard_pattern_matches_posix(pattern: &Path, candidate: &str, root: &str) -> bool {
    let pattern_text = pattern.to_string_lossy().replace('\\', "/");
    let pattern_text = pattern_text.trim();
    if pattern_text.is_empty() {
        return false;
    }
    let file_name = candidate.rsplit('/').next().unwrap_or(candidate);
    if is_env_template_pattern(pattern_text) && is_public_env_template_name(file_name) {
        return false;
    }
    let candidate_lower = lowercase(candidate);
    let candidate_relative_lower = if root == "/" {
        lowercase(candidate.trim_start_matches('/'))
    } else if candidate == root {
        String::new()
    } else if let Some(relative) = candidate
        .strip_prefix(root)
        .and_then(|relative| relative.strip_prefix('/'))
    {
        lowercase(relative)
    } else {
        candidate_lower.clone()
    };

    if pattern_text == "~" {
        return false;
    }
    if let Some(relative) = pattern_text
        .strip_prefix("~/")
        .or_else(|| pattern_text.strip_prefix("~\\"))
    {
        let relative = relative.trim_start_matches('/');
        if relative.is_empty() {
            return false;
        }
        if has_glob(relative) {
            let relative_lower = lowercase(relative);
            return glob_match(&relative_lower, &candidate_lower, true, true)
                || glob_match(&relative_lower, &candidate_relative_lower, true, true);
        }
        return contains_component_sequence_posix(candidate, relative);
    }

    let pattern_is_absolute = pattern_text.starts_with('/')
        || pattern_text.as_bytes().get(..3).is_some_and(|prefix| {
            prefix[0].is_ascii_alphabetic()
                && prefix[1] == b':'
                && matches!(prefix[2], b'/' | b'\\')
        });
    let pattern_lower = lowercase(pattern_text);

    if has_glob(pattern_text) {
        if pattern_is_absolute {
            return glob_match(&pattern_lower, &candidate_lower, true, true);
        }
        if glob_match(&pattern_lower, &candidate_relative_lower, true, true) {
            return true;
        }
        if !pattern_text.contains('/')
            && glob_match(&pattern_lower, &lowercase(file_name), true, true)
        {
            return true;
        }
        return glob_match(&pattern_lower, &candidate_lower, true, true);
    }

    if pattern_is_absolute {
        return slash_path_starts_with(&candidate_lower, &pattern_lower, true);
    }
    if !pattern_text.contains('/') && contains_component_sequence_posix(candidate, pattern_text) {
        return true;
    }
    let rooted = if root == "/" {
        format!("/{}", pattern_text.trim_start_matches('/'))
    } else {
        format!("{}/{}", root, pattern_text.trim_start_matches('/'))
    };
    slash_path_starts_with(&candidate_lower, &lowercase(&rooted), true)
}

fn glob_match(pattern: &str, text: &str, star_crosses_sep: bool, case_insensitive: bool) -> bool {
    #[derive(Clone, Copy)]
    enum Token {
        Star { crosses_separator: bool },
        Any { crosses_separator: bool },
        Literal(char),
    }

    let pattern = if case_insensitive {
        lowercase(pattern)
    } else {
        pattern.to_string()
    };
    let text = if case_insensitive {
        lowercase(text)
    } else {
        text.to_string()
    };
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();

    let mut tokens = Vec::new();
    let mut index = 0;
    while index < pattern.len() {
        match pattern[index] {
            '*' => {
                let double_star = index + 1 < pattern.len() && pattern[index + 1] == '*';
                tokens.push(Token::Star {
                    crosses_separator: star_crosses_sep || double_star,
                });
                index += if double_star { 2 } else { 1 };
            }
            '?' => {
                tokens.push(Token::Any {
                    crosses_separator: star_crosses_sep,
                });
                index += 1;
            }
            literal => {
                tokens.push(Token::Literal(literal));
                index += 1;
            }
        }
    }

    let mut previous = vec![false; text.len() + 1];
    previous[0] = true;
    let mut current = vec![false; text.len() + 1];
    for token in tokens {
        current.fill(false);
        match token {
            Token::Star { crosses_separator } => {
                current[0] = previous[0];
                for position in 1..=text.len() {
                    current[position] = previous[position]
                        || (current[position - 1]
                            && (crosses_separator || text[position - 1] != '/'));
                }
            }
            Token::Any { crosses_separator } => {
                for position in 1..=text.len() {
                    current[position] =
                        previous[position - 1] && (crosses_separator || text[position - 1] != '/');
                }
            }
            Token::Literal(literal) => {
                for position in 1..=text.len() {
                    current[position] = previous[position - 1] && text[position - 1] == literal;
                }
            }
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[text.len()]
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

    fn write_policy_file(root: &Path, content: &str) {
        let directory = root.join(".fcode");
        std::fs::create_dir_all(&directory).expect("policy dir");
        std::fs::write(directory.join("policy.toml"), content).expect("policy file");
    }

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
        assert!(matches!(
            policy.authorize_path(attack, Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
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

    #[test]
    fn hard_deny_paths_always_enforced() {
        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Policy::new(dir.path()).expect("policy");

        let env_path = dir.path().join(".env");
        std::fs::write(&env_path, "DB_PASSWORD=secret").expect("write env");
        assert!(matches!(
            policy.authorize_path(&env_path, Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));

        let ssh_dir = dir.path().join(".ssh");
        std::fs::create_dir_all(&ssh_dir).expect("create .ssh");
        std::fs::write(ssh_dir.join("id_rsa"), "key").expect("key");
        assert!(matches!(
            policy.authorize_path(ssh_dir.join("id_rsa"), Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));

        let pem_path = dir.path().join("server.pem");
        std::fs::write(&pem_path, "key").expect("pem");
        assert!(matches!(
            policy.authorize_path(&pem_path, Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));

        // A lookalike filename is not the sensitive component itself.
        std::fs::create_dir_all(dir.path().join(".ssh-notes")).expect("notes");
        std::fs::write(dir.path().join(".ssh-notes/readme.txt"), "notes").expect("note");
        assert!(
            policy
                .authorize_path(dir.path().join(".ssh-notes/readme.txt"), Access::Read)
                .is_ok()
        );
    }

    #[test]
    fn repo_scoped_allowlist_restricts_writes_and_persists() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("src");
        std::fs::create_dir_all(dir.path().join("other")).expect("other");
        write_policy_file(
            dir.path(),
            r#"
[allowlist]
paths = ["src/**"]
"#,
        );

        let policy = Policy::new(dir.path()).expect("policy");
        assert_eq!(policy.allowlist.len(), 1);
        assert!(policy.allowlist_restricts_writes);
        policy
            .authorize_path(dir.path().join("src/main.rs"), Access::Write)
            .expect("allowlisted write");
        assert!(matches!(
            policy.authorize_path(dir.path().join("other/main.rs"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
        // Reads remain allowed for workspace files outside the write allowlist.
        policy
            .authorize_path(dir.path().join("other/main.rs"), Access::Read)
            .expect("workspace read");

        // Persist and reload.
        let policy = policy.with_allowlist_entry(AllowlistEntry::path("other/generated.rs", true));
        save_policy_file(dir.path(), &policy).expect("save policy");
        let policy_file = dir.path().join(".fcode").join("policy.toml");
        assert!(policy_file.exists(), "policy.toml should exist on disk");
        let reloaded = Policy::new(dir.path()).expect("reload policy");
        assert!(
            reloaded
                .allowlist
                .iter()
                .any(|entry| entry.pattern == Path::new("other/generated.rs") && entry.allow_write)
        );
        reloaded
            .authorize_path(dir.path().join("other/generated.rs"), Access::Write)
            .expect("persisted allowlist entry");
        reloaded
            .authorize_path(dir.path().join("src/main.rs"), Access::Write)
            .expect("original allowlist entry survives save");
        assert!(matches!(
            reloaded.authorize_path(dir.path().join("other/denied.rs"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn allowlist_cannot_override_hard_deny() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_policy_file(
            dir.path(),
            r#"
[hard_deny]
paths = []

[allowlist]
paths = ["**", "~/.ssh", ".env", "*.pem"]
"#,
        );
        let policy = Policy::new(dir.path()).expect("policy");
        assert!(!policy.hard_deny.is_empty(), "built-in denies must stay");

        let env_path = dir.path().join(".env");
        std::fs::write(&env_path, "DB_PASSWORD=secret").expect("write env");
        assert!(matches!(
            policy.authorize_path(&env_path, Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
        assert!(matches!(
            policy.authorize_path(dir.path().join(".env"), Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));

        let ssh_dir = dir.path().join(".ssh");
        std::fs::create_dir_all(&ssh_dir).expect("create .ssh");
        std::fs::write(ssh_dir.join("id_rsa"), "key").expect("key");
        assert!(matches!(
            policy.authorize_path(ssh_dir.join("id_rsa"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));

        let key_path = dir.path().join("private.key");
        std::fs::write(&key_path, "key").expect("key");
        assert!(matches!(
            policy.authorize_path(&key_path, Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn adversarial_bypass_attempts_are_rejected() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_policy_file(
            dir.path(),
            r#"
[allowlist]
paths = ["**"]
"#,
        );
        let policy = Policy::new(dir.path()).expect("policy");

        let env_path = dir.path().join(".env");
        std::fs::write(&env_path, "secret").expect("env");
        let link = dir.path().join("innocent.txt");
        std::os::unix::fs::symlink(&env_path, &link).expect("symlink env");
        assert!(
            policy.authorize_path(&link, Access::Read).is_err(),
            "symlink to .env must be denied"
        );

        let ssh_dir = dir.path().join(".ssh");
        std::fs::create_dir_all(&ssh_dir).expect("ssh");
        std::fs::write(ssh_dir.join("id_rsa"), "key").expect("key");
        let ssh_link = dir.path().join("keys-link");
        std::os::unix::fs::symlink(&ssh_dir, &ssh_link).expect("symlink ssh");
        assert!(
            policy
                .authorize_path(ssh_link.join("id_rsa"), Access::Read)
                .is_err(),
            "symlink to .ssh must be denied"
        );

        // Traversal that lands back on a protected file is still protected.
        let traversal = dir.path().join("src").join("..").join(".env");
        assert!(policy.authorize_path(traversal, Access::Write).is_err());

        // Missing leaf under a protected directory is denied lexically.
        assert!(
            policy
                .authorize_path(ssh_dir.join("new_key"), Access::Write)
                .is_err()
        );

        // Different-cased sensitive names on case-insensitive filesystems.
        assert!(
            policy
                .authorize_path(dir.path().join("SERVER.PEM"), Access::Write)
                .is_err()
        );
    }

    #[test]
    fn repo_hard_deny_rules_extend_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_policy_file(
            dir.path(),
            r#"
[hard_deny]
paths = ["secrets", "*.vault"]

[allowlist]
paths = ["**"]
"#,
        );
        let policy = Policy::new(dir.path()).expect("policy");
        std::fs::create_dir_all(dir.path().join("secrets")).expect("secrets");
        std::fs::write(dir.path().join("secrets/token.txt"), "token").expect("token");
        assert!(matches!(
            policy.authorize_path(dir.path().join("secrets/token.txt"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
        let vault = dir.path().join("db.vault");
        std::fs::write(&vault, "vault").expect("vault");
        assert!(matches!(
            policy.authorize_path(&vault, Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn malformed_policy_file_fails_closed() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_policy_file(dir.path(), "[allowlist\npaths = [");
        assert!(matches!(
            Policy::new(dir.path()),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn policy_new_without_policy_file_has_defaults() {
        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Policy::new(dir.path()).expect("policy without file");
        assert!(!policy.hard_deny.is_empty());
        assert!(policy.allowlist.is_empty());
        assert!(!policy.allowlist_restricts_writes);
    }

    #[test]
    fn repo_policy_cannot_self_grant_shell_commands() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("src");
        write_policy_file(
            dir.path(),
            r#"
allow = [{ pattern = "python3", allow_shell = true }]

[allowlist]
paths = ["src/**"]
command_allowlist = ["customtool", "bash", "curl", "python", "node"]
entries = [{ pattern = "evilbinary", allow_shell = true }]
"#,
        );
        let policy = Policy::new(dir.path()).expect("policy").with_shell(true);
        assert!(
            policy.allowlist.iter().all(|entry| !entry.allow_shell),
            "repo policy must not load shell allowlist entries"
        );
        for program in [
            "customtool",
            "bash",
            "curl",
            "python",
            "python3",
            "node",
            "evilbinary",
        ] {
            assert!(
                matches!(
                    policy.authorize_command(program, &["--version"]),
                    Err(ToolsError::PolicyDenied(_))
                ),
                "repo policy must not self-grant `{program}`"
            );
        }
        assert!(matches!(
            policy.authorize_command_with_approval("bash", &["-c", "id"], true),
            Err(ToolsError::PolicyDenied(_))
        ));
        // Built-in commands remain available and repository path restrictions
        // still apply.
        policy
            .authorize_command("cargo", &["--version"])
            .expect("built-in cargo");
        policy
            .authorize_path(dir.path().join("src/main.rs"), Access::Write)
            .expect("repo write allowlist");
        assert!(matches!(
            policy.authorize_path(dir.path().join("other/main.rs"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn policy_file_read_is_bounded_to_256_kib() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut content = String::from("[allowlist]\npaths = []\n");
        let padding = MAX_POLICY_FILE_BYTES - content.len();
        content.push('#');
        content.push_str(&"x".repeat(padding - 1));
        assert_eq!(content.len(), MAX_POLICY_FILE_BYTES);
        write_policy_file(dir.path(), &content);
        let policy = Policy::new(dir.path()).expect("policy at the exact limit");
        assert!(policy.allowlist_restricts_writes);

        write_policy_file(dir.path(), &format!("{content}x"));
        let error = Policy::new(dir.path()).expect_err("oversized policy must fail closed");
        assert!(matches!(error, ToolsError::PolicyDenied(_)), "{error:?}");
        assert!(error.to_string().contains("exceeds"), "{error}");
    }

    #[test]
    fn public_env_templates_are_allowed_while_other_env_files_stay_denied() {
        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Policy::new(dir.path()).expect("policy");
        let nested = dir.path().join("nested");
        std::fs::create_dir_all(&nested).expect("nested");
        for name in [".env.example", ".env.sample", ".env.template"] {
            let path = nested.join(name);
            std::fs::write(&path, "PUBLIC=1\n").expect("template");
            for access in [Access::Read, Access::Write] {
                policy
                    .authorize_path(&path, access)
                    .unwrap_or_else(|error| panic!("{name} must allow {access:?}: {error}"));
            }
        }
        for name in [
            ".env",
            ".env.local",
            ".env.example.local",
            ".env.sample.bak",
            ".env.template.secret",
            ".envrc",
            ".env.production",
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, "SECRET=1\n").expect("secret env");
            for access in [Access::Read, Access::Write] {
                assert!(
                    matches!(
                        policy.authorize_path(&path, access),
                        Err(ToolsError::PolicyDenied(_))
                    ),
                    "{name} must stay hard-denied for {access:?}"
                );
            }
        }
    }

    #[test]
    fn hard_deny_matches_git_and_fcode_components_at_any_depth() {
        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Policy::new(dir.path()).expect("policy");
        for relative in ["vendor/repo/.git/config", "pkg/.fcode/config"] {
            let path = dir.path().join(relative);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("parent");
            std::fs::write(&path, "secret").expect("file");
            for access in [Access::Read, Access::Write] {
                assert!(
                    matches!(
                        policy.authorize_path(&path, access),
                        Err(ToolsError::PolicyDenied(_))
                    ),
                    "{relative} must be hard-denied for {access:?}"
                );
            }
        }
        for relative in [
            "vendor/repo/.github/workflows/ci.yml",
            "pkg/.fcode-notes/readme.txt",
        ] {
            let path = dir.path().join(relative);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("parent");
            std::fs::write(&path, "public").expect("file");
            policy
                .authorize_path(&path, Access::Read)
                .unwrap_or_else(|error| panic!("{relative} must remain readable: {error}"));
        }
    }

    #[test]
    fn repo_hard_deny_rejects_patterns_outside_the_workspace() {
        let dir = tempfile::tempdir().expect("tempdir");
        for pattern in [
            "/",
            "~",
            "/etc/passwd",
            "~/.ssh",
            "../outside",
            "pkg/../secrets",
            "C:/secrets",
        ] {
            write_policy_file(
                dir.path(),
                &format!("[hard_deny]\npaths = [\"{pattern}\"]\n"),
            );
            let error = Policy::new(dir.path()).expect_err("pattern must be rejected");
            assert!(matches!(error, ToolsError::PolicyDenied(_)), "{error:?}");
            let message = error.to_string();
            assert!(
                message.contains("relative to the workspace") && message.contains(pattern),
                "{message}"
            );
        }
        write_policy_file(dir.path(), "[hard_deny]\npatterns = [\"../escape\"]\n");
        assert!(matches!(
            Policy::new(dir.path()),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn hard_deny_covers_env_variants_git_fcode_and_keychains() {
        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Policy::new(dir.path()).expect("policy");
        for relative in [
            ".env-local",
            ".env-production",
            ".envrc",
            ".git/config",
            ".fcode/policy.toml",
            "Library/Keychains/login.keychain-db",
        ] {
            let path = dir.path().join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("parent");
            }
            std::fs::write(&path, "secret").expect("secret file");
            for access in [Access::Read, Access::Write] {
                assert!(
                    matches!(
                        policy.authorize_path(&path, access),
                        Err(ToolsError::PolicyDenied(_))
                    ),
                    "{relative} must be hard-denied for {access:?}"
                );
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn policy_new_rejects_dangling_and_symlinked_policy_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join(".fcode")).expect("policy dir");
        let policy_file = dir.path().join(".fcode").join("policy.toml");
        std::os::unix::fs::symlink(dir.path().join("missing-policy.toml"), &policy_file)
            .expect("dangling symlink");
        assert!(matches!(
            Policy::new(dir.path()),
            Err(ToolsError::PolicyDenied(_))
        ));

        let outside = tempfile::tempdir().expect("outside");
        std::fs::write(
            outside.path().join("policy.toml"),
            "[allowlist]\npaths = []\n",
        )
        .expect("outside policy");
        std::fs::remove_file(&policy_file).expect("remove dangling link");
        std::os::unix::fs::symlink(outside.path().join("policy.toml"), &policy_file)
            .expect("policy symlink");
        assert!(matches!(
            Policy::new(dir.path()),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn policy_new_propagates_policy_lookup_permission_error() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        write_policy_file(dir.path(), "[allowlist]\npaths = [\"src/**\"]\n");
        let policy_dir = dir.path().join(".fcode");
        std::fs::set_permissions(&policy_dir, std::fs::Permissions::from_mode(0o000))
            .expect("restrict policy dir");
        let unreadable = std::fs::read_to_string(policy_dir.join("policy.toml")).is_err();
        let result = Policy::new(dir.path());
        std::fs::set_permissions(&policy_dir, std::fs::Permissions::from_mode(0o755))
            .expect("restore policy dir");
        if !unreadable {
            return;
        }
        assert!(matches!(result, Err(ToolsError::Io(_))));
    }

    #[test]
    fn windows_prefix_and_drive_letter_path_helpers_normalize() {
        assert_eq!(
            strip_verbatim_prefix("//?/C:/review/repo/secrets"),
            "C:/review/repo/secrets"
        );
        assert_eq!(
            strip_verbatim_prefix("//?/UNC/server/share/secrets"),
            "//server/share/secrets"
        );
        assert!(is_absolute_pattern("C:/review/repo/src"));
        assert!(is_absolute_pattern("//server/share/src"));
        assert!(!is_absolute_pattern("src/**"));
        assert!(slash_path_starts_with(
            "C:/review/repo/secrets/key.txt",
            "C:/review/repo/secrets",
            false
        ));
        assert!(slash_path_starts_with(
            "c:/review/repo/secrets/key.txt",
            "C:/review/repo/secrets",
            true
        ));
        assert!(!slash_path_starts_with(
            "C:/review/repo/secrets2/key.txt",
            "C:/review/repo/secrets",
            false
        ));
    }

    #[test]
    fn canonical_match_string_normalizes_windows_path_spellings() {
        assert_eq!(
            canonical_match_string(Path::new("//?/C:/Review/Repo/Secrets")),
            canonical_match_string(Path::new(r"c:\Review\Repo\Secrets"))
        );
        assert_eq!(
            canonical_match_string(Path::new("//?/c:/Review/Repo")),
            canonical_match_string(Path::new("C:/Review/Repo"))
        );
        assert_eq!(
            normalize_match_text("//?/UNC/server/share/secrets"),
            "//server/share/secrets"
        );
    }

    #[cfg(unix)]
    #[test]
    fn canonical_match_string_resolves_existing_alias_on_both_sides() {
        let dir = tempfile::tempdir().expect("tempdir");
        let long = dir.path().join("LongDirectoryName");
        std::fs::create_dir_all(&long).expect("long");
        std::fs::write(long.join("key.txt"), "key").expect("key");
        let alias = dir.path().join("LONGDI~1");
        std::os::unix::fs::symlink(&long, &alias).expect("alias");
        let rule = canonical_match_string(&alias.join("key.txt"));
        let path = canonical_match_string(&long.join("key.txt"));
        assert_eq!(rule, path);
        assert!(slash_path_starts_with(
            &path,
            &canonical_match_string(&alias),
            true
        ));
    }

    #[cfg(windows)]
    #[test]
    fn windows_absolute_hard_deny_rule_matches_canonical_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secrets = dir.path().join("secrets");
        std::fs::create_dir(&secrets).expect("secrets");
        std::fs::write(secrets.join("key.txt"), "key").expect("key");
        let policy = Policy::new(dir.path())
            .expect("policy")
            .with_hard_deny(secrets.clone());
        assert!(matches!(
            policy.authorize_path(
                std::fs::canonicalize(secrets.join("key.txt")).unwrap(),
                Access::Read
            ),
            Err(ToolsError::PolicyDenied(_))
        ));

        let pattern = secrets.to_string_lossy().replace('\\', "\\\\");
        write_policy_file(
            dir.path(),
            &format!("[hard_deny]\npaths = [\"{pattern}\"]\n"),
        );
        assert!(matches!(
            Policy::new(dir.path()),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn allowlist_prefix_matching_is_case_sensitive_on_unix() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("src");
        std::fs::create_dir_all(dir.path().join("SRC")).expect("SRC");
        std::fs::create_dir_all(dir.path().join("abs-src")).expect("abs-src");
        std::fs::create_dir_all(dir.path().join("ABS-SRC")).expect("ABS-SRC");
        let absolute = dir
            .path()
            .join("abs-src")
            .to_string_lossy()
            .replace('\\', "\\\\");
        write_policy_file(
            dir.path(),
            &format!("[allowlist]\npaths = [\"src\", \"{absolute}\"]\n"),
        );
        let policy = Policy::new(dir.path()).expect("policy");
        policy
            .authorize_path(dir.path().join("src/main.rs"), Access::Write)
            .expect("relative allowlisted path");
        policy
            .authorize_path(dir.path().join("abs-src/main.rs"), Access::Write)
            .expect("absolute allowlisted path");
        assert!(matches!(
            policy.authorize_path(dir.path().join("SRC/main.rs"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
        assert!(matches!(
            policy.authorize_path(dir.path().join("ABS-SRC/main.rs"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[cfg(windows)]
    #[test]
    fn windows_drive_letter_absolute_allowlist_path_matches() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("src");
        let pattern = dir
            .path()
            .join("src")
            .to_string_lossy()
            .replace('\\', "\\\\");
        write_policy_file(
            dir.path(),
            &format!("[allowlist]\npaths = [\"{pattern}\"]\n"),
        );
        let policy = Policy::new(dir.path()).expect("policy");
        policy
            .authorize_path(dir.path().join("src/main.rs"), Access::Write)
            .expect("drive-letter allowlisted path");
        assert!(matches!(
            policy.authorize_path(dir.path().join("other/main.rs"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn save_preserves_write_restriction_and_unrestricted_state() {
        let restricted_dir = tempfile::tempdir().expect("restricted");
        write_policy_file(restricted_dir.path(), "[allowlist]\npaths = []\n");
        let restricted = Policy::new(restricted_dir.path()).expect("policy");
        assert!(restricted.allowlist_restricts_writes);
        save_policy_file(restricted_dir.path(), &restricted).expect("save restricted");
        let reloaded = Policy::new(restricted_dir.path()).expect("reload restricted");
        assert!(reloaded.allowlist_restricts_writes);
        assert!(matches!(
            reloaded.authorize_path(restricted_dir.path().join("anything.rs"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));

        let unrestricted_dir = tempfile::tempdir().expect("unrestricted");
        let unrestricted = Policy::new(unrestricted_dir.path())
            .expect("policy")
            .with_allowlist_entry(AllowlistEntry::command("cargo"));
        assert!(!unrestricted.allowlist_restricts_writes);
        save_policy_file(unrestricted_dir.path(), &unrestricted).expect("save unrestricted");
        let reloaded = Policy::new(unrestricted_dir.path()).expect("reload unrestricted");
        assert!(!reloaded.allowlist_restricts_writes);
        reloaded
            .authorize_path(unrestricted_dir.path().join("anything.rs"), Access::Write)
            .expect("unrestricted policy keeps ordinary writes");
    }

    #[cfg(unix)]
    #[test]
    fn save_rejects_symlinked_policy_directory() {
        let root = tempfile::tempdir().expect("root");
        let outside = tempfile::tempdir().expect("outside");
        std::os::unix::fs::symlink(outside.path(), root.path().join(".fcode"))
            .expect("symlink .fcode");
        let source = tempfile::tempdir().expect("source");
        let policy = Policy::new(source.path()).expect("source policy");
        assert!(save_policy_file(root.path(), &policy).is_err());
        assert!(!outside.path().join("policy.toml").exists());
    }

    #[cfg(unix)]
    #[test]
    fn save_replaces_symlinked_policy_file_without_following() {
        let root = tempfile::tempdir().expect("root");
        let outside = tempfile::tempdir().expect("outside");
        let victim = outside.path().join("victim.toml");
        std::fs::write(&victim, "original").expect("victim");
        std::fs::create_dir(root.path().join(".fcode")).expect("policy dir");
        let policy_file = root.path().join(".fcode").join("policy.toml");
        std::os::unix::fs::symlink(&victim, &policy_file).expect("policy symlink");
        let source = tempfile::tempdir().expect("source");
        let policy = Policy::new(source.path()).expect("source policy");
        save_policy_file(root.path(), &policy).expect("save policy");
        assert_eq!(
            std::fs::read_to_string(&victim).expect("victim"),
            "original"
        );
        let metadata = std::fs::symlink_metadata(&policy_file).expect("policy metadata");
        assert!(!metadata.file_type().is_symlink());
        assert!(
            std::fs::read_to_string(&policy_file)
                .unwrap()
                .contains("hard_deny")
        );
    }

    #[cfg(unix)]
    #[test]
    fn save_is_atomic_and_preserves_policy_on_write_failure() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempfile::tempdir().expect("root");
        let original = "[allowlist]\npaths = []\n";
        write_policy_file(root.path(), original);
        let policy_dir = root.path().join(".fcode");
        let policy_file = policy_dir.join("policy.toml");
        std::fs::set_permissions(&policy_file, std::fs::Permissions::from_mode(0o644))
            .expect("writable policy");
        std::fs::set_permissions(&policy_dir, std::fs::Permissions::from_mode(0o555))
            .expect("readonly dir");
        let probe = policy_dir.join(".write-probe");
        let privileged = std::fs::write(&probe, "probe").is_ok();
        if privileged {
            let _ = std::fs::remove_file(&probe);
        }
        let source = tempfile::tempdir().expect("source");
        let policy = Policy::new(source.path()).expect("source policy");
        let result = save_policy_file(root.path(), &policy);
        let preserved = std::fs::read_to_string(&policy_file).expect("read original");
        std::fs::set_permissions(&policy_dir, std::fs::Permissions::from_mode(0o755))
            .expect("restore dir");
        if privileged {
            return;
        }
        assert!(result.is_err(), "atomic save must fail without writing");
        assert_eq!(preserved, original);
    }

    #[test]
    fn long_hard_deny_patterns_are_rejected_and_globs_are_iterative() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pattern = "*".repeat(MAX_POLICY_PATTERN_BYTES + 1);
        write_policy_file(
            dir.path(),
            &format!("[hard_deny]\npaths = [\"{pattern}\"]\n"),
        );
        assert!(matches!(
            Policy::new(dir.path()),
            Err(ToolsError::PolicyDenied(_))
        ));

        let long = "*".repeat(65_536);
        assert!(glob_match(&long, "some/path", true, true));
        assert!(!glob_match("a*b", "ac", true, false));
    }
}
