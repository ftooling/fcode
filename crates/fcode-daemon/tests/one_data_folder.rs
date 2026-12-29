// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Issue #114: every surface must return the same data and config folder for
//! the same environment, and old data folders stay exactly where they are.
//! The rule is exercised through the pure resolver cores with injected
//! environments and journal probes, so this runs entirely inside temporary
//! folders: the real folders of this machine are never created, written,
//! moved, or deleted, and no daemon is started.

use std::ffi::OsString;
use std::path::Path;

use fcode_protocol::paths::{
    JOURNAL_FILE, data_dir_with, split_data_journals_with, unshared_plugins_dirs_with,
};
use fcode_protocol::profile::Profile;

fn fake_env(pairs: &[(&str, &Path)]) -> impl Fn(&str) -> Option<OsString> + use<> {
    let map: std::collections::HashMap<String, OsString> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.as_os_str().to_os_string()))
        .collect();
    move |key| map.get(key).cloned()
}

fn write_journal(folder: &Path) {
    std::fs::create_dir_all(folder).expect("create folder");
    std::fs::write(folder.join(JOURNAL_FILE), b"journal").expect("write journal");
}

fn has_journal(folder: &Path) -> bool {
    folder.join(JOURNAL_FILE).exists()
}

fn has_plugins_or_skills(folder: &Path) -> bool {
    folder.join("plugins").exists() || folder.join("skills").exists()
}

/// The resolver rule of `fcode-protocol::paths` checked against real journal
/// files inside one temporary tree (no global environment changes).
#[test]
fn resolver_rule_holds_on_a_real_temp_filesystem() {
    let root = tempfile::tempdir().expect("tempdir");
    let home = root.path().join("home");
    let xdg = root.path().join("xdg-data");
    let preferred = xdg.join("fcode");
    let legacy = home.join(".local").join("share").join("fcode");
    let env = fake_env(&[("HOME", home.as_path()), ("XDG_DATA_HOME", xdg.as_path())]);

    // Fresh install (neither folder has a journal): the platform rule answers.
    assert_eq!(
        data_dir_with(&env, false, Profile::Stable, &has_journal),
        preferred
    );

    // Legacy folder only: the old folder stays in use and nothing is created
    // in or moved to the platform folder (issue #114: data never moves).
    write_journal(&legacy);
    assert_eq!(
        data_dir_with(&env, false, Profile::Stable, &has_journal),
        legacy
    );
    assert!(
        !preferred.exists(),
        "the platform folder must stay untouched"
    );

    // Both folders hold a journal: the platform folder wins, nothing merges,
    // and the split becomes reportable for the daemon log and `fcode doctor`.
    write_journal(&preferred);
    assert_eq!(
        data_dir_with(&env, false, Profile::Stable, &has_journal),
        preferred
    );
    assert_eq!(
        split_data_journals_with(&env, false, Profile::Stable, &has_journal),
        Some((preferred.clone(), legacy.clone()))
    );
    assert!(legacy.join(JOURNAL_FILE).exists(), "legacy journal kept");

    // Profile suffix: the dev profile sees the `fcode-dev` journals only.
    let legacy_dev = home.join(".local").join("share").join("fcode-dev");
    write_journal(&legacy_dev);
    assert_eq!(
        data_dir_with(&env, false, Profile::Dev, &has_journal),
        legacy_dev
    );
    assert_eq!(
        split_data_journals_with(&env, false, Profile::Dev, &has_journal),
        None
    );

    // Explicit FCODE_DATA_DIR wins over both journals and reports no split.
    let explicit = root.path().join("chosen");
    let override_env = fake_env(&[
        ("FCODE_DATA_DIR", explicit.as_path()),
        ("HOME", home.as_path()),
        ("XDG_DATA_HOME", xdg.as_path()),
    ]);
    assert_eq!(
        data_dir_with(&override_env, false, Profile::Stable, &has_journal),
        explicit
    );
    assert_eq!(
        split_data_journals_with(&override_env, false, Profile::Stable, &has_journal),
        None
    );

    // Plugins in the old ~/.config/fcode folder are named when the rule
    // points elsewhere; nothing is copied. A home without them reports none.
    let old_config = home.join(".config").join("fcode");
    std::fs::create_dir_all(old_config.join("skills")).expect("create skills");
    let xdg_config = root.path().join("xdg-config");
    let config_env = fake_env(&[
        ("HOME", home.as_path()),
        ("XDG_CONFIG_HOME", xdg_config.as_path()),
    ]);
    assert_eq!(
        unshared_plugins_dirs_with(&config_env, false, Profile::Stable, &has_plugins_or_skills),
        vec![old_config]
    );
    let bare_home = root.path().join("bare-home");
    let bare_env = fake_env(&[
        ("HOME", bare_home.as_path()),
        ("XDG_CONFIG_HOME", xdg_config.as_path()),
    ]);
    assert!(
        unshared_plugins_dirs_with(&bare_env, false, Profile::Stable, &has_plugins_or_skills)
            .is_empty()
    );
}

/// The data and config folders of a default run are distinct, and the
/// schedules file lives inside the data folder (issue #114: one journal and
/// one automation folder per profile, never beside user dotfiles).
#[test]
fn default_folders_stay_distinct_under_a_temporary_home() {
    let root = tempfile::tempdir().expect("tempdir");
    let home = root.path().join("home");
    let env = fake_env(&[("HOME", home.as_path())]);
    let data = data_dir_with(&env, false, Profile::Stable, &has_journal);
    let expected = home.join(".local").join("share").join("fcode");
    assert_eq!(data, expected);
    // Without XDG_DATA_HOME the rule and the legacy folder coincide, so a
    // journal there splits nothing and names nothing.
    assert_eq!(
        split_data_journals_with(&env, false, Profile::Stable, &has_journal),
        None
    );
    assert!(
        unshared_plugins_dirs_with(&env, false, Profile::Stable, &has_plugins_or_skills).is_empty()
    );
    assert!(data.join("schedules.json").starts_with(&expected));
}

/// Every surface that reads the folders must answer with the one shared
/// resolver (issue #114: a private copy would fork the journal again). The
/// rule itself is table-tested above with injected environments and probes;
/// here the live wrappers are only compared with each other, which touches
/// the real folders by path-existence checks at most.
#[test]
fn every_surface_agrees_with_the_shared_resolver() {
    assert_eq!(
        fcode_daemon::schedule::data_dir(),
        fcode_protocol::paths::data_dir()
    );
    assert_eq!(
        fcode_daemon::extensions::config_dir(),
        fcode_protocol::paths::config_dir()
    );
    assert_eq!(
        fcode_provider::config_store::config_dir(),
        fcode_protocol::paths::config_dir()
    );
}

/// The production probe names a legacy config folder by its physical
/// location: `~/.config/fcode` symlinked onto the current config folder is
/// that folder, so its plugins and skills are read and nothing is reported,
/// while a genuinely different folder holding plugins is still named
/// (issue #114 review thread).
#[cfg(unix)]
#[test]
fn the_production_probe_follows_symlinks_before_naming_a_folder() {
    use fcode_protocol::paths::plugins_or_skills_probe;

    let root = tempfile::tempdir().expect("tempdir");
    let home = root.path().join("home");
    let xdg_config = root.path().join("xdg-config");
    let current = xdg_config.join("fcode");
    std::fs::create_dir_all(current.join("plugins")).expect("create plugins");
    std::fs::create_dir_all(home.join(".config")).expect("create .config");
    let old = home.join(".config").join("fcode");
    std::os::unix::fs::symlink(&current, &old).expect("symlink");
    let env = fake_env(&[
        ("HOME", home.as_path()),
        ("XDG_CONFIG_HOME", xdg_config.as_path()),
    ]);
    let probe = plugins_or_skills_probe(&env, false, Profile::Stable);
    assert!(
        unshared_plugins_dirs_with(&env, false, Profile::Stable, &probe).is_empty(),
        "a symlink onto the current config folder must not be reported"
    );

    // The probe must not hide a genuinely unshared folder: a real folder of
    // the same name with skills inside is named again.
    std::fs::remove_file(&old).expect("remove symlink");
    std::fs::create_dir_all(old.join("skills")).expect("create skills");
    assert_eq!(
        unshared_plugins_dirs_with(&env, false, Profile::Stable, &probe),
        vec![old.clone()]
    );

    // A legacy folder holding only the plugins.json toggle file is also
    // named by the production probe.
    std::fs::remove_dir_all(old.join("skills")).expect("remove skills");
    std::fs::write(old.join("plugins.json"), b"{}").expect("write plugins.json");
    assert_eq!(
        unshared_plugins_dirs_with(&env, false, Profile::Stable, &probe),
        vec![old]
    );
}

/// A data folder symlinked onto the legacy folder holds the same journal
/// physically, so `split_data_journals` must not report two journals.
#[cfg(unix)]
#[test]
fn split_data_journals_compare_journals_physically() {
    let root = tempfile::tempdir().expect("tempdir");
    let home = root.path().join("home");
    let xdg = root.path().join("xdg-data");
    let preferred = xdg.join("fcode");
    let legacy = home.join(".local").join("share").join("fcode");
    write_journal(&legacy);
    std::fs::create_dir_all(&xdg).expect("create xdg data");
    std::os::unix::fs::symlink(&legacy, &preferred).expect("symlink");
    let env = fake_env(&[("HOME", home.as_path()), ("XDG_DATA_HOME", xdg.as_path())]);
    assert_eq!(
        split_data_journals_with(&env, false, Profile::Stable, &has_journal),
        None
    );
}
