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
const BUILTIN_HARD_DENY_PATTERNS: [&str; 32] = [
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

const MAX_GLOB_MATCH_STEPS: usize = 1_000_000;

#[cfg(test)]
thread_local! {
    static GLOB_STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn glob_steps() -> u64 {
    GLOB_STEPS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn add_glob_steps(steps: u64) {
    GLOB_STEPS.with(|cell| cell.set(cell.get() + steps));
}

#[cfg(test)]
thread_local! {
    static HARD_CANDIDATE_VIEWS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn hard_candidate_views() -> u64 {
    HARD_CANDIDATE_VIEWS.with(std::cell::Cell::get)
}

#[derive(Debug, Clone, Copy)]
struct GlobBudget {
    remaining: usize,
    exhausted: bool,
}

impl GlobBudget {
    fn new() -> Self {
        Self {
            remaining: MAX_GLOB_MATCH_STEPS,
            exhausted: false,
        }
    }

    fn charge(&mut self, steps: usize) -> bool {
        if self.exhausted {
            return false;
        }
        #[cfg(test)]
        add_glob_steps(steps.min(self.remaining) as u64);
        if steps > self.remaining {
            self.remaining = 0;
            self.exhausted = true;
            return false;
        }
        self.remaining -= steps;
        true
    }
}

#[derive(Debug, Clone)]
struct CompiledHardPattern {
    pattern_text: String,
    kind: HardPatternKind,
    /// Deny path whose current canonical target is resolved at check time.
    ///
    /// Rules whose only anchored check is a literal prefix keep the as-written
    /// prefix in `kind` and re-resolve this source on every check, so a deny
    /// holds in its written form and for the current canonical target even
    /// when a symlink behind it is replaced while the policy stays in memory.
    live_source: Option<PathBuf>,
    /// True for repository or programmatic patterns; built-in defaults stay false.
    explicit: bool,
}

#[derive(Debug, Clone)]
enum HardPatternKind {
    Empty,
    Home {
        home_lower: Option<String>,
    },
    HomeRelative {
        relative_lower: String,
        component_sequence_lower: Vec<String>,
        relative_has_glob: bool,
        expanded_lower: Option<String>,
    },
    Absolute {
        pattern_lower: String,
        has_glob: bool,
    },
    RelativeGlob {
        pattern_lower: String,
        has_path_separator: bool,
    },
    RelativePath {
        contains_component: bool,
        component_sequence_lower: Vec<String>,
        rooted_lower: String,
    },
}

struct HardCandidate {
    text_lower: String,
    components_lower: Vec<String>,
    relative_lower: Option<String>,
    file_name: Option<String>,
}

impl HardCandidate {
    fn new(path: &Path, root: &Path) -> Self {
        #[cfg(test)]
        HARD_CANDIDATE_VIEWS.with(|cell| cell.set(cell.get() + 1));
        let text = canonical_match_string(path);
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let relative_lower = path
            .strip_prefix(root)
            .ok()
            .map(|relative| lowercase(&path_match_string(relative)));
        let components_lower = candidate_components_lower(path);
        Self {
            text_lower: lowercase(&text),
            components_lower,
            relative_lower,
            file_name,
        }
    }
}

fn candidate_components_lower(path: &Path) -> Vec<String> {
    path.components()
        .map(|component| lowercase(&component.as_os_str().to_string_lossy()))
        .collect()
}

fn component_sequence_lower_from_path(path: &Path) -> Vec<String> {
    path.components()
        .filter(|component| !matches!(component, Component::CurDir | Component::RootDir))
        .map(|component| lowercase(&component.as_os_str().to_string_lossy()))
        .collect()
}

fn sequence_matches(candidate: &[String], sequence: &[String]) -> bool {
    if sequence.is_empty() || sequence.len() > candidate.len() {
        return false;
    }
    candidate
        .windows(sequence.len())
        .any(|window| window == sequence)
}

fn path_has_ntfs_stream_component(path: &Path) -> bool {
    path.components().any(|component| match component {
        Component::Normal(value) => value.to_string_lossy().contains(':'),
        _ => false,
    })
}

fn compile_hard_pattern(pattern: &Path, root: &Path) -> CompiledHardPattern {
    let mut live_source: Option<PathBuf> = None;
    let pattern_text = pattern
        .to_string_lossy()
        .replace('\\', "/")
        .trim()
        .to_string();
    let kind = if pattern_text.is_empty() {
        HardPatternKind::Empty
    } else if pattern_text == "~" {
        HardPatternKind::Home {
            home_lower: home_dir().map(|home| lowercase(&canonical_match_string(&home))),
        }
    } else if let Some(relative) = pattern_text
        .strip_prefix("~/")
        .or_else(|| pattern_text.strip_prefix("~\\"))
    {
        let relative = relative.trim_start_matches('/');
        let relative_path = Path::new(relative);
        let relative_has_glob = has_glob(relative);
        let component_sequence_lower = component_sequence_lower_from_path(relative_path);
        let expanded_lower =
            home_dir().map(|home| lowercase(&canonical_match_string(&home.join(relative))));
        HardPatternKind::HomeRelative {
            relative_lower: lowercase(relative),
            component_sequence_lower,
            relative_has_glob,
            expanded_lower,
        }
    } else {
        let expanded_pattern = expand_tilde(Path::new(&pattern_text));
        if is_absolute_pattern(&pattern_text) {
            let pattern_slash = canonical_match_string(&expanded_pattern);
            let has_glob = has_glob(&pattern_slash);
            let pattern_lower = if has_glob {
                lowercase(&pattern_slash)
            } else {
                // Keep the as-written prefix; the current canonical target is
                // resolved at check time through `live_source` instead of
                // caching the filesystem identity of this compile.
                lowercase(&path_match_string(&normalize_for_match(&expanded_pattern)))
            };
            if !has_glob {
                live_source = Some(expanded_pattern);
            }
            HardPatternKind::Absolute {
                has_glob,
                pattern_lower,
            }
        } else {
            let pattern_slash = path_match_string(&expanded_pattern);
            let pattern_lower = lowercase(&pattern_slash);
            let has_path_separator = pattern_text.contains('/');
            if has_glob(&pattern_slash) {
                HardPatternKind::RelativeGlob {
                    pattern_lower,
                    has_path_separator,
                }
            } else {
                let contains_component = !has_path_separator;
                let component_sequence_lower = if contains_component {
                    component_sequence_lower_from_path(Path::new(&pattern_text))
                } else {
                    Vec::new()
                };
                // The as-written root-anchored prefix. A component-sequence
                // rule also matches at any depth, so the deny path's current
                // canonical target is resolved at check time through
                // `live_source` for every literal relative rule.
                let rooted_source = root.join(&expanded_pattern);
                let rooted_lower =
                    lowercase(&path_match_string(&normalize_for_match(&rooted_source)));
                live_source = Some(rooted_source);
                HardPatternKind::RelativePath {
                    contains_component,
                    component_sequence_lower,
                    rooted_lower,
                }
            }
        }
    };
    CompiledHardPattern {
        pattern_text,
        kind,
        live_source,
        explicit: false,
    }
}

fn hard_deny_skill_root_prefixes(path: &Path) -> Vec<String> {
    let normalized = lowercase(&path_match_string(&normalize_for_match(path)));
    let canonical = lowercase(&canonical_match_string(path));
    if normalized == canonical {
        vec![normalized]
    } else {
        vec![normalized, canonical]
    }
}

fn candidate_under_any_prefix(
    normalized: &HardCandidate,
    canonical: Option<&HardCandidate>,
    prefixes: &[String],
) -> bool {
    prefixes.iter().any(|prefix| {
        slash_path_starts_with(&normalized.text_lower, prefix, true)
            || canonical.is_some_and(|canonical| {
                slash_path_starts_with(&canonical.text_lower, prefix, true)
            })
    })
}

fn hard_pattern_matches_compiled(
    compiled: &CompiledHardPattern,
    candidate: &HardCandidate,
    budget: &mut GlobBudget,
) -> bool {
    let pattern_text = compiled.pattern_text.as_str();
    if pattern_text.is_empty() {
        return false;
    }
    if is_env_template_pattern(pattern_text)
        && candidate
            .file_name
            .as_deref()
            .is_some_and(is_public_env_template_name)
        && let HardPatternKind::RelativeGlob {
            pattern_lower,
            has_path_separator: false,
        } = &compiled.kind
    {
        let len = candidate.components_lower.len();
        let ancestors = &candidate.components_lower[..len.saturating_sub(1)];
        if ancestors
            .iter()
            .any(|component| glob_match_bounded(pattern_lower, component, true, true, budget))
        {
            return true;
        }
        if budget.exhausted {
            return true;
        }
        return false;
    }
    match &compiled.kind {
        HardPatternKind::Empty => false,
        HardPatternKind::Home { home_lower } => home_lower
            .as_deref()
            .is_some_and(|home| slash_path_starts_with(&candidate.text_lower, home, true)),
        HardPatternKind::HomeRelative {
            relative_lower,
            component_sequence_lower,
            relative_has_glob,
            expanded_lower,
        } => {
            if *relative_has_glob
                && glob_match_bounded(relative_lower, &candidate.text_lower, true, true, budget)
            {
                return true;
            }
            if sequence_matches(&candidate.components_lower, component_sequence_lower) {
                return true;
            }
            if let Some(expanded_lower) = expanded_lower {
                if *relative_has_glob {
                    return glob_match_bounded(
                        expanded_lower,
                        &candidate.text_lower,
                        true,
                        true,
                        budget,
                    );
                }
                return slash_path_starts_with(&candidate.text_lower, expanded_lower, true);
            }
            false
        }
        HardPatternKind::Absolute {
            pattern_lower,
            has_glob,
        } => {
            if *has_glob {
                glob_match_bounded(pattern_lower, &candidate.text_lower, true, true, budget)
            } else {
                slash_path_starts_with(&candidate.text_lower, pattern_lower, true)
            }
        }
        HardPatternKind::RelativeGlob {
            pattern_lower,
            has_path_separator,
        } => {
            if let Some(relative_lower) = &candidate.relative_lower
                && glob_match_bounded(pattern_lower, relative_lower, true, true, budget)
            {
                return true;
            }
            if !*has_path_separator
                && candidate.components_lower.iter().any(|component| {
                    glob_match_bounded(pattern_lower, component, true, true, budget)
                })
            {
                return true;
            }
            glob_match_bounded(pattern_lower, &candidate.text_lower, true, true, budget)
        }
        HardPatternKind::RelativePath {
            contains_component,
            component_sequence_lower,
            rooted_lower,
        } => {
            if *contains_component
                && sequence_matches(&candidate.components_lower, component_sequence_lower)
            {
                return true;
            }
            slash_path_starts_with(&candidate.text_lower, rooted_lower, true)
        }
    }
}

/// Hard deny patterns that cannot be overridden by any allowlist entry.
///
/// Patterns support `~` expansion, absolute paths, workspace-relative paths,
/// path components at any depth, and `*`/`?`/`**` globs. Matching is case
/// insensitive so a differently cased credential path on a case-insensitive
/// filesystem cannot bypass the check.
#[derive(Debug, Clone)]
pub struct HardDenySet {
    patterns: BTreeSet<PathBuf>,
    explicit_patterns: BTreeSet<PathBuf>,
    root: Option<PathBuf>,
    compiled: Vec<CompiledHardPattern>,
}

impl PartialEq for HardDenySet {
    fn eq(&self, other: &Self) -> bool {
        self.patterns == other.patterns
            && self.explicit_patterns == other.explicit_patterns
            && self.root == other.root
    }
}

impl Eq for HardDenySet {}

impl HardDenySet {
    /// Default sensitive paths that are always enforced.
    #[must_use]
    pub fn builtin() -> Self {
        let patterns = BUILTIN_HARD_DENY_PATTERNS
            .into_iter()
            .map(PathBuf::from)
            .collect();
        let mut set = Self {
            patterns,
            explicit_patterns: BTreeSet::new(),
            root: None,
            compiled: Vec::new(),
        };
        set.rebuild_compiled();
        set
    }

    fn from_patterns(patterns: BTreeSet<PathBuf>, root: Option<PathBuf>) -> Self {
        let explicit_patterns = patterns.clone();
        let mut set = Self {
            patterns,
            explicit_patterns,
            root,
            compiled: Vec::new(),
        };
        set.rebuild_compiled();
        set
    }

    fn rebuild_compiled(&mut self) {
        let root = self.root.clone().unwrap_or_else(|| PathBuf::from("/"));
        self.compiled = self
            .patterns
            .iter()
            .map(|pattern| {
                let mut compiled = compile_hard_pattern(pattern, &root);
                compiled.explicit = self.explicit_patterns.contains(pattern);
                compiled
            })
            .collect();
    }

    /// Insert one additional pattern.
    pub fn insert(&mut self, pattern: impl Into<PathBuf>) {
        let pattern = pattern.into();
        let added = self.patterns.insert(pattern.clone());
        let marked = self.explicit_patterns.insert(pattern.clone());
        if added {
            let root = self.root.clone().unwrap_or_else(|| PathBuf::from("/"));
            let mut compiled = compile_hard_pattern(&pattern, &root);
            compiled.explicit = true;
            self.compiled.push(compiled);
        } else if marked {
            self.rebuild_compiled();
        }
    }

    fn extend_patterns(&mut self, patterns: impl IntoIterator<Item = PathBuf>) {
        let mut changed = false;
        for pattern in patterns {
            changed |= self.patterns.insert(pattern.clone());
            changed |= self.explicit_patterns.insert(pattern);
        }
        if changed {
            self.rebuild_compiled();
        }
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
        self.rebuild_compiled();
        self
    }

    fn is_denied(&self, root: &Path, path: &Path) -> bool {
        self.is_denied_with_skill_exemption(root, path, false)
    }

    fn is_denied_for_skill(&self, root: &Path, path: &Path) -> bool {
        self.is_denied_with_skill_exemption(root, path, true)
    }

    fn is_denied_with_skill_exemption(
        &self,
        root: &Path,
        path: &Path,
        exempt_builtin_skill_roots: bool,
    ) -> bool {
        if cfg!(windows) && path_has_ntfs_stream_component(path) {
            return true;
        }
        let normalized = normalize_for_match(path);
        let candidate_normalized = HardCandidate::new(&normalized, root);
        let canonical_path = std::fs::canonicalize(&normalized).ok();
        let candidate_canonical = canonical_path
            .as_deref()
            .map(|canonical| HardCandidate::new(canonical, root));
        let workspace_skill_prefixes =
            hard_deny_skill_root_prefixes(&root.join(".fcode").join("skills"));
        let global_skill_prefixes =
            hard_deny_skill_root_prefixes(&fcode_protocol::paths::config_dir().join("skills"));
        let mut budget = GlobBudget::new();
        for compiled in &self.compiled {
            let exempt_skill_root_pattern = exempt_builtin_skill_roots
                && !compiled.explicit
                && match compiled.pattern_text.as_str() {
                    ".fcode" => candidate_under_any_prefix(
                        &candidate_normalized,
                        candidate_canonical.as_ref(),
                        &workspace_skill_prefixes,
                    ),
                    "~/.config/fcode" | "~/.config/fcode-dev" | "~/.config/fcode-rc" => {
                        candidate_under_any_prefix(
                            &candidate_normalized,
                            candidate_canonical.as_ref(),
                            &global_skill_prefixes,
                        )
                    }
                    _ => false,
                };
            if exempt_skill_root_pattern {
                continue;
            }
            if hard_pattern_matches_compiled(compiled, &candidate_normalized, &mut budget) {
                return true;
            }
            if budget.exhausted {
                return true;
            }
            if let Some(canonical) = &candidate_canonical {
                if hard_pattern_matches_compiled(compiled, canonical, &mut budget) {
                    return true;
                }
                if budget.exhausted {
                    return true;
                }
            }
            if let Some(source) = &compiled.live_source {
                // Resolve the deny path's current canonical target now, so a
                // symlink replaced since compilation cannot lift the deny in
                // either spelling. A missing deny path resolves to its
                // as-written prefix, which the compiled rule already checks.
                let live_lower = lowercase(&canonical_match_string(source));
                if slash_path_starts_with(&candidate_normalized.text_lower, &live_lower, true)
                    || candidate_canonical.as_ref().is_some_and(|canonical| {
                        slash_path_starts_with(&canonical.text_lower, &live_lower, true)
                    })
                {
                    return true;
                }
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
        let candidate_lower = lowercase(path);
        let candidate_relative_lower = if root == "/" {
            lowercase(path.trim_start_matches('/'))
        } else if path == root {
            String::new()
        } else if let Some(relative) = path
            .strip_prefix(root)
            .and_then(|relative| relative.strip_prefix('/'))
        {
            lowercase(relative)
        } else {
            candidate_lower.clone()
        };
        let file_name = path.rsplit('/').next().unwrap_or(path);
        let components_lower: Vec<String> = path
            .split('/')
            .filter(|part| !part.is_empty())
            .map(lowercase)
            .collect();
        let mut budget = GlobBudget::new();
        for pattern in &self.patterns {
            if hard_pattern_matches_posix(
                pattern,
                root,
                &candidate_lower,
                &candidate_relative_lower,
                file_name,
                &components_lower,
                &mut budget,
            ) {
                return true;
            }
            if budget.exhausted {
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
                    if !metadata.is_file() {
                        return Err(ToolsError::PolicyDenied(format!(
                            "{} must be a regular file",
                            policy_file.display()
                        )));
                    }
                    let loaded = load_policy_file(&policy_file)?;
                    hard_deny.extend_patterns(loaded.hard_deny.patterns);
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

    /// Authorize a skill file path against the hard-deny rules.
    ///
    /// Skill files under the standard workspace (`<root>/.fcode/skills`) and
    /// the active profile's global (`config_dir()/skills`, by default
    /// `~/.config/fcode/skills`) skill roots are exempt from the built-in
    /// config-directory hard-deny patterns that cover those roots.
    /// Repository-configured hard-deny rules and every other built-in pattern
    /// still apply, so a workspace policy can deny a skill path explicitly.
    ///
    /// # Errors
    ///
    /// Returns [`ToolsError::PolicyDenied`] when a hard-deny rule covers the
    /// path.
    pub fn authorize_skill_path(&self, path: impl AsRef<Path>) -> Result<(), ToolsError> {
        let path = path.as_ref();
        if self.hard_deny.is_denied_for_skill(&self.root, path) {
            return Err(ToolsError::PolicyDenied(format!(
                "{} is a protected path and cannot be read as a skill",
                path.display()
            )));
        }
        Ok(())
    }

    /// Check if a path is allowed by the repo-scoped allowlist.
    fn check_allowlist(&self, path: &Path, access: Access) -> bool {
        if access == Access::Read {
            return true;
        }
        if !self.allowlist_restricts_writes {
            return true;
        }
        let mut budget = GlobBudget::new();
        for entry in &self.allowlist {
            if !entry.allow_write {
                continue;
            }
            if self.path_matches_entry(path, &entry.pattern, &mut budget) {
                return true;
            }
            if budget.exhausted {
                return false;
            }
        }
        false
    }

    /// Check if a path matches a workspace allowlist pattern.
    fn path_matches_entry(&self, path: &Path, entry: &Path, budget: &mut GlobBudget) -> bool {
        let candidate = path.strip_prefix(&self.root).unwrap_or(path);
        let pattern = normalize_allowlist_pattern(entry);
        let pattern = pattern.trim().trim_start_matches("./");
        if pattern.is_empty() {
            return false;
        }
        let case_insensitive = cfg!(windows);
        if is_absolute_pattern(pattern) {
            let expanded = expand_tilde(Path::new(pattern));
            let candidate_text = canonical_allowlist_string(path);
            if has_glob(pattern) {
                let pattern_text = canonical_glob_pattern(&expanded);
                return glob_match_bounded(
                    &pattern_text,
                    &candidate_text,
                    false,
                    case_insensitive,
                    budget,
                );
            }
            let pattern_text = canonical_allowlist_string(&expanded);
            return slash_path_starts_with(&candidate_text, &pattern_text, case_insensitive);
        }
        let candidate_text = allowlist_match_string(candidate);
        if has_glob(pattern) {
            return glob_match_bounded(pattern, &candidate_text, false, case_insensitive, budget);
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
    let metadata = std::fs::symlink_metadata(policy_file)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(ToolsError::PolicyDenied(format!(
            "{} must be a regular file",
            policy_file.display()
        )));
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(policy_file)?;
    if !file.metadata()?.is_file() {
        return Err(ToolsError::PolicyDenied(format!(
            "{} must be a regular file",
            policy_file.display()
        )));
    }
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
    parse_policy_content(&content, policy_file)
}

/// Parse policy file content. Shared by loading from disk and by validating
/// serialized output in [`save_policy_file`] before an existing policy file is
/// replaced, so a programmatically built policy can never persist a file that
/// the real loader would reject.
fn parse_policy_content(content: &str, policy_file: &Path) -> Result<LoadedPolicy, ToolsError> {
    let value: toml::Value = toml::from_str(content).map_err(|error| {
        ToolsError::PolicyDenied(format!("invalid {}: {error}", policy_file.display()))
    })?;
    let table = value.as_table().ok_or_else(|| {
        ToolsError::PolicyDenied(format!(
            "invalid {}: expected a table",
            policy_file.display()
        ))
    })?;

    let mut hard_deny_patterns = BTreeSet::new();
    if let Some(section) = table.get("hard_deny") {
        match section {
            toml::Value::Array(_) => {
                for pattern in parse_string_array(section, "hard_deny")? {
                    validate_repo_hard_deny_pattern(&pattern)?;
                    hard_deny_patterns.insert(PathBuf::from(pattern));
                }
            }
            toml::Value::Table(section_table) => {
                if let Some(paths) = section_table
                    .get("paths")
                    .or_else(|| section_table.get("patterns"))
                {
                    for pattern in parse_string_array(paths, "hard_deny.paths")? {
                        validate_repo_hard_deny_pattern(&pattern)?;
                        hard_deny_patterns.insert(PathBuf::from(pattern));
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
    let hard_deny = HardDenySet::from_patterns(hard_deny_patterns, None);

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

    let root = std::fs::canonicalize(root)?;
    let mut document = Map::new();

    let mut hard_paths = Vec::new();
    for path in &policy.hard_deny.patterns {
        let text = path.to_string_lossy();
        let trimmed = text.trim();
        if is_builtin_hard_deny_pattern(trimmed) {
            continue;
        }
        if validate_repo_hard_deny_pattern(trimmed).is_ok() {
            hard_paths.push(Value::String(trimmed.to_string()));
            continue;
        }
        let relative = persistable_relative_hard_deny(path, trimmed, &root)?;
        hard_paths.push(Value::String(relative));
    }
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
    if content.len() > MAX_POLICY_FILE_BYTES {
        return Err(ToolsError::PolicyDenied(format!(
            "serialized .fcode/policy.toml exceeds the {MAX_POLICY_FILE_BYTES} byte policy file limit"
        )));
    }
    // Run the real loader over the serialized text first: empty or overlong
    // patterns that the builders accepted must never replace a valid policy.
    parse_policy_content(&content, &root.join(".fcode").join("policy.toml"))?;
    let policy_dir = prepare_policy_dir(&root)?;
    write_policy_atomic(&policy_dir, content.as_bytes())?;
    Ok(())
}

fn is_builtin_hard_deny_pattern(pattern: &str) -> bool {
    let normalized = pattern.replace('\\', "/");
    let normalized = normalized.trim();
    BUILTIN_HARD_DENY_PATTERNS.contains(&normalized)
}

fn persistable_relative_hard_deny(
    pattern: &Path,
    trimmed: &str,
    root: &Path,
) -> Result<String, ToolsError> {
    if let Ok(relative) = pattern.strip_prefix(root) {
        let relative = relative.to_string_lossy().replace('\\', "/");
        if validate_repo_hard_deny_pattern(&relative).is_ok() {
            return Ok(relative);
        }
    }
    let bytes = trimmed.as_bytes();
    let drive_absolute = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');
    let absolute_like = is_absolute_pattern(trimmed) || trimmed.starts_with('\\') || drive_absolute;
    if absolute_like && !trimmed.starts_with('~') {
        let expanded = expand_tilde(Path::new(trimmed));
        let pattern_norm = if has_glob(trimmed) {
            canonical_glob_pattern(&expanded)
        } else {
            canonical_allowlist_string(&expanded)
        };
        let root_norm = canonical_allowlist_string(root);
        let root_trimmed = root_norm.trim_end_matches('/');
        if let Some(rest) = pattern_norm.strip_prefix(root_trimmed)
            && let Some(relative) = rest.strip_prefix('/')
        {
            let relative = relative.trim();
            if validate_repo_hard_deny_pattern(relative).is_ok() {
                return Ok(relative.to_string());
            }
        }
    }
    Err(ToolsError::PolicyDenied(format!(
        "hard_deny entry `{trimmed}` cannot be persisted in .fcode/policy.toml: it must be relative to the workspace"
    )))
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
            Component::Normal(value) => {
                #[cfg(windows)]
                let value = &trim_windows_name_terminators(value);
                normalized.push(value);
            }
        }
    }
    normalized
}

/// Strip the trailing dots and spaces a Win32 name may carry.
///
/// Windows treats trailing dots and spaces of a name as insignificant, but
/// depending on the API and the component position it either strips them on
/// open or keeps them as distinct text, so a rule written for `secrets/data`
/// and a request for `secrets/data./token.txt` can reach the same file through
/// different match text. The matcher normalizes both sides so a deny rule
/// cannot be bypassed through such a spelling, without ever turning a name
/// into `.` or `..`.
#[cfg(windows)]
fn trim_windows_name_terminators(name: &std::ffi::OsStr) -> std::borrow::Cow<'_, std::ffi::OsStr> {
    let text = name.to_string_lossy();
    let trimmed = text.trim_end_matches(['.', ' ']);
    if trimmed == text.as_ref()
        || trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.chars().all(|c| c == '.')
    {
        std::borrow::Cow::Borrowed(name)
    } else {
        std::borrow::Cow::Owned(std::ffi::OsString::from(trimmed))
    }
}

fn has_glob(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?')
}

fn lowercase(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

fn strip_verbatim_prefix(text: &str) -> String {
    if let Some(rest) = text
        .strip_prefix("//?/UNC/")
        .or_else(|| text.strip_prefix("\\\\?\\UNC\\"))
    {
        format!("//{rest}")
    } else if let Some(rest) = text
        .strip_prefix("//?/")
        .or_else(|| text.strip_prefix("\\\\?\\"))
    {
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

fn normalize_allowlist_pattern(pattern: &Path) -> String {
    let raw = pattern.to_string_lossy();
    if cfg!(windows) {
        raw.replace('\\', "/")
    } else {
        raw.into_owned()
    }
}

fn allowlist_match_string(path: &Path) -> String {
    #[cfg(windows)]
    {
        path_match_string(path)
    }
    #[cfg(not(windows))]
    {
        path.to_string_lossy().into_owned()
    }
}

fn canonical_allowlist_string(path: &Path) -> String {
    #[cfg(windows)]
    {
        canonical_match_string(path)
    }
    #[cfg(not(windows))]
    {
        let raw = path.to_string_lossy();
        let slashed = raw.replace('\\', "/");
        let stripped = strip_verbatim_prefix(&slashed);
        let foreign_windows_drive = stripped.as_bytes().get(..3).is_some_and(|prefix| {
            prefix[0].is_ascii_alphabetic() && prefix[1] == b':' && prefix[2] == b'/'
        });
        if foreign_windows_drive {
            return normalize_match_text(&raw);
        }
        let normalized = normalize_for_match(path);
        let mut current = normalized.clone();
        let mut suffix: Vec<std::ffi::OsString> = Vec::new();
        loop {
            if let Ok(canonical) = std::fs::canonicalize(&current) {
                let mut resolved = canonical;
                for component in suffix.iter().rev() {
                    resolved.push(component);
                }
                return resolved.to_string_lossy().into_owned();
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
        normalized.to_string_lossy().into_owned()
    }
}

fn canonical_glob_pattern(pattern: &Path) -> String {
    let raw = pattern.to_string_lossy();
    let normalized = if cfg!(windows) {
        raw.replace('\\', "/")
    } else {
        raw.into_owned()
    };
    // Remove the Windows verbatim prefix first: its `?` is not a glob
    // character and must not anchor the literal prefix split.
    let normalized = strip_verbatim_prefix(&normalized);
    let Some(glob_index) = normalized.find(['*', '?']) else {
        return canonical_allowlist_string(Path::new(&normalized));
    };
    let before = &normalized[..glob_index];
    let Some(sep_index) = before.rfind('/') else {
        return normalized;
    };
    let prefix_path = &normalized[..=sep_index];
    let remainder = &normalized[sep_index + 1..];
    let mut out = canonical_allowlist_string(Path::new(prefix_path));
    if !out.ends_with('/') && !remainder.is_empty() {
        out.push('/');
    }
    out.push_str(remainder);
    out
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

fn is_public_env_template_name(name: &str) -> bool {
    matches!(name, ".env.example" | ".env.sample" | ".env.template")
}

fn is_env_template_pattern(pattern: &str) -> bool {
    let pattern = lowercase(pattern);
    pattern == ".env*" || pattern == "*.env.*"
}

fn sequence_posix_lower(sequence: &str) -> Vec<String> {
    sequence
        .split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
        .map(lowercase)
        .collect()
}

fn hard_pattern_matches_posix(
    pattern: &Path,
    root: &str,
    candidate_lower: &str,
    candidate_relative_lower: &str,
    file_name: &str,
    components_lower: &[String],
    budget: &mut GlobBudget,
) -> bool {
    let pattern_text = pattern.to_string_lossy().replace('\\', "/");
    let pattern_text = pattern_text.trim();
    if pattern_text.is_empty() {
        return false;
    }
    let pattern_lower = lowercase(pattern_text);
    let basename_glob =
        !pattern_text.contains('/') && !pattern_text.contains('\\') && has_glob(pattern_text);
    if is_env_template_pattern(pattern_text) && is_public_env_template_name(file_name) {
        let len = components_lower.len();
        let ancestors = &components_lower[..len.saturating_sub(1)];
        if basename_glob
            && ancestors
                .iter()
                .any(|component| glob_match_bounded(&pattern_lower, component, true, true, budget))
        {
            return true;
        }
        if budget.exhausted {
            return true;
        }
        return false;
    }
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
            return glob_match_bounded(&relative_lower, candidate_lower, true, true, budget)
                || glob_match_bounded(
                    &relative_lower,
                    candidate_relative_lower,
                    true,
                    true,
                    budget,
                );
        }
        let sequence = sequence_posix_lower(relative);
        return sequence_matches(components_lower, &sequence);
    }

    let pattern_is_absolute = pattern_text.starts_with('/')
        || pattern_text.as_bytes().get(..3).is_some_and(|prefix| {
            prefix[0].is_ascii_alphabetic()
                && prefix[1] == b':'
                && matches!(prefix[2], b'/' | b'\\')
        });

    if has_glob(pattern_text) {
        if pattern_is_absolute {
            return glob_match_bounded(&pattern_lower, candidate_lower, true, true, budget);
        }
        if glob_match_bounded(&pattern_lower, candidate_relative_lower, true, true, budget) {
            return true;
        }
        if basename_glob
            && components_lower
                .iter()
                .any(|component| glob_match_bounded(&pattern_lower, component, true, true, budget))
        {
            return true;
        }
        return glob_match_bounded(&pattern_lower, candidate_lower, true, true, budget);
    }

    if pattern_is_absolute {
        return slash_path_starts_with(candidate_lower, &pattern_lower, true);
    }
    if !pattern_text.contains('/') {
        let sequence = sequence_posix_lower(pattern_text);
        if sequence_matches(components_lower, &sequence) {
            return true;
        }
    }
    let rooted = if root == "/" {
        format!("/{}", pattern_text.trim_start_matches('/'))
    } else {
        format!("{}/{}", root, pattern_text.trim_start_matches('/'))
    };
    slash_path_starts_with(candidate_lower, &lowercase(&rooted), true)
}

#[cfg(test)]
fn glob_match(pattern: &str, text: &str, star_crosses_sep: bool, case_insensitive: bool) -> bool {
    let mut budget = GlobBudget::new();
    glob_match_bounded(
        pattern,
        text,
        star_crosses_sep,
        case_insensitive,
        &mut budget,
    )
}

fn glob_match_bounded(
    pattern: &str,
    text: &str,
    star_crosses_sep: bool,
    case_insensitive: bool,
    budget: &mut GlobBudget,
) -> bool {
    #[derive(Clone, Copy)]
    enum Token {
        Star { crosses_separator: bool },
        Any { crosses_separator: bool },
        Literal(char),
    }

    let pattern_units = pattern.chars().count();
    let text_units = text.chars().count();
    if !budget.charge(pattern_units.saturating_add(text_units)) {
        return false;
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
    let mut min_len = 0usize;
    let mut index = 0;
    while index < pattern.len() {
        match pattern[index] {
            '*' => {
                let double_star = index + 1 < pattern.len() && pattern[index + 1] == '*';
                let crosses = star_crosses_sep || double_star;
                if let Some(Token::Star { crosses_separator }) = tokens.last_mut() {
                    *crosses_separator |= crosses;
                } else {
                    tokens.push(Token::Star {
                        crosses_separator: crosses,
                    });
                }
                index += if double_star { 2 } else { 1 };
            }
            '?' => {
                tokens.push(Token::Any {
                    crosses_separator: star_crosses_sep,
                });
                min_len += 1;
                index += 1;
            }
            literal => {
                tokens.push(Token::Literal(literal));
                min_len += 1;
                index += 1;
            }
        }
    }
    if tokens.is_empty() {
        return text.is_empty();
    }
    if min_len > text.len() {
        return false;
    }

    let mut previous = vec![false; text.len() + 1];
    previous[0] = true;
    let mut current = vec![false; text.len() + 1];
    for token in tokens {
        if !budget.charge(text.len() + 1) {
            return false;
        }
        current.fill(false);
        let mut any = false;
        match token {
            Token::Star { crosses_separator } => {
                current[0] = previous[0];
                any = current[0];
                for position in 1..=text.len() {
                    let value = previous[position]
                        || (current[position - 1]
                            && (crosses_separator || text[position - 1] != '/'));
                    current[position] = value;
                    any |= value;
                }
            }
            Token::Any { crosses_separator } => {
                for position in 1..=text.len() {
                    let value =
                        previous[position - 1] && (crosses_separator || text[position - 1] != '/');
                    current[position] = value;
                    any |= value;
                }
            }
            Token::Literal(literal) => {
                for position in 1..=text.len() {
                    let value = previous[position - 1] && text[position - 1] == literal;
                    current[position] = value;
                    any |= value;
                }
            }
        }
        std::mem::swap(&mut previous, &mut current);
        if !any {
            return false;
        }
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
            // The failure is first given a brief chance to clear: on Windows
            // an anti-malware scan, the search indexer, or a directory that
            // a sandboxed child just created (and whose parent ACL the
            // sandbox has just finished adjusting) can hold the final open
            // denied for a few milliseconds before it succeeds. Retrying the
            // canonicalization changes nothing about what may pass: only a
            // path that resolves is ever authorised, and a persistent
            // failure still fails closed with the last error.
            return canonicalize_existing(path).map_err(|error| {
                // Name the state a support engineer would otherwise have to
                // reproduce to read: the OS error of the final attempt plus
                // the security descriptors of the path and its parents.
                let mut targets: Vec<&Path> = Vec::new();
                let mut cursor = path;
                for _ in 0..3 {
                    targets.push(cursor);
                    match cursor.parent() {
                        Some(parent) => cursor = parent,
                        None => break,
                    }
                }
                let report = report_descriptors(&targets);
                ToolsError::PolicyDenied(format!(
                    "cannot canonically resolve existing path {} (last attempt: {error}; descriptors: {report})",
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

/// `std::fs::canonicalize` with a short bounded retry for transient
/// platform races; see [`resolve_path`]. Every attempt is a real
/// canonicalization, so a path that only becomes resolvable after the retry
/// budget is exhausted still reports the error of the final attempt.
/// The budget (~1.9 s worst case) covers anti-malware "block at first
/// sight" holds, which on fresh CI runners can stall the first real open of
/// a newly created directory for seconds; a request that genuinely races
/// that hold should wait briefly rather than fail.
fn canonicalize_existing(path: &Path) -> std::io::Result<PathBuf> {
    canonicalize_existing_with(path.to_path_buf(), std::fs::canonicalize)
}

/// Security-relevant state of `paths` for denial forensics: on Windows the
/// owner, DACL protection and ACEs via the winjob summariser; elsewhere the
/// POSIX mode and ownership. It never changes a decision; it annotates a
/// failure that already happened.
fn report_descriptors(paths: &[&Path]) -> String {
    #[cfg(target_os = "windows")]
    {
        fcode_winjob::appcontainer::dacl_report(paths).join(" | ")
    }
    #[cfg(not(target_os = "windows"))]
    {
        paths
            .iter()
            .map(|path| {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    match std::fs::symlink_metadata(path) {
                        Ok(meta) => format!(
                            "{}: mode=0o{:o} uid={} gid={}",
                            path.display(),
                            meta.mode(),
                            meta.uid(),
                            meta.gid()
                        ),
                        Err(error) => format!("{}: metadata failed: {error}", path.display()),
                    }
                }
                #[cfg(not(unix))]
                {
                    format!("{}: no descriptor probe", path.display())
                }
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

fn canonicalize_existing_with(
    path: PathBuf,
    mut canonicalize: impl FnMut(PathBuf) -> std::io::Result<PathBuf>,
) -> std::io::Result<PathBuf> {
    let mut last = match canonicalize(path.clone()) {
        Ok(resolved) => return Ok(resolved),
        Err(error) => error,
    };
    for delay_ms in [25u64, 100, 300, 600, 900] {
        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        last = match canonicalize(path.clone()) {
            Ok(resolved) => return Ok(resolved),
            Err(error) => error,
        };
    }
    Err(last)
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
    fn skill_paths_exempt_active_profile_global_skill_root_but_not_repo_hard_deny() {
        let dir = tempfile::tempdir().expect("tempdir");
        let skill_file = fcode_protocol::paths::config_dir()
            .join("skills")
            .join("demo")
            .join("SKILL.md");

        let policy = Policy::new(dir.path()).expect("policy");
        policy
            .authorize_skill_path(&skill_file)
            .expect("active profile global skill root is exempt from built-in config deny");

        // The same config dir must remain denied for non-skill reads.
        let secret = fcode_protocol::paths::config_dir()
            .join("skills")
            .join("demo")
            .join("notes.txt");
        assert!(
            matches!(
                policy.authorize_path(&secret, Access::Read),
                Err(ToolsError::PolicyDenied(_))
            ),
            "non-skill files under the config dir must remain hard-denied"
        );

        // Repository-configured hard deny still applies.
        write_policy_file(
            dir.path(),
            "[hard_deny]\npaths = [\".fcode/skills/demo\"]\n",
        );
        let workspace_skill = dir
            .path()
            .join(".fcode")
            .join("skills")
            .join("demo")
            .join("SKILL.md");
        let policy = Policy::new(dir.path()).expect("policy");
        assert!(
            matches!(
                policy.authorize_skill_path(&workspace_skill),
                Err(ToolsError::PolicyDenied(_))
            ),
            "explicit repo hard deny must still block skill loads"
        );
    }

    #[test]
    fn skill_paths_exempt_builtin_config_roots_but_not_repo_hard_deny() {
        let dir = tempfile::tempdir().expect("tempdir");
        let skill_dir = dir.path().join(".fcode").join("skills").join("demo");
        std::fs::create_dir_all(&skill_dir).expect("skill dir");
        let skill_file = skill_dir.join("SKILL.md");
        std::fs::write(&skill_file, "skill").expect("skill file");

        let policy = Policy::new(dir.path()).expect("policy");
        assert!(
            matches!(
                policy.authorize_path(&skill_file, Access::Read),
                Err(ToolsError::PolicyDenied(_))
            ),
            "read_file still applies the built-in .fcode hard deny"
        );
        policy
            .authorize_skill_path(&skill_file)
            .expect("standard workspace skill root is exempt from the built-in config-dir deny");

        for pattern in [".fcode", ".fcode/skills/demo", "SKILL.md"] {
            write_policy_file(
                dir.path(),
                &format!("[hard_deny]\npaths = [\"{pattern}\"]\n"),
            );
            let policy = Policy::new(dir.path()).expect("policy");
            assert!(
                matches!(
                    policy.authorize_skill_path(&skill_file),
                    Err(ToolsError::PolicyDenied(_))
                ),
                "repository hard deny {pattern} must block the skill file"
            );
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
    fn canonical_glob_pattern_strips_verbatim_prefix_before_glob_search() {
        // The `?` of a `\\?\` verbatim prefix is not a glob character. The
        // expectations hold on every platform: the search and the split must
        // operate on text with the verbatim prefix removed.
        let verbatim = canonical_glob_pattern(Path::new(r"\\?\C:\repo\src\*"));
        assert!(!verbatim.contains('?'), "{verbatim}");
        assert_eq!(
            verbatim,
            canonical_glob_pattern(Path::new(r"C:\repo\src\*"))
        );
        let unc = canonical_glob_pattern(Path::new("\\\\?\\UNC\\server\\share\\src\\*"));
        assert!(!unc.contains('?'), "{unc}");
        if cfg!(windows) {
            assert_eq!(verbatim, "C:/repo/src/*");
            assert_eq!(
                unc,
                canonical_glob_pattern(Path::new(r"\\server\share\src\*"))
            );
            assert_eq!(unc, "//server/share/src/*");
        } else {
            // On Unix the text keeps its backslash spelling, but the verbatim
            // prefix must still be removed before the glob search.
            assert_eq!(verbatim, r"C:\repo\src\*");
        }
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
    fn allowlist_prefix_matching_tracks_filesystem_case_sensitivity() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("src");
        // Some Unix file systems (the macOS default) ignore case, so `SRC`
        // already names the `src` directory there. Probe the temporary
        // directory's file system instead of assuming one.
        let case_sensitive = std::fs::metadata(dir.path().join("SRC")).is_err();
        std::fs::create_dir_all(dir.path().join("abs-src")).expect("abs-src");
        if case_sensitive {
            std::fs::create_dir_all(dir.path().join("SRC")).expect("SRC");
            std::fs::create_dir_all(dir.path().join("ABS-SRC")).expect("ABS-SRC");
        }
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
        if case_sensitive {
            assert!(matches!(
                policy.authorize_path(dir.path().join("SRC/main.rs"), Access::Write),
                Err(ToolsError::PolicyDenied(_))
            ));
            assert!(matches!(
                policy.authorize_path(dir.path().join("ABS-SRC/main.rs"), Access::Write),
                Err(ToolsError::PolicyDenied(_))
            ));
        } else {
            // A case-insensitive file system resolves both spellings to the
            // same directory, so the allowlist must treat them the same.
            policy
                .authorize_path(dir.path().join("SRC/main.rs"), Access::Write)
                .expect("case-insensitive spelling reaches the same directory");
            policy
                .authorize_path(dir.path().join("ABS-SRC/main.rs"), Access::Write)
                .expect("case-insensitive spelling reaches the same directory");
        }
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
    fn absolute_allowlist_glob_does_not_cross_path_separators() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src/deep")).expect("src");
        let pattern = dir
            .path()
            .join("src")
            .join("*")
            .to_string_lossy()
            .replace('\\', "\\\\");
        write_policy_file(
            dir.path(),
            &format!("[allowlist]\npaths = [\"{pattern}\"]\n"),
        );
        let policy = Policy::new(dir.path()).expect("policy");
        policy
            .authorize_path(dir.path().join("src/top.txt"), Access::Write)
            .expect("single-level absolute glob match");
        assert!(matches!(
            policy.authorize_path(dir.path().join("src/deep/file.txt"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn unix_backslash_filename_is_not_treated_as_path_separator() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("src");
        write_policy_file(dir.path(), "[allowlist]\npaths = [\"src/**\"]\n");
        let policy = Policy::new(dir.path()).expect("policy");
        let backslash_file = dir.path().join(r"src\outside.txt");
        assert!(matches!(
            policy.authorize_path(&backslash_file, Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));

        let absolute_pattern = dir
            .path()
            .join("src")
            .to_string_lossy()
            .replace('\\', "\\\\");
        write_policy_file(
            dir.path(),
            &format!("[allowlist]\npaths = [\"{absolute_pattern}\"]\n"),
        );
        std::os::unix::fs::symlink(dir.path().join("src"), dir.path().join("alias"))
            .expect("alias symlink");
        let policy = Policy::new(dir.path()).expect("policy");
        let alias_backslash = dir.path().join(r"alias\outside.txt");
        assert!(matches!(
            policy.authorize_path(&alias_backslash, Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn protected_env_directory_denies_descendants_and_nested_templates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Policy::new(dir.path()).expect("policy");
        let protected = dir.path().join("nested/.env");
        std::fs::create_dir_all(&protected).expect("protected dir");
        let secret = protected.join("secret.txt");
        let template = protected.join(".env.example");
        std::fs::write(&secret, "secret").expect("secret");
        std::fs::write(&template, "PUBLIC=1\n").expect("template");
        for path in [&secret, &template] {
            for access in [Access::Read, Access::Write] {
                assert!(
                    matches!(
                        policy.authorize_path(path, access),
                        Err(ToolsError::PolicyDenied(_))
                    ),
                    "{} must be denied for {access:?}",
                    path.display()
                );
            }
        }

        let root = dir.path().to_string_lossy().replace('\\', "/");
        let secret_posix = format!("{root}/nested/.env/secret.txt");
        let template_posix = format!("{root}/nested/.env/.env.example");
        let public_template_posix = format!("{root}/nested/.env.example");
        let denies = HardDenySet::builtin();
        assert!(denies.denies_posix(&root, &secret_posix));
        assert!(denies.denies_posix(&root, &template_posix));
        assert!(!denies.denies_posix(&root, &public_template_posix));
    }

    #[cfg(unix)]
    #[test]
    fn non_regular_policy_file_is_rejected_without_blocking() {
        let dir = tempfile::tempdir().expect("tempdir");
        let policy_dir = dir.path().join(".fcode");
        std::fs::create_dir(&policy_dir).expect("policy dir");
        let policy_file = policy_dir.join("policy.toml");
        std::fs::create_dir(&policy_file).expect("directory policy file");
        assert!(matches!(
            Policy::new(dir.path()),
            Err(ToolsError::PolicyDenied(_))
        ));
        std::fs::remove_dir(&policy_file).expect("remove dir policy");

        let status = std::process::Command::new("mkfifo")
            .arg(&policy_file)
            .status()
            .expect("mkfifo");
        assert!(status.success(), "mkfifo failed");
        assert!(matches!(
            Policy::new(dir.path()),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn save_converts_in_workspace_absolute_hard_deny_and_rejects_outside() {
        let dir = tempfile::tempdir().expect("tempdir");
        let secrets = dir.path().join("secrets");
        let policy = Policy::new(dir.path())
            .expect("policy")
            .with_hard_deny(secrets.clone());
        policy.save().expect("save converted deny");
        let content =
            std::fs::read_to_string(dir.path().join(".fcode/policy.toml")).expect("saved policy");
        let absolute = secrets.to_string_lossy().replace('\\', "\\\\");
        assert!(!content.contains(&absolute), "{content}");
        assert!(content.contains("\"secrets\""), "{content}");
        std::fs::create_dir_all(&secrets).expect("secrets");
        std::fs::write(secrets.join("token.txt"), "token").expect("token");
        let reloaded = Policy::new(dir.path()).expect("reload policy");
        assert!(matches!(
            reloaded.authorize_path(secrets.join("token.txt"), Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));

        let outside = tempfile::tempdir().expect("outside");
        let outside_rule = outside.path().join("vault");
        let policy = Policy::new(dir.path())
            .expect("policy")
            .with_hard_deny(outside_rule);
        let original = "[allowlist]\npaths = []\n";
        write_policy_file(dir.path(), original);
        assert!(matches!(policy.save(), Err(ToolsError::PolicyDenied(_))));
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".fcode/policy.toml"))
                .expect("preserved policy"),
            original
        );
    }

    #[test]
    fn save_rejects_serialized_output_above_policy_file_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let original = "[allowlist]\npaths = []\n";
        write_policy_file(dir.path(), original);
        let mut policy = Policy::new(dir.path()).expect("policy");
        for index in 0..7000 {
            policy = policy.with_allowlist_entry(AllowlistEntry::path(
                format!("src/generated/file_{index:05}.rs"),
                true,
            ));
        }
        let error = policy.save().expect_err("oversized save must fail");
        assert!(matches!(error, ToolsError::PolicyDenied(_)), "{error:?}");
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".fcode/policy.toml"))
                .expect("preserved policy"),
            original
        );
    }

    #[cfg(windows)]
    #[test]
    fn ntfs_stream_suffix_cannot_bypass_hard_deny() {
        let dir = tempfile::tempdir().expect("tempdir");
        let policy = Policy::new(dir.path()).expect("policy");
        for name in ["private.key::$DATA", "id_rsa:stream"] {
            let path = dir.path().join(name);
            assert!(
                matches!(
                    policy.authorize_path(&path, Access::Write),
                    Err(ToolsError::PolicyDenied(_))
                ),
                "write to missing leaf {name} must be denied"
            );
        }
        let base = dir.path().join("id_rsa");
        std::fs::write(&base, "key").expect("key");
        let stream = dir.path().join("id_rsa:stream");
        assert!(matches!(
            policy.authorize_path(&stream, Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn glob_matching_work_is_bounded_across_many_long_rules() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut policy = Policy::new(dir.path()).expect("policy");
        for index in 0..500 {
            let prefix = format!("a{index:03}");
            let middle = "a".repeat(250 - prefix.len());
            let suffix = "b".repeat(253);
            let pattern = format!("{prefix}{middle}*{suffix}");
            assert_eq!(pattern.len(), 504);
            policy = policy.with_allowlist_entry(AllowlistEntry::path(pattern, true));
        }
        let long_relative = "a".repeat(2049);
        let candidate = dir.path().join(&long_relative);
        let before = glob_steps();
        let allowed = policy.check_allowlist(&candidate, Access::Write);
        let steps = glob_steps() - before;
        assert!(!allowed, "work exhaustion must fail closed");
        assert!(steps > 0, "matching must be counted");
        assert!(
            steps <= MAX_GLOB_MATCH_STEPS as u64,
            "glob work exceeded budget: {steps}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn absolute_allowlist_glob_does_not_canonicalize_glob_characters() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("src")).expect("src");
        std::fs::write(dir.path().join("outside.txt"), "outside").expect("outside");
        std::os::unix::fs::symlink(
            dir.path().join("outside.txt"),
            dir.path().join("src").join("*"),
        )
        .expect("literal star symlink");
        let pattern = dir
            .path()
            .join("src")
            .join("*")
            .to_string_lossy()
            .replace('\\', "\\\\");
        write_policy_file(
            dir.path(),
            &format!("[allowlist]\npaths = [\"{pattern}\"]\n"),
        );
        let policy = Policy::new(dir.path()).expect("policy");
        policy
            .authorize_path(dir.path().join("src/inside.txt"), Access::Write)
            .expect("intended directory remains allowlisted");
        assert!(matches!(
            policy.authorize_path(dir.path().join("outside.txt"), Access::Write),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn hard_deny_builds_candidate_views_once_per_check() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("src")).expect("src");
        std::fs::write(dir.path().join("src/normal.txt"), "ok").expect("file");
        let policy = Policy::new(dir.path()).expect("policy");
        let candidate = dir.path().join("src/normal.txt");
        let before = hard_candidate_views();
        assert!(!policy.hard_deny.is_denied(policy.root(), &candidate));
        let views = hard_candidate_views() - before;
        assert!(
            (1..=2).contains(&views),
            "candidate canonicalization repeated per pattern: {views}"
        );
    }

    #[test]
    fn ntfs_stream_components_are_detected() {
        assert!(path_has_ntfs_stream_component(Path::new(
            "private.key::$DATA"
        )));
        assert!(path_has_ntfs_stream_component(Path::new("id_rsa:stream")));
        assert!(!path_has_ntfs_stream_component(Path::new("src/normal.txt")));
    }

    #[cfg(unix)]
    #[test]
    fn relative_hard_deny_holds_after_link_replacement() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("public/data")).expect("public");
        std::fs::write(dir.path().join("public/data/token.txt"), "token").expect("token");
        std::os::unix::fs::symlink(dir.path().join("public"), dir.path().join("secrets"))
            .expect("secrets link");
        // The policy is compiled while `secrets` still resolves to `public`.
        let policy = Policy::new(dir.path())
            .expect("policy")
            .with_hard_deny("secrets/data");
        assert!(matches!(
            policy.authorize_path(dir.path().join("secrets/data/token.txt"), Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));
        assert!(
            matches!(
                policy.authorize_path(dir.path().join("public/data/token.txt"), Access::Read),
                Err(ToolsError::PolicyDenied(_))
            ),
            "the current canonical target is the deny path while the link exists"
        );

        // Replace the link with a real directory while the policy stays alive.
        std::fs::remove_file(dir.path().join("secrets")).expect("unlink");
        std::fs::create_dir_all(dir.path().join("secrets/data")).expect("data");
        std::fs::write(dir.path().join("secrets/data/token.txt"), "token").expect("token");
        assert!(
            matches!(
                policy.authorize_path(dir.path().join("secrets/data/token.txt"), Access::Read),
                Err(ToolsError::PolicyDenied(_))
            ),
            "the configured deny path must stay denied after the link is replaced"
        );
        let fresh = Policy::new(dir.path())
            .expect("fresh policy")
            .with_hard_deny("secrets/data");
        assert!(matches!(
            fresh.authorize_path(dir.path().join("secrets/data/token.txt"), Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn single_component_hard_deny_holds_after_link_replacement() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("public/data")).expect("public");
        std::fs::write(dir.path().join("public/data/token.txt"), "token").expect("token");
        std::os::unix::fs::symlink(dir.path().join("public"), dir.path().join("secrets"))
            .expect("secrets link");
        std::fs::create_dir_all(dir.path().join("keys")).expect("keys");
        std::fs::write(dir.path().join("keys/backup"), "victim").expect("backup");
        // The built-in `id_rsa` shape: a bare name whose workspace instance
        // is a symlink to another in-workspace path.
        std::os::unix::fs::symlink(dir.path().join("keys/backup"), dir.path().join("id_rsa"))
            .expect("id_rsa link");
        let policy = Policy::new(dir.path())
            .expect("policy")
            .with_hard_deny("secrets");
        assert!(matches!(
            policy.authorize_path(dir.path().join("secrets/data/token.txt"), Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));
        assert!(
            matches!(
                policy.authorize_path(dir.path().join("public/data/token.txt"), Access::Read),
                Err(ToolsError::PolicyDenied(_))
            ),
            "the current canonical target of a single-component deny stays denied while the link exists"
        );
        assert!(
            matches!(
                policy.authorize_path(dir.path().join("keys/backup"), Access::Read),
                Err(ToolsError::PolicyDenied(_))
            ),
            "a single-component deny reaches through a symlink of the same name"
        );

        // Replace the link with a real directory while the policy stays alive.
        std::fs::remove_file(dir.path().join("secrets")).expect("unlink");
        std::fs::create_dir_all(dir.path().join("secrets/data")).expect("data");
        std::fs::write(dir.path().join("secrets/data/token.txt"), "token").expect("token");
        assert!(
            matches!(
                policy.authorize_path(dir.path().join("secrets/data/token.txt"), Access::Read),
                Err(ToolsError::PolicyDenied(_))
            ),
            "the configured deny path must stay denied after the link is replaced"
        );
        assert!(
            policy
                .authorize_path(dir.path().join("public/data/token.txt"), Access::Read)
                .is_ok(),
            "the former link target is not a stale deny once the deny path is a real directory"
        );
    }

    #[test]
    fn hard_deny_rule_and_path_form_matrix() {
        struct MatrixCase {
            rule: String,
            path: String,
            denied: bool,
            note: &'static str,
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(dir.path()).expect("canonical root");
        let root_text = {
            let text = root.to_string_lossy().into_owned();
            if cfg!(windows) {
                // Matrix rules and paths use the plain drive spelling; the
                // `{verbatim}` rows add the verbatim prefix back.
                text.strip_prefix(r"\\?\")
                    .map(str::to_string)
                    .unwrap_or(text)
            } else {
                text
            }
        };
        let fixture = |relative: &str| {
            let path = root.join(relative);
            std::fs::create_dir_all(path.parent().unwrap_or(&root)).expect("fixture parent");
            let _ = std::fs::write(&path, "token");
        };
        fixture("secrets/data/token.txt");
        fixture("secrets/data2/x.txt");
        fixture("other/secrets/data/token.txt");
        fixture("anywhere/secrets/data/token.txt");
        fixture("src/f.txt");
        fixture("src/vault/k.txt");
        fixture("src/vaulty/x.txt");
        fixture("secrets/data./token.txt");
        fixture("secrets/data /token.txt");
        // On Windows these spellings alias the fixtures above; creating them
        // simply succeeds on the same files.
        fixture("SECRETS/DATA/token.txt");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("secrets"), root.join("alias")).expect("alias");
            std::fs::write(root.join(r"secrets\data\token.txt"), "token").expect("backslash name");
        }

        let expand = |text: String| {
            let text = text.replace("{root}", &root_text);
            if cfg!(windows) {
                // Verbatim spelling of the canonical workspace root; Windows
                // matrix paths use backslashes so verbatim spellings stay
                // valid Windows paths.
                let text = text.replace("{verbatim}", &format!("\\\\?\\{root_text}"));
                text.replace('/', "\\")
            } else {
                text
            }
        };
        let rel = |text: &str| expand(text.to_string());
        let win = |text: &str| expand(text.to_string());

        let mut cases: Vec<MatrixCase> = vec![
            // Rule form: workspace-relative multi-component path.
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel("secrets/data"),
                denied: true,
                note: "the deny directory itself",
            },
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel("secrets/data/token.txt"),
                denied: true,
                note: "plain file under the deny path",
            },
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel("secrets/data/new.txt"),
                denied: true,
                note: "missing leaf under the deny path",
            },
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel("secrets/data/token.txt::$DATA"),
                denied: true,
                note: "stream spelling keeps the deny boundary",
            },
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel("SECRETS/DATA/token.txt"),
                denied: true,
                note: "other case spelling",
            },
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel("secrets/../secrets/data/token.txt"),
                denied: true,
                note: "dot-dot landing back under the deny path",
            },
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel("src/../secrets/data/token.txt"),
                denied: true,
                note: "dot-dot from a sibling into the deny path",
            },
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel("secrets/data2/x.txt"),
                denied: false,
                note: "sibling directory keeps the boundary",
            },
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel("other/secrets/data/token.txt"),
                denied: false,
                note: "multi-component rules anchor at the workspace root",
            },
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel(r"secrets\data\token.txt"),
                denied: true,
                note: "backslashes: separators on Windows, literal name fail-closed on Unix",
            },
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel("secrets/data./token.txt"),
                denied: cfg!(windows),
                note: "trailing dots: name terminators on Windows, distinct names on Unix",
            },
            MatrixCase {
                rule: rel("secrets/data"),
                path: rel("secrets/data /token.txt"),
                denied: cfg!(windows),
                note: "trailing spaces: name terminators on Windows, distinct names on Unix",
            },
            // Rule form: single component (matches at any depth).
            MatrixCase {
                rule: rel("vault"),
                path: rel("src/vault/k.txt"),
                denied: true,
                note: "single-component rules match at any depth",
            },
            MatrixCase {
                rule: rel("vault"),
                path: rel("src/vaulty/x.txt"),
                denied: false,
                note: "a name prefix is not a component match",
            },
            // Rule form: absolute path.
            MatrixCase {
                rule: rel("{root}/secrets/data"),
                path: rel("{root}/secrets/data/token.txt"),
                denied: true,
                note: "absolute rule, plain spelling",
            },
            MatrixCase {
                rule: rel("{root}/secrets/data"),
                path: rel("{root}/SECRETS/DATA/token.txt"),
                denied: true,
                note: "absolute rule, other case",
            },
            MatrixCase {
                rule: rel("{root}/secrets/data"),
                path: rel("{root}/secrets/data2/x.txt"),
                denied: false,
                note: "absolute rule, sibling boundary",
            },
            // Rule form: relative glob.
            MatrixCase {
                rule: rel("secrets/*"),
                path: rel("secrets/data/token.txt"),
                denied: true,
                note: "relative glob anchored at the workspace root",
            },
            MatrixCase {
                rule: rel("secrets/*"),
                path: rel("other/secrets/data/x.txt"),
                denied: false,
                note: "relative globs do not match at arbitrary depth",
            },
            // Rule form: absolute glob.
            MatrixCase {
                rule: rel("{root}/secrets/*"),
                path: rel("{root}/secrets/data/token.txt"),
                denied: true,
                note: "absolute glob",
            },
            MatrixCase {
                rule: rel("{root}/secrets/*"),
                path: rel("{root}/secrets2/x.txt"),
                denied: false,
                note: "absolute glob keeps the component boundary",
            },
            // Rule form: home-relative (component sequence, independent of $HOME).
            MatrixCase {
                rule: rel("~/secrets/data"),
                path: rel("anywhere/secrets/data/token.txt"),
                denied: true,
                note: "home-relative rules match the component sequence at any depth",
            },
            MatrixCase {
                rule: rel("~/secrets/data"),
                path: rel("secrets/data2/x.txt"),
                denied: false,
                note: "no component sequence match keeps the allow",
            },
        ];
        if cfg!(unix) {
            cases.extend([
                MatrixCase {
                    rule: rel("secrets/data"),
                    path: rel("alias/data/token.txt"),
                    denied: true,
                    note: "symlink spelling of the deny path",
                },
                MatrixCase {
                    rule: rel("{root}/secrets/data"),
                    path: rel("alias/data/token.txt"),
                    denied: true,
                    note: "absolute rule, symlink spelling of the deny path",
                },
            ]);
        }
        if cfg!(windows) {
            cases.extend([
                MatrixCase {
                    rule: rel("{root}/secrets/data"),
                    path: win("{verbatim}\\secrets\\data\\token.txt"),
                    denied: true,
                    note: "verbatim prefix spelling of the deny path",
                },
                MatrixCase {
                    rule: rel("secrets/*"),
                    path: win("{verbatim}\\secrets\\data\\token.txt"),
                    denied: true,
                    note: "verbatim spelling under a glob rule",
                },
            ]);
        }

        for case in &cases {
            let policy = Policy::new(&root)
                .expect("policy")
                .with_hard_deny(PathBuf::from(&case.rule));
            let result = policy.authorize_path(root.join(Path::new(&case.path)), Access::Read);
            if case.denied {
                match &result {
                    Err(ToolsError::PolicyDenied(reason)) => assert!(
                        reason.contains("protected"),
                        "{}: {} -> expected hard deny, got {reason}",
                        case.note,
                        case.path
                    ),
                    other => panic!(
                        "{}: {} -> expected hard deny, got {other:?}",
                        case.note, case.path
                    ),
                }
            } else {
                assert!(
                    result.is_ok(),
                    "{}: {} -> expected allow, got {result:?}",
                    case.note,
                    case.path
                );
            }
        }
    }

    #[test]
    fn windows_path_spelling_string_matrix_normalizes_to_one_form() {
        // Pure string normalizations must agree on every platform, including
        // verbatim drive and UNC spellings with backslashes.
        let spellings = [
            (r"\\?\C:\Repo\secrets\data", "C:/Repo/secrets/data"),
            (r"//?/C:/Repo/secrets/data", "C:/Repo/secrets/data"),
            (
                "\\\\?\\UNC\\server\\share\\secrets",
                "//server/share/secrets",
            ),
            (r"\\server\share\secrets", "//server/share/secrets"),
            (r"\\?\c:\repo\secrets", "C:/repo/secrets"),
        ];
        for (spelling, expected) in spellings {
            assert_eq!(normalize_match_text(spelling), expected, "{spelling}");
        }
        for spelling in [
            r"\\?\C:\Repo\secrets\data",
            r"//?/C:/Repo/secrets/data",
            "C:/Repo/secrets/data",
            "~/secrets/data",
        ] {
            assert!(
                is_absolute_pattern(&spelling.replace('\\', "/")),
                "{spelling}"
            );
        }
        for text in ["secrets/data", "secrets/*"] {
            assert!(!is_absolute_pattern(text), "{text}");
        }
        assert!(path_has_ntfs_stream_component(Path::new(
            "secrets/data/token.txt::$DATA"
        )));
        assert!(!path_has_ntfs_stream_component(Path::new(
            "secrets/data/token.txt"
        )));
    }

    #[cfg(unix)]
    #[test]
    fn absolute_hard_deny_holds_after_link_replacement() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("public/data")).expect("public");
        std::fs::write(dir.path().join("public/data/token.txt"), "token").expect("token");
        std::os::unix::fs::symlink(dir.path().join("public"), dir.path().join("secrets"))
            .expect("secrets link");
        let rule = dir.path().join("secrets/data");
        let policy = Policy::new(dir.path())
            .expect("policy")
            .with_hard_deny(rule.clone());
        assert!(matches!(
            policy.authorize_path(dir.path().join("secrets/data/token.txt"), Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));

        std::fs::remove_file(dir.path().join("secrets")).expect("unlink");
        std::fs::create_dir_all(dir.path().join("secrets/data")).expect("data");
        std::fs::write(dir.path().join("secrets/data/token.txt"), "token").expect("token");
        assert!(
            matches!(
                policy.authorize_path(dir.path().join("secrets/data/token.txt"), Access::Read),
                Err(ToolsError::PolicyDenied(_))
            ),
            "an absolute deny path must stay denied after the link is replaced"
        );

        // The current canonical target stays denied while a link exists.
        let dir2 = tempfile::tempdir().expect("tempdir2");
        std::fs::create_dir_all(dir2.path().join("real/data")).expect("real");
        std::fs::write(dir2.path().join("real/data/token.txt"), "token").expect("token");
        std::os::unix::fs::symlink(dir2.path().join("real"), dir2.path().join("masked"))
            .expect("masked link");
        let policy2 = Policy::new(dir2.path())
            .expect("policy2")
            .with_hard_deny(dir2.path().join("masked/data"));
        assert!(matches!(
            policy2.authorize_path(dir2.path().join("real/data/token.txt"), Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));
    }

    #[test]
    fn save_rejects_patterns_the_loader_would_refuse() {
        let dir = tempfile::tempdir().expect("tempdir");
        let original = "[allowlist]\npaths = []\n";
        write_policy_file(dir.path(), original);
        let policy_file = dir.path().join(".fcode").join("policy.toml");
        let overlong = "*".repeat(MAX_POLICY_PATTERN_BYTES + 1);

        // The builders must not persist files that fail to reload.
        let policy = Policy::new(dir.path())
            .expect("policy")
            .with_hard_deny(overlong.clone());
        let error = policy.save().expect_err("overlong deny pattern must fail");
        assert!(matches!(error, ToolsError::PolicyDenied(_)), "{error:?}");
        assert_eq!(
            std::fs::read_to_string(&policy_file).expect("preserved policy"),
            original
        );

        let policy = Policy::new(dir.path())
            .expect("policy")
            .with_allowlist_entry(AllowlistEntry::path(overlong, true));
        assert!(matches!(policy.save(), Err(ToolsError::PolicyDenied(_))));
        assert_eq!(
            std::fs::read_to_string(&policy_file).expect("preserved policy"),
            original
        );

        let policy = Policy::new(dir.path())
            .expect("policy")
            .with_allowlist_entry(AllowlistEntry::path("", true));
        assert!(matches!(policy.save(), Err(ToolsError::PolicyDenied(_))));
        assert_eq!(
            std::fs::read_to_string(&policy_file).expect("preserved policy"),
            original
        );

        // A valid programmatic policy still round-trips through the loader.
        let policy = Policy::new(dir.path())
            .expect("policy")
            .with_hard_deny("secrets/data")
            .with_allowlist_entry(AllowlistEntry::path("src/main.rs", true));
        policy.save().expect("valid save");
        let reloaded = Policy::new(dir.path()).expect("reload after save");
        std::fs::create_dir_all(dir.path().join("secrets/data")).expect("secrets");
        std::fs::write(dir.path().join("secrets/data/token.txt"), "token").expect("token");
        assert!(matches!(
            reloaded.authorize_path(dir.path().join("secrets/data/token.txt"), Access::Read),
            Err(ToolsError::PolicyDenied(_))
        ));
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

    #[test]
    fn denial_names_the_os_error_and_the_descriptor_state() {
        // A persistent denial must say what the machine is actually doing:
        // the failing OS error and the security state of the path and its
        // parents, so a CI failure names its cause from the log alone.
        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().expect("tempdir");
            let dangling = dir.path().join("dangling");
            std::os::unix::fs::symlink(dir.path().join("absent-target"), &dangling)
                .expect("symlink");
            // The link exists (so resolution must not take the lexical path)
            // yet no canonical form can ever be produced, in any harness.
            let message = match resolve_path(&dangling) {
                Err(ToolsError::PolicyDenied(message)) => message,
                other => panic!("expected a denial, got {other:?}"),
            };
            assert!(message.contains("last attempt:"), "{message}");
            assert!(message.contains("mode="), "{message}");
        }
    }

    #[test]
    fn existing_path_canonicalization_retries_transient_failures_and_keeps_failing_closed() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("present.txt");
        std::fs::write(&file, "x").expect("file");

        // A failure that clears after two attempts, like the anti-malware
        // scan or parent-ACL update that can race a freshly created sandbox
        // directory on Windows, still resolves to the real path.
        let attempts = AtomicUsize::new(0);
        let resolved = canonicalize_existing_with(file.to_path_buf(), |_| {
            match attempts.fetch_add(1, Ordering::SeqCst) {
                0 | 1 => Err(std::io::Error::other("transient denial")),
                _ => std::fs::canonicalize(&file),
            }
        })
        .expect("a transient denial must be retried before failing");
        assert_eq!(resolved, std::fs::canonicalize(&file).expect("canonical"));
        assert_eq!(attempts.load(Ordering::SeqCst), 3);

        // A persistent failure still fails closed, reporting the last
        // attempt's error; no lexical fallback is ever taken here.
        let attempts = AtomicUsize::new(0);
        let error = canonicalize_existing_with(file.to_path_buf(), |_| {
            attempts.fetch_add(1, Ordering::SeqCst);
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "denied",
            ))
        })
        .expect_err("a persistent denial must fail closed");
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(attempts.load(Ordering::SeqCst), 6);

        // End to end: a path that exists but can never be canonicalised is
        // still denied. On Linux the cwd link of another uid's process is
        // exactly that; the check skips where it does not apply.
        #[cfg(target_os = "linux")]
        {
            let foreign_cwd = std::path::Path::new("/proc/1/cwd");
            if foreign_cwd.symlink_metadata().is_ok() && std::fs::canonicalize(foreign_cwd).is_err()
            {
                assert!(matches!(
                    resolve_path(foreign_cwd),
                    Err(ToolsError::PolicyDenied(_))
                ));
            }
        }
    }

    #[test]
    fn hard_denies_keep_a_managed_worktree_lane_open_and_its_git_file_closed() {
        use crate::WorktreeManager;

        let parent = tempfile::tempdir().expect("parent");
        let repo = parent.path().join("main-repo");
        std::fs::create_dir_all(&repo).expect("repo dir");
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .env("GIT_AUTHOR_NAME", "fcode")
                .env("GIT_AUTHOR_EMAIL", "fcode@example.test")
                .env("GIT_COMMITTER_NAME", "fcode")
                .env("GIT_COMMITTER_EMAIL", "fcode@example.test")
                .stdin(std::process::Stdio::null())
                .status()
                .expect("git");
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("README.md"), "seed\n").expect("seed");
        git(&["add", "README.md"]);
        git(&["commit", "-q", "-m", "initial"]);

        let manager = WorktreeManager::open(&repo).expect("manager");
        let lane = manager.create("lane", "HEAD").expect("managed lane");
        std::fs::write(lane.path.join("lane.txt"), "lane work\n").expect("lane file");

        // The dispatcher gives a worktree session a policy rooted at the lane
        // path and authorizes candidates joined onto that root. The shared
        // base directory is spelled `.fcode-worktrees`, so the `.fcode` hard
        // deny must not swallow the session by prefix, and lane files stay
        // readable and writable.
        let policy = Policy::new(&lane.path).expect("lane policy");
        policy
            .authorize_path(lane.path.join("lane.txt"), Access::Read)
            .expect("lane file readable");
        policy
            .authorize_path(lane.path.join("new-file.txt"), Access::Write)
            .expect("lane file writable");
        policy
            .authorize_path(lane.path.join("lane.txt"), Access::Write)
            .expect("lane file writable for edits");

        // The linked worktree's `.git` file points at the real gitdir, so it
        // is exactly as protected as a `.git` directory, for reading as well
        // as writing.
        for access in [Access::Read, Access::Write] {
            let error = policy
                .authorize_path(lane.path.join(".git"), access)
                .expect_err(".git pointer must stay denied");
            assert!(
                matches!(error, ToolsError::PolicyDenied(ref message) if message.contains("protected")),
                ".git denial must come from the hard deny set, got {error:?}"
            );
        }
    }
}
