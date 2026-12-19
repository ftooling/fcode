// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Minimum age before an inactive Cargo artifact directory is pruned.
const STALE_ARTIFACT_AGE: Duration = Duration::from_secs(60 * 60);

/// Remove stale Cargo artifact directories for this package.
///
/// Cargo stores each target variant under `target/<profile>/build/<package>/<hash>/out`.
/// When a package is built with a different feature/profile graph, the previous
/// hash directory is not removed automatically and large debug binaries
/// (hundreds of MB) accumulate over time. This build script runs under Cargo's
/// target lock; pruning only siblings that have not been touched for an hour
/// keeps current-invocation artifacts intact while bounding disk growth without
/// touching other crates or source files.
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
    let Ok(entries) = std::fs::read_dir(package_build_dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() || path == current_hash_dir {
            continue;
        }
        // Only prune directories that look like Cargo hash artifact folders.
        // Keep anything unexpected (for example a user-created folder) intact.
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
