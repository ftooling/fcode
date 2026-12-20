// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared, display-only path normalization.
//!
//! Windows extended-length (`\\?\`) and UNC (`\\?\UNC\`) prefixes are an
//! implementation detail of the OS path APIs. They must never leak into the
//! Desktop UI, the TUI, session titles, or logs. Every crate calls this one
//! function instead of maintaining its own copy of the prefix stripping rules.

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
    if let Some(rest) = strip_prefix_ascii_ci(value, r"\\wsl.localhost\") {
        if let Some(wsl) = normalize_wsl_tail(rest) {
            return wsl;
        }
    }
    if let Some(rest) = strip_prefix_ascii_ci(value, r"\\wsl$\") {
        if let Some(wsl) = normalize_wsl_tail(rest) {
            return wsl;
        }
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
