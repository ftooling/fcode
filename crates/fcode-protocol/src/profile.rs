// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Runtime profile isolation (`dev`, `rc`, `stable`).
//!
//! A single user can run a development checkout, a release candidate, and a
//! daily stable install side by side without sharing config, data, IPC
//! sockets, loopback ports, or analytics attribution. `FCODE_PROFILE` or a
//! CLI `--profile <name>` flag selects the active profile; stable is the
//! default and keeps the historical paths unchanged.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};

/// Supported runtime profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Profile {
    /// Development profile: `fcode-dev`, port 8900, `fcode-dev` IPC names.
    Dev,
    /// Release-candidate profile: `fcode-rc`, port 8898, `fcode-rc` IPC names.
    Rc,
    /// Daily stable profile: `fcode`, port 8899.
    Stable,
}

const PROFILE_UNSET: u8 = 0;
const PROFILE_DEV: u8 = 1;
const PROFILE_RC: u8 = 2;
const PROFILE_STABLE: u8 = 3;

static ACTIVE_PROFILE: AtomicU8 = AtomicU8::new(PROFILE_UNSET);

impl Profile {
    /// Every supported profile.
    pub const ALL: [Self; 3] = [Self::Dev, Self::Rc, Self::Stable];

    /// Parse `dev`, `rc`, or `stable` (case-insensitive, surrounding whitespace ignored).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dev" | "development" => Some(Self::Dev),
            "rc" | "beta" | "preview" => Some(Self::Rc),
            "stable" | "prod" | "production" => Some(Self::Stable),
            _ => None,
        }
    }

    /// Stable lowercase label used in CLI output and telemetry.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Rc => "rc",
            Self::Stable => "stable",
        }
    }

    /// Directory suffix (`""`, `"-dev"`, `"-rc"`).
    #[must_use]
    pub const fn dir_suffix(self) -> &'static str {
        match self {
            Self::Dev => "-dev",
            Self::Rc => "-rc",
            Self::Stable => "",
        }
    }

    /// Default loopback HTTP port for this profile.
    #[must_use]
    pub const fn default_port(self) -> u16 {
        match self {
            Self::Dev => 8900,
            Self::Rc => 8898,
            Self::Stable => 8899,
        }
    }

    /// Platform directory name derived from `base` (`fcode`, `fcode-dev`, `fcode-rc`).
    #[must_use]
    pub fn app_name(self, base: &str) -> String {
        format!("{base}{}", self.dir_suffix())
    }

    /// Analytics environment label (`dev`, `rc`, or `stable`).
    #[must_use]
    pub const fn environment(self) -> &'static str {
        self.as_str()
    }

    fn code(self) -> u8 {
        match self {
            Self::Dev => PROFILE_DEV,
            Self::Rc => PROFILE_RC,
            Self::Stable => PROFILE_STABLE,
        }
    }

    const fn from_code(code: u8) -> Option<Self> {
        match code {
            PROFILE_DEV => Some(Self::Dev),
            PROFILE_RC => Some(Self::Rc),
            PROFILE_STABLE => Some(Self::Stable),
            _ => None,
        }
    }
}

impl std::fmt::Display for Profile {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Resolve an analytics profile from an explicit value and version string.
///
/// Explicit values win; otherwise a `-rc.` / `-beta.` prerelease version
/// auto-selects [`Profile::Rc`] and everything else stays stable.
#[must_use]
pub fn resolve_profile(raw: Option<&str>, version: &str) -> Profile {
    if let Some(profile) = raw.and_then(Profile::parse) {
        return profile;
    }
    let lower = version.to_ascii_lowercase();
    if lower.contains("-rc.") || lower.contains("-beta.") {
        Profile::Rc
    } else {
        Profile::Stable
    }
}

/// Pin the active profile for this process. Called after parsing `--profile`.
pub fn set_active_profile(profile: Profile) {
    ACTIVE_PROFILE.store(profile.code(), Ordering::SeqCst);
}

/// Clear a pinned profile (used by tests that exercise resolution).
#[cfg(test)]
pub fn clear_active_profile() {
    ACTIVE_PROFILE.store(PROFILE_UNSET, Ordering::SeqCst);
}

fn explicit_profile() -> Option<Profile> {
    if let Some(profile) = Profile::from_code(ACTIVE_PROFILE.load(Ordering::SeqCst)) {
        return Some(profile);
    }
    std::env::var("FCODE_PROFILE")
        .ok()
        .and_then(|raw| Profile::parse(&raw))
}

/// Active runtime profile for directories, sockets, and ports.
///
/// Explicit `--profile` / `FCODE_PROFILE` wins; otherwise stable is used so a
/// release-candidate build upgraded through the opt-in RC channel keeps the
/// same user data directory and sessions as the stable release it becomes.
#[must_use]
pub fn active_profile() -> Profile {
    explicit_profile().unwrap_or(Profile::Stable)
}

/// Analytics environment (`dev`, `rc`, or `stable`).
///
/// Explicit profile wins; otherwise a `-rc.`/`-beta.` version auto-selects
/// `rc`, debug builds report `dev`, and release builds report `stable`.
#[must_use]
pub fn active_environment() -> Profile {
    if let Some(profile) = explicit_profile() {
        return profile;
    }
    let version_environment = resolve_profile(None, crate::PROTOCOL_VERSION);
    if version_environment != Profile::Stable {
        return version_environment;
    }
    if cfg!(debug_assertions) {
        Profile::Dev
    } else {
        Profile::Stable
    }
}

/// Append the active profile suffix to a directory name.
#[must_use]
pub fn profile_dir_name(base: &str, profile: Profile) -> String {
    profile.app_name(base)
}

/// Append the active profile suffix to a base directory path.
#[must_use]
pub fn profile_dir(base: PathBuf, profile: Profile) -> PathBuf {
    let Some(name) = base.file_name().map(OsString::from) else {
        return base;
    };
    let name = name.to_string_lossy();
    base.with_file_name(profile.app_name(&name))
}

fn parse_port(raw: Option<&str>, profile: Profile) -> u16 {
    raw.and_then(|value| value.trim().parse::<u16>().ok())
        .filter(|value| *value != 0)
        .unwrap_or_else(|| profile.default_port())
}

/// Loopback HTTP port for the active profile, overridable with `FCODE_HTTP_PORT`.
#[must_use]
pub fn http_port() -> u16 {
    parse_port(
        std::env::var("FCODE_HTTP_PORT").ok().as_deref(),
        active_profile(),
    )
}

/// Default daemon URL for the active profile, overridable with `FCODE_DAEMON_URL`.
#[must_use]
pub fn default_daemon_url() -> String {
    if let Ok(url) = std::env::var("FCODE_DAEMON_URL")
        && !url.trim().is_empty()
    {
        return url.trim().trim_end_matches('/').to_string();
    }
    format!("http://127.0.0.1:{}", http_port())
}

/// Parse a global `--profile` flag from CLI arguments.
///
/// Accepts `--profile <name>` and `--profile=<name>`, removes the flag from
/// the argument list, and returns the resolved profile. Unknown profile names
/// fail closed with a clear error instead of guessing.
pub fn take_profile_flag(args: &mut Vec<String>) -> Result<Option<Profile>, String> {
    let mut selected: Option<Profile> = None;
    let mut remaining = Vec::with_capacity(args.len());
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if let Some(value) = arg.strip_prefix("--profile=") {
            let profile = Profile::parse(value)
                .ok_or_else(|| format!("unknown profile `{value}`; use dev, rc, or stable"))?;
            selected = Some(profile);
            index += 1;
            continue;
        }
        if arg == "--profile" {
            let value = args
                .get(index + 1)
                .ok_or_else(|| "--profile requires dev, rc, or stable".to_string())?;
            let profile = Profile::parse(value)
                .ok_or_else(|| format!("unknown profile `{value}`; use dev, rc, or stable"))?;
            selected = Some(profile);
            index += 2;
            continue;
        }
        remaining.push(arg.clone());
        index += 1;
    }
    *args = remaining;
    Ok(selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_parsing_and_names() {
        assert_eq!(Profile::parse("dev"), Some(Profile::Dev));
        assert_eq!(Profile::parse(" DEV "), Some(Profile::Dev));
        assert_eq!(Profile::parse("rc"), Some(Profile::Rc));
        assert_eq!(Profile::parse("stable"), Some(Profile::Stable));
        assert_eq!(Profile::parse("nightly"), None);
        assert_eq!(Profile::Dev.app_name("fcode"), "fcode-dev");
        assert_eq!(Profile::Rc.app_name("fcode"), "fcode-rc");
        assert_eq!(Profile::Stable.app_name("fcode"), "fcode");
        assert_eq!(Profile::Dev.default_port(), 8900);
        assert_eq!(Profile::Rc.default_port(), 8898);
        assert_eq!(Profile::Stable.default_port(), 8899);
        assert_eq!(Profile::Dev.environment(), "dev");
    }

    #[test]
    fn version_suffix_infers_rc_environment() {
        assert_eq!(resolve_profile(None, "1.0.7-rc.1"), Profile::Rc);
        assert_eq!(resolve_profile(None, "1.0.7-beta.2"), Profile::Rc);
        assert_eq!(resolve_profile(None, "1.0.6"), Profile::Stable);
        assert_eq!(resolve_profile(Some("dev"), "1.0.7-rc.1"), Profile::Dev);
        assert_eq!(
            resolve_profile(Some("stable"), "1.0.7-rc.1"),
            Profile::Stable
        );
    }

    #[test]
    fn port_env_is_validated() {
        assert_eq!(parse_port(Some("9123"), Profile::Stable), 9123);
        assert_eq!(parse_port(Some("0"), Profile::Stable), 8899);
        assert_eq!(parse_port(Some("nope"), Profile::Dev), 8900);
        assert_eq!(parse_port(None, Profile::Rc), 8898);
    }

    #[test]
    fn profile_flag_is_removed_and_validated() {
        let mut args = vec![
            "run".to_string(),
            "--profile".to_string(),
            "dev".to_string(),
            "hello".to_string(),
        ];
        assert_eq!(
            take_profile_flag(&mut args).expect("parse"),
            Some(Profile::Dev)
        );
        assert_eq!(args, vec!["run", "hello"]);

        let mut inline = vec!["--profile=rc".to_string(), "daemon".to_string()];
        assert_eq!(
            take_profile_flag(&mut inline).expect("parse"),
            Some(Profile::Rc)
        );
        assert_eq!(inline, vec!["daemon"]);

        let mut bad = vec!["--profile".to_string(), "nope".to_string()];
        assert!(take_profile_flag(&mut bad).is_err());
    }

    #[test]
    fn directory_names_follow_profile() {
        assert_eq!(profile_dir_name("fcode", Profile::Dev), "fcode-dev");
        assert_eq!(
            profile_dir(PathBuf::from("/tmp/fcode"), Profile::Rc),
            PathBuf::from("/tmp/fcode-rc")
        );
    }
}
