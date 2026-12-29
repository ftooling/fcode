// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Issue #114: move the default folders into the one resolver every surface
//! shares, before the daemon opens its journal.
//!
//! The unified resolver (`fcode_protocol::paths`) changed the default data
//! folder on Windows (`%LOCALAPPDATA%\\fcode` instead of
//! `%USERPROFILE%\\.local\\share\\fcode`) and wherever `XDG_DATA_HOME` is set.
//! This module relocates the old default folder's contents into the new one so
//! sessions survive the upgrade:
//!
//! * The move runs once, on the default folder only: never with
//!   `FCODE_DATA_DIR` (or `FCODE_CONFIG_DIR`) set, and never when `--db`
//!   points somewhere other than the default journal.
//! * Only the old folder has a journal: the whole folder is moved (journal
//!   with `-wal`/`-shm`, `schedules.json`, `mcp.json`, logs, `updates/`,
//!   `checkpoints/`, ...). A crash in the middle loses nothing: the journal
//!   trio moves write-ahead (WAL before main database) and a second start
//!   finishes the job.
//! * Both folders have a journal with sessions: the new folder is used,
//!   nothing is touched, one line is written to the log, and `fcode doctor`
//!   names both folders.
//! * An empty journal without sessions does not count as data.
//! * A daemon that answers on the profile health port keeps the old journal
//!   open: nothing moves while it runs.
//! * Plugins and skills in the old config folder (`~/.config/fcode`, which
//!   ignored `XDG_CONFIG_HOME` and the profile suffix) are copied — never
//!   deleted from the source, because that folder may still belong to another
//!   profile — into the new config folder without overwriting anything.
//!
//! Nothing is ever overwritten: an existing file in the destination always
//! wins, and the skipped source stays where it is.

use std::fs;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Journal file name inside the data folder.
pub const JOURNAL_FILE: &str = "fcode.sqlite3";
const JOURNAL_WAL: &str = "fcode.sqlite3-wal";
const JOURNAL_SHM: &str = "fcode.sqlite3-shm";
const MARKER_FILE: &str = ".fcode-data-migration.json";
const TMP_SUFFIX: &str = ".fcode-mig-tmp";

/// Config entries the old extensions code kept under `~/.config/fcode` and
/// that therefore have to follow the resolver to the unified config folder.
pub const CONFIG_PLUGIN_SKILL_ENTRIES: [&str; 4] =
    ["plugins", "skills", "plugins.json", "plugins-enabled.json"];

/// Outcome of the data-folder move, reported to the daemon log and tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataMove {
    /// The gate declined the move (`FCODE_DATA_DIR` set, non-default `--db`).
    Skipped,
    /// Old and new folder are the same, or the old folder holds no journal.
    NotNeeded,
    /// The old journal holds no sessions: not user data, nothing moved.
    OldJournalEmpty,
    /// Both folders have a journal with sessions: the new one wins, nothing
    /// was touched, and `fcode doctor` names both.
    BothJournals { old: PathBuf, new: PathBuf },
    /// A healthy daemon answered on the profile port: the journal may be
    /// open, so nothing moved. The next default start retries.
    DaemonRunning,
    /// The old folder was moved into the new one (`resumed` marks a run that
    /// completed a move an earlier crash had left half-finished).
    Moved { files: usize, resumed: bool },
    /// A file in the destination blocked a source file (never overwritten);
    /// the source stays in the old folder. `moved` files were relocated.
    MovedWithConflicts { moved: usize, conflicts: usize },
    /// An IO error interrupted the pass. The marker on disk lets the next
    /// default start finish the move without losing anything.
    Failed(String),
}

impl DataMove {
    /// One-line description for the daemon log.
    #[must_use]
    pub fn log_line(&self) -> Option<String> {
        match self {
            DataMove::Skipped | DataMove::NotNeeded | DataMove::Moved { resumed: false, .. } => {
                None
            }
            DataMove::Moved {
                files,
                resumed: true,
            } => Some(format!(
                "finished moving {files} file(s) from the old data folder (crash recovery)"
            )),
            DataMove::OldJournalEmpty => Some(
                "old data folder holds only an empty journal; keeping the new folder".to_string(),
            ),
            DataMove::BothJournals { old, new } => Some(format!(
                "both data folders have a journal: using {new} and touching nothing; old folder is {old} (fcode doctor names both)",
                new = new.display(),
                old = old.display()
            )),
            DataMove::DaemonRunning => Some(
                "a daemon is answering on the profile port; data folder move deferred".to_string(),
            ),
            DataMove::MovedWithConflicts { moved, conflicts } => Some(format!(
                "moved {moved} file(s) into the new data folder; {conflicts} file(s) were kept in place because the new folder already had them"
            )),
            DataMove::Failed(error) => Some(format!(
                "data folder move incomplete ({error}); will retry on next start"
            )),
        }
    }
}

/// Persisted crash-recovery marker inside the new data folder.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Marker {
    /// Old data folder this move started from.
    from: String,
    /// Files whose complete staged copy already reached the destination
    /// filesystem; a resumed run may rename (or delete the source for) them
    /// without re-copying.
    staged: Vec<String>,
    /// The journal trio (WAL, SHM, main database) reached the destination.
    journal_done: bool,
}

fn exdev_kind(error: &io::Error) -> bool {
    // Linux/macOS `EXDEV` = 18, Windows `ERROR_NOT_SAME_FILE` = 17.
    error.raw_os_error() == Some(if cfg!(windows) { 17 } else { 18 })
}

/// Crash-injection budget used by the tests; `None` disables injection.
struct Budget {
    remaining: Option<usize>,
}

impl Budget {
    fn new(fail_after: Option<usize>) -> Self {
        Self {
            remaining: fail_after,
        }
    }

    fn charge(&mut self) -> io::Result<()> {
        match self.remaining {
            Some(0) => Err(io::Error::other("injected migration crash")),
            Some(rest) => {
                self.remaining = Some(rest - 1);
                Ok(())
            }
            None => Ok(()),
        }
    }
}

/// The folder the old daemon/TUI resolver produced before issue #114:
/// `HOME`/`USERPROFILE` + `.local/share/<app>` with the profile suffix, on
/// every platform, ignoring `XDG_DATA_HOME` and `LOCALAPPDATA`.
fn legacy_data_dir_with(
    get: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    profile: fcode_protocol::profile::Profile,
) -> Option<PathBuf> {
    let home = ["HOME", "USERPROFILE"]
        .iter()
        .find_map(|key| get(key).filter(|value| !value.is_empty()))
        .map(PathBuf::from)?;
    Some(
        home.join(".local")
            .join("share")
            .join(fcode_protocol::profile::profile_dir_name("fcode", profile)),
    )
}

/// The folder the old `extensions::config_dir` produced before issue #114:
/// `HOME`/`USERPROFILE` + `.config/fcode` without any profile suffix and
/// ignoring `XDG_CONFIG_HOME`.
fn legacy_config_dir_with(get: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    let home = ["HOME", "USERPROFILE"]
        .iter()
        .find_map(|key| get(key).filter(|value| !value.is_empty()))
        .map(PathBuf::from)?;
    Some(home.join(".config").join("fcode"))
}

/// The old default data folder on the live environment, when resolvable.
#[must_use]
pub fn legacy_data_dir() -> Option<PathBuf> {
    legacy_data_dir_with(
        &|key| std::env::var_os(key),
        fcode_protocol::profile::active_profile(),
    )
}

/// The old default config folder on the live environment, when resolvable.
#[must_use]
pub fn legacy_config_dir() -> Option<PathBuf> {
    legacy_config_dir_with(&|key| std::env::var_os(key))
}

fn env_nonempty(key: &str) -> bool {
    std::env::var_os(key).is_some_and(|value| !value.is_empty())
}

/// Lexically normalized equality of two folder paths (no filesystem access).
fn same_dir(a: &Path, b: &Path) -> bool {
    fn normalize(path: &Path) -> PathBuf {
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let mut out = PathBuf::new();
        for component in absolute.components() {
            match component {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                other => out.push(other.as_os_str()),
            }
        }
        out
    }
    let (a, b) = (normalize(a), normalize(b));
    if a == b {
        return true;
    }
    // Fall back to canonical equality when both folders exist (symlinks,
    // `..` through symlinks, Windows drive-letter spelling).
    match (fs::canonicalize(&a), fs::canonicalize(&b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// True when a daemon already answers `GET /healthz` on the profile URL,
/// which means the journal may be open elsewhere and must not move.
fn health_responds(base_url: &str) -> bool {
    let address = base_url
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let Ok(socket) = ToSocketAddrs::to_socket_addrs(&address).and_then(|mut addrs| {
        addrs
            .next()
            .ok_or_else(|| io::Error::other("health address has no socket"))
    }) else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&socket, Duration::from_millis(300)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let path = if base_url.contains('/') {
        base_url
            .trim_start_matches("http://")
            .trim_start_matches("https://")
            .split_once('/')
            .map_or("/healthz".to_string(), |(_, rest)| {
                format!("/{rest}/healthz")
            })
    } else {
        "/healthz".to_string()
    };
    if stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .is_err()
    {
        return false;
    }
    let mut buffer = [0u8; 64];
    let read = stream.read(&mut buffer).unwrap_or(0);
    let head = String::from_utf8_lossy(&buffer[..read]);
    head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200")
}

/// Report whether the journal at `path` holds sessions. Opens are strictly
/// read-only. Any probe failure counts as "has data" (fail closed).
fn journal_has_sessions(path: &Path) -> bool {
    // A probe failure (unreadable, mid-WAL-recovery) counts as "has data".
    fcode_memory::journal_contains_sessions(path).unwrap_or(true)
}

fn tmp_for(dst: &Path) -> PathBuf {
    let name = dst
        .file_name()
        .map(|name| format!("{}{TMP_SUFFIX}", name.to_string_lossy()))
        .unwrap_or_else(|| format!("fcode-mig{TMP_SUFFIX}"));
    dst.with_file_name(name)
}

fn copy_fsync(src: &Path, dst: &Path) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(dst)?;
    let mut buffer = [0u8; 64 * 1024];
    let mut source = fs::File::open(src)?;
    loop {
        let read = source.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        file.write_all(&buffer[..read])?;
    }
    file.flush()?;
    drop(file);
    // Preserve metadata that matters to fcode (the 0600 token and key files).
    if let Ok(metadata) = fs::metadata(src) {
        let _ = fs::set_permissions(dst, metadata.permissions());
    }
    Ok(())
}

fn write_marker(new_dir: &Path, marker: &Marker) -> io::Result<()> {
    let tmp = new_dir.join(format!("marker{TMP_SUFFIX}"));
    fs::write(&tmp, serde_json::to_vec(marker).map_err(io::Error::other)?)?;
    fs::rename(&tmp, new_dir.join(MARKER_FILE))
}

fn read_marker(new_dir: &Path) -> Option<Marker> {
    let text = fs::read(new_dir.join(MARKER_FILE)).ok()?;
    serde_json::from_slice(&text).ok()
}

/// Move one file with staging and crash recovery. The destination never gets
/// overwritten: an existing destination file always wins. Returns
/// `(moved, conflicts)` for this entry: `(1,0)` relocated, `(0,1)` kept the
/// destination file, `(0,0)` the source was already gone.
fn move_one_file(
    src: &Path,
    dst: &Path,
    rel: &str,
    new_dir: &Path,
    marker: &mut Marker,
    budget: &mut Budget,
) -> io::Result<(usize, usize)> {
    let staged = marker.staged.iter().any(|entry| entry == rel);
    let tmp = tmp_for(dst);
    if dst.symlink_metadata().is_ok() {
        if staged {
            // Our complete copy landed on the destination filesystem during
            // an earlier pass: the source is now a duplicate we may delete.
            if src.symlink_metadata().is_ok() {
                budget.charge()?;
                if src.is_dir() {
                    let _ = fs::remove_dir_all(src);
                } else {
                    fs::remove_file(src)?;
                }
            }
            marker.staged.retain(|entry| entry != rel);
            write_marker(new_dir, marker)?;
            return Ok((1, 0));
        }
        return Ok((0, 1));
    }
    if staged && tmp.symlink_metadata().is_ok() {
        budget.charge()?;
        fs::rename(&tmp, dst)?;
        marker.staged.retain(|entry| entry != rel);
        write_marker(new_dir, marker)?;
        if src.symlink_metadata().is_ok() {
            budget.charge()?;
            fs::remove_file(src)?;
        }
        return Ok((1, 0));
    }
    if src.symlink_metadata().is_err() {
        return Ok((0, 0));
    }
    budget.charge()?;
    match fs::rename(src, dst) {
        Ok(()) => {
            marker.staged.retain(|entry| entry != rel);
            return Ok((1, 0));
        }
        // Directories cannot be renamed onto an existing empty directory on
        // Windows; fall through to the recursive merge.
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => {}
        Err(error) if exdev_kind(&error) => {}
        Err(error) => return Err(error),
    }
    if src.is_dir() {
        budget.charge()?;
        fs::create_dir_all(dst)?;
        merge_tree(src, dst, rel, new_dir, marker, budget)
    } else {
        // Cross-device copy: stage a complete copy first, record it, then
        // rename into place and delete the source.
        budget.charge()?;
        copy_fsync(src, &tmp)?;
        marker.staged.push(rel.to_string());
        write_marker(new_dir, marker)?;
        budget.charge()?;
        fs::rename(&tmp, dst)?;
        budget.charge()?;
        fs::remove_file(src)?;
        marker.staged.retain(|entry| entry != rel);
        write_marker(new_dir, marker)?;
        Ok((1, 0))
    }
}

/// Recursively relocate `from` into `to`. Returns `(moved, conflicts)`.
fn merge_tree(
    from: &Path,
    to: &Path,
    prefix: &str,
    new_dir: &Path,
    marker: &mut Marker,
    budget: &mut Budget,
) -> io::Result<(usize, usize)> {
    let mut moved = 0;
    let mut conflicts = 0;
    let mut entries: Vec<_> = fs::read_dir(from)?.flatten().map(|e| e.path()).collect();
    entries.sort();
    for src in entries {
        let name = match src.file_name() {
            Some(name) => name,
            None => continue,
        };
        let rel = if prefix.is_empty() {
            name.to_string_lossy().into_owned()
        } else {
            format!("{prefix}/{}", name.to_string_lossy())
        };
        if rel == MARKER_FILE || rel.ends_with(TMP_SUFFIX) {
            continue;
        }
        let dst = to.join(name);
        let (entry_moved, entry_conflicts) =
            move_one_file(&src, &dst, &rel, new_dir, marker, budget)?;
        moved += entry_moved;
        conflicts += entry_conflicts;
    }
    Ok((moved, conflicts))
}

/// Move the journal trio write-ahead: WAL first, then SHM, then the main
/// database. A crash between any two renames never leaves a main database
/// without its WAL on the destination, and the marker-driven resume always
/// reunites the trio before the journal is opened again. A main database that
/// is not our staged copy (a conflict) is checked before anything moves, and
/// a conflict that appears mid-pass reverts this pass's trio renames.
fn move_journal_trio(
    old: &Path,
    new: &Path,
    new_dir: &Path,
    marker: &mut Marker,
    budget: &mut Budget,
) -> io::Result<Result<(), DataMove>> {
    let conflict = || DataMove::BothJournals {
        old: old.to_path_buf(),
        new: new.to_path_buf(),
    };
    let main_staged = marker.staged.iter().any(|entry| entry == JOURNAL_FILE);
    if !main_staged && new.join(JOURNAL_FILE).symlink_metadata().is_ok() {
        // The main database in the new folder is not our staged copy: a
        // journal conflict, so touch nothing.
        return Ok(Err(conflict()));
    }
    let mut reverted = Vec::new();
    for name in [JOURNAL_WAL, JOURNAL_SHM, JOURNAL_FILE] {
        let src = old.join(name);
        let dst = new.join(name);
        if name == JOURNAL_FILE && !main_staged && dst.symlink_metadata().is_ok() {
            // Race: the main database appeared mid-pass. Undo this pass's
            // WAL/SHM renames so both folders stay self-consistent.
            for (dst, src) in reverted.into_iter().rev() {
                let _ = fs::rename(&dst, &src);
            }
            return Ok(Err(conflict()));
        }
        if src.symlink_metadata().is_ok() {
            let before = marker.staged.len();
            let (entry_moved, _) = move_one_file(&src, &dst, name, new_dir, marker, budget)?;
            if entry_moved > 0 && !main_staged && before == marker.staged.len() {
                // Moved by this pass (plain rename): undoable on conflict.
                reverted.push((dst.clone(), src.clone()));
            }
        }
        budget.charge()?;
    }
    Ok(Ok(()))
}

fn finish_pass(old: &Path, new_dir: &Path, marker: &mut Marker) -> io::Result<()> {
    // A resumed pass may have staged entries whose destination vanished
    // again (external deletion): they stay in `staged` only while their tmp
    // copy exists; otherwise drop the bookkeeping.
    marker.staged.retain(|rel| {
        let tmp = tmp_for(&new_dir.join(rel));
        tmp.symlink_metadata().is_ok() || new_dir.join(rel).symlink_metadata().is_ok()
    });
    let journal_settled = marker.journal_done
        || !old
            .join(JOURNAL_FILE)
            .symlink_metadata()
            .is_ok_and(|m| m.is_file());
    if marker.staged.is_empty() && journal_settled {
        let _ = fs::remove_file(new_dir.join(MARKER_FILE));
        let _ = fs::remove_file(new_dir.join(format!("marker{TMP_SUFFIX}")));
        // The old folder is only removed when the move left it empty.
        let _ = fs::remove_dir(old);
    } else {
        write_marker(new_dir, marker)?;
    }
    Ok(())
}

/// Best-effort cleanup after an aborted pass: drop our marker and any
/// half-written staged copies (they carry the unique tmp suffix).
fn abort_pass(new_dir: &Path) {
    let _ = fs::remove_file(new_dir.join(MARKER_FILE));
    if let Ok(entries) = fs::read_dir(new_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().ends_with(TMP_SUFFIX))
            {
                let _ = fs::remove_file(path);
            }
        }
    }
}

/// One full migration pass over the data folders. `fail_after` injects a
/// crash after N filesystem operations for the tests.
fn migrate_data_with(
    old: &Path,
    new: &Path,
    health_base: &str,
    fail_after: Option<usize>,
) -> DataMove {
    match attempt_data_move(old, new, health_base, fail_after) {
        Ok(outcome) => outcome,
        Err(error) => DataMove::Failed(error.to_string()),
    }
}

fn attempt_data_move(
    old: &Path,
    new: &Path,
    health_base: &str,
    fail_after: Option<usize>,
) -> io::Result<DataMove> {
    if same_dir(old, new) {
        return Ok(DataMove::NotNeeded);
    }
    let marker_path = new.join(MARKER_FILE);
    let resumed = marker_path.is_file();
    if old.symlink_metadata().is_err() && !resumed {
        return Ok(DataMove::NotNeeded);
    }
    let old_journal = old.join(JOURNAL_FILE);
    if !resumed && old_journal.symlink_metadata().is_err() {
        // Only a journal counts as data for the data folder.
        return Ok(DataMove::NotNeeded);
    }
    let mut marker = match read_marker(new) {
        Some(marker) => marker,
        None => {
            let new_journal = new.join(JOURNAL_FILE);
            if new_journal.symlink_metadata().is_ok() {
                if journal_has_sessions(&old_journal) {
                    return Ok(DataMove::BothJournals {
                        old: old.to_path_buf(),
                        new: new.to_path_buf(),
                    });
                }
                return Ok(DataMove::NotNeeded);
            }
            if !journal_has_sessions(&old_journal) {
                return Ok(DataMove::OldJournalEmpty);
            }
            if health_responds(health_base) {
                return Ok(DataMove::DaemonRunning);
            }
            fs::create_dir_all(new)?;
            let marker = Marker {
                from: old.display().to_string(),
                staged: Vec::new(),
                journal_done: false,
            };
            write_marker(new, &marker)?;
            marker
        }
    };
    if health_responds(health_base) {
        return Ok(DataMove::DaemonRunning);
    }
    let mut budget = Budget::new(fail_after);
    if !marker.journal_done && old_journal.symlink_metadata().is_ok() {
        match move_journal_trio(old, new, new, &mut marker, &mut budget)? {
            Ok(()) => {
                marker.journal_done = true;
                write_marker(new, &marker)?;
            }
            Err(conflict) => {
                abort_pass(new);
                return Ok(conflict);
            }
        }
    }
    if old.symlink_metadata().is_ok() {
        let (moved, conflicts) = merge_tree(old, new, "", new, &mut marker, &mut budget)?;
        finish_pass(old, new, &mut marker)?;
        let total = moved + usize::from(marker.journal_done);
        if conflicts > 0 {
            return Ok(DataMove::MovedWithConflicts { moved, conflicts });
        }
        return Ok(DataMove::Moved {
            files: total,
            resumed,
        });
    }
    finish_pass(old, new, &mut marker)?;
    Ok(DataMove::Moved { files: 0, resumed })
}

/// Copy plugins/skills from the old config folder into the unified one.
/// Copies never overwrite and never delete: the legacy folder may still be
/// another profile's folder (the old resolver ignored the profile suffix).
fn copy_config_subset_with(
    old: &Path,
    new: &Path,
    entries: &[&str],
    fail_after: Option<usize>,
) -> Result<(usize, usize), io::Error> {
    if same_dir(old, new) || old.symlink_metadata().is_err() {
        return Ok((0, 0));
    }
    let mut budget = Budget::new(fail_after);
    fs::create_dir_all(new)?;
    let mut copied = 0;
    let mut conflicts = 0;
    for name in entries {
        let src = old.join(name);
        if src.symlink_metadata().is_err() {
            continue;
        }
        let dst = new.join(name);
        if src.is_dir() {
            let (files, blocked) = copy_tree(&src, &dst, &mut budget)?;
            copied += files;
            conflicts += blocked;
        } else {
            budget.charge()?;
            if dst.symlink_metadata().is_ok() {
                conflicts += 1;
                continue;
            }
            let tmp = tmp_for(&dst);
            copy_fsync(&src, &tmp)?;
            fs::rename(&tmp, &dst)?;
            copied += 1;
        }
    }
    Ok((copied, conflicts))
}

fn copy_tree(from: &Path, to: &Path, budget: &mut Budget) -> io::Result<(usize, usize)> {
    let mut copied = 0;
    let mut conflicts = 0;
    budget.charge()?;
    fs::create_dir_all(to)?;
    let mut entries: Vec<_> = fs::read_dir(from)?.flatten().map(|e| e.path()).collect();
    entries.sort();
    for src in entries {
        let dst = to.join(src.file_name().unwrap_or_default());
        if src.is_dir() {
            let (inner, blocked) = copy_tree(&src, &dst, budget)?;
            copied += inner;
            conflicts += blocked;
        } else if dst.symlink_metadata().is_ok() {
            conflicts += 1;
        } else {
            budget.charge()?;
            let tmp = tmp_for(&dst);
            copy_fsync(&src, &tmp)?;
            fs::rename(&tmp, &dst)?;
            copied += 1;
        }
    }
    Ok((copied, conflicts))
}

/// True when the journal path is exactly the default `fcode.sqlite3` inside
/// the unified data folder, i.e. no `--db` override is in play.
#[must_use]
pub fn journal_path_is_default(db: &Path, data: &Path) -> bool {
    db.parent().is_some_and(|parent| same_dir(parent, data))
        && db.file_name().is_some_and(|name| name == JOURNAL_FILE)
}

/// Doctor note for issue #114: name both folders when a legacy journal is
/// still around next to the unified one. `None` when there is nothing to say.
#[must_use]
pub fn legacy_journal_note(legacy: &Path, current: &Path) -> Option<String> {
    if same_dir(legacy, current) {
        return None;
    }
    let legacy_journal = legacy.join(JOURNAL_FILE);
    if legacy_journal.symlink_metadata().is_err() {
        return None;
    }
    let current_journal = current.join(JOURNAL_FILE);
    if current_journal.symlink_metadata().is_ok() {
        Some(format!(
            "two journals: using {} while {} also has one (fcode never merges them; review the old folder once you are done)",
            current.display(),
            legacy.display()
        ))
    } else {
        Some(format!(
            "old data folder {} still holds the journal; a default daemon start moves it into {}",
            legacy.display(),
            current.display()
        ))
    }
}

/// The daemon calls this before it opens the journal. It returns log lines
/// (empty when there is nothing to report).
#[must_use]
pub fn migrate_before_journal(db: &Path) -> Vec<String> {
    let new_data = fcode_protocol::paths::data_dir();
    let mut lines = Vec::new();
    if !env_nonempty(fcode_protocol::paths::FCODE_DATA_DIR_ENV)
        && journal_path_is_default(db, &new_data)
        && let Some(old) = legacy_data_dir()
    {
        let outcome = migrate_data_with(
            &old,
            &new_data,
            &fcode_protocol::profile::default_daemon_url(),
            None,
        );
        if let Some(line) = outcome.log_line() {
            lines.push(line);
        }
    }
    if !env_nonempty(fcode_protocol::paths::FCODE_CONFIG_DIR_ENV)
        && let Some(old) = legacy_config_dir()
    {
        let new = fcode_protocol::paths::config_dir();
        match copy_config_subset_with(&old, &new, &CONFIG_PLUGIN_SKILL_ENTRIES, None) {
            Ok((0, 0)) => {}
            Ok((copied, conflicts)) => lines.push(format!(
                "copied {copied} legacy plugin/skill file(s) from {} into the unified config folder{}",
                old.display(),
                if conflicts > 0 {
                    format!(" ({conflicts} kept the existing newer file)")
                } else {
                    String::new()
                }
            )),
            Err(error) => lines.push(format!(
                "legacy plugin/skill copy from {} failed ({error}); plugins keep working from the old folder until it succeeds",
                old.display()
            )),
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use fcode_memory::{MemoryStore, new_summary};
    use std::ffi::OsString;

    fn seeded_journal(path: &Path) {
        let store = MemoryStore::open(path).expect("store");
        let summary = new_summary("session", "/workspace/fcode", "mock-provider/a");
        store.upsert_session(&summary).expect("upsert");
        drop(store);
    }

    fn empty_journal(path: &Path) {
        let store = MemoryStore::open(path).expect("store");
        drop(store);
    }

    /// Fill an "old" folder the way a pre-#114 daemon left it.
    fn populated_old(dir: &Path) {
        fs::create_dir_all(dir.join("updates")).expect("updates");
        seeded_journal(&dir.join(JOURNAL_FILE));
        fs::write(dir.join(JOURNAL_WAL), b"wal bytes").expect("wal");
        fs::write(dir.join(JOURNAL_SHM), b"shm bytes").expect("shm");
        fs::write(dir.join("schedules.json"), b"{\"jobs\":[]}").expect("schedules");
        fs::write(dir.join("mcp.json"), b"{\"servers\":[]}").expect("mcp");
        fs::write(dir.join("daemon.log"), b"hello log").expect("log");
        fs::write(dir.join("update-check.json"), b"{}").expect("update check");
        fs::write(dir.join("updates").join("payload.bin"), b"payload").expect("payload");
    }

    fn assert_folder_moved_complete(old: &Path, new: &Path) {
        assert!(
            new.join(JOURNAL_FILE).is_file(),
            "journal must land in the new folder"
        );
        assert!(journal_has_sessions(&new.join(JOURNAL_FILE)));
        assert_eq!(fs::read(new.join(JOURNAL_WAL)).expect("wal"), b"wal bytes");
        assert!(new.join("schedules.json").is_file());
        assert!(new.join("mcp.json").is_file());
        assert!(new.join("daemon.log").is_file());
        assert!(new.join("update-check.json").is_file());
        assert_eq!(
            fs::read(new.join("updates").join("payload.bin")).expect("payload"),
            b"payload"
        );
        // The old journal must be gone, so the next start cannot fork history.
        assert!(!old.join(JOURNAL_FILE).exists());
        assert!(
            !new.join(MARKER_FILE).exists(),
            "marker must be cleared when the move completes"
        );
    }

    #[test]
    fn legacy_resolvers_match_the_pre_issue_directories() {
        let env = |pairs: &[(&str, &str)]| {
            let map: std::collections::HashMap<String, OsString> = pairs
                .iter()
                .map(|(k, v)| ((*k).to_string(), OsString::from(*v)))
                .collect();
            move |key: &str| map.get(key).cloned()
        };
        // The old daemon/TUI data rule: HOME + .local/share, even on Windows.
        assert_eq!(
            legacy_data_dir_with(
                &env(&[("HOME", "/home/u")]),
                fcode_protocol::profile::Profile::Dev
            )
            .expect("legacy"),
            PathBuf::from("/home/u/.local/share/fcode-dev")
        );
        assert_eq!(
            legacy_data_dir_with(
                &env(&[
                    ("USERPROFILE", "C:/Users/u"),
                    ("LOCALAPPDATA", "C:/Users/u/AppData/Local")
                ]),
                fcode_protocol::profile::Profile::Stable
            )
            .expect("legacy"),
            PathBuf::from("C:/Users/u/.local/share/fcode")
        );
        // The old extensions config rule: no profile suffix, no XDG.
        assert_eq!(
            legacy_config_dir_with(&env(&[("HOME", "/home/u"), ("XDG_CONFIG_HOME", "/xdg")]))
                .expect("legacy"),
            PathBuf::from("/home/u/.config/fcode")
        );
        assert!(
            legacy_data_dir_with(&env(&[]), fcode_protocol::profile::Profile::Stable).is_none()
        );
    }

    #[test]
    fn same_folder_is_a_noop() {
        let dir = tempfile::tempdir().expect("tempdir");
        let same = dir.path().join("fcode");
        populated_old(&same);
        let outcome = migrate_data_with(&same, &same, "http://127.0.0.1:1", None);
        assert_eq!(outcome, DataMove::NotNeeded);
        assert!(same.join(JOURNAL_FILE).is_file());
    }

    #[test]
    fn only_old_has_journal_moves_whole_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = dir.path().join("old").join("fcode");
        let new = dir.path().join("new").join("fcode");
        populated_old(&old);
        let outcome = migrate_data_with(&old, &new, "http://127.0.0.1:1", None);
        assert!(
            matches!(outcome, DataMove::Moved { files, resumed: false } if files >= 3),
            "unexpected outcome {outcome:?}"
        );
        assert_folder_moved_complete(&old, &new);
    }

    #[test]
    fn both_journals_touch_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        populated_old(&old);
        populated_old(&new);
        let before_old = fs::read(old.join(JOURNAL_FILE)).expect("before");
        let before_new = fs::read(new.join(JOURNAL_FILE)).expect("before");
        let outcome = migrate_data_with(&old, &new, "http://127.0.0.1:1", None);
        assert_eq!(
            outcome,
            DataMove::BothJournals {
                old: old.clone(),
                new: new.clone()
            }
        );
        assert_eq!(fs::read(old.join(JOURNAL_FILE)).expect("after"), before_old);
        assert_eq!(fs::read(new.join(JOURNAL_FILE)).expect("after"), before_new);
        assert!(outcome.log_line().is_some(), "doctor line must exist");
    }

    #[test]
    fn empty_old_journal_is_not_data() {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        fs::create_dir_all(&old).expect("old");
        empty_journal(&old.join(JOURNAL_FILE));
        fs::write(old.join("mcp.json"), b"{\"servers\":[]}").expect("mcp");
        let outcome = migrate_data_with(&old, &new, "http://127.0.0.1:1", None);
        assert_eq!(outcome, DataMove::OldJournalEmpty);
        assert!(old.join(JOURNAL_FILE).is_file());
        assert!(old.join("mcp.json").is_file());
        assert!(!new.exists());
    }

    #[test]
    fn old_journal_with_wal_conflict_never_merges() {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        populated_old(&old);
        fs::create_dir_all(&new).expect("new dir");
        seeded_journal(&new.join(JOURNAL_FILE));
        let outcome = migrate_data_with(&old, &new, "http://127.0.0.1:1", None);
        assert!(matches!(outcome, DataMove::BothJournals { .. }));
        assert!(old.join(JOURNAL_FILE).is_file());
        assert!(old.join(JOURNAL_WAL).is_file());
    }

    #[test]
    fn crash_at_every_step_recovers_without_loss() {
        // Inject a crash after every reachable step count: a second start
        // must always finish the move with every file intact.
        for steps in 0..12 {
            let dir = tempfile::tempdir().expect("tempdir");
            let old = dir.path().join("old");
            let new = dir.path().join("new");
            populated_old(&old);
            let first = migrate_data_with(&old, &new, "http://127.0.0.1:1", Some(steps));
            let partial_ok = matches!(
                first,
                DataMove::Moved { .. } | DataMove::MovedWithConflicts { .. }
            );
            if partial_ok {
                // The injected crash never triggered for this budget; the
                // move completed in one pass.
                assert_folder_moved_complete(&old, &new);
                continue;
            }
            assert!(
                matches!(first, DataMove::Failed(_)),
                "crash {steps}: {first:?}"
            );
            // Nothing may be lost mid-crash: every original file is either
            // in old or in new, never half-written.
            let second = migrate_data_with(&old, &new, "http://127.0.0.1:1", None);
            assert!(
                matches!(second, DataMove::Moved { resumed: true, .. }),
                "resume after crash budget {steps}: {second:?} (first {first:?})"
            );
            assert_folder_moved_complete(&old, &new);
        }
    }

    #[test]
    fn wal_moves_before_the_main_database() {
        // Crash right after the WAL rename (budget 0 inside the trio loop
        // still writes the marker first): the old main database may never
        // sit without its WAL in the new folder.
        let dir = tempfile::tempdir().expect("tempdir");
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        populated_old(&old);
        let outcome = migrate_data_with(&old, &new, "http://127.0.0.1:1", Some(1));
        assert!(matches!(outcome, DataMove::Failed(_)), "{outcome:?}");
        if new.join(JOURNAL_FILE).exists() {
            assert!(
                new.join(JOURNAL_WAL).exists(),
                "main database landed in the new folder without its WAL"
            );
        }
        // Resume reunites the trio and finishes.
        let second = migrate_data_with(&old, &new, "http://127.0.0.1:1", None);
        assert!(
            matches!(second, DataMove::Moved { resumed: true, .. }),
            "{second:?}"
        );
        assert_folder_moved_complete(&old, &new);
    }

    #[test]
    fn running_daemon_blocks_the_move() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().expect("addr").port();
        let server = std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 256];
                let _ = stream.read(&mut buffer);
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n{\"ok\":true}");
                let _ = stream.flush();
            }
        });
        let dir = tempfile::tempdir().expect("tempdir");
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        populated_old(&old);
        let outcome = migrate_data_with(&old, &new, &format!("http://127.0.0.1:{port}"), None);
        assert_eq!(outcome, DataMove::DaemonRunning);
        assert!(old.join(JOURNAL_FILE).is_file());
        assert!(!new.join(JOURNAL_FILE).exists());
        server.join().expect("join");
    }

    #[test]
    fn existing_new_files_are_never_overwritten() {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = dir.path().join("old");
        let new = dir.path().join("new");
        populated_old(&old);
        fs::create_dir_all(&new).expect("new");
        fs::write(new.join("mcp.json"), b"{\"servers\":[\"kept\"]}").expect("kept mcp");
        let outcome = migrate_data_with(&old, &new, "http://127.0.0.1:1", None);
        assert!(
            matches!(outcome, DataMove::MovedWithConflicts { conflicts: 1, .. }),
            "{outcome:?}"
        );
        assert_eq!(
            fs::read(new.join("mcp.json")).expect("kept"),
            b"{\"servers\":[\"kept\"]}"
        );
        assert_eq!(
            fs::read(old.join("mcp.json")).expect("source kept"),
            b"{\"servers\":[]}"
        );
        assert!(journal_has_sessions(&new.join(JOURNAL_FILE)));
    }

    #[test]
    fn journal_gate_refuses_overrides() {
        let data = Path::new(if cfg!(windows) {
            "C:/data/fcode"
        } else {
            "/tmp/data/fcode"
        });
        assert!(journal_path_is_default(&data.join(JOURNAL_FILE), data));
        assert!(!journal_path_is_default(Path::new("./fcode.sqlite3"), data));
        assert!(!journal_path_is_default(&data.join("custom.sqlite3"), data));
        assert!(!journal_path_is_default(
            &data.join("elsewhere").join(JOURNAL_FILE),
            data
        ));
    }

    #[test]
    fn doctor_names_both_folders() {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = dir.path().join("old");
        let current = dir.path().join("current");
        assert!(legacy_journal_note(&old, &current).is_none());
        populated_old(&old);
        let note = legacy_journal_note(&old, &current).expect("note");
        assert!(note.contains(&old.display().to_string()), "{note}");
        fs::create_dir_all(&current).expect("current");
        seeded_journal(&current.join(JOURNAL_FILE));
        let note = legacy_journal_note(&old, &current).expect("note two");
        assert!(note.contains("two journals"), "{note}");
        assert!(note.contains(&old.display().to_string()), "{note}");
        assert!(note.contains(&current.display().to_string()), "{note}");
        assert!(legacy_journal_note(&current, &current).is_none());
    }

    #[test]
    fn config_plugins_and_skills_are_copied_without_loss() {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = dir.path().join("old-config");
        let new = dir.path().join("new-config");
        fs::create_dir_all(old.join("skills").join("pdf")).expect("skills");
        fs::create_dir_all(old.join("plugins").join("pack")).expect("plugins");
        fs::write(old.join("skills").join("pdf").join("SKILL.md"), b"skill").expect("skill");
        fs::write(
            old.join("plugins").join("pack").join("fcode-plugin.toml"),
            b"[plugin]",
        )
        .expect("plugin");
        fs::write(old.join("plugins.json"), b"{\"plugins\":{}}").expect("plugins.json");
        fs::write(old.join("plugins-enabled.json"), b"[]").expect("enabled");
        // Credentials are NOT part of the plugin/skill copy: they belong to
        // exactly one profile and stay in the folder the provider rule reads.
        fs::write(old.join("providers.toml"), b"[providers]").expect("providers");

        let (copied, conflicts) =
            copy_config_subset_with(&old, &new, &CONFIG_PLUGIN_SKILL_ENTRIES, None).expect("copy");
        assert_eq!(conflicts, 0);
        assert_eq!(copied, 4, "unexpected copy report: {copied}");
        assert_eq!(
            fs::read(new.join("skills").join("pdf").join("SKILL.md")).expect("copied skill"),
            b"skill"
        );
        assert!(
            new.join("plugins")
                .join("pack")
                .join("fcode-plugin.toml")
                .is_file()
        );
        assert!(new.join("plugins.json").is_file());
        assert!(new.join("plugins-enabled.json").is_file());
        assert!(!new.join("providers.toml").exists());
        // The source folder keeps everything (it may belong to another profile).
        assert!(old.join("skills").join("pdf").join("SKILL.md").is_file());
        assert!(old.join("providers.toml").is_file());

        // A second run copies nothing and overwrites nothing: every existing
        // destination file is reported as a conflict and kept.
        fs::write(new.join("plugins.json"), b"{\"plugins\":{\"kept\":true}}").expect("keep");
        let (copied, conflicts) =
            copy_config_subset_with(&old, &new, &CONFIG_PLUGIN_SKILL_ENTRIES, None).expect("copy2");
        assert_eq!(copied, 0);
        assert_eq!(conflicts, 4);
        assert_eq!(
            fs::read(new.join("plugins.json")).expect("kept"),
            b"{\"plugins\":{\"kept\":true}}"
        );
    }

    #[test]
    fn config_copy_same_folder_is_a_noop() {
        let dir = tempfile::tempdir().expect("tempdir");
        let same = dir.path().join("config");
        fs::create_dir_all(same.join("skills")).expect("skills");
        assert_eq!(
            copy_config_subset_with(&same, &same, &CONFIG_PLUGIN_SKILL_ENTRIES, None)
                .expect("noop"),
            (0, 0)
        );
    }

    #[test]
    fn config_copy_crash_finishes_on_restart() {
        let dir = tempfile::tempdir().expect("tempdir");
        let old = dir.path().join("old-config");
        let new = dir.path().join("new-config");
        populated_old(&old);
        fs::create_dir_all(old.join("skills").join("pdf")).expect("skills");
        fs::write(old.join("skills").join("pdf").join("SKILL.md"), b"skill").expect("skill");
        fs::write(old.join("plugins.json"), b"{\"plugins\":{}}").expect("plugins.json");
        assert!(
            copy_config_subset_with(&old, &new, &CONFIG_PLUGIN_SKILL_ENTRIES, Some(1)).is_err()
        );
        // No half files: staged copies are renamed atomically.
        let (copied, _) = copy_config_subset_with(&old, &new, &CONFIG_PLUGIN_SKILL_ENTRIES, None)
            .expect("resume");
        assert!(copied > 0);
        assert!(new.join("plugins.json").is_file());
        assert!(old.join("plugins.json").is_file());
    }
}
