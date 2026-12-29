// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared path resolution: display-only normalization and the single data /
//! config folder resolvers used by every fcode surface.
//!
//! Windows extended-length (`\\?\`) and UNC (`\\?\UNC\`) prefixes are an
//! implementation detail of the OS path APIs. They must never leak into the
//! Desktop UI, the TUI, session titles, or logs. Every crate calls this one
//! function instead of maintaining its own copy of the prefix stripping rules.
//!
//! [`data_dir`] and [`config_dir`] are the only folder resolvers in the
//! workspace (issue #114): the daemon, CLI, TUI, Desktop shell, and MCP
//! server all return the same folder for the same environment. The
//! environment-reading entry points are thin wrappers over pure cores that
//! take the environment map, the host platform, and the active profile, so
//! every rule of the table is testable on every platform.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::profile::{Profile, active_profile, profile_dir_name};

/// Environment variable names that select the data folder.
pub const FCODE_DATA_DIR_ENV: &str = "FCODE_DATA_DIR";
/// Environment variable names that select the config folder.
pub const FCODE_CONFIG_DIR_ENV: &str = "FCODE_CONFIG_DIR";

/// Read `key` from the environment, treating empty as unset.
fn env_nonempty(get: &dyn Fn(&str) -> Option<OsString>, key: &str) -> Option<OsString> {
    get(key).filter(|value| !value.is_empty())
}

/// Home directory candidate used by the fallback branches, in the historical
/// order: `HOME` first, then `USERPROFILE`.
fn home_dir(get: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    env_nonempty(get, "HOME")
        .or_else(|| env_nonempty(get, "USERPROFILE"))
        .map(PathBuf::from)
}

/// The single data folder rule for every surface and platform:
///
/// 1. `FCODE_DATA_DIR`, when set to a non-empty value.
/// 2. On Windows, `%LOCALAPPDATA%\<app>`, when `LOCALAPPDATA` is non-empty.
/// 3. Elsewhere, `$XDG_DATA_HOME/<app>` when set, non-empty, and absolute.
/// 4. `~/.local/share/<app>` from `HOME`, then `USERPROFILE`; `.` as last resort.
///
/// `<app>` carries the active profile suffix (`fcode`, `fcode-dev`, `fcode-rc`).
#[must_use]
pub fn data_dir() -> PathBuf {
    data_dir_with(
        &|key| std::env::var_os(key),
        cfg!(windows),
        active_profile(),
    )
}

/// The single config folder rule for every surface and platform. This is the
/// rule `fcode-provider` always followed; every other surface now uses it too:
///
/// 1. `FCODE_CONFIG_DIR`, when set to a non-empty value.
/// 2. On Windows, `%APPDATA%\<app>`, when `APPDATA` is non-empty.
/// 3. Elsewhere, `$XDG_CONFIG_HOME/<app>` when set to a non-empty value.
/// 4. `~/.config/<app>` from `HOME`, then `USERPROFILE`.
/// 5. The relative fallback `.config/<app>`.
#[must_use]
pub fn config_dir() -> PathBuf {
    config_dir_with(
        &|key| std::env::var_os(key),
        cfg!(windows),
        active_profile(),
    )
}

fn data_dir_with(
    get: &dyn Fn(&str) -> Option<OsString>,
    on_windows: bool,
    profile: Profile,
) -> PathBuf {
    if let Some(dir) = env_nonempty(get, FCODE_DATA_DIR_ENV) {
        return PathBuf::from(dir);
    }
    let app_dir = profile_dir_name("fcode", profile);
    if on_windows {
        if let Some(local_appdata) = env_nonempty(get, "LOCALAPPDATA") {
            return PathBuf::from(local_appdata).join(app_dir);
        }
    } else if let Some(xdg) = env_nonempty(get, "XDG_DATA_HOME") {
        let path = PathBuf::from(&xdg);
        if path.is_absolute() {
            return path.join(app_dir);
        }
    }
    home_dir(get)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local")
        .join("share")
        .join(app_dir)
}

fn config_dir_with(
    get: &dyn Fn(&str) -> Option<OsString>,
    on_windows: bool,
    profile: Profile,
) -> PathBuf {
    if let Some(dir) = env_nonempty(get, FCODE_CONFIG_DIR_ENV) {
        return PathBuf::from(dir);
    }
    let app_dir = profile_dir_name("fcode", profile);
    if on_windows {
        if let Some(appdata) = env_nonempty(get, "APPDATA") {
            return PathBuf::from(appdata).join(&app_dir);
        }
    } else if let Some(xdg) = env_nonempty(get, "XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join(&app_dir);
    }
    if let Some(home) = home_dir(get) {
        return home.join(".config").join(app_dir);
    }
    PathBuf::from(".config").join(app_dir)
}

/// Build a fake environment getter for tests.
#[cfg(test)]
fn fake_env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let map: std::collections::HashMap<String, OsString> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), OsString::from(*value)))
        .collect();
    move |key| map.get(key).cloned()
}

fn strip_prefix_ascii_ci<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    let bytes = value.as_bytes();
    let prefix_bytes = prefix.as_bytes();
    if bytes.len() < prefix_bytes.len() {
        return None;
    }
    if bytes[..prefix_bytes.len()].eq_ignore_ascii_case(prefix_bytes) {
        Some(&value[prefix_bytes.len()..])
    } else {
        None
    }
}

fn normalize_wsl_tail(rest: &str) -> Option<String> {
    let rest = rest.trim_start_matches(['\\', '/']);
    let (distro, tail) = rest.split_once(['\\', '/']).unwrap_or((rest, ""));
    if distro.is_empty() {
        return None;
    }
    let tail = tail.replace('\\', "/");
    let tail = tail.trim_matches('/');
    Some(if tail.is_empty() {
        format!("wsl://{distro}")
    } else {
        format!("wsl://{distro}/{tail}")
    })
}

fn normalize_unc_wsl(rest: &str) -> Option<String> {
    let rest = rest.trim_start_matches(['\\', '/']);
    let (server, tail) = rest.split_once(['\\', '/']).unwrap_or((rest, ""));
    if server.eq_ignore_ascii_case("wsl.localhost") || server.eq_ignore_ascii_case("wsl$") {
        return normalize_wsl_tail(tail);
    }
    if server.is_empty() {
        return None;
    }
    let tail = tail.replace('/', "\\");
    Some(if tail.is_empty() {
        format!(r"\\{server}")
    } else {
        format!(r"\\{server}\{tail}")
    })
}

/// Normalize a filesystem or workspace path for human-facing display.
///
/// - `\\?\UNC\wsl.localhost\<distro>\...` and `\\wsl.localhost\<distro>\...`
///   become `wsl://<distro>/...`.
/// - `\\?\UNC\<server>\<share>\...` becomes `\\<server>\<share>\...`.
/// - `\\?\C:\...` becomes `C:\...`.
/// - Any other `\\?\` prefix is removed.
///
/// The returned string is guaranteed not to contain the `\\?\` verbatim
/// marker. Ordinary paths are returned trimmed and otherwise unchanged.
#[must_use]
pub fn normalize_display_path(raw: &str) -> String {
    let value = raw.trim();
    if value.is_empty() {
        return String::new();
    }

    if let Some(rest) = strip_prefix_ascii_ci(value, r"\\?\UNC\") {
        if let Some(wsl) = normalize_unc_wsl(rest) {
            return wsl;
        }
        return format!(r"\\{}", rest.trim_start_matches(['\\', '/']));
    }
    if let Some(rest) = strip_prefix_ascii_ci(value, r"\\?\") {
        // `\\?\UNC\...` is normally caught above; guard against mixed separators.
        if let Some(unc) =
            strip_prefix_ascii_ci(rest, "UNC\\").or_else(|| strip_prefix_ascii_ci(rest, "UNC/"))
        {
            if let Some(wsl) = normalize_unc_wsl(unc) {
                return wsl;
            }
            return format!(r"\\{}", unc.trim_start_matches(['\\', '/']));
        }
        let cleaned = rest.trim_start_matches(['\\', '/']);
        return cleaned.to_string();
    }
    if let Some(rest) = strip_prefix_ascii_ci(value, r"\\wsl.localhost\")
        && let Some(wsl) = normalize_wsl_tail(rest)
    {
        return wsl;
    }
    if let Some(rest) = strip_prefix_ascii_ci(value, r"\\wsl$\")
        && let Some(wsl) = normalize_wsl_tail(rest)
    {
        return wsl;
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_no_verbatim(value: &str) {
        assert!(
            !value.contains(r"\\?\"),
            "verbatim prefix leaked into display path: {value}"
        );
    }

    #[test]
    fn wsl_unc_paths_become_clean_wsl_uris() {
        let cases = [
            (
                r"\\?\UNC\wsl.localhost\Ubuntu\home\user\proj",
                "wsl://Ubuntu/home/user/proj",
            ),
            (r"\\?\unc\wsl$\Ubuntu-24.04", "wsl://Ubuntu-24.04"),
            (
                r"\\wsl.localhost\Ubuntu\mixed\Case",
                "wsl://Ubuntu/mixed/Case",
            ),
            (r"\\wsl$\Debian\src\main.rs", "wsl://Debian/src/main.rs"),
            (
                r"\\?\UNC\WSL.LOCALHOST\Ubuntu\home\user",
                "wsl://Ubuntu/home/user",
            ),
        ];
        for (input, expected) in cases {
            let output = normalize_display_path(input);
            assert_eq!(output, expected, "input: {input}");
            assert_no_verbatim(&output);
        }
    }

    #[test]
    fn drive_and_unc_verbatim_prefixes_are_stripped() {
        assert_eq!(
            normalize_display_path(r"\\?\C:\Users\user\repo"),
            r"C:\Users\user\repo"
        );
        assert_eq!(
            normalize_display_path(r"\\?\UNC\server\share\dir"),
            r"\\server\share\dir"
        );
        assert_eq!(
            normalize_display_path(r"\\?\Volume{1234}\data"),
            r"Volume{1234}\data"
        );
        for input in [
            r"\\?\C:\Users\user\repo",
            r"\\?\UNC\server\share\dir",
            r"\\?\Volume{1234}\data",
        ] {
            assert_no_verbatim(&normalize_display_path(input));
        }
    }

    #[test]
    fn ordinary_paths_are_preserved() {
        assert_eq!(
            normalize_display_path("/home/user/project"),
            "/home/user/project"
        );
        assert_eq!(
            normalize_display_path("  /workspace/acme-api  "),
            "/workspace/acme-api"
        );
        assert_eq!(
            normalize_display_path(r"C:\work\acme-api"),
            r"C:\work\acme-api"
        );
        assert_eq!(
            normalize_display_path("wsl://Ubuntu/home/user"),
            "wsl://Ubuntu/home/user"
        );
        assert_eq!(normalize_display_path(""), "");
    }
}

#[cfg(test)]
mod resolver_tests {
    use super::*;
    use std::path::Path;

    const HOME: [(&str, &str); 1] = [("HOME", "/home/user")];

    #[test]
    fn fcode_data_dir_wins_on_every_platform_and_profile() {
        for on_windows in [false, true] {
            for profile in Profile::ALL {
                let env = fake_env(&[
                    ("FCODE_DATA_DIR", "/tmp/explicit-data"),
                    ("LOCALAPPDATA", "C:/Users/user/AppData/Local"),
                    ("XDG_DATA_HOME", "/tmp/xdg-data"),
                    ("HOME", "/home/user"),
                ]);
                assert_eq!(
                    data_dir_with(&env, on_windows, profile),
                    PathBuf::from("/tmp/explicit-data")
                );
            }
        }
    }

    #[test]
    fn empty_fcode_data_dir_is_ignored() {
        let env = fake_env(&[("FCODE_DATA_DIR", ""), ("HOME", "/home/user")]);
        assert_eq!(
            data_dir_with(&env, false, Profile::Stable),
            PathBuf::from("/home/user/.local/share/fcode")
        );
    }

    #[test]
    fn windows_data_dir_uses_localappdata() {
        let env = fake_env(&[
            ("LOCALAPPDATA", "C:/Users/user/AppData/Local"),
            ("HOME", "/home/user"),
        ]);
        assert_eq!(
            data_dir_with(&env, true, Profile::Stable),
            PathBuf::from("C:/Users/user/AppData/Local/fcode")
        );
        assert_eq!(
            data_dir_with(&env, true, Profile::Dev),
            PathBuf::from("C:/Users/user/AppData/Local/fcode-dev")
        );
        assert_eq!(
            data_dir_with(&env, true, Profile::Rc),
            PathBuf::from("C:/Users/user/AppData/Local/fcode-rc")
        );
    }

    #[test]
    fn windows_without_localappdata_falls_back_to_home_local_share() {
        let env = fake_env(&[("USERPROFILE", "C:/Users/user")]);
        let dir = data_dir_with(&env, true, Profile::Stable);
        assert!(
            dir.ends_with(Path::new(".local").join("share").join("fcode")),
            "unexpected fallback {dir:?}"
        );
    }

    #[test]
    fn unix_data_dir_prefers_absolute_xdg_data_home() {
        let env = fake_env(&[("XDG_DATA_HOME", "/tmp/xdg-data"), ("HOME", "/home/user")]);
        assert_eq!(
            data_dir_with(&env, false, Profile::Stable),
            PathBuf::from("/tmp/xdg-data/fcode")
        );
        assert_eq!(
            data_dir_with(&env, false, Profile::Dev),
            PathBuf::from("/tmp/xdg-data/fcode-dev")
        );
    }

    #[test]
    fn unix_relative_or_empty_xdg_data_home_is_ignored() {
        for xdg in ["", "relative/data", ""] {
            let env = fake_env(&[("XDG_DATA_HOME", xdg), ("HOME", "/home/user")]);
            assert_eq!(
                data_dir_with(&env, false, Profile::Stable),
                PathBuf::from("/home/user/.local/share/fcode"),
                "XDG_DATA_HOME={xdg:?}"
            );
        }
    }

    #[test]
    fn unix_data_dir_falls_back_to_home_then_userprofile() {
        assert_eq!(
            data_dir_with(&fake_env(&HOME), false, Profile::Stable),
            PathBuf::from("/home/user/.local/share/fcode")
        );
        let env = fake_env(&[("USERPROFILE", "C:/Users/user")]);
        let dir = data_dir_with(&env, false, Profile::Dev);
        assert!(
            dir.ends_with(Path::new(".local").join("share").join("fcode-dev")),
            "unexpected fallback {dir:?}"
        );
        assert_eq!(
            data_dir_with(&fake_env(&[]), false, Profile::Stable),
            Path::new(".").join(".local").join("share").join("fcode")
        );
    }

    #[test]
    fn fcode_config_dir_wins_on_every_platform_and_profile() {
        for on_windows in [false, true] {
            for profile in Profile::ALL {
                let env = fake_env(&[
                    ("FCODE_CONFIG_DIR", "/tmp/explicit-config"),
                    ("APPDATA", "C:/Users/user/AppData/Roaming"),
                    ("XDG_CONFIG_HOME", "/tmp/xdg-config"),
                    ("HOME", "/home/user"),
                ]);
                assert_eq!(
                    config_dir_with(&env, on_windows, profile),
                    PathBuf::from("/tmp/explicit-config")
                );
            }
        }
    }

    #[test]
    fn windows_config_dir_uses_appdata() {
        let env = fake_env(&[
            ("APPDATA", "C:/Users/user/AppData/Roaming"),
            ("HOME", "/home/user"),
        ]);
        assert_eq!(
            config_dir_with(&env, true, Profile::Stable),
            PathBuf::from("C:/Users/user/AppData/Roaming/fcode")
        );
        assert_eq!(
            config_dir_with(&env, true, Profile::Dev),
            PathBuf::from("C:/Users/user/AppData/Roaming/fcode-dev")
        );
    }

    #[test]
    fn unix_config_dir_follows_provider_rule() {
        let env = fake_env(&[
            ("XDG_CONFIG_HOME", "/tmp/xdg-config"),
            ("HOME", "/home/user"),
        ]);
        assert_eq!(
            config_dir_with(&env, false, Profile::Stable),
            PathBuf::from("/tmp/xdg-config/fcode")
        );
        assert_eq!(
            config_dir_with(&fake_env(&HOME), false, Profile::Rc),
            PathBuf::from("/home/user/.config/fcode-rc")
        );
        let env = fake_env(&[("USERPROFILE", "C:/Users/user")]);
        let dir = config_dir_with(&env, false, Profile::Stable);
        assert!(
            dir.ends_with(Path::new(".config").join("fcode")),
            "unexpected fallback {dir:?}"
        );
        assert_eq!(
            config_dir_with(&fake_env(&[]), false, Profile::Stable),
            PathBuf::from(".config/fcode")
        );
    }

    #[test]
    fn data_and_config_roots_stay_distinct() {
        let env = fake_env(&HOME);
        let data = data_dir_with(&env, false, Profile::Stable);
        let config = config_dir_with(&env, false, Profile::Stable);
        assert_eq!(data, PathBuf::from("/home/user/.local/share/fcode"));
        assert_eq!(config, PathBuf::from("/home/user/.config/fcode"));
        assert_ne!(data, config);
    }

    #[test]
    fn public_resolvers_match_their_pure_cores_on_the_live_environment() {
        assert_eq!(
            data_dir(),
            data_dir_with(
                &|key| std::env::var_os(key),
                cfg!(windows),
                active_profile()
            )
        );
        assert_eq!(
            config_dir(),
            config_dir_with(
                &|key| std::env::var_os(key),
                cfg!(windows),
                active_profile()
            )
        );
    }
}
