// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Repository policy gate and AppContainer-safe path resolution.
//!
//! A workspace may persist repo-scoped rules in `.fcode/policy.toml`. Repository
//! policy is untrusted workspace content: it may only tighten the boundary by
//! adding hard deny paths and restricting writes to workspace paths. It can
//! never widen or self-grant shell command execution beyond the built-in and
//! operator allowlists. Hard deny paths are always enforced first and cannot be
//! removed or overridden by repository policy, allowlist entries, symlinks,
//! or parent traversal.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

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
/// path component prefixes, and `*`/`?`/`**` globs. Matching is case
/// insensitive so a differently cased credential path on a case-insensitive
/// filesystem cannot bypass the check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardDenySet(BTreeSet<PathBuf>);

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
            "*.env",
            "*.env.*",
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
        Self(patterns.into_iter().map(PathBuf::from).collect())
    }

    /// Insert one additional pattern.
    pub fn insert(&mut self, pattern: impl Into<PathBuf>) {
        self.0.insert(pattern.into());
    }

    /// Whether any pattern is present.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Number of hard deny patterns.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    fn is_denied(&self, root: &Path, path: &Path) -> bool {
        let normalized = normalize_for_match(path);
        let canonical = std::fs::canonicalize(&normalized).ok();
        for pattern in &self.0 {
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
        let policy_file = root.join(".fcode").join("policy.toml");
        if policy_file.exists() {
            let loaded = load_policy_file(&policy_file)?;
            for pattern in loaded.hard_deny.0 {
                hard_deny.insert(pattern);
            }
            allowlist = loaded.allowlist;
            allowlist_restricts_writes = loaded.restrict_writes;
        }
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
        if pattern.starts_with('/') || pattern.starts_with('~') {
            let expanded = expand_tilde(Path::new(pattern));
            let normalized = normalize_for_match(&expanded);
            if has_glob(pattern) {
                return glob_match(
                    &slash_string(&normalized),
                    &slash_string(path),
                    true,
                    cfg!(windows),
                );
            }
            return path_starts_with(path, &normalized);
        }
        let candidate = slash_string(candidate);
        if has_glob(pattern) {
            return glob_match(pattern, &candidate, false, cfg!(windows));
        }
        let pattern_path = Path::new(pattern);
        path_starts_with(Path::new(&candidate), pattern_path)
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

/// Load policy from `.fcode/policy.toml`.
fn load_policy_file(policy_file: &Path) -> Result<LoadedPolicy, ToolsError> {
    let content = std::fs::read_to_string(policy_file)?;
    let value: toml::Value = toml::from_str(&content).map_err(|error| {
        ToolsError::PolicyDenied(format!("invalid {}: {error}", policy_file.display()))
    })?;
    let table = value.as_table().ok_or_else(|| {
        ToolsError::PolicyDenied(format!(
            "invalid {}: expected a table",
            policy_file.display()
        ))
    })?;

    let mut hard_deny = HardDenySet(BTreeSet::new());
    if let Some(section) = table.get("hard_deny") {
        match section {
            toml::Value::Array(_) => {
                for pattern in parse_string_array(section, "hard_deny")? {
                    hard_deny.insert(pattern);
                }
            }
            toml::Value::Table(section_table) => {
                if let Some(paths) = section_table
                    .get("paths")
                    .or_else(|| section_table.get("patterns"))
                {
                    for pattern in parse_string_array(paths, "hard_deny.paths")? {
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
        patterns.push(text.to_string());
    }
    Ok(patterns)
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
        .0
        .iter()
        .map(|path| Value::String(path.to_string_lossy().into_owned()))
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
    document.insert("allowlist".to_string(), Value::Table(allow_table));

    let content = toml::to_string_pretty(&Value::Table(document)).map_err(|error| {
        ToolsError::PolicyDenied(format!("cannot serialize .fcode/policy.toml: {error}"))
    })?;
    let policy_file = root.join(".fcode").join("policy.toml");
    if let Some(parent) = policy_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&policy_file, content)?;
    Ok(())
}

/// Whether a path is denied by the built-in hard deny set.
#[must_use]
pub(crate) fn builtin_hard_deny_denies(path: &Path) -> bool {
    HardDenySet::builtin().is_denied(Path::new("/"), path)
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

fn slash_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn has_glob(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?')
}

fn lowercase(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

fn path_starts_with(candidate: &Path, prefix: &Path) -> bool {
    let mut candidate_components = candidate.components();
    for prefix_component in prefix.components() {
        let Some(candidate_component) = candidate_components.next() else {
            return false;
        };
        if !candidate_component
            .as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&prefix_component.as_os_str().to_string_lossy())
        {
            return false;
        }
    }
    true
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

fn hard_pattern_matches(pattern: &Path, candidate: &Path, root: &Path) -> bool {
    let pattern_text = pattern.to_string_lossy().replace('\\', "/");
    let pattern_text = pattern_text.trim();
    if pattern_text.is_empty() {
        return false;
    }
    let candidate_slash = slash_string(candidate);
    let candidate_lower = lowercase(&candidate_slash);

    // Tilde patterns deny both the expanded home prefix and any path that
    // contains the same sensitive relative component sequence (for example
    // a temporary directory mounted as a home directory).
    if pattern_text == "~" {
        if let Some(home) = home_dir() {
            return path_starts_with(candidate, &normalize_for_match(&home));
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
            let expanded = normalize_for_match(&home.join(relative));
            if has_glob(relative) {
                return glob_match(
                    &lowercase(&slash_string(&expanded)),
                    &candidate_lower,
                    true,
                    true,
                );
            }
            return path_starts_with(candidate, &expanded);
        }
        return false;
    }

    let expanded_pattern = expand_tilde(Path::new(pattern_text));
    let pattern_is_absolute = expanded_pattern.is_absolute();
    let pattern_slash = slash_string(&expanded_pattern);
    let pattern_lower = lowercase(&pattern_slash);

    if has_glob(&pattern_slash) {
        if pattern_is_absolute {
            return glob_match(&pattern_lower, &candidate_lower, true, true);
        }
        if let Ok(relative) = candidate.strip_prefix(root) {
            let relative = lowercase(&slash_string(relative));
            if glob_match(&pattern_lower, &relative, true, true) {
                return true;
            }
        }
        // Basename patterns such as `*.env` or `*.pem` match at any depth.
        if !pattern_slash.contains('/')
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
        return path_starts_with(candidate, &normalize_for_match(&expanded_pattern));
    }

    // No slash: match a basename anywhere (id_rsa) and a workspace-relative
    // prefix (secrets).
    if !pattern_text.contains('/')
        && let Some(file_name) = candidate.file_name()
        && file_name
            .to_string_lossy()
            .eq_ignore_ascii_case(pattern_text)
    {
        return true;
    }
    let rooted = normalize_for_match(&root.join(&expanded_pattern));
    path_starts_with(candidate, &rooted)
}

fn glob_match(pattern: &str, text: &str, star_crosses_sep: bool, case_insensitive: bool) -> bool {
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
    let mut memo = vec![vec![None; text.len() + 1]; pattern.len() + 1];
    glob_match_inner(&pattern, &text, 0, 0, star_crosses_sep, &mut memo)
}

fn glob_match_inner(
    pattern: &[char],
    text: &[char],
    pattern_index: usize,
    text_index: usize,
    star_crosses_sep: bool,
    memo: &mut [Vec<Option<bool>>],
) -> bool {
    if let Some(result) = memo[pattern_index][text_index] {
        return result;
    }
    let result = if pattern_index == pattern.len() {
        text_index == text.len()
    } else {
        match pattern[pattern_index] {
            '*' => {
                let double_star =
                    pattern_index + 1 < pattern.len() && pattern[pattern_index + 1] == '*';
                let next_pattern = pattern_index + if double_star { 2 } else { 1 };
                let matches_empty = glob_match_inner(
                    pattern,
                    text,
                    next_pattern,
                    text_index,
                    star_crosses_sep,
                    memo,
                );
                if matches_empty {
                    true
                } else if text_index < text.len()
                    && (star_crosses_sep || double_star || text[text_index] != '/')
                {
                    glob_match_inner(
                        pattern,
                        text,
                        pattern_index,
                        text_index + 1,
                        star_crosses_sep,
                        memo,
                    )
                } else {
                    false
                }
            }
            '?' => {
                text_index < text.len()
                    && (star_crosses_sep || text[text_index] != '/')
                    && glob_match_inner(
                        pattern,
                        text,
                        pattern_index + 1,
                        text_index + 1,
                        star_crosses_sep,
                        memo,
                    )
            }
            literal => {
                text_index < text.len()
                    && text[text_index] == literal
                    && glob_match_inner(
                        pattern,
                        text,
                        pattern_index + 1,
                        text_index + 1,
                        star_crosses_sep,
                        memo,
                    )
            }
        }
    };
    memo[pattern_index][text_index] = Some(result);
    result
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
}
