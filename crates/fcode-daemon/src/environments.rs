// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Multi-repo git discovery and WSL/SSH remote environments.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use axum::Router;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::response::Json;
use axum::routing::{get, post};
use fcode_protocol::{SessionId, normalize_display_path};
use fcode_tools::git_scan::{
    GitBranchesSummary, WorkspaceGitSummary, list_git_branches, scan_workspace_repos,
    switch_git_branch, validate_branch_name,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::state::DaemonState;

/// Environment id used when no default or session override is set.
pub const DEFAULT_ENVIRONMENT_ID: &str = "local";

/// Kind of execution environment exposed by the daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentKind {
    /// The local machine running the daemon.
    Local,
    /// A WSL distribution on a Windows host.
    Wsl,
    /// A remote host defined in an SSH config file.
    Ssh,
    /// A named remote profile.
    RemoteProfile,
}

/// A discoverable execution environment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredEnvironment {
    /// Stable unique identifier.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Environment kind.
    pub kind: EnvironmentKind,
    /// Remote host name, when applicable.
    pub host: Option<String>,
    /// Remote user name, when applicable.
    pub user: Option<String>,
    /// Remote port, when applicable.
    pub port: Option<u16>,
    /// Identity file path, when applicable.
    pub identity_file: Option<String>,
    /// WSL distribution name, when applicable.
    pub distro: Option<String>,
    /// Where this environment definition came from.
    pub source: String,
}

/// Decode the output of `wsl.exe -l -q`, which may be UTF-16LE or UTF-8.
#[must_use]
pub fn parse_wsl_list_output(raw: &[u8]) -> Vec<String> {
    if raw.is_empty() {
        return Vec::new();
    }
    let decoded = if raw.starts_with(&[0xFF, 0xFE]) {
        decode_utf16le(&raw[2..])
    } else if raw.contains(&0) {
        decode_utf16le(raw)
    } else {
        String::from_utf8_lossy(raw).into_owned()
    };
    decoded
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn decode_utf16le(bytes: &[u8]) -> String {
    let (chunks, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = chunks
        .iter()
        .map(|chunk| u16::from_le_bytes(*chunk))
        .collect();
    String::from_utf16_lossy(&units)
}

/// Discover installed WSL distributions on Windows.
#[must_use]
pub fn discover_wsl_distros() -> Vec<DiscoveredEnvironment> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let Ok(output) = Command::new("wsl.exe").args(["-l", "-q"]).output() else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_wsl_list_output(&output.stdout)
        .into_iter()
        .filter(|distro| !distro.starts_with("docker-desktop"))
        .map(|distro| DiscoveredEnvironment {
            id: format!("wsl:{distro}"),
            name: distro.clone(),
            kind: EnvironmentKind::Wsl,
            host: None,
            user: None,
            port: None,
            identity_file: None,
            distro: Some(distro),
            source: "wsl".to_string(),
        })
        .collect()
}

#[derive(Default)]
struct SshHostDraft {
    aliases: Vec<String>,
    hostname: Option<String>,
    user: Option<String>,
    port: Option<u16>,
    identity_file: Option<String>,
}

impl SshHostDraft {
    fn is_empty(&self) -> bool {
        self.aliases.is_empty()
    }

    fn finish(&mut self, out: &mut Vec<DiscoveredEnvironment>) {
        for alias in std::mem::take(&mut self.aliases) {
            let host = self.hostname.clone().unwrap_or_else(|| alias.clone());
            out.push(DiscoveredEnvironment {
                id: format!("ssh:{alias}"),
                name: alias,
                kind: EnvironmentKind::Ssh,
                host: Some(host),
                user: self.user.clone(),
                port: self.port,
                identity_file: self.identity_file.clone(),
                distro: None,
                source: "ssh-config".to_string(),
            });
        }
        self.hostname = None;
        self.user = None;
        self.port = None;
        self.identity_file = None;
    }
}

struct SshParser {
    visited: HashSet<PathBuf>,
    current: SshHostDraft,
    entries: Vec<DiscoveredEnvironment>,
}

impl SshParser {
    fn new() -> Self {
        Self {
            visited: HashSet::new(),
            current: SshHostDraft::default(),
            entries: Vec::new(),
        }
    }

    fn parse_file(&mut self, path: &Path) {
        let Ok(canonical) = dunce::canonicalize(path) else {
            return;
        };
        if !self.visited.insert(canonical.clone()) {
            return;
        }
        let Ok(contents) = fs::read_to_string(&canonical) else {
            return;
        };
        let base_dir = canonical.parent().map(Path::to_path_buf);
        for raw_line in contents.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, value)) = split_directive(line) else {
                continue;
            };
            match key.to_ascii_lowercase().as_str() {
                "host" => {
                    if !self.current.is_empty() {
                        self.current.finish(&mut self.entries);
                    }
                    self.current.aliases = value
                        .split_whitespace()
                        .filter(|alias| {
                            !alias.is_empty()
                                && !alias.contains('*')
                                && !alias.contains('?')
                                && !alias.starts_with('!')
                        })
                        .map(ToOwned::to_owned)
                        .collect();
                }
                "hostname" => {
                    if !value.is_empty() {
                        self.current.hostname = Some(value.to_string());
                    }
                }
                "user" => {
                    if !value.is_empty() {
                        self.current.user = Some(value.to_string());
                    }
                }
                "port" => {
                    if let Ok(port) = value.parse::<u16>() {
                        self.current.port = Some(port);
                    }
                }
                "identityfile" => {
                    if !value.is_empty() {
                        self.current.identity_file = Some(strip_quotes(value));
                    }
                }
                "include" => {
                    for include in split_include_args(value) {
                        for resolved in resolve_include_paths(&include, base_dir.as_deref()) {
                            self.parse_file(&resolved);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn finish(mut self) -> Vec<DiscoveredEnvironment> {
        if !self.current.is_empty() {
            self.current.finish(&mut self.entries);
        }
        self.entries
    }
}

fn split_directive(line: &str) -> Option<(&str, &str)> {
    if let Some((key, value)) = line.split_once('=') {
        return Some((key.trim(), value.trim()));
    }
    let mut parts = line.splitn(2, char::is_whitespace);
    let key = parts.next()?.trim();
    let value = parts.next().unwrap_or("").trim();
    Some((key, value))
}

fn strip_quotes(value: &str) -> String {
    let value = value.trim();
    if value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
    {
        value[1..value.len() - 1].to_string()
    } else {
        value.to_string()
    }
}

fn split_include_args(value: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in value.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}

fn resolve_include_paths(raw: &str, base_dir: Option<&Path>) -> Vec<PathBuf> {
    let expanded = if let Some(rest) = raw.strip_prefix("~/") {
        home_dir().map_or_else(|| PathBuf::from(raw), |home| home.join(rest))
    } else if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        base_dir.map_or_else(|| PathBuf::from(raw), |base| base.join(raw))
    };
    let expanded_clean = dunce::simplified(&expanded);
    let pattern = expanded_clean.to_string_lossy().into_owned();
    let mut paths: Vec<PathBuf> = glob::glob(&pattern)
        .map(|entries| entries.filter_map(Result::ok).collect())
        .unwrap_or_default();
    if paths.is_empty() && expanded.is_file() {
        paths.push(expanded);
    }
    paths.sort();
    paths
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Parse an SSH config file, including `Include` directives with cycle guard.
#[must_use]
pub fn parse_ssh_config_from(path: &Path) -> Vec<DiscoveredEnvironment> {
    let mut parser = SshParser::new();
    parser.parse_file(path);
    parser.finish()
}

/// Discover SSH hosts from `~/.ssh/config` and `%USERPROFILE%\.ssh\config`.
#[must_use]
pub fn discover_ssh_hosts() -> Vec<DiscoveredEnvironment> {
    let mut candidates = Vec::new();
    for var in ["HOME", "USERPROFILE"] {
        if let Some(home) = std::env::var_os(var) {
            let path = PathBuf::from(home).join(".ssh").join("config");
            if !candidates.contains(&path) {
                candidates.push(path);
            }
        }
    }
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for candidate in candidates {
        if !candidate.is_file() {
            continue;
        }
        for entry in parse_ssh_config_from(&candidate) {
            if seen.insert(entry.id.clone()) {
                entries.push(entry);
            }
        }
    }
    entries
}

/// Discover local, WSL, and SSH environments.
#[must_use]
pub fn discover_all_environments() -> Vec<DiscoveredEnvironment> {
    let mut entries = vec![DiscoveredEnvironment {
        id: "local".to_string(),
        name: "This Computer".to_string(),
        kind: EnvironmentKind::Local,
        host: None,
        user: None,
        port: None,
        identity_file: None,
        distro: None,
        source: "local".to_string(),
    }];
    let mut seen: HashSet<String> = entries.iter().map(|entry| entry.id.clone()).collect();
    for entry in discover_wsl_distros()
        .into_iter()
        .chain(discover_ssh_hosts())
    {
        if seen.insert(entry.id.clone()) {
            entries.push(entry);
        }
    }
    entries
}

/// Whether a session cwd names an fcode-managed worktree path, either
/// lexically under `.fcode-worktrees` or through the linked-worktree gitfile
/// after canonicalization resolved a symlinked worktree root. A path that is
/// nested below a managed worktree (for example `.fcode-worktrees/lane/src`) is
/// recognized through its containing worktree root.
#[must_use]
pub fn is_managed_worktree_path(path: &Path) -> bool {
    path.ancestors().any(is_managed_worktree_root)
}

/// Whether `path` is itself an fcode-managed worktree root (one directory under
/// `.fcode-worktrees`, or a linked-worktree gitfile that names its own
/// directory under a `.git/worktrees` directory).
#[must_use]
fn is_managed_worktree_root(path: &Path) -> bool {
    let lexical = path
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str())
        == Some(".fcode-worktrees")
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(valid_worktree_name);
    if lexical {
        return true;
    }
    let Ok(gitfile) = fs::read_to_string(path.join(".git")) else {
        return false;
    };
    let Some(gitdir) = gitfile
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("gitdir:"))
    else {
        return false;
    };
    let raw = Path::new(gitdir.trim());
    let gitdir = if raw.is_absolute() {
        raw.to_path_buf()
    } else {
        path.join(raw)
    };
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if !valid_worktree_name(name) {
        return false;
    }
    gitdir.file_name().and_then(|entry| entry.to_str()) == Some(name)
        && gitdir
            .parent()
            .and_then(|parent| parent.file_name())
            .is_some_and(|entry| entry == "worktrees")
        && gitdir
            .parent()
            .and_then(|parent| parent.parent())
            .and_then(|parent| parent.file_name())
            .is_some_and(|entry| entry == ".git")
}

fn valid_worktree_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

/// Whether a persisted session cwd belongs to a managed worktree.
#[must_use]
pub fn session_cwd_is_managed_worktree(cwd: &str) -> bool {
    let path = Path::new(cwd);
    if is_managed_worktree_path(path) {
        return true;
    }
    dunce::canonicalize(path).is_ok_and(|resolved| is_managed_worktree_path(&resolved))
}

/// Active and per-session execution-environment selection shared by the
/// dispatcher and the HTTP API. The default is `local`; a session binding
/// overrides the default for one session only. Sessions created in a managed
/// worktree carry a local-only constraint derived from their persisted cwd and
/// can never be rebound or switched to a remote environment.
#[derive(Debug)]
pub struct EnvironmentRegistry {
    active: RwLock<String>,
    sessions: Mutex<BTreeMap<SessionId, String>>,
    local_only: Mutex<BTreeSet<SessionId>>,
    /// Fail-closed latch: set when worktree constraints could not be restored at
    /// startup, so every session is treated as local-only until a clean restore.
    local_only_all: AtomicBool,
    /// Serializes session binding + remote-marker updates so concurrent binds
    /// cannot interleave and leave routing state diverged from persistence.
    bind_lock: Mutex<()>,
}

impl Default for EnvironmentRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl EnvironmentRegistry {
    /// Registry whose default environment is `local`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            active: RwLock::new(DEFAULT_ENVIRONMENT_ID.to_string()),
            sessions: Mutex::new(BTreeMap::new()),
            local_only: Mutex::new(BTreeSet::new()),
            local_only_all: AtomicBool::new(false),
            bind_lock: Mutex::new(()),
        }
    }

    /// Current default environment id.
    #[must_use]
    pub fn active(&self) -> String {
        self.active
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Update the default environment id. Callers validate against discovery
    /// before storing.
    pub fn set_active(&self, id: &str) {
        *self
            .active
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = id.to_string();
    }

    /// Mark one session as local-only. It stays on `local` even when the
    /// active environment changes, and non-local bindings are ignored.
    pub fn restrict_local(&self, session: SessionId) {
        self.local_only
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(session);
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(session, DEFAULT_ENVIRONMENT_ID.to_string());
    }

    /// Mark the registry degraded: every session is treated as local-only. Used
    /// when worktree constraints could not be restored, so a worktree session is
    /// never routed to a remote environment because it was not recognised.
    pub fn restrict_local_all(&self) {
        self.local_only_all.store(true, Ordering::SeqCst);
    }

    /// Whether one session is constrained to the local environment.
    #[must_use]
    pub fn is_local_only(&self, session: SessionId) -> bool {
        if self.local_only_all.load(Ordering::SeqCst) {
            return true;
        }
        self.local_only
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(&session)
    }

    /// Bind one session to an environment id, overriding the default. A
    /// local-only session ignores non-local bindings.
    pub fn bind_session(&self, session: SessionId, id: &str) {
        if self.is_local_only(session) && id != DEFAULT_ENVIRONMENT_ID {
            return;
        }
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(session, id.to_string());
    }

    /// Remove an explicit per-session binding, restoring fallback to the
    /// active default environment.
    pub fn unbind_session(&self, session: SessionId) {
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&session);
    }

    /// Explicit per-session binding, if one exists.
    #[must_use]
    pub fn explicit_for_session(&self, session: SessionId) -> Option<String> {
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&session)
            .cloned()
    }

    /// Lock guarding session bind + remote marker updates.
    pub fn lock_bind_sync(&self) -> std::sync::MutexGuard<'_, ()> {
        self.bind_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Environment in effect for one session: `local` for a local-only
    /// session, else the session binding, else the default.
    #[must_use]
    pub fn for_session(&self, session: SessionId) -> String {
        if self.is_local_only(session) {
            return DEFAULT_ENVIRONMENT_ID.to_string();
        }
        self.sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&session)
            .cloned()
            .unwrap_or_else(|| self.active())
    }
}

/// One browsable directory entry from a local or remote environment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemoteDirEntry {
    /// Directory name.
    pub name: String,
    /// Full path of the directory.
    pub path: String,
    /// Always `dir`; only directories are listed.
    pub kind: &'static str,
}

/// Parse a Windows UNC path into the WSL distribution and its POSIX path.
///
/// Accepts `\\?\UNC\wsl.localhost\<distro>\...`, `\\wsl.localhost\<distro>\...`,
/// and `\\wsl$\<distro>\...`; backslashes inside the path become forward
/// slashes. Returns `None` for any other path shape.
#[must_use]
pub fn parse_wsl_unc_path(raw: &str) -> Option<(String, String)> {
    const PREFIXES: [&str; 4] = [
        r"\\?\unc\wsl.localhost\",
        r"\\?\unc\wsl$\",
        r"\\wsl.localhost\",
        r"\\wsl$\",
    ];
    let lowered = raw.to_ascii_lowercase();
    let rest = PREFIXES
        .iter()
        .find_map(|prefix| lowered.strip_prefix(prefix))?;
    let tail = &raw[raw.len() - rest.len()..];
    let (distro, remainder) = match tail.find('\\') {
        Some(index) => (&tail[..index], &tail[index + 1..]),
        None => (tail, ""),
    };
    if distro.is_empty() {
        return None;
    }
    let posix = if remainder.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", remainder.replace('\\', "/"))
    };
    Some((distro.to_string(), posix))
}

/// Parse a `wsl://<distro>/<path>` or `wsl:<distro>` workspace URI, or a
/// Windows UNC WSL path, into `(distro, clean POSIX path)`.
#[must_use]
pub fn parse_wsl_uri(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("wsl://").map(|_| &trimmed[6..]) {
        let (distro, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if distro.trim().is_empty() {
            return None;
        }
        let path = if tail.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", tail.trim_start_matches('/'))
        };
        return Some((distro.to_string(), path));
    }
    if let Some(rest) = lower.strip_prefix("wsl:").map(|_| &trimmed[4..]) {
        let rest = rest.trim_start_matches("//");
        let (distro, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if distro.trim().is_empty() {
            return None;
        }
        let path = if tail.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", tail.trim_start_matches('/'))
        };
        return Some((distro.to_string(), path));
    }
    parse_wsl_unc_path(trimmed)
}

/// Parse an `ssh://<alias>/<path>` or `ssh:<alias>` workspace URI into
/// `(alias, clean POSIX path)`.
#[must_use]
pub fn parse_ssh_uri(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("ssh://").map(|_| &trimmed[6..]) {
        let (alias, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if alias.trim().is_empty() {
            return None;
        }
        let path = if tail.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", tail.trim_start_matches('/'))
        };
        return Some((alias.to_string(), path));
    }
    if let Some(rest) = lower.strip_prefix("ssh:").map(|_| &trimmed[4..]) {
        let rest = rest.trim_start_matches("//");
        let (alias, tail) = rest.split_once('/').unwrap_or((rest, ""));
        if alias.trim().is_empty() {
            return None;
        }
        let path = if tail.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", tail.trim_start_matches('/'))
        };
        return Some((alias.to_string(), path));
    }
    None
}

/// Infer the environment id (`wsl:<distro>`, `ssh:<alias>`, or `local`) from a
/// workspace path. Used to keep the active environment synced with projects.
#[must_use]
pub fn environment_id_for_path(raw: &str) -> String {
    if let Some((distro, _)) = parse_wsl_uri(raw) {
        return format!("wsl:{distro}");
    }
    if let Some((alias, _)) = parse_ssh_uri(raw) {
        return format!("ssh:{alias}");
    }
    DEFAULT_ENVIRONMENT_ID.to_string()
}

/// Normalize a path passed to a remote browser/tool into a clean POSIX path
/// under the requested environment. Strips `wsl://` / `ssh://` URIs and
/// Windows WSL UNC prefixes; Windows drive paths map to `/mnt/<drive>` for
/// WSL. Relative paths are anchored at `/`.
#[must_use]
pub fn normalize_remote_posix_path(env_id: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let id = env_id.trim().to_ascii_lowercase();
    let parsed = if id.starts_with("wsl:") {
        parse_wsl_uri(trimmed).map(|(_, path)| path)
    } else if id.starts_with("ssh:") {
        parse_ssh_uri(trimmed)
            .map(|(_, path)| path)
            .or_else(|| parse_wsl_unc_path(trimmed).map(|(_, path)| path))
    } else {
        None
    };
    if let Some(path) = parsed {
        return normalize_remote_base(&path);
    }
    let cleaned = clean_display_path(trimmed);
    if cleaned.starts_with('/') {
        return normalize_remote_base(&cleaned.replace('\\', "/"));
    }
    let bytes = cleaned.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = cleaned[2..].replace('\\', "/");
        if rest.is_empty() || rest == "/" {
            return format!("/mnt/{drive}");
        }
        return normalize_remote_base(&format!("/mnt/{drive}{rest}"));
    }
    let slash = cleaned.replace('\\', "/");
    if slash.starts_with('/') {
        normalize_remote_base(&slash)
    } else {
        normalize_remote_base(&format!("/{slash}"))
    }
}

/// Strip Windows canonicalization prefixes for display.
///
/// Delegates to the single shared normalizer in `fcode-protocol` so the
/// daemon, TUI, Desktop, and logs can never disagree about display paths.
#[must_use]
pub fn clean_display_path(raw: &str) -> String {
    normalize_display_path(raw)
}

/// Quote one argument for POSIX `sh` with single quotes, the escaping used
/// for every WSL and SSH remote command line.
#[must_use]
pub fn shell_quote(arg: &str) -> String {
    format!("'{}'", arg.replace('\'', r"'\''"))
}

/// Parse the newline-delimited directory listing produced by
/// [`remote_browse_script`] into sorted entries. Lines may be absolute or
/// `./`-relative POSIX paths; the browsed base itself and blank lines are
/// ignored, and relative paths are joined onto `base`.
#[must_use]
pub fn parse_remote_browse_output(stdout: &str, base: &str) -> Vec<RemoteDirEntry> {
    let base = normalize_remote_base(base);
    let mut seen: HashSet<String> = HashSet::new();
    let mut entries: Vec<RemoteDirEntry> = stdout
        .lines()
        .map(|line| line.trim().trim_end_matches('/'))
        .filter(|line| !line.is_empty() && *line != "." && *line != base)
        .filter_map(|line| {
            let name = line.rsplit('/').next()?;
            if name.is_empty() {
                return None;
            }
            let path = if line.starts_with('/') {
                line.to_string()
            } else {
                let relative = line.strip_prefix("./").unwrap_or(line);
                if base == "/" {
                    format!("/{relative}")
                } else {
                    format!("{base}/{relative}")
                }
            };
            if !seen.insert(path.clone()) {
                return None;
            }
            Some(RemoteDirEntry {
                name: name.to_string(),
                path,
                kind: "dir",
            })
        })
        .collect();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    entries
}

/// Normalized POSIX browse base: non-empty, without a trailing slash unless
/// the path is the root.
#[must_use]
pub fn normalize_remote_base(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Parent of a POSIX path; `None` at the root or for relative paths.
#[must_use]
pub fn posix_parent(path: &str) -> Option<String> {
    let trimmed = normalize_remote_base(path);
    if trimmed == "/" {
        return None;
    }
    match trimmed.rfind('/') {
        Some(0) => Some("/".to_string()),
        Some(index) => Some(trimmed[..index].to_string()),
        None => None,
    }
}

/// Remote command that lists immediate subdirectories of `path`.
#[must_use]
pub fn remote_browse_script(path: &str) -> String {
    format!("find {} -maxdepth 1 -mindepth 1 -type d", shell_quote(path))
}

/// `wsl.exe` arguments listing `path` inside the distribution.
#[must_use]
pub fn wsl_browse_args(distro: &str, path: &str) -> Vec<String> {
    vec![
        "-d".to_string(),
        distro.to_string(),
        "--".to_string(),
        "sh".to_string(),
        "-lc".to_string(),
        remote_browse_script(path),
    ]
}

/// `ssh` arguments listing `path` on the configured host alias. `BatchMode`
/// and a bounded connect timeout keep a dead host from stalling the daemon.
/// The remote command is one shell-quoted string because OpenSSH joins
/// trailing arguments with spaces before handing them to the login shell.
#[must_use]
pub fn ssh_browse_args(alias: &str, path: &str) -> Vec<String> {
    let script = remote_browse_script(path);
    vec![
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=8".to_string(),
        "--".to_string(),
        alias.to_string(),
        format!("sh -lc {}", shell_quote(&script)),
    ]
}

/// One SSH remote command string that runs `script` via `sh -lc`.
#[must_use]
pub fn ssh_remote_command(script: &str) -> String {
    format!("sh -lc {}", shell_quote(script))
}

fn bad_request(message: impl Into<String>) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": message.into() })),
    )
}

fn server_error(message: impl Into<String>) -> (StatusCode, Json<Value>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": message.into() })),
    )
}

async fn discover() -> Result<Vec<DiscoveredEnvironment>, (StatusCode, Json<Value>)> {
    tokio::task::spawn_blocking(discover_all_environments)
        .await
        .map_err(|error| server_error(format!("environment discovery failed: {error}")))
}

async fn lookup_environment(id: &str) -> Result<DiscoveredEnvironment, (StatusCode, Json<Value>)> {
    let wanted = id.trim();
    discover()
        .await?
        .into_iter()
        .find(|entry| entry.id == wanted)
        .ok_or_else(|| bad_request(format!("unknown environment `{id}`")))
}

/// List local directories with clean display paths.
fn browse_local(env_id: &str, path: &Path) -> Result<Value, String> {
    let canonical = dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut entries: Vec<RemoteDirEntry> = fs::read_dir(&canonical)
        .map_err(|error| format!("browse {}: {error}", canonical.display()))?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_dir() {
                return None;
            }
            Some(RemoteDirEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                path: clean_display_path(&path.display().to_string()),
                kind: "dir",
            })
        })
        .collect();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    let cwd = clean_display_path(&canonical.display().to_string());
    Ok(json!({
        "env": env_id,
        "cwd": cwd,
        "parent": canonical.parent().map(|parent| clean_display_path(&parent.display().to_string())),
        "entries": entries,
    }))
}

const REMOTE_HOME_BROWSE_SCRIPT: &str = r#"target="${HOME:-/}"; printf '%s\n' "$target"; find "$target" -maxdepth 1 -mindepth 1 -type d 2>/dev/null || true"#;

fn remote_home_browse_args(env_id: &str) -> Result<(String, Vec<String>), String> {
    if let Some(distro) = env_id.strip_prefix("wsl:") {
        Ok((
            "wsl.exe".to_string(),
            vec![
                "-d".to_string(),
                distro.to_string(),
                "--".to_string(),
                "sh".to_string(),
                "-lc".to_string(),
                REMOTE_HOME_BROWSE_SCRIPT.to_string(),
            ],
        ))
    } else if let Some(alias) = env_id.strip_prefix("ssh:") {
        Ok((
            "ssh".to_string(),
            vec![
                "-o".to_string(),
                "BatchMode=yes".to_string(),
                "-o".to_string(),
                "ConnectTimeout=8".to_string(),
                "--".to_string(),
                alias.to_string(),
                ssh_remote_command(REMOTE_HOME_BROWSE_SCRIPT),
            ],
        ))
    } else {
        Err(format!("environment `{env_id}` does not support browsing"))
    }
}

/// List directories inside a WSL distribution or SSH host over one batched,
/// non-interactive process invocation.
fn browse_remote(env_id: &str, raw_path: &str) -> Result<Value, String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || trimmed == "~" {
        let (program, args) = remote_home_browse_args(env_id)?;
        let output = Command::new(&program)
            .args(&args)
            .output()
            .map_err(|error| format!("cannot run {program}: {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "{program} failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let (first, rest) = stdout.split_once('\n').unwrap_or((stdout.as_str(), ""));
        let base = normalize_remote_base(first.trim());
        return Ok(json!({
            "env": env_id,
            "cwd": base,
            "parent": posix_parent(&base),
            "entries": parse_remote_browse_output(rest, &base),
        }));
    }
    let (program, args, base) = if let Some(distro) = env_id.strip_prefix("wsl:") {
        let posix = normalize_remote_posix_path(env_id, trimmed);
        let base = normalize_remote_base(&posix);
        ("wsl.exe".to_string(), wsl_browse_args(distro, &base), base)
    } else if let Some(alias) = env_id.strip_prefix("ssh:") {
        let base = normalize_remote_base(&normalize_remote_posix_path(env_id, trimmed));
        ("ssh".to_string(), ssh_browse_args(alias, &base), base)
    } else {
        return Err(format!("environment `{env_id}` does not support browsing"));
    };
    let output = Command::new(&program)
        .args(&args)
        .output()
        .map_err(|error| format!("cannot run {program}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok(json!({
        "env": env_id,
        "cwd": base,
        "parent": posix_parent(&base),
        "entries": parse_remote_browse_output(&stdout, &base),
    }))
}

#[derive(Debug, Deserialize)]
struct ActiveEnvironmentBody {
    #[serde(alias = "environment_id", alias = "env")]
    id: String,
}

#[derive(Debug, Deserialize)]
struct SessionEnvironmentBody {
    #[serde(alias = "id", alias = "env")]
    environment_id: String,
}

#[derive(Debug, Deserialize)]
struct SessionCwdBody {
    cwd: String,
}

#[derive(Debug, Deserialize)]
struct BrowseQuery {
    env: Option<String>,
    path: Option<String>,
}

async fn active_environment(
    State(state): State<Arc<DaemonState>>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let id = state.environments.active();
    let environment = discover().await?.into_iter().find(|entry| entry.id == id);
    Ok(Json(json!({ "id": id, "environment": environment })))
}

async fn set_active_environment(
    State(state): State<Arc<DaemonState>>,
    Json(body): Json<ActiveEnvironmentBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let environment = lookup_environment(&body.id).await?;
    state.environments.set_active(&environment.id);
    Ok(Json(
        json!({ "id": environment.id.clone(), "environment": environment }),
    ))
}

fn core_error_response(error: fcode_core::CoreError) -> (StatusCode, Json<Value>) {
    let (status, code) = match &error {
        fcode_core::CoreError::Store(fcode_memory::MemoryError::SessionNotFound(_))
        | fcode_core::CoreError::SessionNotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
        fcode_core::CoreError::InvalidRequest(_) | fcode_core::CoreError::Workspace(_) => {
            (StatusCode::BAD_REQUEST, "invalid_request")
        }
        _ => (StatusCode::INTERNAL_SERVER_ERROR, "internal_error"),
    };
    (
        status,
        Json(json!({
            "code": code,
            "error": error.to_string(),
        })),
    )
}

async fn bind_session_environment(
    State(state): State<Arc<DaemonState>>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<SessionEnvironmentBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let session = SessionId::from_str(&id)
        .map_err(|error| bad_request(format!("invalid session id: {error}")))?;
    let local_only = state.session_is_local_only(session);
    let requested = body.environment_id.trim();
    if local_only && requested != DEFAULT_ENVIRONMENT_ID {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({
                "code": "worktree_requires_local",
                "error": "worktree sessions require the local environment",
            })),
        ));
    }
    let environment = lookup_environment(&body.environment_id).await?;
    let result = {
        let _bind_guard = state.environments.lock_bind_sync();
        let was_local_only = state.environments.is_local_only(session);
        let effective_env = if local_only {
            DEFAULT_ENVIRONMENT_ID.to_string()
        } else {
            environment.id.clone()
        };
        let is_remote = effective_env != DEFAULT_ENVIRONMENT_ID;
        // Update the persisted/in-memory remote marker before publishing the
        // in-memory binding. `bind_session` is infallible after validation and
        // the marker update, so in-flight tool calls cannot observe a binding
        // that the engine has already rejected.
        state
            .engine
            .set_remote_workspace(session, is_remote)
            .map_err(core_error_response)?;
        if local_only || was_local_only {
            state.environments.restrict_local(session);
        } else {
            state.environments.bind_session(session, &environment.id);
        }
        let effective_env = state.environments.for_session(session);
        let is_remote = effective_env != DEFAULT_ENVIRONMENT_ID;
        Ok(json!({
            "session_id": id,
            "environment_id": effective_env,
            "remote_workspace": is_remote,
        }))
    };
    result.map(Json)
}

/// Select the active sub-repository cwd for one session.
///
/// Local paths are canonicalized with `dunce` and must stay inside the
/// session's canonical workspace root; canonicalization failures fail closed
/// instead of falling back to unnormalized lexical paths. Remote paths are
/// normalized and contained under the session workspace root by the same
/// dispatcher rules.
async fn bind_session_cwd(
    State(state): State<Arc<DaemonState>>,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<SessionCwdBody>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let session = SessionId::from_str(&id)
        .map_err(|error| bad_request(format!("invalid session id: {error}")))?;
    let snapshot = state
        .engine
        .snapshot(session)
        .map_err(|error| bad_request(format!("session: {error}")))?;
    let requested = body.cwd.trim();
    if requested.is_empty() {
        state.active_repos.clear(session);
        return Ok(Json(json!({
            "session_id": id,
            "cwd": snapshot.summary.cwd,
            "cleared": true,
        })));
    }
    let env_id = state.environments.for_session(session);
    let resolved = if env_id == DEFAULT_ENVIRONMENT_ID {
        let root = dunce::canonicalize(&snapshot.summary.cwd)
            .map_err(|error| bad_request(format!("workspace canonicalize: {error}")))?;
        let requested_path = Path::new(requested);
        let candidate_input = if requested_path.is_absolute() {
            requested_path.to_path_buf()
        } else {
            root.join(requested_path)
        };
        let candidate = dunce::canonicalize(&candidate_input)
            .map_err(|error| bad_request(format!("cwd canonicalize: {error}")))?;
        if !candidate.is_dir() {
            return Err(bad_request(format!(
                "cwd is not a directory: {}",
                candidate.display()
            )));
        }
        if candidate != root && !candidate.starts_with(&root) {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": format!(
                        "cwd `{}` escapes workspace root `{}`",
                        candidate.display(),
                        root.display()
                    )
                })),
            ));
        }
        candidate.display().to_string()
    } else {
        let root = crate::dispatcher::remote_posix_cwd(&env_id, Path::new(&snapshot.summary.cwd));
        let normalized = crate::dispatcher::resolve_remote_under_root(&root, requested, &env_id)
            .map_err(|error| bad_request(error.to_string()))?;
        if env_id.starts_with("wsl") {
            let distro = env_id.trim_start_matches("wsl:").to_string();
            let remote_path = normalized.clone();
            let output = tokio::task::spawn_blocking(move || {
                Command::new("wsl.exe")
                    .args(["-d", &distro, "--", "test", "-d", &remote_path])
                    .output()
            })
            .await
            .map_err(|error| server_error(format!("wsl check task failed: {error}")))?
            .map_err(|error| bad_request(format!("wsl check failed: {error}")))?;
            if !output.status.success() {
                return Err(bad_request(format!(
                    "remote cwd is not a directory: {normalized}"
                )));
            }
        }
        normalized
    };
    state.active_repos.set(session, resolved.clone());
    Ok(Json(json!({
        "session_id": id,
        "cwd": resolved,
        "environment_id": env_id,
    })))
}

async fn browse_environment(
    State(state): State<Arc<DaemonState>>,
    Query(query): Query<BrowseQuery>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let env_id = query.env.unwrap_or_else(|| state.environments.active());
    if env_id == DEFAULT_ENVIRONMENT_ID {
        let path = query.path.map_or_else(
            || std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            PathBuf::from,
        );
        let value =
            tokio::task::spawn_blocking(move || browse_local(DEFAULT_ENVIRONMENT_ID, &path))
                .await
                .map_err(|error| server_error(error.to_string()))?
                .map_err(bad_request)?;
        return Ok(Json(value));
    }
    let environment = lookup_environment(&env_id).await?;
    let path = query.path.unwrap_or_default();
    let value = tokio::task::spawn_blocking(move || browse_remote(&environment.id, &path))
        .await
        .map_err(|error| server_error(error.to_string()))?
        .map_err(bad_request)?;
    Ok(Json(value))
}

#[derive(Debug, Deserialize)]
struct ReposQuery {
    cwd: Option<String>,
}

async fn git_repos(
    Query(query): Query<ReposQuery>,
) -> Result<Json<WorkspaceGitSummary>, (StatusCode, Json<Value>)> {
    let cwd = query.cwd.map_or_else(
        || std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
        PathBuf::from,
    );
    let summary = tokio::task::spawn_blocking(move || scan_workspace_repos(&cwd, 2))
        .await
        .map_err(|error| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("git scan failed: {error}") })),
            )
        })?;
    Ok(Json(summary))
}

#[derive(Debug, Deserialize)]
struct BranchQuery {
    cwd: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SwitchBranchBody {
    cwd: Option<String>,
    branch: String,
    #[serde(default)]
    create: bool,
}

fn git_error(error: String) -> (StatusCode, Json<Value>) {
    let lower = error.to_ascii_lowercase();
    let status = if lower.contains("invalid branch") || lower.contains("must not be empty") {
        StatusCode::BAD_REQUEST
    } else if lower.contains("overwritten by checkout")
        || lower.contains("local changes")
        || lower.contains("would be overwritten")
    {
        StatusCode::CONFLICT
    } else if lower.contains("not a git repository") || lower.contains("does not exist") {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    };
    (status, Json(json!({ "error": error })))
}

fn resolve_git_cwd(raw: Option<&str>) -> PathBuf {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

/// Run git branch operations inside a WSL/SSH environment when the workspace
/// is addressed through a remote URI.
fn remote_git_command(cwd: &str, args: &[&str]) -> Option<(String, Vec<String>)> {
    if let Some((distro, posix)) = parse_wsl_uri(cwd) {
        let path = normalize_remote_base(&normalize_remote_posix_path(
            &format!("wsl:{distro}"),
            &posix,
        ));
        let mut command = vec![
            "-d".to_string(),
            distro,
            "--".to_string(),
            "git".to_string(),
            "-C".to_string(),
            path,
        ];
        command.extend(args.iter().map(ToString::to_string));
        #[cfg(windows)]
        return Some(("wsl.exe".to_string(), command));
        #[cfg(not(windows))]
        {
            let _ = command;
            None
        }
    } else if let Some((alias, posix)) = parse_ssh_uri(cwd) {
        let path = normalize_remote_base(&normalize_remote_posix_path(
            &format!("ssh:{alias}"),
            &posix,
        ));
        let mut script = format!("git -C {} ", shell_quote(&path));
        for arg in args {
            script.push_str(&shell_quote(arg));
            script.push(' ');
        }
        Some((
            "ssh".to_string(),
            vec![
                "-o".to_string(),
                "BatchMode=yes".to_string(),
                "-o".to_string(),
                "ConnectTimeout=8".to_string(),
                "--".to_string(),
                alias,
                ssh_remote_command(script.trim_end()),
            ],
        ))
    } else {
        None
    }
}

fn run_remote_git(args: &[&str], cwd: &str) -> Result<GitBranchesSummary, String> {
    let Some((program, command_args)) = remote_git_command(cwd, args) else {
        return Err("workspace is not a remote environment".to_string());
    };
    let output = Command::new(&program)
        .args(&command_args)
        .output()
        .map_err(|error| format!("cannot run {program}: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok(parse_remote_branch_list(cwd, &stdout))
}

fn parse_remote_branch_list(cwd: &str, stdout: &str) -> GitBranchesSummary {
    let mut branches = Vec::new();
    let mut current = None;
    let mut dirty = false;
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("CURRENT\t") {
            current = (!rest.trim().is_empty()).then(|| rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("DIRTY\t") {
            dirty = rest.trim() == "1";
        } else if let Some(rest) = line.strip_prefix("BRANCH\t") {
            let mut parts = rest.splitn(3, '\t');
            let remote = parts.next().unwrap_or("0") == "1";
            let current_flag = matches!(parts.next().unwrap_or("0").trim(), "1" | "*");
            let name = parts.next().unwrap_or("").trim();
            if !name.is_empty() {
                branches.push(fcode_tools::git_scan::GitBranchInfo {
                    name: name.to_string(),
                    current: current_flag,
                    remote,
                });
            }
        }
    }
    GitBranchesSummary {
        cwd: PathBuf::from(cwd),
        current,
        dirty,
        branches,
    }
}

fn remote_branch_script(path: &str) -> String {
    format!(
        "cd {} || exit 1; printf 'CURRENT\\t%s\\n' \"$(git symbolic-ref --short HEAD 2>/dev/null || git rev-parse --short HEAD 2>/dev/null)\"; if [ -n \"$(git status --porcelain 2>/dev/null)\" ]; then printf 'DIRTY\\t1\\n'; else printf 'DIRTY\\t0\\n'; fi; git for-each-ref --format='BRANCH%090%09%(HEAD)%09%(refname:short)' refs/heads 2>/dev/null; git for-each-ref --format='BRANCH%091%090%09%(refname:short)' refs/remotes 2>/dev/null | grep -v '/HEAD$' || true",
        shell_quote(path)
    )
}

async fn git_branches(
    Query(query): Query<BranchQuery>,
) -> Result<Json<GitBranchesSummary>, (StatusCode, Json<Value>)> {
    let cwd = resolve_git_cwd(query.cwd.as_deref());
    let cwd_text = cwd.to_string_lossy().into_owned();
    let result = tokio::task::spawn_blocking(move || {
        if parse_ssh_uri(&cwd_text).is_some() {
            return run_branch_script_remote(&cwd_text);
        }
        #[cfg(windows)]
        if parse_wsl_uri(&cwd_text).is_some() {
            return run_branch_script_remote(&cwd_text);
        }
        list_git_branches(&cwd)
    })
    .await
    .map_err(|error| git_error(format!("git branch scan failed: {error}")))?
    .map_err(git_error)?;
    Ok(Json(result))
}

fn run_branch_script_remote(cwd: &str) -> Result<GitBranchesSummary, String> {
    if let Some((distro, posix)) = parse_wsl_uri(cwd) {
        let path = normalize_remote_base(&normalize_remote_posix_path(
            &format!("wsl:{distro}"),
            &posix,
        ));
        let script = remote_branch_script(&path);
        let output = Command::new("wsl.exe")
            .args(["-d", &distro, "--", "sh", "-lc", &script])
            .output()
            .map_err(|error| format!("cannot run wsl.exe: {error}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        return Ok(parse_remote_branch_list(
            cwd,
            &String::from_utf8_lossy(&output.stdout),
        ));
    }
    if let Some((alias, posix)) = parse_ssh_uri(cwd) {
        let path = normalize_remote_base(&normalize_remote_posix_path(
            &format!("ssh:{alias}"),
            &posix,
        ));
        let script = remote_branch_script(&path);
        let output = Command::new("ssh")
            .args([
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=8",
                "--",
                &alias,
                &ssh_remote_command(&script),
            ])
            .output()
            .map_err(|error| format!("cannot run ssh: {error}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        return Ok(parse_remote_branch_list(
            cwd,
            &String::from_utf8_lossy(&output.stdout),
        ));
    }
    Err("workspace is not a remote environment".to_string())
}

async fn git_switch_branch(
    Json(body): Json<SwitchBranchBody>,
) -> Result<Json<GitBranchesSummary>, (StatusCode, Json<Value>)> {
    validate_branch_name(&body.branch).map_err(git_error)?;
    let cwd = resolve_git_cwd(body.cwd.as_deref());
    let cwd_text = cwd.to_string_lossy().into_owned();
    let branch = body.branch.clone();
    let create = body.create;
    let result = tokio::task::spawn_blocking(move || {
        if parse_ssh_uri(&cwd_text).is_some() {
            let args = if create {
                vec!["switch", "-c", branch.as_str()]
            } else {
                vec!["switch", "--no-guess", branch.as_str()]
            };
            run_remote_git(&args, &cwd_text)?;
            return run_branch_script_remote(&cwd_text);
        }
        #[cfg(windows)]
        if parse_wsl_uri(&cwd_text).is_some() {
            let args = if create {
                vec!["switch", "-c", branch.as_str()]
            } else {
                vec!["switch", "--no-guess", branch.as_str()]
            };
            run_remote_git(&args, &cwd_text)?;
            return run_branch_script_remote(&cwd_text);
        }
        switch_git_branch(&cwd, &branch, create)
    })
    .await
    .map_err(|error| git_error(format!("git branch switch failed: {error}")))?
    .map_err(git_error)?;
    Ok(Json(result))
}

async fn environments() -> Result<Json<Vec<DiscoveredEnvironment>>, (StatusCode, Json<Value>)> {
    Ok(Json(discover().await?))
}

/// Router fragment for git workspace and environment discovery.
pub fn router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/api/v1/git/repos", get(git_repos))
        .route("/api/v1/git/branches", get(git_branches))
        .route("/api/v1/git/branches/switch", post(git_switch_branch))
        .route("/api/v1/environments", get(environments))
        .route(
            "/api/v1/environments/active",
            get(active_environment).post(set_active_environment),
        )
        .route("/api/v1/environments/browse", get(browse_environment))
        .route(
            "/api/v1/sessions/{id}/environment",
            post(bind_session_environment),
        )
        .route("/api/v1/sessions/{id}/cwd", post(bind_session_cwd))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn parses_utf16le_wsl_output_with_bom_and_crlf() {
        let mut bytes = vec![0xFF, 0xFE];
        let text = "Ubuntu-24.04\r\nDebian\r\n";
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let distros = parse_wsl_list_output(&bytes);
        assert_eq!(distros, vec!["Ubuntu-24.04", "Debian"]);
    }

    #[test]
    fn parses_utf8_wsl_output() {
        let distros = parse_wsl_list_output(b"Ubuntu-24.04\r\n\r\nDebian\n");
        assert_eq!(distros, vec!["Ubuntu-24.04", "Debian"]);
    }

    #[test]
    fn ssh_include_cycle_and_wildcard_handling() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = temp.path().join("config");
        let extra = temp.path().join("extra.conf");
        fs::write(
            &config,
            "Host web db\n  HostName example.com\n  User deploy\n  Port 2222\n  IdentityFile ~/.ssh/id_ed25519\n  Include extra.conf\nHost *.internal\n  User ignored\nHost bad? !neg\n  User ignored\nInclude config\n",
        )
        .expect("write config");
        fs::write(&extra, "Host extra\n  HostName 10.0.0.5\n").expect("write extra");

        let entries = parse_ssh_config_from(&config);
        let ids: Vec<&str> = entries.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, vec!["ssh:web", "ssh:db", "ssh:extra"]);

        let web = &entries[0];
        assert_eq!(web.kind, EnvironmentKind::Ssh);
        assert_eq!(web.host.as_deref(), Some("example.com"));
        assert_eq!(web.user.as_deref(), Some("deploy"));
        assert_eq!(web.port, Some(2222));
        assert_eq!(web.identity_file.as_deref(), Some("~/.ssh/id_ed25519"));
    }

    #[test]
    fn ssh_self_include_terminates() {
        let temp = tempfile::tempdir().expect("tempdir");
        let config = temp.path().join("config");
        let mut file = fs::File::create(&config).expect("create config");
        writeln!(
            file,
            "Host loop\n  HostName loop.example.com\nInclude config\n"
        )
        .expect("write config");
        let entries = parse_ssh_config_from(&config);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].host.as_deref(), Some("loop.example.com"));
    }

    #[test]
    fn registry_defaults_to_local_and_honors_overrides() {
        let registry = EnvironmentRegistry::new();
        assert_eq!(registry.active(), "local");
        let session = SessionId::new();
        assert_eq!(registry.for_session(session), "local");
        registry.set_active("wsl:Ubuntu");
        assert_eq!(registry.for_session(session), "wsl:Ubuntu");
        registry.bind_session(session, "ssh:web");
        assert_eq!(registry.for_session(session), "ssh:web");
        assert_eq!(registry.active(), "wsl:Ubuntu");
        assert_eq!(registry.for_session(SessionId::new()), "wsl:Ubuntu");

        registry.restrict_local(session);
        registry.bind_session(session, "ssh:web");
        registry.set_active("ssh:other");
        assert_eq!(registry.for_session(session), "local");
        assert!(registry.is_local_only(session));
    }

    #[test]
    fn managed_worktree_detection_recognizes_subdirectories() {
        assert!(is_managed_worktree_path(Path::new(
            "/repo/.fcode-worktrees/lane"
        )));
        assert!(is_managed_worktree_path(Path::new(
            "/repo/.fcode-worktrees/lane/src"
        )));
        assert!(is_managed_worktree_path(Path::new(
            "/repo/.fcode-worktrees/lane/src/deep/dir"
        )));
        assert!(session_cwd_is_managed_worktree(
            "/repo/.fcode-worktrees/lane/src"
        ));
        assert!(!is_managed_worktree_path(Path::new("/home/user/proj/src")));
        assert!(!is_managed_worktree_path(Path::new("/repo/other/lane/src")));
    }

    #[test]
    fn degraded_registry_pins_every_session_local() {
        let registry = EnvironmentRegistry::new();
        let session = SessionId::new();
        registry.set_active("ssh:dev");
        assert_eq!(registry.for_session(session), "ssh:dev");
        registry.restrict_local_all();
        assert!(registry.is_local_only(session));
        assert_eq!(registry.for_session(session), "local");
        registry.bind_session(session, "ssh:dev");
        assert_eq!(registry.for_session(session), "local");
        assert_eq!(registry.for_session(SessionId::new()), "local");
    }

    #[test]
    fn parses_wsl_unc_paths_across_all_prefix_forms() {
        assert_eq!(
            parse_wsl_unc_path(r"\\?\UNC\wsl.localhost\Ubuntu\home\user\proj"),
            Some(("Ubuntu".to_string(), "/home/user/proj".to_string()))
        );
        assert_eq!(
            parse_wsl_unc_path(r"\\wsl.localhost\Debian\src"),
            Some(("Debian".to_string(), "/src".to_string()))
        );
        assert_eq!(
            parse_wsl_unc_path(r"\\wsl$\Ubuntu-24.04\home\user"),
            Some(("Ubuntu-24.04".to_string(), "/home/user".to_string()))
        );
        assert_eq!(
            parse_wsl_unc_path(r"\\WSL.LOCALHOST\Ubuntu\mixed\Case"),
            Some(("Ubuntu".to_string(), "/mixed/Case".to_string()))
        );
        assert_eq!(
            parse_wsl_unc_path(r"\\wsl.localhost\Ubuntu"),
            Some(("Ubuntu".to_string(), "/".to_string()))
        );
        assert_eq!(parse_wsl_unc_path(r"\\?\UNC\server\share\dir"), None);
        assert_eq!(parse_wsl_unc_path(r"C:\Users\user\proj"), None);
        assert_eq!(parse_wsl_unc_path(r"\\wsl.localhost\\"), None);
    }

    #[test]
    fn cleans_windows_canonicalization_prefixes() {
        assert_eq!(
            clean_display_path(r"\\?\UNC\wsl.localhost\Ubuntu\home\user"),
            "wsl://Ubuntu/home/user"
        );
        assert_eq!(clean_display_path(r"\\?\C:\Users\user"), r"C:\Users\user");
        assert_eq!(
            clean_display_path(r"\\wsl.localhost\Ubuntu"),
            "wsl://Ubuntu"
        );
        assert_eq!(clean_display_path("/home/user"), "/home/user");
    }

    #[test]
    fn shell_quotes_posix_arguments() {
        assert_eq!(shell_quote("plain"), "'plain'");
        assert_eq!(shell_quote("/home/user dir"), "'/home/user dir'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn parses_remote_branch_list_marks_current_local_and_remote_branches() {
        let raw = "CURRENT\tmain\nDIRTY\t1\nBRANCH\t0\t*\tmain\nBRANCH\t0\t \tfeat/v103\nBRANCH\t1\t0\torigin/main\n";
        let parsed = parse_remote_branch_list("/home/user/project", raw);
        assert_eq!(parsed.current.as_deref(), Some("main"));
        assert!(parsed.dirty);
        assert_eq!(parsed.branches.len(), 3);
        assert!(
            parsed
                .branches
                .iter()
                .any(|b| b.name == "main" && b.current && !b.remote)
        );
        assert!(
            parsed
                .branches
                .iter()
                .any(|b| b.name == "feat/v103" && !b.current && !b.remote)
        );
        assert!(
            parsed
                .branches
                .iter()
                .any(|b| b.name == "origin/main" && !b.current && b.remote)
        );
    }

    #[test]
    fn remote_branch_script_quotes_spaces_and_single_quotes() {
        let script = remote_branch_script("/home/user/it's project");
        assert!(script.starts_with("cd '/home/user/it'\\''s project' || exit 1;"));
        assert!(script.contains("git for-each-ref"));
        assert!(script.contains("%09"));
        assert!(!script.contains("BRANCH\\t"));
    }

    #[cfg(unix)]
    #[test]
    fn remote_branch_script_emits_real_tabs_and_parses_remote_list() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path();
        let run_git = |args: &[&str]| {
            let status = Command::new("git")
                .args(["-C"])
                .arg(repo)
                .args(args)
                .status()
                .expect("git");
            assert!(status.success(), "git {args:?}");
        };
        run_git(&["init", "-q", "-b", "main"]);
        run_git(&["config", "user.name", "Fixture"]);
        run_git(&["config", "user.email", "fixture@example.invalid"]);
        fs::write(repo.join("README.md"), "hello\n").expect("write");
        run_git(&["add", "README.md"]);
        run_git(&["commit", "-q", "-m", "initial"]);
        run_git(&["branch", "feat/wsl-live"]);

        let script = remote_branch_script(&repo.display().to_string());
        let output = Command::new("sh")
            .args(["-lc", &script])
            .output()
            .expect("run branch script");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("BRANCH\t0\t*\tmain"), "stdout: {stdout}");
        let parsed = parse_remote_branch_list(&repo.display().to_string(), &stdout);
        assert_eq!(parsed.current.as_deref(), Some("main"));
        assert!(
            parsed
                .branches
                .iter()
                .any(|branch| branch.name == "main" && branch.current && !branch.remote)
        );
        assert!(
            parsed
                .branches
                .iter()
                .any(|branch| branch.name == "feat/wsl-live" && !branch.current && !branch.remote)
        );
    }

    #[test]
    fn remote_git_command_builds_ssh_git_invocation() {
        let (program, args) = remote_git_command(
            "ssh:devbox/home/user/project",
            &["switch", "--no-guess", "feat/v103"],
        )
        .expect("ssh command");
        assert_eq!(program, "ssh");
        assert_eq!(
            &args[..6],
            &[
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=8",
                "--",
                "devbox",
            ]
        );
        assert!(args[6].contains("sh -lc"));
        assert!(args[6].contains("git -C"));
        assert!(args[6].contains("/home/user/project"));
        assert!(args[6].contains("switch"));
        assert!(args[6].contains("--no-guess"));
        assert!(args[6].contains("feat/v103"));
    }

    #[test]
    fn parses_remote_browse_output() {
        let entries = parse_remote_browse_output(
            "/home/user/base/zeta\n\n/home/user/base/alpha/\n/home/user/base\n./nested\n",
            "/home/user/base",
        );
        assert_eq!(
            entries,
            vec![
                RemoteDirEntry {
                    name: "alpha".to_string(),
                    path: "/home/user/base/alpha".to_string(),
                    kind: "dir",
                },
                RemoteDirEntry {
                    name: "nested".to_string(),
                    path: "/home/user/base/nested".to_string(),
                    kind: "dir",
                },
                RemoteDirEntry {
                    name: "zeta".to_string(),
                    path: "/home/user/base/zeta".to_string(),
                    kind: "dir",
                },
            ]
        );
        assert!(parse_remote_browse_output("", "/home/user").is_empty());
    }

    #[test]
    fn remote_browse_helpers_build_batchmode_commands() {
        assert_eq!(
            remote_browse_script("/home/user"),
            "find '/home/user' -maxdepth 1 -mindepth 1 -type d"
        );
        assert_eq!(
            wsl_browse_args("Ubuntu", "/home/user"),
            vec![
                "-d",
                "Ubuntu",
                "--",
                "sh",
                "-lc",
                "find '/home/user' -maxdepth 1 -mindepth 1 -type d"
            ]
        );
        assert_eq!(
            ssh_browse_args("web", "/srv"),
            vec![
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=8",
                "--",
                "web",
                "sh -lc 'find '\\''/srv'\\'' -maxdepth 1 -mindepth 1 -type d'"
            ]
        );
        assert_eq!(normalize_remote_base("/home/user/"), "/home/user");
        assert_eq!(normalize_remote_base("/"), "/");
        assert_eq!(
            posix_parent("/home/user/proj").as_deref(),
            Some("/home/user")
        );
        assert_eq!(posix_parent("/home").as_deref(), Some("/"));
        assert_eq!(posix_parent("/"), None);
    }

    #[test]
    fn parses_workspace_uris_and_normalizes_remote_paths() {
        assert_eq!(
            parse_wsl_uri("wsl://fcode-dev/home/user/work/fcode"),
            Some(("fcode-dev".to_string(), "/home/user/work/fcode".to_string()))
        );
        assert_eq!(
            parse_wsl_uri(r"\\wsl.localhost\Ubuntu\home\user"),
            Some(("Ubuntu".to_string(), "/home/user".to_string()))
        );
        assert_eq!(
            parse_wsl_uri("wsl:fcode-dev"),
            Some(("fcode-dev".to_string(), "/".to_string()))
        );
        assert_eq!(
            parse_ssh_uri("ssh://prod/srv/app"),
            Some(("prod".to_string(), "/srv/app".to_string()))
        );
        assert_eq!(
            environment_id_for_path("wsl://fcode-dev/home/user"),
            "wsl:fcode-dev"
        );
        assert_eq!(environment_id_for_path("ssh://prod/srv/app"), "ssh:prod");
        assert_eq!(environment_id_for_path("/home/user/project"), "local");
        assert_eq!(
            normalize_remote_posix_path("wsl:fcode-dev", "wsl://fcode-dev/home/user/work/fcode"),
            "/home/user/work/fcode"
        );
        assert_eq!(
            normalize_remote_posix_path(
                "wsl:fcode-dev",
                r"\\?\UNC\wsl.localhost\fcode-dev\home\user"
            ),
            "/home/user"
        );
        assert_eq!(
            normalize_remote_posix_path("ssh:prod", "ssh://prod/srv/app"),
            "/srv/app"
        );
        assert_eq!(
            normalize_remote_posix_path("wsl:fcode-dev", r"C:\work\repo"),
            "/mnt/c/work/repo"
        );
    }
}

#[cfg(test)]
mod route_tests {
    use super::*;
    use async_trait::async_trait;
    use axum::body::Body;
    use axum::http::Request;
    use fcode_core::{CoreError, ModelBackend, ModelReply, ModelRequest, ModelStep, SessionEngine};
    use tower::ServiceExt;

    struct DummyBackend;

    #[async_trait]
    impl ModelBackend for DummyBackend {
        async fn complete(&self, _request: ModelRequest) -> Result<ModelReply, CoreError> {
            Ok(ModelReply {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                attempts: 1,
            })
        }

        async fn step(&self, _request: ModelRequest) -> Result<ModelStep, CoreError> {
            Ok(ModelStep {
                text: "ok".to_string(),
                reasoning: None,
                usage: None,
                calls: Vec::new(),
                attempts: 1,
            })
        }
    }

    fn test_app() -> (axum::Router, Arc<DaemonState>) {
        let dir = tempfile::tempdir().expect("tempdir");
        let engine = SessionEngine::open(dir.path().join("engine.sqlite3"), Arc::new(DummyBackend))
            .expect("open test engine");
        let state = Arc::new(DaemonState::new(engine));
        let app = router().with_state(Arc::clone(&state));
        (app, state)
    }

    fn absent_environment_id() -> String {
        format!("ssh:absent-{}", uuid::Uuid::now_v7())
    }

    async fn call(
        app: axum::Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        let body = body
            .map(|body| Body::from(serde_json::to_vec(&body).expect("json")))
            .unwrap_or_else(Body::empty);
        let response = app
            .oneshot(builder.body(body).expect("request"))
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let value: Value = serde_json::from_slice(&bytes).expect("json response");
        (status, value)
    }

    #[tokio::test]
    async fn active_environment_defaults_to_local() {
        let (app, state) = test_app();
        let (status, value) = call(app, "GET", "/api/v1/environments/active", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["id"], "local");
        assert_eq!(value["environment"]["id"], "local");
        assert_eq!(state.environments.active(), "local");
    }

    #[tokio::test]
    async fn active_environment_round_trip_and_unknown_is_400() {
        let (app, state) = test_app();
        let (status, value) = call(
            app.clone(),
            "POST",
            "/api/v1/environments/active",
            Some(json!({ "id": "local" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["id"], "local");
        assert_eq!(state.environments.active(), "local");

        let absent = absent_environment_id();
        let (status, value) = call(
            app.clone(),
            "POST",
            "/api/v1/environments/active",
            Some(json!({ "id": absent })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            value["error"]
                .as_str()
                .is_some_and(|text| text.contains("unknown environment"))
        );
        assert_eq!(state.environments.active(), "local");

        let (status, value) = call(app, "GET", "/api/v1/environments/active", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["id"], "local");
    }

    #[tokio::test]
    async fn session_environment_binding_validates_and_binds() {
        let (app, state) = test_app();
        let started = state
            .engine
            .start_session(fcode_core::StartSessionRequest {
                cwd: std::env::current_dir()
                    .expect("cwd")
                    .to_string_lossy()
                    .to_string(),
                model: "mock-provider/mock-model-fast".to_string(),
                title: Some("env bind".to_string()),
                prompt: None,
                options: fcode_core::SessionOptions::default(),
            })
            .await
            .expect("start");
        let session = started.summary.id;
        let (status, value) = call(
            app.clone(),
            "POST",
            &format!("/api/v1/sessions/{session}/environment"),
            Some(json!({ "environment_id": "local" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["session_id"], session.to_string());
        assert_eq!(value["environment_id"], "local");
        assert_eq!(state.environments.for_session(session), "local");

        let absent = absent_environment_id();
        let (status, _) = call(
            app.clone(),
            "POST",
            &format!("/api/v1/sessions/{session}/environment"),
            Some(json!({ "environment_id": absent })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, _) = call(
            app,
            "POST",
            "/api/v1/sessions/not-a-uuid/environment",
            Some(json!({ "environment_id": "local" })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn browse_local_lists_sorted_directories_with_parent() {
        let (app, _state) = test_app();
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("beta")).expect("mkdir beta");
        std::fs::create_dir(dir.path().join("alpha")).expect("mkdir alpha");
        std::fs::write(dir.path().join("not-a-dir.txt"), "x").expect("write file");
        let canonical = dunce::canonicalize(dir.path()).expect("canonical");
        let uri = format!(
            "/api/v1/environments/browse?env=local&path={}",
            canonical.display()
        );
        let (status, value) = call(app, "GET", &uri, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["env"], "local");
        assert_eq!(
            value["cwd"],
            clean_display_path(&canonical.display().to_string())
        );
        assert_eq!(
            value["parent"],
            clean_display_path(&canonical.parent().expect("parent").display().to_string())
        );
        let names: Vec<&str> = value["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .map(|entry| entry["name"].as_str().expect("name"))
            .collect();
        assert_eq!(names, vec!["alpha", "beta"]);
        for entry in value["entries"].as_array().expect("entries") {
            assert_eq!(entry["kind"], "dir");
            assert!(
                entry["path"]
                    .as_str()
                    .expect("path")
                    .starts_with(value["cwd"].as_str().expect("cwd"))
            );
        }
    }

    #[tokio::test]
    async fn browse_rejects_unknown_environment_and_missing_directory() {
        let (app, _state) = test_app();
        let absent = absent_environment_id();
        let (status, value) = call(
            app.clone(),
            "GET",
            &format!("/api/v1/environments/browse?env={absent}&path=/"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            value["error"]
                .as_str()
                .is_some_and(|text| text.contains("unknown environment"))
        );

        let missing = format!("/definitely-missing-{}", uuid::Uuid::now_v7());
        let (status, value) = call(
            app,
            "GET",
            &format!("/api/v1/environments/browse?env=local&path={missing}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            value["error"]
                .as_str()
                .is_some_and(|text| text.contains("browse"))
        );
    }

    #[tokio::test]
    async fn rejected_bind_without_prior_binding_does_not_pin_session_to_local() {
        let (app, state) = test_app();
        let unknown_session = SessionId::new();

        let (status, value) = call(
            app,
            "POST",
            &format!("/api/v1/sessions/{unknown_session}/environment"),
            Some(json!({ "environment_id": "local" })),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(value["code"], "not_found");
        assert_eq!(
            state.environments.explicit_for_session(unknown_session),
            None
        );

        state.environments.set_active("ssh:dev");
        assert_eq!(state.environments.for_session(unknown_session), "ssh:dev");
    }
}
