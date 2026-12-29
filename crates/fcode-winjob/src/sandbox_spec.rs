// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Facts shared by every process that launches the sandbox helper, so the
//! daemon's `sandbox-exec` subcommand and the small `fcode-sandbox` binary
//! cannot drift apart: the per-workspace temporary directory name, the
//! read-only root defaults, and the search for a helper binary next to the
//! calling executable.

use std::path::{Path, PathBuf};

/// Directory under the workspace that receives the sandboxed child's scratch
/// writes (`TMP`, `TEMP`). Both sandbox entry points derive it this way.
pub const SANDBOX_TEMP_DIR_NAME: &str = ".fcode-tmp";

/// Read-only roots granted to every sandboxed child.
#[must_use]
pub fn default_read_only_roots() -> Vec<PathBuf> {
    #[cfg(windows)]
    let mut roots = Vec::new();
    #[cfg(not(windows))]
    let mut roots = [
        "/bin", "/usr", "/lib", "/lib64", "/etc", "/sys", "/run", "/opt",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect::<Vec<_>>();
    #[cfg(windows)]
    {
        // Deliberately empty. Stock Windows already grants
        // `ALL RESTRICTED APPLICATION PACKAGES` (present in every
        // AppContainer token) read+execute on the system roots with proper
        // inheritance, which is the designed mechanism for package binaries
        // to reach system DLLs. Re-granting those trees recursively from
        // every sandbox launch forced Windows to re-propagate the inherited
        // ACEs across hundreds of thousands of files, costing seconds per
        // launch; a host stripped of the stock grants simply fails the
        // sandboxed call closed.
    }
    // Device nodes and toolchain caches are allowlisted individually. In
    // particular, /proc is not mounted into the sandbox (it exposes another
    // process's environment), and the cargo/git config roots are not exposed
    // wholesale because they can contain registry or URL credentials.
    for device in [
        "/dev/urandom",
        "/dev/random",
        "/dev/zero",
        "/dev/full",
        "/dev/tty",
    ] {
        let path = PathBuf::from(device);
        if path.exists() {
            roots.push(path);
        }
    }
    if let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
    {
        for relative in [
            ".cargo/bin",
            ".cargo/registry",
            ".cargo/git/db",
            ".cargo/git/checkouts",
            ".rustup",
            ".rustup/settings.toml",
            ".rustup/toolchains",
            ".rustup/update-hashes",
        ] {
            let path = home.join(relative);
            if path.exists() {
                roots.push(path);
            }
        }
    }
    roots.into_iter().filter(|path| path.exists()).collect()
}

/// Helper binary names in preference order. The small `fcode-sandbox`
/// executable speaks the same protocol as `fcode-daemon sandbox-exec` but is
/// orders of magnitude smaller, so loading it (and any antivirus scan of it)
/// costs a fraction per launch; the daemon remains the fallback for installs
/// that predate the helper. Unix never uses a helper binary for git, so only
/// the daemon name is searched there.
#[must_use]
pub fn helper_candidates() -> &'static [&'static str] {
    if cfg!(windows) {
        &["fcode-sandbox.exe", "fcode-daemon.exe"]
    } else {
        &["fcode-daemon"]
    }
}

/// Locate a sandbox helper executable.
///
/// An explicit `FCODE_SANDBOX_HELPER` override is used verbatim: if it does
/// not point at a file, no helper is returned, which is how a caller disables
/// sandboxed helper calls (tests run the bare command that way). Otherwise
/// each candidate name from [`helper_candidates`] is searched next
/// to the calling executable, one level up from a Cargo `deps` directory, and
/// two levels up from a Cargo `build/<crate>/<hash>/out` directory (where
/// Cargo 1.100+ places unit-test executables), before falling back to the
/// calling executable itself when it is itself a candidate.
#[must_use]
pub fn find_helper_binary(current_exe: &Path, env_override: Option<&Path>) -> Option<PathBuf> {
    if let Some(helper) = env_override {
        return helper.is_file().then(|| helper.to_path_buf());
    }
    let parent = current_exe.parent()?;
    for name in helper_candidates() {
        let sibling = parent.join(name);
        if sibling.is_file() {
            return Some(sibling);
        }
        if parent.file_name().is_some_and(|file| file == "deps")
            && let Some(grandparent) = parent.parent()
        {
            let candidate = grandparent.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if parent.file_name().is_some_and(|file| file == "out")
            && let Some(hash_dir) = parent.parent()
            && let Some(package_dir) = hash_dir.parent()
            && let Some(build_dir) = package_dir.parent()
            && build_dir.file_name().is_some_and(|file| file == "build")
            && let Some(profile_dir) = build_dir.parent()
        {
            // Derive only that exact profile sibling, never a general
            // ancestor scan.
            let candidate = profile_dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if current_exe.file_name().is_some_and(|file| file == *name) {
            return Some(current_exe.to_path_buf());
        }
    }
    None
}

/// Resolve the helper for the running process, honouring the environment
/// override exactly like [`find_helper_binary`].
#[must_use]
pub fn resolve_sandbox_helper() -> Option<PathBuf> {
    let env_override = std::env::var_os("FCODE_SANDBOX_HELPER").map(PathBuf::from);
    let current_exe = std::env::current_exe().ok()?;
    find_helper_binary(&current_exe, env_override.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(path: &Path) {
        std::fs::write(path, b"").expect("write helper stand-in");
    }

    #[test]
    fn env_override_wins_when_it_is_a_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let helper = dir.path().join("custom-helper");
        touch(&helper);
        let missing = dir.path().join("nowhere-helper");
        let current = dir
            .path()
            .join(helper_candidates()[helper_candidates().len() - 1]);
        touch(&current);
        assert_eq!(
            find_helper_binary(&current, Some(&helper)),
            Some(helper.clone())
        );
        // A non-file override disables the helper instead of falling back to
        // the sibling search; callers fail closed on a helper-less call.
        assert_eq!(find_helper_binary(&current, Some(&missing)), None);
    }

    #[test]
    fn prefers_the_first_candidate_next_to_the_executable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let current = dir.path().join("fcode-daemon");
        touch(&current);
        for name in helper_candidates() {
            touch(&dir.path().join(name));
        }
        let found = find_helper_binary(&current, None).expect("helper");
        assert_eq!(
            found.file_name().and_then(|name| name.to_str()),
            Some(helper_candidates()[0])
        );
    }

    #[test]
    fn falls_back_to_the_calling_executable_when_named_like_a_candidate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let current = dir
            .path()
            .join(helper_candidates()[helper_candidates().len() - 1]);
        touch(&current);
        assert_eq!(find_helper_binary(&current, None), Some(current));
    }

    #[test]
    fn resolves_from_deps_and_build_out_shapes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let profile = dir.path().to_path_buf();
        let deps = profile.join("deps");
        std::fs::create_dir_all(&deps).expect("deps");
        let exe = deps.join("v110-abc");
        touch(&exe);
        // No candidate anywhere: no helper, callers fail closed.
        assert_eq!(find_helper_binary(&exe, None), None);
        for name in helper_candidates() {
            touch(&profile.join(name));
        }
        let found = find_helper_binary(&exe, None).expect("deps sibling");
        assert_eq!(found.parent(), Some(profile.as_path()));

        let out = profile
            .join("build")
            .join("fcode-tools")
            .join("hash1")
            .join("out");
        std::fs::create_dir_all(&out).expect("out");
        let unit_test = out.join("fcode_tools-123");
        touch(&unit_test);
        let found = find_helper_binary(&unit_test, None).expect("profile sibling");
        assert_eq!(found.parent(), Some(profile.as_path()));
    }

    #[test]
    fn returns_nothing_when_no_candidate_exists() {
        let dir = tempfile::tempdir().expect("tempdir");
        let exe = dir.path().join("fcode-cli");
        touch(&exe);
        assert_eq!(find_helper_binary(&exe, None), None);
    }
}
