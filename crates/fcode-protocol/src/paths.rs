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
//! server all return the same folder for the same environment. Old data is
//! never moved: when the platform rule points at a folder without a journal
//! and the old default `~/.local/share/<app>` has one, the old folder stays
//! in use. The environment-reading entry points are thin wrappers over pure
//! cores that take the environment map, the host platform, the active
//! profile, and a journal probe, so every rule of the table is testable on
//! every platform without a filesystem.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::profile::{Profile, active_profile, profile_dir_name};

/// The journal file that marks a data folder as holding sessions.
pub const JOURNAL_FILE: &str = "fcode.sqlite3";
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

/// The resolver's home folder for this process: `HOME`, then `USERPROFILE`,
/// exactly the value [`data_dir`] and [`config_dir`] build their folders
/// from. Surfaces that must hide the account name in display text use this
/// one accessor instead of inventing another home rule (review thread on
/// issue #114: `fcode doctor --redact`).
#[must_use]
pub fn home_dir_env() -> Option<PathBuf> {
    home_dir(&|key| std::env::var_os(key))
}

/// The single data folder rule for every surface and platform:
///
/// 1. `FCODE_DATA_DIR`, when set to a non-empty value.
/// 2. `preferred`, the platform rule: on Windows `%LOCALAPPDATA%\<app>` when
///    `LOCALAPPDATA` is non-empty; elsewhere `$XDG_DATA_HOME/<app>` when set,
///    non-empty, and absolute (rooted at `/` or absolute on the running
///    host); else `~/.local/share/<app>` from `HOME`, then `USERPROFILE`.
/// 3. `legacy` = `~/.local/share/<app>`, the folder every surface used before
///    issue #114. When it differs from `preferred`, holds a journal, and
///    `preferred` does not, `legacy` stays in use: existing data is never
///    moved, copied, or merged (ADR 0022). An empty journal is a journal.
///
/// `<app>` carries the active profile suffix (`fcode`, `fcode-dev`, `fcode-rc`).
#[must_use]
pub fn data_dir() -> PathBuf {
    data_dir_with(
        &|key| std::env::var_os(key),
        cfg!(windows),
        active_profile(),
        &folder_has_journal,
    )
}

/// True when `folder` holds the session journal (issue #114: the journal
/// file's existence is the only probe; an empty journal counts).
fn folder_has_journal(folder: &Path) -> bool {
    folder.join(JOURNAL_FILE).exists()
}

/// Pure core of [`data_dir`]. `has_journal` reports whether a folder holds a
/// journal; production passes the filesystem, tests pass a table, so every
/// row of the rule is testable on every platform without a filesystem.
#[must_use]
pub fn data_dir_with(
    get: &dyn Fn(&str) -> Option<OsString>,
    on_windows: bool,
    profile: Profile,
    has_journal: &dyn Fn(&Path) -> bool,
) -> PathBuf {
    if let Some(dir) = env_nonempty(get, FCODE_DATA_DIR_ENV) {
        return PathBuf::from(dir);
    }
    let preferred = preferred_data_dir(get, on_windows, profile);
    if let Some(legacy) = legacy_data_dir(get, profile)
        && legacy != preferred
        && !has_journal(&preferred)
        && has_journal(&legacy)
    {
        return legacy;
    }
    preferred
}

/// The platform rule of [`data_dir`], before the legacy-journal step.
fn preferred_data_dir(
    get: &dyn Fn(&str) -> Option<OsString>,
    on_windows: bool,
    profile: Profile,
) -> PathBuf {
    let app_dir = profile_dir_name("fcode", profile);
    if on_windows {
        if let Some(local_appdata) = env_nonempty(get, "LOCALAPPDATA") {
            return PathBuf::from(local_appdata).join(app_dir);
        }
    } else if let Some(xdg) = env_nonempty(get, "XDG_DATA_HOME") {
        let path = PathBuf::from(&xdg);
        // The non-Windows rule reads the value with unix syntax, so a root
        // `/` counts as absolute on every host; a host-native absolute path
        // counts as well (integration tests inject real temporary folders of
        // the running host with an injected unix rule). On a unix host this
        // is exactly the previous host rule; Windows production traffic
        // answers from `LOCALAPPDATA` above and never reaches this branch,
        // so no production outcome changes (review thread on #114).
        if path.starts_with("/") || path.is_absolute() {
            return path.join(app_dir);
        }
    }
    home_dir(get)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local")
        .join("share")
        .join(app_dir)
}

/// `~/.local/share/<app>` from `HOME`, then `USERPROFILE`: the folder the
/// daemon, CLI, and TUI always used before issue #114. `None` when no home
/// directory is known.
fn legacy_data_dir(get: &dyn Fn(&str) -> Option<OsString>, profile: Profile) -> Option<PathBuf> {
    Some(
        home_dir(get)?
            .join(".local")
            .join("share")
            .join(profile_dir_name("fcode", profile)),
    )
}

/// `(in use, other)` when both the platform folder and the legacy
/// `~/.local/share/<app>` folder hold a journal (issue #114). Nothing is
/// merged: the platform folder is in use and this lets the daemon log one
/// line and `fcode doctor` name both folders with the command that opens the
/// other. `None` when an explicit `FCODE_DATA_DIR` is set, the journals are
/// the same physical file, or at most one folder holds a journal.
#[must_use]
pub fn split_data_journals() -> Option<(PathBuf, PathBuf)> {
    split_data_journals_with(
        &|key| std::env::var_os(key),
        cfg!(windows),
        active_profile(),
        &folder_has_journal,
    )
}

/// Pure core of [`split_data_journals`], with an injected journal probe.
#[must_use]
pub fn split_data_journals_with(
    get: &dyn Fn(&str) -> Option<OsString>,
    on_windows: bool,
    profile: Profile,
    has_journal: &dyn Fn(&Path) -> bool,
) -> Option<(PathBuf, PathBuf)> {
    if env_nonempty(get, FCODE_DATA_DIR_ENV).is_some() {
        return None;
    }
    let preferred = preferred_data_dir(get, on_windows, profile);
    let legacy = legacy_data_dir(get, profile)?;
    let preferred_journal = preferred.join(JOURNAL_FILE);
    let legacy_journal = legacy.join(JOURNAL_FILE);
    if !same_physical_path(&preferred_journal, &legacy_journal)
        && has_journal(&preferred)
        && has_journal(&legacy)
    {
        Some((preferred, legacy))
    } else {
        None
    }
}

/// Old profile-less config folders that are no longer read, when they differ
/// from the unified [`config_dir`] and still hold a `plugins` folder, a
/// `skills` folder, or a `plugins.json` file (issue #114):
///
/// * `~/.config/fcode`, the pre-#114 fallback written without
///   `XDG_CONFIG_HOME` and without the profile suffix;
/// * on Windows, `%APPDATA%\fcode`, which every dev or rc profile read
///   before #114 because the old extensions resolver had no profile suffix.
///
/// Nothing is copied automatically; `fcode doctor` names them. Empty when
/// there is nothing to report.
#[must_use]
pub fn unshared_plugins_dirs() -> Vec<PathBuf> {
    let get = |key: &str| std::env::var_os(key);
    let on_windows = cfg!(windows);
    let profile = active_profile();
    unshared_plugins_dirs_with(
        &get,
        on_windows,
        profile,
        &plugins_or_skills_probe(&get, on_windows, profile),
    )
}

/// Production content probe for [`unshared_plugins_dirs`] (review thread on
/// issue #114): a candidate folder that is the current config folder after
/// canonicalization, e.g. `~/.config/fcode` symlinked to that folder,
/// holds plugins, skills, or a `plugins.json` file that *are* read, so it is
/// not a candidate. The pure core keeps its filesystem-free lexical
/// comparison.
pub fn plugins_or_skills_probe(
    get: &dyn Fn(&str) -> Option<OsString>,
    on_windows: bool,
    profile: Profile,
) -> impl Fn(&Path) -> bool + use<> {
    let current = config_dir_with(get, on_windows, profile);
    move |candidate| {
        !same_physical_path(candidate, &current)
            && (candidate.join("plugins").exists()
                || candidate.join("skills").exists()
                || candidate.join("plugins.json").exists())
    }
}

/// True when both paths name the same entry: their canonical forms are
/// equal when both can be computed (a symlink then resolves to the entry it
/// points at), falling back to lexical equality while either path is missing
/// or cannot be canonicalized.
fn same_physical_path(left: &Path, right: &Path) -> bool {
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

/// Pure core of [`unshared_plugins_dirs`], with an injected content probe.
#[must_use]
pub fn unshared_plugins_dirs_with(
    get: &dyn Fn(&str) -> Option<OsString>,
    on_windows: bool,
    profile: Profile,
    has_plugins_or_skills: &dyn Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let current = config_dir_with(get, on_windows, profile);
    let mut candidates = Vec::new();
    if on_windows && let Some(appdata) = env_nonempty(get, "APPDATA") {
        candidates.push(PathBuf::from(appdata).join("fcode"));
    }
    if let Some(home) = home_dir(get) {
        candidates.push(home.join(".config").join("fcode"));
    }
    let mut reported: Vec<PathBuf> = Vec::new();
    for candidate in candidates {
        if candidate != current
            && !reported.contains(&candidate)
            && has_plugins_or_skills(&candidate)
        {
            reported.push(candidate);
        }
    }
    reported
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

    /// Journal probe backed by a table of folder paths (no filesystem).
    fn journals(folders: &[&str]) -> impl Fn(&Path) -> bool + use<> {
        let set: std::collections::HashSet<PathBuf> = folders
            .iter()
            .map(|folder| Path::new(folder).join(JOURNAL_FILE))
            .collect();
        move |folder| set.contains(&folder.join(JOURNAL_FILE))
    }

    fn no_journal(_: &Path) -> bool {
        false
    }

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
                // Even with journals sitting in both candidate folders, the
                // explicit choice wins and nothing is reported.
                assert_eq!(
                    data_dir_with(
                        &env,
                        on_windows,
                        profile,
                        &journals(&["/tmp/xdg-data/fcode", "/home/user/.local/share/fcode"])
                    ),
                    PathBuf::from("/tmp/explicit-data")
                );
            }
        }
    }

    #[test]
    fn empty_fcode_data_dir_is_ignored() {
        let env = fake_env(&[("FCODE_DATA_DIR", ""), ("HOME", "/home/user")]);
        assert_eq!(
            data_dir_with(&env, false, Profile::Stable, &no_journal),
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
            data_dir_with(&env, true, Profile::Stable, &no_journal),
            PathBuf::from("C:/Users/user/AppData/Local/fcode")
        );
        assert_eq!(
            data_dir_with(&env, true, Profile::Dev, &no_journal),
            PathBuf::from("C:/Users/user/AppData/Local/fcode-dev")
        );
        assert_eq!(
            data_dir_with(&env, true, Profile::Rc, &no_journal),
            PathBuf::from("C:/Users/user/AppData/Local/fcode-rc")
        );
    }

    #[test]
    fn legacy_journal_keeps_the_old_folder_on_windows_and_linux() {
        // Issue #114: when the platform rule points at a folder without a
        // journal and the old default ~/.local/share/<app> has one, the old
        // folder stays in use; data is never moved.
        let windows_env = fake_env(&[
            ("LOCALAPPDATA", "C:/Users/user/AppData/Local"),
            ("USERPROFILE", "C:/Users/user"),
        ]);
        assert_eq!(
            data_dir_with(
                &windows_env,
                true,
                Profile::Stable,
                &journals(&["C:/Users/user/.local/share/fcode"])
            ),
            PathBuf::from("C:/Users/user/.local/share/fcode")
        );
        let unix_env = fake_env(&[("XDG_DATA_HOME", "/tmp/xdg-data"), ("HOME", "/home/user")]);
        assert_eq!(
            data_dir_with(
                &unix_env,
                false,
                Profile::Dev,
                &journals(&["/home/user/.local/share/fcode-dev"])
            ),
            PathBuf::from("/home/user/.local/share/fcode-dev")
        );
    }

    #[test]
    fn platform_folder_wins_when_both_or_neither_hold_a_journal() {
        let env = fake_env(&[("XDG_DATA_HOME", "/tmp/xdg-data"), ("HOME", "/home/user")]);
        let preferred = PathBuf::from("/tmp/xdg-data/fcode");
        // Both journals: platform folder in use, nothing merged (issue #114).
        assert_eq!(
            data_dir_with(
                &env,
                false,
                Profile::Stable,
                &journals(&["/tmp/xdg-data/fcode", "/home/user/.local/share/fcode"])
            ),
            preferred
        );
        // Fresh install, no journal anywhere: platform folder.
        assert_eq!(
            data_dir_with(&env, false, Profile::Stable, &no_journal),
            preferred
        );
        // Journal only in the platform folder: platform folder.
        assert_eq!(
            data_dir_with(
                &env,
                false,
                Profile::Stable,
                &journals(&["/tmp/xdg-data/fcode"])
            ),
            preferred
        );
    }

    #[test]
    fn coinciding_folders_need_no_journal_rule() {
        // Without XDG_DATA_HOME (or LOCALAPPDATA on Windows) the rule already
        // answers ~/.local/share/<app>, so the legacy step must not even
        // probe: the machine's real folders are none of its business.
        let probes = std::cell::Cell::new(0usize);
        let probe = |folder: &Path| {
            probes.set(probes.get() + 1);
            folder.join(JOURNAL_FILE).exists()
        };
        assert_eq!(
            data_dir_with(&fake_env(&HOME), false, Profile::Stable, &probe),
            PathBuf::from("/home/user/.local/share/fcode")
        );
        let env = fake_env(&[("USERPROFILE", "C:/Users/user")]);
        assert_eq!(
            data_dir_with(&env, true, Profile::Stable, &probe),
            PathBuf::from("C:/Users/user/.local/share/fcode")
        );
        assert_eq!(probes.get(), 0, "identical folders must skip the probe");
    }

    #[test]
    fn split_data_journals_needs_two_journals_in_two_folders() {
        let env = fake_env(&[("XDG_DATA_HOME", "/tmp/xdg-data"), ("HOME", "/home/user")]);
        // Both folders hold a journal: report (in use, other).
        assert_eq!(
            split_data_journals_with(
                &env,
                false,
                Profile::Stable,
                &journals(&["/tmp/xdg-data/fcode", "/home/user/.local/share/fcode"])
            ),
            Some((
                PathBuf::from("/tmp/xdg-data/fcode"),
                PathBuf::from("/home/user/.local/share/fcode")
            ))
        );
        // At most one journal: nothing to report.
        assert_eq!(
            split_data_journals_with(
                &env,
                false,
                Profile::Stable,
                &journals(&["/home/user/.local/share/fcode"])
            ),
            None
        );
        assert_eq!(
            split_data_journals_with(
                &env,
                false,
                Profile::Stable,
                &journals(&["/tmp/xdg-data/fcode"])
            ),
            None
        );
        assert_eq!(
            split_data_journals_with(&env, false, Profile::Stable, &no_journal),
            None
        );
        // Folders coincide: nothing can be split.
        assert_eq!(
            split_data_journals_with(
                &fake_env(&HOME),
                false,
                Profile::Stable,
                &journals(&["/home/user/.local/share/fcode"])
            ),
            None
        );
        // An explicit FCODE_DATA_DIR is a deliberate choice: never report.
        let chosen = fake_env(&[
            ("FCODE_DATA_DIR", "/srv/fcode"),
            ("XDG_DATA_HOME", "/tmp/xdg-data"),
            ("HOME", "/home/user"),
        ]);
        assert_eq!(
            split_data_journals_with(
                &chosen,
                false,
                Profile::Stable,
                &journals(&["/tmp/xdg-data/fcode", "/home/user/.local/share/fcode"])
            ),
            None
        );
    }

    #[test]
    fn unshared_plugins_dirs_names_the_old_config_folders() {
        let yes = |_: &Path| true;
        let no = |_: &Path| false;
        // XDG_CONFIG_HOME moved the folder: old plugins or skills are named.
        let env = fake_env(&[
            ("XDG_CONFIG_HOME", "/tmp/xdg-config"),
            ("HOME", "/home/user"),
        ]);
        assert_eq!(
            unshared_plugins_dirs_with(&env, false, Profile::Stable, &yes),
            vec![PathBuf::from("/home/user/.config/fcode")]
        );
        // The old folder is the current folder: nothing to name.
        assert!(
            unshared_plugins_dirs_with(&fake_env(&HOME), false, Profile::Stable, &yes).is_empty()
        );
        // Different folder but no plugins or skills inside: nothing to say.
        assert!(unshared_plugins_dirs_with(&env, false, Profile::Stable, &no).is_empty());
        // A dev profile reads ~/.config/fcode-dev: stable plugins are named.
        assert_eq!(
            unshared_plugins_dirs_with(&fake_env(&HOME), false, Profile::Dev, &yes),
            vec![PathBuf::from("/home/user/.config/fcode")]
        );
        // Windows: before #114 the extensions folder had no profile suffix,
        // so a dev or rc run read %APPDATA%\fcode. With the suffix that
        // folder is no longer read, so a dev run names it (and the
        // home-relative fallback) while plugins or skills sit inside.
        let windows_env = fake_env(&[
            ("APPDATA", "C:/Users/user/AppData/Roaming"),
            ("USERPROFILE", "C:/Users/user"),
        ]);
        assert_eq!(
            unshared_plugins_dirs_with(&windows_env, true, Profile::Dev, &yes),
            vec![
                PathBuf::from("C:/Users/user/AppData/Roaming/fcode"),
                PathBuf::from("C:/Users/user/.config/fcode"),
            ]
        );
        // The stable profile still reads %APPDATA%\fcode: only the
        // home-relative folder can be named there.
        assert_eq!(
            unshared_plugins_dirs_with(&windows_env, true, Profile::Stable, &yes),
            vec![PathBuf::from("C:/Users/user/.config/fcode")]
        );
        // Windows dev with empty content everywhere: nothing to say.
        assert!(unshared_plugins_dirs_with(&windows_env, true, Profile::Dev, &no).is_empty());
        // No home directory and no APPDATA: nothing to report.
        assert!(
            unshared_plugins_dirs_with(&fake_env(&[]), false, Profile::Stable, &yes).is_empty()
        );
    }

    #[test]
    fn windows_without_localappdata_falls_back_to_home_local_share() {
        let env = fake_env(&[("USERPROFILE", "C:/Users/user")]);
        let dir = data_dir_with(&env, true, Profile::Stable, &no_journal);
        assert!(
            dir.ends_with(Path::new(".local").join("share").join("fcode")),
            "unexpected fallback {dir:?}"
        );
    }

    #[test]
    fn unix_data_dir_prefers_absolute_xdg_data_home() {
        let env = fake_env(&[("XDG_DATA_HOME", "/tmp/xdg-data"), ("HOME", "/home/user")]);
        assert_eq!(
            data_dir_with(&env, false, Profile::Stable, &no_journal),
            PathBuf::from("/tmp/xdg-data/fcode")
        );
        assert_eq!(
            data_dir_with(&env, false, Profile::Dev, &no_journal),
            PathBuf::from("/tmp/xdg-data/fcode-dev")
        );
    }

    #[test]
    fn unix_relative_or_empty_xdg_data_home_is_ignored() {
        for xdg in ["", "relative/data", ""] {
            let env = fake_env(&[("XDG_DATA_HOME", xdg), ("HOME", "/home/user")]);
            assert_eq!(
                data_dir_with(&env, false, Profile::Stable, &no_journal),
                PathBuf::from("/home/user/.local/share/fcode"),
                "XDG_DATA_HOME={xdg:?}"
            );
        }
    }

    #[test]
    fn unix_data_dir_falls_back_to_home_then_userprofile() {
        assert_eq!(
            data_dir_with(&fake_env(&HOME), false, Profile::Stable, &no_journal),
            PathBuf::from("/home/user/.local/share/fcode")
        );
        let env = fake_env(&[("USERPROFILE", "C:/Users/user")]);
        let dir = data_dir_with(&env, false, Profile::Dev, &no_journal);
        assert!(
            dir.ends_with(Path::new(".local").join("share").join("fcode-dev")),
            "unexpected fallback {dir:?}"
        );
        assert_eq!(
            data_dir_with(&fake_env(&[]), false, Profile::Stable, &no_journal),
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
        let data = data_dir_with(&env, false, Profile::Stable, &no_journal);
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
                active_profile(),
                &folder_has_journal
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
