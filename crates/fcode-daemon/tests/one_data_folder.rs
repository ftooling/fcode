// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Issue #114: every surface must return the same data and config folder for
//! the same environment. The expected value is computed here from the issue
//! table independently of the production resolver, so a regression that
//! reintroduces a private copy fails even if the shared resolver drifts.

use std::ffi::OsString;
use std::path::PathBuf;

fn var_nonempty(key: &str) -> Option<OsString> {
    std::env::var_os(key).filter(|value| !value.is_empty())
}

fn app_name() -> String {
    format!(
        "fcode{}",
        fcode_protocol::profile::active_profile().dir_suffix()
    )
}

/// The data folder from the issue table, written out independently.
fn expected_data_dir() -> PathBuf {
    if let Some(dir) = var_nonempty("FCODE_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let app = app_name();
    if cfg!(windows) {
        if let Some(local) = var_nonempty("LOCALAPPDATA") {
            return PathBuf::from(local).join(app);
        }
    } else if let Some(xdg) = var_nonempty("XDG_DATA_HOME") {
        let path = PathBuf::from(xdg);
        if path.is_absolute() {
            return path.join(app);
        }
    }
    var_nonempty("HOME")
        .or_else(|| var_nonempty("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".local")
        .join("share")
        .join(app)
}

/// The config folder from the kept `fcode-provider` rule, written out
/// independently.
fn expected_config_dir() -> PathBuf {
    if let Some(dir) = var_nonempty("FCODE_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    let app = app_name();
    if cfg!(windows) {
        if let Some(appdata) = var_nonempty("APPDATA") {
            return PathBuf::from(appdata).join(&app);
        }
    } else if let Some(xdg) = var_nonempty("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join(&app);
    }
    for home_var in ["HOME", "USERPROFILE"] {
        if let Some(home) = var_nonempty(home_var) {
            return PathBuf::from(home).join(".config").join(&app);
        }
    }
    PathBuf::from(".config").join(app)
}

#[test]
fn daemon_cli_and_protocol_agree_on_the_data_folder() {
    let expected = expected_data_dir();
    assert_eq!(fcode_daemon::schedule::data_dir(), expected);
    assert_eq!(fcode_protocol::paths::data_dir(), expected);
}

#[test]
fn daemon_and_provider_agree_on_the_config_folder() {
    let expected = expected_config_dir();
    assert_eq!(fcode_daemon::extensions::config_dir(), expected);
    assert_eq!(fcode_provider::config_store::config_dir(), expected);
    assert_eq!(fcode_protocol::paths::config_dir(), expected);
}
