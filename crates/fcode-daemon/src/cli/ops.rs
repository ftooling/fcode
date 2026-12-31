// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use super::*;
use ext as extensions;
use std::io::Write;

pub(super) fn cmd_bench(args: Vec<String>) -> Result<(), String> {
    let json = args.iter().any(|arg| arg == "--json");
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let results = extensions::run_micro_bench(&cwd)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "version": fcode_protocol::PROTOCOL_VERSION,
                "workspace": cwd.display().to_string(),
                "results": results,
            }))
            .map_err(|error| error.to_string())?
        );
    } else {
        println!(
            "fcode {} · local micro-benchmarks",
            fcode_protocol::PROTOCOL_VERSION
        );
        println!("{:<26} {:>12}  unit", "metric", "value");
        for result in results {
            println!(
                "{:<26} {:>12.3}  {}",
                result.name, result.value, result.unit
            );
        }
        println!(
            "methodology: 20k-line fixture, 200 atomic LINE#HASH edits, 5 nucleo searches; \
             run scripts/bench.sh for startup and RSS"
        );
    }
    Ok(())
}

pub(super) fn cmd_bug_report(args: Vec<String>) -> Result<(), String> {
    let json = args.iter().any(|arg| arg == "--json");
    let mut title = None;
    let mut notes = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--title" => {
                i += 1;
                title = Some(args.get(i).ok_or("--title requires a value")?.as_str());
            }
            "--notes" => {
                i += 1;
                notes = Some(args.get(i).ok_or("--notes requires a value")?.as_str());
            }
            "--json" => {}
            other => return Err(format!("unknown bug-report flag `{other}`")),
        }
        i += 1;
    }
    let report = crate::posthog::build_bug_report(title, notes);
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "ok": true,
                "title": report.title,
                "markdown": report.markdown,
                "github_url": report.github_url,
            }))
            .map_err(|e| e.to_string())?
        );
    } else {
        println!("Title: {}\n", report.title);
        println!("{}\n", report.markdown);
        println!("Open in browser: {}", report.github_url);
    }
    Ok(())
}

pub(super) fn cmd_tree(_args: Vec<String>) -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    let manager = WorktreeManager::open(&cwd).map_err(|error| error.to_string())?;
    println!("repository {}", manager.root().display());
    for worktree in manager.list().map_err(|error| error.to_string())? {
        println!(
            "{}  {}  {}",
            worktree.name,
            worktree.branch,
            worktree.path.display()
        );
    }
    Ok(())
}

/// The doctor's cleaning of a path for display: normalization first, then,
/// under `--redact`, the home placeholder and the report scrubber. Every
/// doctor line that carries a path goes through this one function.
fn doctor_path_text(path: &std::path::Path, redact: bool) -> String {
    let normalized = fcode_protocol::normalize_display_path(&path.display().to_string());
    if redact {
        redact_text_with_home(
            &normalized,
            fcode_protocol::paths::home_dir_env().as_deref(),
        )
    } else {
        normalized
    }
}

/// The doctor's redaction chain for any display text: first the home folder
/// becomes `<HOME>`, then the report scrubber runs. Path lines and the daemon
/// error text both use this chain so no line can leak the account name.
fn redact_text_with_home(text: &str, home: Option<&std::path::Path>) -> String {
    crate::posthog::scrub_text(&hide_home_prefix(text, home))
}

/// Replace every whole-path-segment occurrence of `home` (the resolver's
/// home folder, exactly as [`fcode_protocol::paths`] holds it (issue #114:
/// `HOME`, then `USERPROFILE`)) with the `<HOME>` placeholder. The scrubber
/// only recognises `/home/…`, `/Users/…` and `<drive>:\Users\…`, so a home
/// such as `/srv/people/alice` or `C:\Profiles\alice` would otherwise keep
/// the account name visible in a redacted report (review thread on #114).
/// A no-op when no home is known. Display-only: the result is never a path.
fn hide_home_prefix(text: &str, home: Option<&std::path::Path>) -> String {
    // A trailing separator in the variable would break the segment check
    // below (`Path::join` ignores it too), so compare without one. An empty
    // or bare-root home would match everywhere, so require a real folder.
    let Some(home) = home
        .map(|home| home.display().to_string())
        .map(|home| home.trim_end_matches(['/', '\\']).to_string())
        .filter(|home| home.len() >= 2)
    else {
        return text.to_string();
    };
    let bytes = text.as_bytes();
    let is_path_char = |byte: Option<&u8>| match byte {
        Some(byte) => {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'_' | b'-' | b'.' | b'~')
                || !byte.is_ascii()
        }
        None => false,
    };
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    while let Some(offset) = text[from..].find(home.as_str()) {
        let start = from + offset;
        let end = start + home.len();
        // Only whole path segments count: the home must not be flanked by a
        // character that continues a path segment, so `/srv/people/alice2`
        // and `/not/srv/people/alice` keep their segments while a path inside
        // a sentence such as `see /srv/people/alice/.local` is replaced.
        let whole_segment =
            !is_path_char(bytes.get(start.wrapping_sub(1))) && !is_path_char(bytes.get(end));
        if whole_segment {
            out.push_str(&text[from..start]);
            out.push_str("<HOME>");
            from = end;
        } else {
            // Advance one character at a time, on char boundaries (home can
            // start with a multi-byte character).
            let step = text[start..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&text[from..start + step]);
            from = start + step;
        }
    }
    out.push_str(&text[from..]);
    out
}

/// The doctor lines for a split journal pair (issue #114). No shell command
/// is printed: it breaks with paths containing spaces or `$`, and a running
/// daemon keeps the other folder open anyway, so the lines name both folders
/// and state the manual steps instead. Both folders go through the same
/// cleaning as every other doctor line.
fn doctor_split_journal_lines(
    used: &std::path::Path,
    other: &std::path::Path,
    redact: bool,
) -> Vec<String> {
    let used = doctor_path_text(used, redact);
    let other = doctor_path_text(other, redact);
    vec![
        format!(
            "  ! two journals: {used} is in use and {other} also holds one; fcode never merges or deletes journals"
        ),
        format!(
            "    to see the sessions of the other folder, end fcode and its daemon, set the environment variable FCODE_DATA_DIR to {other} and start fcode again"
        ),
    ]
}

pub(super) async fn cmd_doctor(args: Vec<String>) -> Result<(), String> {
    let mut redact = false;
    let mut fix = false;
    let mut yes = false;
    let mut json = false;
    for arg in &args {
        match arg.as_str() {
            "--redact" => redact = true,
            "--fix" => fix = true,
            "--yes" => yes = true,
            "--json" => json = true,
            other => return Err(format!("unknown doctor flag `{other}`")),
        }
    }
    if yes && !fix {
        return Err("doctor --yes requires --fix".to_string());
    }
    if json && !fix {
        return Err("doctor --json requires --fix".to_string());
    }
    if fix {
        return cmd_doctor_fix(redact, yes, json);
    }
    cmd_doctor_diagnose(redact).await
}

async fn cmd_doctor_diagnose(redact: bool) -> Result<(), String> {
    let home = fcode_protocol::paths::home_dir_env();
    let clean = |text: &str| {
        if redact {
            redact_text_with_home(text, home.as_deref())
        } else {
            text.to_string()
        }
    };
    let clean_path = |path: &std::path::Path| doctor_path_text(path, redact);
    let mut failures = 0;
    println!("fcode doctor{}", if redact { " (redacted)" } else { "" });
    let data = data_dir();
    match std::fs::create_dir_all(&data).and_then(|()| {
        let probe = data.join(".doctor");
        std::fs::write(&probe, b"ok")?;
        std::fs::remove_file(probe)
    }) {
        Ok(()) => println!("  ✓ data dir {}", clean_path(&data)),
        Err(error) => {
            failures += 1;
            println!(
                "  ✗ data dir {}: {}",
                clean_path(&data),
                clean(&error.to_string())
            );
        }
    }
    // Issue #114: when both the platform folder and the old default folder
    // hold a journal, fcode uses the platform folder and never merges them.
    // Name both folders and state the manual steps; a printed command would
    // break with spaces and `$`, and a running daemon keeps the other folder
    // open, so none is printed.
    if let Some((used, other)) = fcode_protocol::paths::split_data_journals() {
        for line in doctor_split_journal_lines(&used, &other, redact) {
            println!("{line}");
        }
    }
    // Issue #114: plugins, skills, or a plugins.json file left in an old
    // profile-less config folder (the `~/.config/fcode` fallback, or
    // `%APPDATA%\fcode` on Windows dev and rc runs) are not read and are
    // never copied automatically; name each folder.
    for legacy in fcode_protocol::paths::unshared_plugins_dirs() {
        println!(
            "  ! plugins or skills in {} are not read; the config folder is {}",
            clean_path(&legacy),
            clean_path(&fcode_protocol::paths::config_dir())
        );
    }
    match ensure_daemon().await {
        Ok(api) => println!("  ✓ daemon {}", clean(&api.base)),
        Err(error) => {
            failures += 1;
            println!("  ✗ daemon: {}", clean(&error));
        }
    }
    match ProviderBackend::from_env() {
        Ok(provider) => {
            if let Err(error) = provider.refresh_local_providers().await {
                failures += 1;
                println!("  ✗ local provider probe: {}", clean(&error.to_string()));
            }
            let ready = provider.ready_providers();
            println!(
                "  {} credentials: {}",
                if ready.is_empty() { "!" } else { "✓" },
                if ready.is_empty() {
                    "none (run `/connect` in the TUI, `fcode providers connect <id>`, or set an API key env var)"
                        .to_string()
                } else {
                    ready.join(", ")
                }
            );
            if ready.is_empty() {
                failures += 1;
            }
        }
        Err(error) => {
            failures += 1;
            println!("  ✗ provider config: {}", clean(&error.to_string()));
        }
    }
    for name in ["fcode-daemon", "fcode-tui"] {
        let path = sibling(name);
        if path.exists() {
            println!("  ✓ {} {}", name, clean_path(&path));
        } else {
            println!("  ! {} not found next to fcode", name);
        }
    }
    if failures == 0 {
        println!("doctor: OK");
        Ok(())
    } else {
        Err(format!("doctor: {failures} check(s) failed"))
    }
}

/// Paths checked by `fcode doctor --fix`.
struct DoctorFixPaths {
    data: PathBuf,
    config: PathBuf,
    sockets: Vec<PathBuf>,
}

impl DoctorFixPaths {
    fn current() -> Self {
        let data = data_dir();
        let config = fcode_protocol::paths::config_dir();
        let sockets = {
            #[cfg(unix)]
            {
                let mut sockets = vec![data.join("ipc").join("fcode.sock")];
                let runtime = crate::ipc::default_socket_path();
                if !sockets.contains(&runtime) {
                    sockets.push(runtime);
                }
                sockets
            }
            #[cfg(not(unix))]
            {
                Vec::new()
            }
        };
        Self {
            data,
            config,
            sockets,
        }
    }
}

/// Identity of a filesystem object captured when a stale repair is planned.
/// The repair only unlinks the path while the object still matches.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StaleFileMetadata {
    len: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl StaleFileMetadata {
    fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            dev: metadata.dev(),
            #[cfg(unix)]
            ino: metadata.ino(),
        }
    }
}

/// What made a path stale at plan time, re-checked right before removal so a
/// replacement daemon that started after confirmation keeps its live state.
#[derive(Debug, Clone, PartialEq, Eq)]
enum StaleFileState {
    PidFile {
        contents: String,
        metadata: StaleFileMetadata,
    },
    #[cfg(unix)]
    Socket {
        metadata: StaleFileMetadata,
        pid_path: PathBuf,
        dead_pid_proof: bool,
    },
}

#[cfg(unix)]
fn pid_file_missing(path: &Path) -> bool {
    matches!(
        std::fs::symlink_metadata(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound
    )
}

#[cfg(unix)]
fn daemon_pid_file_proves_dead(pid_path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(pid_path) else {
        return false;
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    match trimmed.parse::<u32>() {
        Ok(pid) => pid <= 1 || !fcode_winjob::process_exists(pid),
        Err(_) => true,
    }
}

impl StaleFileState {
    fn still_stale_at(&self, path: &Path) -> bool {
        let Ok(metadata) = std::fs::symlink_metadata(path) else {
            return false;
        };
        let expected = match self {
            Self::PidFile { metadata, .. } => metadata,
            #[cfg(unix)]
            Self::Socket { metadata, .. } => metadata,
        };
        if StaleFileMetadata::from_metadata(&metadata) != *expected {
            return false;
        }
        match self {
            Self::PidFile { contents, .. } => {
                std::fs::read_to_string(path).is_ok_and(|current| current == *contents)
            }
            #[cfg(unix)]
            Self::Socket {
                pid_path,
                dead_pid_proof,
                ..
            } => {
                use std::os::unix::fs::FileTypeExt;
                metadata.file_type().is_socket()
                    && socket_has_no_listener(path, || {
                        daemon_pid_file_proves_dead(pid_path)
                            || (*dead_pid_proof && pid_file_missing(pid_path))
                    })
            }
        }
    }
}

/// Probe a Unix socket without blocking on a full accept backlog. A
/// non-blocking `connect` returning `ECONNREFUSED` proves no listener is bound
/// on Linux. On macOS XNU also returns `ECONNREFUSED` when a live listener's
/// accept queue is full, so there the probe additionally requires evidence
/// that the daemon pid is gone. `EAGAIN`/`EINPROGRESS` and every other error
/// leave the socket alone.
#[cfg(unix)]
fn socket_has_no_listener(path: &Path, dead_pid_evidence: impl FnOnce() -> bool) -> bool {
    use rustix::net::{AddressFamily, SocketAddrUnix, SocketType};

    let Ok(fd) = rustix::net::socket(AddressFamily::UNIX, SocketType::STREAM, None) else {
        return false;
    };
    if rustix::io::ioctl_fionbio(&fd, true).is_err() {
        return false;
    }
    let Ok(address) = SocketAddrUnix::new(path) else {
        return false;
    };
    let refused = matches!(
        rustix::net::connect(&fd, &address),
        Err(errno) if errno == rustix::io::Errno::CONNREFUSED
    );
    if !refused {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        dead_pid_evidence()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = dead_pid_evidence;
        true
    }
}

#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DirIdentity {
    dev: u64,
    ino: u64,
}

#[cfg(unix)]
impl DirIdentity {
    fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            dev: metadata.dev(),
            ino: metadata.ino(),
        }
    }
}

/// Set a directory to mode 0700 without requiring read permission on that
/// directory. The parent directory is opened instead, the entry is verified
/// with a no-follow `statat` (including its planned `dev`/`ino` identity when
/// one is given), and `chmodat` changes the permissions relative to the
/// verified parent. Owner-only directories such as 0300 or 0000 therefore
/// remain repairable; opening the target with `O_RDONLY` would fail with
/// EACCES before the repair runs.
#[cfg(unix)]
fn set_directory_mode_0700_nofollow(
    path: &Path,
    expected: Option<DirIdentity>,
    redact: bool,
) -> Result<RepairOutcome, String> {
    use rustix::fs::{AtFlags, FileType, Mode, OFlags};
    use rustix::io::Errno;

    let gone =
        |error: Errno| error == Errno::LOOP || error == Errno::NOTDIR || error == Errno::NOENT;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let Some(name) = path.file_name() else {
        return Err(format!(
            "cannot open {}: path has no file name",
            doctor_path_text(path, redact)
        ));
    };
    let parent_fd = match rustix::fs::open(
        parent,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::from_raw_mode(0),
    ) {
        Ok(fd) => fd,
        Err(error) if gone(error) => return Ok(RepairOutcome::Skipped),
        Err(error) => {
            return Err(format!(
                "cannot open {}: {error}",
                doctor_path_text(path, redact)
            ));
        }
    };
    let stat = match rustix::fs::statat(&parent_fd, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(error) if gone(error) => return Ok(RepairOutcome::Skipped),
        Err(error) => {
            return Err(format!(
                "cannot inspect {}: {error}",
                doctor_path_text(path, redact)
            ));
        }
    };
    if !FileType::from_raw_mode(stat.st_mode).is_dir() {
        return Ok(RepairOutcome::Skipped);
    }
    if let Some(expected) = expected {
        let actual = DirIdentity {
            dev: stat.st_dev as u64,
            ino: stat.st_ino as u64,
        };
        if actual != expected {
            return Ok(RepairOutcome::Skipped);
        }
    }
    match rustix::fs::chmodat(
        &parent_fd,
        name,
        Mode::from_raw_mode(0o700),
        AtFlags::empty(),
    ) {
        Ok(()) => Ok(RepairOutcome::Applied),
        Err(error) if gone(error) => Ok(RepairOutcome::Skipped),
        Err(error) => Err(format!(
            "cannot set permissions on {}: {error}",
            doctor_path_text(path, redact)
        )),
    }
}

/// Result of applying one planned repair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RepairOutcome {
    Applied,
    Skipped,
}

/// One safe, deterministic repair proposed by `fcode doctor --fix`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DoctorRepair {
    CreateDir(PathBuf),
    #[cfg(unix)]
    SetDirMode0700 {
        path: PathBuf,
        identity: DirIdentity,
    },
    RemoveStaleFile {
        path: PathBuf,
        reason: String,
        state: StaleFileState,
    },
}

impl DoctorRepair {
    fn path(&self) -> &Path {
        match self {
            Self::CreateDir(path) => path,
            #[cfg(unix)]
            Self::SetDirMode0700 { path, .. } => path,
            Self::RemoveStaleFile { path, .. } => path,
        }
    }

    fn describe(&self, redact: bool) -> String {
        let path = doctor_path_text(self.path(), redact);
        match self {
            Self::CreateDir(_) => format!("  + create directory {path}"),
            #[cfg(unix)]
            Self::SetDirMode0700 { .. } => {
                format!("  ~ set directory permissions to 0700 on {path}")
            }
            Self::RemoveStaleFile { reason, .. } => {
                format!("  - remove stale file {path} ({reason})")
            }
        }
    }

    fn json(&self, redact: bool) -> Value {
        let path = doctor_path_text(self.path(), redact);
        match self {
            Self::CreateDir(_) => json!({
                "action": "create_dir",
                "path": path,
            }),
            #[cfg(unix)]
            Self::SetDirMode0700 { .. } => json!({
                "action": "set_mode_0700",
                "path": path,
            }),
            Self::RemoveStaleFile { reason, .. } => json!({
                "action": "remove_stale_file",
                "path": path,
                "reason": reason,
            }),
        }
    }

    fn apply(&self, redact: bool) -> Result<RepairOutcome, String> {
        match self {
            Self::CreateDir(path) => {
                match std::fs::symlink_metadata(path) {
                    Ok(_) => return Ok(RepairOutcome::Skipped),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(format!(
                            "cannot inspect {}: {error}",
                            doctor_path_text(path, redact)
                        ));
                    }
                }
                let mut builder = std::fs::DirBuilder::new();
                builder.recursive(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    builder.mode(0o700);
                }
                match builder.create(path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        if std::fs::symlink_metadata(path).is_ok() {
                            return Ok(RepairOutcome::Skipped);
                        }
                        return Err(format!(
                            "cannot create {}: {error}",
                            doctor_path_text(path, redact)
                        ));
                    }
                    Err(error) => {
                        return Err(format!(
                            "cannot create {}: {error}",
                            doctor_path_text(path, redact)
                        ));
                    }
                }
                #[cfg(unix)]
                {
                    set_directory_mode_0700_nofollow(path, None, redact)
                }
                #[cfg(not(unix))]
                {
                    Ok(RepairOutcome::Applied)
                }
            }
            #[cfg(unix)]
            Self::SetDirMode0700 { path, identity } => {
                set_directory_mode_0700_nofollow(path, Some(*identity), redact)
            }
            Self::RemoveStaleFile { path, state, .. } => {
                if !state.still_stale_at(path) {
                    return Ok(RepairOutcome::Skipped);
                }
                match std::fs::remove_file(path) {
                    Ok(()) => Ok(RepairOutcome::Applied),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        Ok(RepairOutcome::Skipped)
                    }
                    Err(error) => Err(format!(
                        "cannot remove {}: {error}",
                        doctor_path_text(path, redact)
                    )),
                }
            }
        }
    }
}

/// Repairs and non-destructive notes for one `fcode doctor --fix` run.
#[derive(Debug, Default)]
struct DoctorFixPlan {
    repairs: Vec<DoctorRepair>,
    notes: Vec<String>,
}

fn plan_private_dir(path: &Path, repairs: &mut Vec<DoctorRepair>) {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = metadata.permissions().mode() & 0o777;
                if mode != 0o700 {
                    repairs.push(DoctorRepair::SetDirMode0700 {
                        path: path.to_path_buf(),
                        identity: DirIdentity::from_metadata(&metadata),
                    });
                }
            }
            #[cfg(not(unix))]
            let _ = metadata;
        }
        Ok(_) => {
            // A file or symlink where a directory belongs needs an operator
            // decision; diagnostics still report the failed check.
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            repairs.push(DoctorRepair::CreateDir(path.to_path_buf()));
        }
        Err(_) => {
            // An unreadable path is not mutated; diagnostics report it.
        }
    }
}

#[cfg(unix)]
fn plan_stale_socket(
    path: &Path,
    pid_path: &Path,
    dead_pid_proof: bool,
    repairs: &mut Vec<DoctorRepair>,
) {
    use std::os::unix::fs::FileTypeExt;

    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if !metadata.file_type().is_socket() {
        return;
    }
    if socket_has_no_listener(path, || dead_pid_proof) {
        repairs.push(DoctorRepair::RemoveStaleFile {
            path: path.to_path_buf(),
            reason: "socket has no listener".to_string(),
            state: StaleFileState::Socket {
                metadata: StaleFileMetadata::from_metadata(&metadata),
                pid_path: pid_path.to_path_buf(),
                dead_pid_proof,
            },
        });
    }
}

#[cfg(not(unix))]
fn plan_stale_socket(
    _path: &Path,
    _pid_path: &Path,
    _dead_pid_proof: bool,
    _repairs: &mut Vec<DoctorRepair>,
) {
}

fn plan_stale_pid_file(
    path: &Path,
    contents: &str,
    reason: String,
    repairs: &mut Vec<DoctorRepair>,
) {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    repairs.push(DoctorRepair::RemoveStaleFile {
        path: path.to_path_buf(),
        reason,
        state: StaleFileState::PidFile {
            contents: contents.to_string(),
            metadata: StaleFileMetadata::from_metadata(&metadata),
        },
    });
}

fn plan_doctor_fixes(paths: &DoctorFixPaths, process_alive: &dyn Fn(u32) -> bool) -> DoctorFixPlan {
    let mut plan = DoctorFixPlan::default();
    plan_private_dir(&paths.data, &mut plan.repairs);
    plan_private_dir(&paths.config, &mut plan.repairs);

    let mut daemon_alive = false;
    let mut daemon_pid_dead = false;
    let pid_path = paths.data.join("daemon.pid");
    match std::fs::read_to_string(&pid_path) {
        Ok(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                plan_stale_pid_file(
                    &pid_path,
                    &text,
                    "empty daemon pid file".to_string(),
                    &mut plan.repairs,
                );
                daemon_pid_dead = true;
            } else if let Ok(pid) = trimmed.parse::<u32>() {
                if pid <= 1 {
                    plan_stale_pid_file(
                        &pid_path,
                        &text,
                        format!("invalid daemon pid {pid}"),
                        &mut plan.repairs,
                    );
                    daemon_pid_dead = true;
                } else if process_alive(pid) {
                    daemon_alive = true;
                } else {
                    plan_stale_pid_file(
                        &pid_path,
                        &text,
                        format!("daemon process {pid} is not running"),
                        &mut plan.repairs,
                    );
                    daemon_pid_dead = true;
                }
            } else {
                plan_stale_pid_file(
                    &pid_path,
                    &text,
                    "daemon pid file does not contain a pid".to_string(),
                    &mut plan.repairs,
                );
                daemon_pid_dead = true;
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {}
    }
    if !daemon_alive {
        for socket in &paths.sockets {
            plan_stale_socket(socket, &pid_path, daemon_pid_dead, &mut plan.repairs);
        }
    }
    plan
}

fn path_entry_matches(entry: &Path, expected: &Path) -> bool {
    let entry = entry.to_string_lossy();
    let expected = expected.to_string_lossy();
    let entry = entry.trim_end_matches(['/', '\\']);
    let expected = expected.trim_end_matches(['/', '\\']);
    if cfg!(windows) {
        entry
            .replace('\\', "/")
            .eq_ignore_ascii_case(&expected.replace('\\', "/"))
    } else {
        entry == expected
    }
}

fn missing_path_note(
    bin: &Path,
    path_env: Option<&std::ffi::OsStr>,
    redact: bool,
    hint: impl FnOnce(&str) -> String,
) -> Option<String> {
    let path_env = path_env?;
    if std::env::split_paths(path_env).any(|entry| path_entry_matches(&entry, bin)) {
        return None;
    }
    let bin_text = doctor_path_text(bin, redact);
    Some(format!(
        "  ! {} is not on PATH; {}",
        bin_text,
        hint(&bin_text)
    ))
}

#[cfg(unix)]
fn doctor_path_note(
    home: Option<&Path>,
    path_env: Option<&std::ffi::OsStr>,
    redact: bool,
) -> Option<String> {
    let home = home?;
    let bin = home.join(".local").join("bin");
    missing_path_note(&bin, path_env, redact, |_| {
        "add it in your shell profile, for example: export PATH=\"$HOME/.local/bin:$PATH\""
            .to_string()
    })
}

#[cfg(windows)]
fn doctor_path_note(
    home: Option<&Path>,
    path_env: Option<&std::ffi::OsStr>,
    redact: bool,
) -> Option<String> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|home| home.join("AppData").join("Local")))?;
    let bin = local_app_data.join("fcode").join("bin");
    missing_path_note(&bin, path_env, redact, |bin_text| {
        format!("add it in PowerShell, for example: $env:Path = \"{bin_text};$env:Path\"")
    })
}

#[cfg(not(any(unix, windows)))]
fn doctor_path_note(
    _home: Option<&Path>,
    _path_env: Option<&std::ffi::OsStr>,
    _redact: bool,
) -> Option<String> {
    None
}

#[derive(Debug, Clone, Copy)]
struct DoctorFixOptions {
    redact: bool,
    yes: bool,
    json: bool,
    interactive: bool,
}

fn confirm_doctor_fix(
    options: DoctorFixOptions,
    input: &mut dyn std::io::BufRead,
    prompt_out: &mut dyn Write,
) -> Result<(), String> {
    if options.yes {
        return Ok(());
    }
    if !options.interactive {
        return Err(
            "doctor --fix needs an interactive terminal for confirmation; re-run with --yes to apply non-interactively"
                .to_string(),
        );
    }
    write!(prompt_out, "Apply these fixes? [y/N] ").map_err(|error| error.to_string())?;
    prompt_out.flush().map_err(|error| error.to_string())?;
    let mut line = String::new();
    let read = input
        .read_line(&mut line)
        .map_err(|error| error.to_string())?;
    if read > 0 && matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        Ok(())
    } else {
        Err("doctor --fix was not confirmed; no changes were made".to_string())
    }
}

fn execute_doctor_fix(
    plan: &DoctorFixPlan,
    options: DoctorFixOptions,
    input: &mut dyn std::io::BufRead,
    out: &mut dyn Write,
    prompt_out: &mut dyn Write,
) -> Result<(), String> {
    let describe = |repair: &DoctorRepair| repair.describe(options.redact);
    if plan.repairs.is_empty() {
        if options.json {
            let payload = json!({
                "ok": true,
                "fix": true,
                "changed": false,
                "nothing_to_fix": true,
                "repairs": [],
                "applied": [],
                "skipped": [],
                "failed": [],
                "notes": &plan.notes,
            });
            writeln!(
                out,
                "{}",
                serde_json::to_string_pretty(&payload).map_err(|error| error.to_string())?
            )
            .map_err(|error| error.to_string())?;
        } else {
            writeln!(
                out,
                "fcode doctor --fix{}",
                if options.redact { " (redacted)" } else { "" }
            )
            .map_err(|error| error.to_string())?;
            for note in &plan.notes {
                writeln!(out, "{note}").map_err(|error| error.to_string())?;
            }
            writeln!(out, "doctor: nothing to fix").map_err(|error| error.to_string())?;
        }
        return Ok(());
    }

    if options.json {
        for repair in &plan.repairs {
            writeln!(prompt_out, "{}", describe(repair)).map_err(|error| error.to_string())?;
        }
        for note in &plan.notes {
            writeln!(prompt_out, "{note}").map_err(|error| error.to_string())?;
        }
    } else {
        writeln!(
            out,
            "fcode doctor --fix{}",
            if options.redact { " (redacted)" } else { "" }
        )
        .map_err(|error| error.to_string())?;
        for repair in &plan.repairs {
            writeln!(out, "{}", describe(repair)).map_err(|error| error.to_string())?;
        }
        for note in &plan.notes {
            writeln!(out, "{note}").map_err(|error| error.to_string())?;
        }
    }
    out.flush().map_err(|error| error.to_string())?;
    confirm_doctor_fix(options, input, if options.json { prompt_out } else { out })?;

    let mut applied: Vec<&DoctorRepair> = Vec::new();
    let mut skipped: Vec<&DoctorRepair> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for repair in &plan.repairs {
        match repair.apply(options.redact) {
            Ok(RepairOutcome::Applied) => applied.push(repair),
            Ok(RepairOutcome::Skipped) => skipped.push(repair),
            Err(error) => {
                let error = if options.redact {
                    redact_text_with_home(&error, fcode_protocol::paths::home_dir_env().as_deref())
                } else {
                    error
                };
                failed.push(format!("{}: {error}", describe(repair).trim_start()));
            }
        }
    }
    if options.json {
        let payload = json!({
            "ok": failed.is_empty(),
            "fix": true,
            "changed": !applied.is_empty(),
            "nothing_to_fix": false,
            "repairs": plan.repairs.iter().map(|repair| repair.json(options.redact)).collect::<Vec<_>>(),
            "applied": applied.iter().map(|repair| repair.json(options.redact)).collect::<Vec<_>>(),
            "skipped": skipped.iter().map(|repair| repair.json(options.redact)).collect::<Vec<_>>(),
            "failed": &failed,
            "notes": &plan.notes,
        });
        writeln!(
            out,
            "{}",
            serde_json::to_string_pretty(&payload).map_err(|error| error.to_string())?
        )
        .map_err(|error| error.to_string())?;
    } else {
        for repair in &skipped {
            writeln!(out, "  = skipped {}", describe(repair).trim_start())
                .map_err(|error| error.to_string())?;
        }
        for failure in &failed {
            writeln!(out, "  x {failure}").map_err(|error| error.to_string())?;
        }
        if failed.is_empty() {
            if skipped.is_empty() {
                writeln!(out, "doctor: fixed {} item(s)", applied.len())
                    .map_err(|error| error.to_string())?;
            } else {
                writeln!(
                    out,
                    "doctor: fixed {} item(s), skipped {} item(s)",
                    applied.len(),
                    skipped.len()
                )
                .map_err(|error| error.to_string())?;
            }
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("doctor --fix: {} repair(s) failed", failed.len()))
    }
}

fn cmd_doctor_fix(redact: bool, yes: bool, json: bool) -> Result<(), String> {
    let paths = DoctorFixPaths::current();
    let mut plan = plan_doctor_fixes(&paths, &fcode_winjob::process_exists);
    let home = fcode_protocol::paths::home_dir_env();
    if let Some(note) =
        doctor_path_note(home.as_deref(), std::env::var_os("PATH").as_deref(), redact)
    {
        plan.notes.push(note);
    }
    let options = DoctorFixOptions {
        redact,
        yes,
        json,
        interactive: providers::stdin_is_interactive(),
    };
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let stderr = std::io::stderr();
    let mut prompt_out = stderr.lock();
    execute_doctor_fix(&plan, options, &mut input, &mut out, &mut prompt_out)
}

pub(super) fn run_acp(mut args: Vec<String>) -> Result<(), String> {
    let mut protocol = fcode_acp::AcpProtocol::V1;
    let mut setup = false;
    let mut iter = args.drain(..);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--protocol" => {
                let value = iter.next().ok_or("--protocol requires 1 or 2")?;
                protocol = value.parse()?;
            }
            "--setup" => setup = true,
            other => return Err(format!("unknown acp option `{other}`")),
        }
    }
    if setup && !providers::stdin_is_interactive() {
        return Err(
            "fcode acp --setup requires an interactive terminal; run `fcode providers connect <id>` (or `fcode providers connect <id> --key-env <ENV>`) and restart the ACP client"
                .to_string(),
        );
    }
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    if setup {
        return runtime.block_on(providers::cmd_provider_setup());
    }
    let data = data_dir();
    std::fs::create_dir_all(&data).map_err(|error| error.to_string())?;
    let backend = ProviderBackend::from_env().map_err(|error| error.to_string())?;
    runtime
        .block_on(backend.refresh_local_providers())
        .map_err(|error| error.to_string())?;
    let model = std::env::var("FCODE_MODEL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| (!DEFAULT_MODEL.trim().is_empty()).then(|| DEFAULT_MODEL.to_string()))
        .or_else(|| local_first_ready_route(&backend));
    let executor: std::sync::Arc<dyn fcode_acp::PromptExecutor> = if let Some(model) = model {
        let mcp = crate::McpSessionRegistry::new();
        let backend = backend.with_mcp(std::sync::Arc::clone(&mcp));
        let permissions = std::sync::Arc::new(crate::permission::PermissionRegistry::new());
        let plugins = std::sync::Arc::new(std::sync::RwLock::new(
            crate::plugins_api::discover_and_load_runtime(),
        ));
        let dispatcher = WorkspaceDispatcher::new()
            .with_permissions(std::sync::Arc::clone(&permissions))
            .with_plugins(plugins)
            .with_mcp(std::sync::Arc::clone(&mcp));
        let approval_gate: std::sync::Arc<dyn fcode_core::ApprovalGate> =
            std::sync::Arc::new(crate::acp_executor::HeadlessApprovalGate::new(
                std::sync::Arc::clone(&permissions),
                Some(std::sync::Arc::clone(&mcp)),
            ));
        let engine = SessionEngine::open_with_parts(
            data.join("fcode-acp.sqlite3"),
            std::sync::Arc::new(backend),
            Some(std::sync::Arc::new(dispatcher)),
            Some(approval_gate),
        )
        .map_err(|error| error.to_string())?;
        let environments = std::sync::Arc::new(crate::environments::EnvironmentRegistry::new());
        let engine_for_check = engine.clone();
        let env_for_check = std::sync::Arc::clone(&environments);
        runtime.block_on(async {
            std::sync::Arc::new(
                EngineAcpExecutor::new(engine, model)
                    .with_mcp(mcp)
                    .with_permissions(permissions)
                    .with_prompt_admission(std::sync::Arc::new(move |session_id| {
                        if engine_for_check.session_is_remote(session_id)
                            && env_for_check.explicit_for_session(session_id).is_none()
                        {
                            return Err(fcode_core::CoreError::EnvironmentRebindRequired(
                                session_id,
                            ));
                        }
                        Ok(())
                    })),
            )
        })
    } else {
        eprintln!(
            "fcode acp: no usable model configured; prompts return AUTH_REQUIRED until `fcode acp --setup` connects a provider"
        );
        std::sync::Arc::new(fcode_acp::UnconfiguredExecutor)
    };
    runtime
        .block_on(fcode_acp::serve_stdio(protocol, executor))
        .map_err(|error| error.to_string())
}

/// First ready `provider/model` chat route for standalone hosts (ACP) that
/// have no daemon to ask, mirroring the daemon catalog order: built-in
/// allowlist first, then custom providers.
fn local_first_ready_route(backend: &ProviderBackend) -> Option<String> {
    let ready = backend.ready_providers();
    let routes = backend.custom_routes();
    select_first_ready_route(&ready, &routes)
}

fn select_first_ready_route(ready: &[String], routes: &[String]) -> Option<String> {
    if let Ok(catalog) = ProviderCatalog::builtin() {
        for entry in catalog.entries() {
            if !ready.iter().any(|id| id == entry.provider.as_str()) {
                continue;
            }
            if let Some(model) = entry
                .models
                .iter()
                .find(|model| model.capability == fcode_provider::ModelCapability::Chat)
            {
                return Some(format!("{}/{}", entry.provider.as_str(), model.model));
            }
        }
    }
    routes.iter().find_map(|route| {
        route
            .split_once('/')
            .filter(|(name, _)| ready.iter().any(|id| id == name))
            .map(|_| route.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct OfflineTransport;

    #[async_trait::async_trait]
    impl fcode_provider::HttpTransport for OfflineTransport {
        async fn send(
            &self,
            _request: fcode_provider::HttpRequest,
        ) -> Result<fcode_provider::HttpResponse, fcode_provider::ProviderError> {
            Err(fcode_provider::ProviderError::Transport(
                "offline test transport".to_string(),
            ))
        }
    }

    #[test]
    fn local_keyless_model_is_a_usable_acp_route() {
        let mut backend = ProviderBackend::new(std::sync::Arc::new(OfflineTransport));
        backend
            .with_custom_endpoint(
                "lmstudio",
                "http://127.0.0.1:1234/v1",
                None,
                fcode_provider::WireKind::OpenAiChat,
                vec!["local-model".to_string()],
                Vec::new(),
            )
            .expect("local provider");
        assert_eq!(
            select_first_ready_route(&["lmstudio".to_string()], &backend.custom_routes())
                .as_deref(),
            Some("lmstudio/local-model")
        );
    }

    #[test]
    fn keyed_builtin_provider_is_selected_without_custom_routes() {
        let catalog = ProviderCatalog::builtin().expect("builtin catalog");
        let expected = catalog
            .entries()
            .iter()
            .find(|entry| entry.provider.as_str() == "vultr")
            .and_then(|entry| {
                entry
                    .models
                    .iter()
                    .find(|model| model.capability == fcode_provider::ModelCapability::Chat)
            })
            .map(|model| format!("vultr/{}", model.model))
            .expect("builtin vultr chat model");
        // A built-in provider whose env key counts as configured must select
        // its catalog chat route even when no custom route exists.
        let backend = ProviderBackend::new(std::sync::Arc::new(OfflineTransport))
            .with_key("VULTR_INFERENCE_API_KEY", "test-key");
        assert_eq!(
            local_first_ready_route(&backend).as_deref(),
            Some(expected.as_str())
        );
    }

    fn split_lines(redact: bool) -> String {
        doctor_split_journal_lines(
            std::path::Path::new("/home/user/.local/share/fcode"),
            std::path::Path::new("/home/user/My Documents/fcode"),
            redact,
        )
        .join("\n")
    }

    #[test]
    fn doctor_split_journal_lines_name_both_folders_and_print_no_command() {
        let text = split_lines(false);
        assert!(text.contains("/home/user/.local/share/fcode"), "{text}");
        assert!(text.contains("/home/user/My Documents/fcode"), "{text}");
        assert!(text.contains("end fcode and its daemon"), "{text}");
        assert!(
            !text.contains("FCODE_DATA_DIR="),
            "no shell command: {text}"
        );
        assert!(!text.contains('$'), "no shell syntax: {text}");
    }

    #[test]
    fn redacted_doctor_paths_hide_a_non_standard_home() {
        // The scrubber only knows `/home/…`, `/Users/…` and
        // `<drive>:\Users\…`; a home outside those rules must still leave
        // no account name behind (review thread on #114).
        let home = std::path::Path::new("/srv/people/alice");
        assert_eq!(
            redact_text_with_home("/srv/people/alice/.local/share/fcode", Some(home)),
            "<HOME>/.local/share/fcode"
        );
        assert_eq!(
            redact_text_with_home(
                r"C:\Profiles\alice\AppData\Local\fcode",
                Some(std::path::Path::new(r"C:\Profiles\alice"))
            ),
            r"<HOME>\AppData\Local\fcode"
        );
        // A similar folder whose name only starts like the home keeps its
        // segments, and a path without a known home reaches the scrubber
        // unchanged.
        assert_eq!(
            redact_text_with_home("/srv/people/alice2/fcode", Some(home)),
            "/srv/people/alice2/fcode"
        );
        assert_eq!(
            redact_text_with_home("/srv/people/alice/fcode", None),
            "/srv/people/alice/fcode"
        );
        // Sentence text from the daemon timeout error names daemon.log under
        // the data folder, so the home is not at a text edge.
        assert_eq!(
            redact_text_with_home(
                "daemon did not become healthy; see /srv/people/alice/.local/share/fcode/daemon.log",
                Some(home)
            ),
            "daemon did not become healthy; see <HOME>/.local/share/fcode/daemon.log"
        );
        assert_eq!(
            redact_text_with_home(
                r"daemon did not become healthy; see C:\Profiles\alice\AppData\Local\fcode\daemon.log",
                Some(std::path::Path::new(r"C:\Profiles\alice"))
            ),
            r"daemon did not become healthy; see <HOME>\AppData\Local\fcode\daemon.log"
        );
    }

    #[test]
    fn doctor_path_text_hides_the_resolver_home_of_this_process() {
        // The production wiring: `doctor_path_text` reads the resolver's own
        // home, so every doctor path under it loses the account name.
        let Some(home) = fcode_protocol::paths::home_dir_env() else {
            return; // No home known on this host: nothing to hide.
        };
        let home_text = home.display().to_string();
        if home_text.len() < 2 {
            return; // A bare root holds no account name to hide.
        }
        let text = doctor_path_text(&home.join(".local").join("share").join("fcode"), true);
        assert!(!text.contains(&home_text), "home leaked: {text}");
        assert!(
            text.contains("<HOME>") || text.contains("<USER>"),
            "no placeholder: {text}"
        );
    }

    #[test]
    fn doctor_split_journal_lines_with_redact_leave_no_home_path() {
        let text = split_lines(true);
        assert!(!text.contains("/home/user"), "home path leaked: {text}");
        assert!(
            text.contains("<HOME>") || text.contains("<USER>"),
            "redaction placeholder missing: {text}"
        );
        assert!(
            text.contains("FCODE_DATA_DIR"),
            "the environment variable must still be named: {text}"
        );
    }

    fn doctor_test_private_dir(path: &Path) {
        std::fs::create_dir_all(path).expect("create test dir");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
                .expect("set test dir mode");
        }
    }

    fn doctor_test_paths(root: &Path, sockets: Vec<PathBuf>) -> DoctorFixPaths {
        DoctorFixPaths {
            data: root.join("data"),
            config: root.join("config"),
            sockets,
        }
    }

    fn doctor_test_run_fix(
        plan: &DoctorFixPlan,
        options: DoctorFixOptions,
        input: &str,
    ) -> (Result<(), String>, String, String) {
        let mut reader = std::io::Cursor::new(input.as_bytes());
        let mut out = Vec::new();
        let mut prompt_out = Vec::new();
        let result = execute_doctor_fix(plan, options, &mut reader, &mut out, &mut prompt_out);
        (
            result,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&prompt_out).into_owned(),
        )
    }

    #[test]
    fn doctor_fix_reports_nothing_to_do_without_writing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let paths = doctor_test_paths(root, vec![root.join("run").join("daemon.sock")]);
        doctor_test_private_dir(&paths.data);
        doctor_test_private_dir(&paths.config);

        let plan = plan_doctor_fixes(&paths, &|_| false);
        assert!(plan.repairs.is_empty(), "{:?}", plan.repairs);

        let options = DoctorFixOptions {
            redact: false,
            yes: false,
            json: false,
            interactive: false,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "");
        result.expect("nothing to fix succeeds without --yes");
        assert!(stdout.contains("nothing to fix"), "{stdout}");
        assert_eq!(std::fs::read_dir(&paths.data).expect("data").count(), 0);
        assert_eq!(std::fs::read_dir(&paths.config).expect("config").count(), 0);
        assert!(!paths.data.join("daemon.pid").exists());

        let json_options = DoctorFixOptions {
            json: true,
            ..options
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, json_options, "");
        result.expect("json nothing to fix");
        let payload: Value = serde_json::from_str(&stdout).expect("json payload");
        assert_eq!(payload["ok"], json!(true));
        assert_eq!(payload["changed"], json!(false));
        assert_eq!(payload["nothing_to_fix"], json!(true));
        assert!(payload["repairs"].as_array().is_some_and(Vec::is_empty));
    }

    #[test]
    fn doctor_fix_declining_or_eof_writes_nothing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let paths = doctor_test_paths(root, Vec::new());
        doctor_test_private_dir(&paths.data);
        std::fs::write(paths.data.join("daemon.pid"), "424242").expect("write pid");
        let plan = plan_doctor_fixes(&paths, &|_| false);
        assert!(!plan.repairs.is_empty());

        let options = DoctorFixOptions {
            redact: false,
            yes: false,
            json: false,
            interactive: true,
        };
        for answer in ["n\n", "", "maybe\n"] {
            let (result, stdout, _) = doctor_test_run_fix(&plan, options, answer);
            assert!(result.is_err(), "answer {answer:?} must decline");
            assert!(
                result.unwrap_err().contains("not confirmed"),
                "decline message"
            );
            assert!(stdout.contains("[y/N]"), "{stdout}");
            assert!(!paths.config.exists(), "config must not be created");
            assert!(
                paths.data.join("daemon.pid").exists(),
                "pid file must survive decline"
            );
        }
    }

    #[test]
    fn doctor_fix_accepts_interactive_yes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let paths = doctor_test_paths(root, Vec::new());
        doctor_test_private_dir(&paths.data);
        let plan = plan_doctor_fixes(&paths, &|_| false);
        let options = DoctorFixOptions {
            redact: false,
            yes: false,
            json: false,
            interactive: true,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "yes\n");
        result.expect("interactive yes applies");
        assert!(stdout.contains("[y/N]"), "{stdout}");
        assert!(paths.config.is_dir(), "config directory created");
        assert!(plan_doctor_fixes(&paths, &|_| false).repairs.is_empty());
    }

    #[test]
    fn doctor_fix_non_tty_without_yes_never_writes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let paths = doctor_test_paths(root, Vec::new());
        doctor_test_private_dir(&paths.data);
        let plan = plan_doctor_fixes(&paths, &|_| false);
        assert!(!plan.repairs.is_empty());

        let options = DoctorFixOptions {
            redact: false,
            yes: false,
            json: false,
            interactive: false,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "y\n");
        let error = result.expect_err("non-tty without --yes must fail");
        assert!(error.contains("interactive terminal"), "{error}");
        assert!(error.contains("--yes"), "{error}");
        assert!(!stdout.contains("Apply these fixes"), "{stdout}");
        assert!(!paths.config.exists(), "config must not be created");
    }

    #[test]
    fn doctor_fix_yes_applies_safe_repairs_and_is_idempotent() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let paths = doctor_test_paths(root, Vec::new());
        doctor_test_private_dir(&paths.data);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&paths.data, std::fs::Permissions::from_mode(0o755))
                .expect("widen data mode");
        }
        std::fs::write(paths.data.join("daemon.pid"), "424242").expect("write pid");

        let plan = plan_doctor_fixes(&paths, &|_| false);
        #[cfg(unix)]
        assert_eq!(plan.repairs.len(), 3, "{:?}", plan.repairs);
        #[cfg(not(unix))]
        assert_eq!(plan.repairs.len(), 2, "{:?}", plan.repairs);
        assert!(!paths.config.is_dir());

        let options = DoctorFixOptions {
            redact: false,
            yes: true,
            json: true,
            interactive: false,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "");
        result.expect("apply repairs");
        let payload: Value = serde_json::from_str(&stdout).expect("json payload");
        assert_eq!(payload["ok"], json!(true));
        assert_eq!(payload["changed"], json!(true));
        assert_eq!(
            payload["applied"].as_array().expect("applied array").len(),
            plan.repairs.len()
        );
        assert!(paths.config.is_dir());
        assert!(!paths.data.join("daemon.pid").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let data_mode = std::fs::metadata(&paths.data)
                .expect("data metadata")
                .permissions()
                .mode()
                & 0o777;
            let config_mode = std::fs::metadata(&paths.config)
                .expect("config metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(data_mode, 0o700);
            assert_eq!(config_mode, 0o700);
        }

        let second = plan_doctor_fixes(&paths, &|_| false);
        assert!(second.repairs.is_empty(), "{:?}", second.repairs);
        let (result, stdout, _) = doctor_test_run_fix(
            &second,
            DoctorFixOptions {
                json: false,
                ..options
            },
            "",
        );
        result.expect("second run is clean");
        assert!(stdout.contains("nothing to fix"), "{stdout}");
    }

    #[cfg(unix)]
    #[test]
    fn doctor_fix_skips_directory_replaced_by_symlink_before_apply() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let paths = doctor_test_paths(root, Vec::new());
        doctor_test_private_dir(&paths.data);
        doctor_test_private_dir(&paths.config);
        std::fs::set_permissions(&paths.data, std::fs::Permissions::from_mode(0o755))
            .expect("widen data mode");

        let plan = plan_doctor_fixes(&paths, &|_| false);
        assert_eq!(plan.repairs.len(), 1, "{:?}", plan.repairs);

        let target = root.join("target");
        std::fs::create_dir(&target).expect("target dir");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
            .expect("target mode");
        std::fs::remove_dir(&paths.data).expect("remove planned dir");
        symlink(&target, &paths.data).expect("replace with symlink");

        let options = DoctorFixOptions {
            redact: false,
            yes: true,
            json: true,
            interactive: false,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "");
        result.expect("replaced directory must not fail the run");
        assert!(
            std::fs::symlink_metadata(&paths.data)
                .expect("data symlink metadata")
                .file_type()
                .is_symlink(),
            "symlink must survive"
        );
        let target_mode = std::fs::metadata(&target)
            .expect("target metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(target_mode, 0o755, "symlink target mode must not change");
        let payload: Value = serde_json::from_str(&stdout).expect("json payload");
        assert_eq!(payload["ok"], json!(true));
        assert_eq!(payload["changed"], json!(false));
        assert!(payload["applied"].as_array().is_some_and(Vec::is_empty));
        assert_eq!(
            payload["skipped"].as_array().expect("skipped array").len(),
            1
        );
    }

    #[cfg(unix)]
    #[test]
    fn doctor_fix_skips_directory_replaced_by_other_directory_before_apply() {
        use std::os::unix::fs::PermissionsExt;

        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let paths = doctor_test_paths(root, Vec::new());
        doctor_test_private_dir(&paths.data);
        doctor_test_private_dir(&paths.config);
        std::fs::set_permissions(&paths.data, std::fs::Permissions::from_mode(0o755))
            .expect("widen data mode");

        let plan = plan_doctor_fixes(&paths, &|_| false);
        assert_eq!(plan.repairs.len(), 1, "{:?}", plan.repairs);

        let replacement = root.join("replacement");
        std::fs::create_dir(&replacement).expect("replacement dir");
        std::fs::set_permissions(&replacement, std::fs::Permissions::from_mode(0o755))
            .expect("replacement mode");
        std::fs::remove_dir(&paths.data).expect("remove planned dir");
        std::fs::rename(&replacement, &paths.data).expect("move replacement into place");

        let options = DoctorFixOptions {
            redact: false,
            yes: true,
            json: true,
            interactive: false,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "");
        result.expect("replaced directory must not fail the run");
        let mode = std::fs::metadata(&paths.data)
            .expect("data metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o755, "replacement directory mode must not change");
        let payload: Value = serde_json::from_str(&stdout).expect("json payload");
        assert_eq!(payload["ok"], json!(true));
        assert_eq!(payload["changed"], json!(false));
        assert_eq!(
            payload["skipped"].as_array().expect("skipped array").len(),
            1
        );
    }

    #[cfg(unix)]
    #[test]
    fn doctor_fix_create_dir_skips_trailing_symlink_before_apply() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let paths = doctor_test_paths(root, Vec::new());
        doctor_test_private_dir(&paths.data);
        let plan = plan_doctor_fixes(&paths, &|_| false);
        assert_eq!(plan.repairs.len(), 1, "{:?}", plan.repairs);

        let target = root.join("target");
        std::fs::create_dir(&target).expect("target dir");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
            .expect("target mode");
        symlink(&target, &paths.config).expect("symlink at planned config path");

        let options = DoctorFixOptions {
            redact: false,
            yes: true,
            json: true,
            interactive: false,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "");
        result.expect("trailing symlink must not fail the run");
        assert!(
            std::fs::symlink_metadata(&paths.config)
                .expect("config symlink metadata")
                .file_type()
                .is_symlink(),
            "symlink must survive"
        );
        let target_mode = std::fs::metadata(&target)
            .expect("target metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(target_mode, 0o755, "symlink target mode must not change");
        let payload: Value = serde_json::from_str(&stdout).expect("json payload");
        assert_eq!(payload["ok"], json!(true));
        assert_eq!(payload["changed"], json!(false));
        assert_eq!(
            payload["skipped"].as_array().expect("skipped array").len(),
            1
        );
    }

    #[test]
    fn doctor_fix_preserves_live_daemon_pid_and_socket() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let paths = doctor_test_paths(root, vec![root.join("run").join("daemon.sock")]);
        doctor_test_private_dir(&paths.data);
        doctor_test_private_dir(&paths.config);
        std::fs::write(paths.data.join("daemon.pid"), "424242").expect("write pid");

        let plan = plan_doctor_fixes(&paths, &|pid| pid == 424242);
        assert!(plan.repairs.is_empty(), "{:?}", plan.repairs);
        assert!(paths.data.join("daemon.pid").exists());
    }

    #[test]
    fn doctor_fix_keeps_pid_file_replaced_by_live_daemon_before_apply() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let paths = doctor_test_paths(root, Vec::new());
        doctor_test_private_dir(&paths.data);
        doctor_test_private_dir(&paths.config);
        let pid_path = paths.data.join("daemon.pid");
        std::fs::write(&pid_path, "424242").expect("write stale pid");

        let plan = plan_doctor_fixes(&paths, &|_| false);
        assert_eq!(plan.repairs.len(), 1, "{:?}", plan.repairs);

        // A replacement daemon starts after planning and replaces the stale
        // PID file before the user confirms the repair.
        std::fs::remove_file(&pid_path).expect("remove stale pid");
        std::fs::write(&pid_path, "555555").expect("write replacement pid");

        let options = DoctorFixOptions {
            redact: false,
            yes: true,
            json: true,
            interactive: false,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "");
        result.expect("replacement daemon state must not fail the run");
        assert_eq!(
            std::fs::read_to_string(&pid_path).expect("replacement pid survives"),
            "555555"
        );
        let payload: Value = serde_json::from_str(&stdout).expect("json payload");
        assert_eq!(payload["ok"], json!(true));
        assert_eq!(payload["changed"], json!(false));
        assert!(payload["applied"].as_array().is_some_and(Vec::is_empty));
        let skipped = payload["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{payload}");
        assert_eq!(
            skipped[0]["path"],
            json!(doctor_path_text(&pid_path, false))
        );

        let (result, stdout, _) = doctor_test_run_fix(
            &plan,
            DoctorFixOptions {
                json: false,
                ..options
            },
            "",
        );
        result.expect("skipped text run succeeds");
        assert!(stdout.contains("skipped 1 item(s)"), "{stdout}");
        assert!(stdout.contains("fixed 0 item(s)"), "{stdout}");
    }

    #[test]
    fn doctor_fix_keeps_pid_file_overwritten_in_place_before_apply() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let paths = doctor_test_paths(root, Vec::new());
        doctor_test_private_dir(&paths.data);
        doctor_test_private_dir(&paths.config);
        let pid_path = paths.data.join("daemon.pid");
        std::fs::write(&pid_path, "424242").expect("write stale pid");

        let plan = plan_doctor_fixes(&paths, &|_| false);
        assert_eq!(plan.repairs.len(), 1, "{:?}", plan.repairs);

        // Same inode, new contents: the PID file now belongs to a live daemon.
        std::fs::write(&pid_path, "31337").expect("overwrite pid");
        let options = DoctorFixOptions {
            redact: false,
            yes: true,
            json: true,
            interactive: false,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "");
        result.expect("overwritten pid file must not fail the run");
        assert_eq!(
            std::fs::read_to_string(&pid_path).expect("replacement pid survives"),
            "31337"
        );
        let payload: Value = serde_json::from_str(&stdout).expect("json payload");
        assert_eq!(payload["ok"], json!(true));
        assert_eq!(payload["changed"], json!(false));
        assert!(payload["applied"].as_array().is_some_and(Vec::is_empty));
        let skipped = payload["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{payload}");
        assert_eq!(
            skipped[0]["path"],
            json!(doctor_path_text(&pid_path, false))
        );
    }

    #[test]
    fn doctor_fix_redact_hides_failed_repair_error_path() {
        let home = fcode_protocol::paths::home_dir_env().expect("home dir");
        let temp = tempfile::Builder::new()
            .tempdir_in(&home)
            .expect("tempdir in home");
        let blocker = temp.path().join("blocked");
        std::fs::write(&blocker, b"file").expect("write blocking file");
        let target = blocker.join("child");
        let plan = DoctorFixPlan {
            repairs: vec![DoctorRepair::CreateDir(target.clone())],
            notes: Vec::new(),
        };
        let options = DoctorFixOptions {
            redact: true,
            yes: true,
            json: false,
            interactive: false,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "");
        assert!(result.is_err(), "repair over a file must fail");
        let raw_target = target.display().to_string();
        let raw_home = home.display().to_string();
        assert!(!stdout.contains(&raw_target), "raw path leaked: {stdout}");
        assert!(!stdout.contains(&raw_home), "home path leaked: {stdout}");
        assert!(
            stdout.contains("<HOME>") || stdout.contains("<USER>"),
            "redaction placeholder missing: {stdout}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn doctor_fix_keeps_socket_replaced_by_live_daemon_before_apply() {
        use std::os::unix::net::{UnixListener, UnixStream};

        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let socket = root.join("data").join("ipc").join("fcode.sock");
        std::fs::create_dir_all(socket.parent().expect("ipc parent")).expect("ipc dir");
        let stale_listener = UnixListener::bind(&socket).expect("bind stale socket");
        drop(stale_listener);

        let paths = doctor_test_paths(root, vec![socket.clone()]);
        doctor_test_private_dir(&paths.data);
        doctor_test_private_dir(&paths.config);
        let pid_path = paths.data.join("daemon.pid");
        std::fs::write(&pid_path, "4294967290").expect("write stale pid");
        let plan = plan_doctor_fixes(&paths, &|_| false);
        assert_eq!(plan.repairs.len(), 2, "{:?}", plan.repairs);

        // A replacement daemon binds a live socket after planning.
        std::fs::remove_file(&socket).expect("remove stale socket");
        let live_listener = UnixListener::bind(&socket).expect("bind replacement socket");

        let options = DoctorFixOptions {
            redact: false,
            yes: true,
            json: true,
            interactive: false,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "");
        result.expect("replacement socket must not fail the run");
        assert!(socket.exists(), "replacement socket must survive");
        UnixStream::connect(&socket).expect("replacement socket is still live");
        let payload: Value = serde_json::from_str(&stdout).expect("json payload");
        assert_eq!(payload["ok"], json!(true));
        assert_eq!(payload["changed"], json!(true));
        assert_eq!(
            payload["applied"].as_array().expect("applied array").len(),
            1
        );
        let skipped = payload["skipped"].as_array().expect("skipped array");
        assert_eq!(skipped.len(), 1, "{payload}");
        assert_eq!(skipped[0]["path"], json!(doctor_path_text(&socket, false)));
        drop(live_listener);
    }

    #[cfg(unix)]
    #[test]
    fn doctor_fix_does_not_hang_or_delete_socket_with_full_accept_backlog() {
        use rustix::io::Errno;
        use rustix::net::{AddressFamily, SocketAddrUnix, SocketType};
        use std::os::unix::net::UnixListener;
        use std::time::Duration;

        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let socket = root.join("data").join("ipc").join("fcode.sock");
        std::fs::create_dir_all(socket.parent().expect("ipc parent")).expect("ipc dir");
        let listener = UnixListener::bind(&socket).expect("bind live socket");
        let address = SocketAddrUnix::new(&socket).expect("socket address");

        // Fill the listener's accept backlog without accepting any connection.
        let mut queued = Vec::new();
        let mut backlog_full = false;
        for _ in 0..8192 {
            let fd = rustix::net::socket(AddressFamily::UNIX, SocketType::STREAM, None)
                .expect("client socket");
            rustix::io::ioctl_fionbio(&fd, true).expect("nonblocking client");
            match rustix::net::connect(&fd, &address) {
                Ok(()) => queued.push(fd),
                Err(errno)
                    if errno == Errno::AGAIN
                        || errno == Errno::WOULDBLOCK
                        || errno == Errno::INPROGRESS
                        || (cfg!(target_os = "macos") && errno == Errno::CONNREFUSED) =>
                {
                    backlog_full = true;
                    break;
                }
                Err(errno) => panic!("unexpected connect error: {errno:?}"),
            }
        }
        assert!(backlog_full, "listener backlog did not fill");

        let paths = doctor_test_paths(root, vec![socket.clone()]);
        doctor_test_private_dir(&paths.data);
        doctor_test_private_dir(&paths.config);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let plan = plan_doctor_fixes(&paths, &|_| false);
            let _ = tx.send(plan.repairs.len());
        });
        let repairs = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("planning must not block on a full accept backlog");
        assert_eq!(repairs, 0, "live socket must not be marked for removal");
        assert!(socket.exists(), "live socket must survive");
        drop(queued);
        drop(listener);
    }

    #[cfg(unix)]
    #[test]
    fn doctor_fix_removes_stale_socket_and_keeps_live_socket() {
        use std::os::unix::net::UnixListener;

        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let runtime = root.join("run");
        std::fs::create_dir_all(&runtime).expect("runtime dir");
        let stale_socket = root.join("data").join("ipc").join("fcode.sock");
        std::fs::create_dir_all(stale_socket.parent().expect("ipc parent")).expect("ipc dir");
        let stale_listener = UnixListener::bind(&stale_socket).expect("bind stale socket");
        drop(stale_listener);
        assert!(stale_socket.exists(), "dropped listener leaves socket file");

        let live_socket = runtime.join("daemon.sock");
        let live_listener = UnixListener::bind(&live_socket).expect("bind live socket");

        let paths = doctor_test_paths(root, vec![stale_socket.clone(), live_socket.clone()]);
        doctor_test_private_dir(&paths.data);
        doctor_test_private_dir(&paths.config);
        std::fs::write(paths.data.join("daemon.pid"), "4294967290").expect("write stale pid");
        let plan = plan_doctor_fixes(&paths, &|_| false);
        assert_eq!(plan.repairs.len(), 2, "{:?}", plan.repairs);
        assert!(
            plan.repairs
                .iter()
                .any(|repair| repair.path() == stale_socket.as_path())
        );

        let options = DoctorFixOptions {
            redact: false,
            yes: true,
            json: false,
            interactive: false,
        };
        let (result, stdout, _) = doctor_test_run_fix(&plan, options, "");
        result.expect("remove stale socket");
        assert!(stdout.contains("socket has no listener"), "{stdout}");
        assert!(!stale_socket.exists());
        assert!(live_socket.exists());
        assert!(plan_doctor_fixes(&paths, &|_| false).repairs.is_empty());
        drop(live_listener);
    }

    #[cfg(unix)]
    #[test]
    fn doctor_path_note_explains_missing_local_bin_and_skips_present_entry() {
        let home = Path::new("home").join("user");
        let bin = home.join(".local").join("bin");
        let without_bin =
            std::env::join_paths([Path::new("usr"), Path::new("bin")]).expect("join path list");
        let note = doctor_path_note(Some(&home), Some(&without_bin), false)
            .expect("missing local bin note");
        assert!(
            note.contains(&doctor_path_text(&bin, false)),
            "note names the missing folder: {note}"
        );
        assert!(note.contains("export PATH="), "{note}");
        let with_bin =
            std::env::join_paths([Path::new("usr"), bin.as_path()]).expect("join path list");
        assert!(doctor_path_note(Some(&home), Some(&with_bin), false).is_none());
        // A trailing separator in a PATH entry still matches the folder.
        let with_trailing = format!("{}{}", bin.display(), std::path::MAIN_SEPARATOR);
        assert!(
            doctor_path_note(
                Some(&home),
                Some(std::ffi::OsStr::new(&with_trailing)),
                false
            )
            .is_none()
        );
        assert!(doctor_path_note(Some(&home), None, false).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn doctor_path_note_uses_windows_install_bin_and_powershell_hint() {
        let Some(local_app_data) = std::env::var_os("LOCALAPPDATA")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
        else {
            return;
        };
        let home = Path::new("home").join("user");
        let bin = local_app_data.join("fcode").join("bin");
        let without_bin = std::env::join_paths([Path::new("C:\\Windows")]).expect("join path list");
        let note = doctor_path_note(Some(&home), Some(&without_bin), false)
            .expect("missing Windows install bin note");
        assert!(
            note.contains(&doctor_path_text(&bin, false)),
            "note names the missing Windows folder: {note}"
        );
        assert!(note.contains("PowerShell"), "{note}");
        assert!(!note.contains("export PATH="), "{note}");
        let with_bin = std::env::join_paths([Path::new("C:\\Windows"), bin.as_path()])
            .expect("join path list");
        assert!(doctor_path_note(Some(&home), Some(&with_bin), false).is_none());
    }

    #[test]
    fn doctor_missing_path_note_matches_entries_and_formats_the_hint() {
        let bin = Path::new("opt").join("fcode").join("bin");
        let without_bin =
            std::env::join_paths([Path::new("usr"), Path::new("bin")]).expect("join path list");
        let note = missing_path_note(&bin, Some(&without_bin), false, |bin_text| {
            format!("use {bin_text}")
        })
        .expect("missing bin note");
        assert!(note.contains(&doctor_path_text(&bin, false)), "{note}");
        assert!(note.contains("use "), "{note}");
        let with_bin =
            std::env::join_paths([Path::new("usr"), bin.as_path()]).expect("join path list");
        assert!(missing_path_note(&bin, Some(&with_bin), false, |_| "hint".into()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn doctor_fix_repairs_owner_unreadable_directory_modes() {
        use std::os::unix::fs::PermissionsExt;

        for mode in [0o300, 0o000] {
            let temp = tempfile::tempdir().expect("tempdir");
            let root = temp.path();
            let paths = doctor_test_paths(root, Vec::new());
            doctor_test_private_dir(&paths.data);
            doctor_test_private_dir(&paths.config);
            std::fs::set_permissions(&paths.data, std::fs::Permissions::from_mode(mode))
                .expect("set unreadable mode");

            let plan = plan_doctor_fixes(&paths, &|_| false);
            assert_eq!(plan.repairs.len(), 1, "mode {mode:o}: {:?}", plan.repairs);

            let options = DoctorFixOptions {
                redact: false,
                yes: true,
                json: true,
                interactive: false,
            };
            let (result, stdout, _) = doctor_test_run_fix(&plan, options, "");
            result.unwrap_or_else(|error| panic!("mode {mode:o} repair failed: {error}"));
            let payload: Value = serde_json::from_str(&stdout).expect("json payload");
            assert_eq!(payload["ok"], json!(true), "mode {mode:o}");
            let repaired_mode = std::fs::metadata(&paths.data)
                .expect("data metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(repaired_mode, 0o700, "mode {mode:o} was not repaired");
        }
    }
}
