// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Multi-repo git discovery and WSL/SSH remote environments.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use axum::Router;
use axum::extract::Query;
use axum::http::StatusCode;
use axum::response::Json;
use axum::routing::get;
use fcode_tools::git_scan::{WorkspaceGitSummary, scan_workspace_repos};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::state::DaemonState;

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

async fn environments() -> Result<Json<Vec<DiscoveredEnvironment>>, (StatusCode, Json<Value>)> {
    let entries = tokio::task::spawn_blocking(discover_all_environments)
        .await
        .map_err(|error| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("environment discovery failed: {error}") })),
            )
        })?;
    Ok(Json(entries))
}

/// Router fragment for git workspace and environment discovery.
pub fn router() -> Router<Arc<DaemonState>> {
    Router::new()
        .route("/api/v1/git/repos", get(git_repos))
        .route("/api/v1/environments", get(environments))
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
}
