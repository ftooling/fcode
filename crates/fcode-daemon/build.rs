// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Minimum age before an inactive Cargo artifact directory is pruned.
const STALE_ARTIFACT_AGE: Duration = Duration::from_secs(60 * 60);

fn is_cargo_hash_dir_name(name: &str) -> bool {
    (8..=32).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Remove stale Cargo artifact directories for this package.
///
/// Newer Cargo layouts store each unit variant under
/// `target/<profile>/build/<package>/<hash>/out`, where the package-scoped
/// parent keeps all variants of this crate together. When a package is rebuilt
/// with a different feature or test graph, previous hash directories accumulate
/// large debug binaries (hundreds of MB) that Cargo does not reclaim on its own.
///
/// This build script runs under Cargo's target lock. It only prunes sibling hash
/// directories when the parent directory is provably this package's own
/// `build/<CARGO_PKG_NAME>/` directory and every candidate has a Cargo hash
/// name. The classic layout `build/<package>-<hash>/out` shares its parent with
/// every dependency crate, so it is intentionally never pruned.
fn prune_stale_package_artifacts() {
    let Ok(out_dir) = std::env::var("OUT_DIR") else {
        return;
    };
    let out_path = PathBuf::from(out_dir);
    let Some(current_hash_dir) = out_path.parent() else {
        return;
    };
    let Some(package_build_dir) = current_hash_dir.parent() else {
        return;
    };
    let Ok(package_name) = std::env::var("CARGO_PKG_NAME") else {
        return;
    };
    if package_build_dir.file_name().and_then(OsStr::to_str) != Some(package_name.as_str()) {
        return;
    }
    if !current_hash_dir
        .file_name()
        .and_then(OsStr::to_str)
        .is_some_and(is_cargo_hash_dir_name)
    {
        return;
    }
    let Ok(entries) = std::fs::read_dir(package_build_dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() || path == current_hash_dir {
            continue;
        }
        let Some(name) = path.file_name().and_then(OsStr::to_str) else {
            continue;
        };
        // Only prune Cargo hash artifact folders for this package. Keep
        // anything unexpected (for example a user-created folder) intact.
        if !is_cargo_hash_dir_name(name) {
            continue;
        }
        if !path.join("fingerprint").is_dir() && !path.join("out").is_dir() {
            continue;
        }
        let newest = newest_mtime(&path);
        let Some(newest) = newest else {
            continue;
        };
        let stale = now
            .duration_since(newest)
            .is_ok_and(|age| age >= STALE_ARTIFACT_AGE);
        if stale {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

fn newest_mtime(path: &Path) -> Option<SystemTime> {
    let mut newest = path.metadata().ok().and_then(|meta| meta.modified().ok());
    for child in [
        path.join("fingerprint"),
        path.join("out"),
        path.join("fingerprint").join("invoked.timestamp"),
    ] {
        if let Some(modified) = child.metadata().ok().and_then(|meta| meta.modified().ok())
            && newest.is_none_or(|current| modified > current)
        {
            newest = Some(modified);
        }
    }
    newest
}

fn main() {
    prune_stale_package_artifacts();
    #[cfg(windows)]
    {
        let icon = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/brand/fcode-mark.ico"
        );
        let version = env!("CARGO_PKG_VERSION");
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon(icon)
            .set("ProductName", "fcode")
            .set("CompanyName", "Furkan Köykıran")
            .set("FileDescription", "fcode native harness and daemon")
            .set("ProductVersion", version)
            .set("FileVersion", version)
            .set("LegalCopyright", "Copyright (C) 2026 Furkan Köykıran")
            .set("OriginalFilename", "fcode-daemon.exe");
        if let Err(error) = resource.compile() {
            panic!("winresource failed: {error}");
        }
    }
}
