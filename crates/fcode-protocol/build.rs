// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Bake the real short git commit SHA into every fcode binary and surface.
//!
//! `FCODE_GIT_COMMIT` from CI wins when non-empty. Otherwise the script runs
//! `git rev-parse --short HEAD` from the nearest ancestor repository. The
//! fallback is `unknown` (never `dev`) so release checks can fail closed.

use std::path::{Path, PathBuf};
use std::process::Command;

fn repository_root() -> Option<PathBuf> {
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")?;
    let mut current = PathBuf::from(manifest_dir);
    for _ in 0..8 {
        if current.join(".git").exists() {
            return Some(current);
        }
        if !current.pop() {
            break;
        }
    }
    None
}

fn resolve_git_dir(root: &Path) -> Option<PathBuf> {
    if let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--git-dir"])
        .output()
        && output.status.success()
        && let Ok(text) = String::from_utf8(output.stdout)
    {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            let path = Path::new(trimmed);
            return Some(if path.is_absolute() {
                path.to_path_buf()
            } else {
                root.join(path)
            });
        }
    }
    let dot_git = root.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    let pointer = std::fs::read_to_string(&dot_git).ok()?;
    let target = pointer.trim().strip_prefix("gitdir:")?.trim();
    let path = Path::new(target);
    Some(if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    })
}

fn resolve_common_git_dir(root: &Path, git_dir: &Path) -> PathBuf {
    if let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--git-common-dir"])
        .output()
        && output.status.success()
        && let Ok(text) = String::from_utf8(output.stdout)
    {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            let path = Path::new(trimmed);
            return if path.is_absolute() {
                path.to_path_buf()
            } else {
                root.join(path)
            };
        }
    }
    if let Ok(text) = std::fs::read_to_string(git_dir.join("commondir")) {
        let target = Path::new(text.trim());
        if !target.as_os_str().is_empty() {
            return if target.is_absolute() {
                target.to_path_buf()
            } else {
                git_dir.join(target)
            };
        }
    }
    git_dir.to_path_buf()
}

fn watch_git_refs(git_dir: &Path, common_dir: &Path) {
    println!("cargo:rerun-if-changed={}", git_dir.join("HEAD").display());
    for packed in [git_dir.join("packed-refs"), common_dir.join("packed-refs")] {
        if packed.exists() {
            println!("cargo:rerun-if-changed={}", packed.display());
        }
    }
    if let Ok(head) = std::fs::read_to_string(git_dir.join("HEAD"))
        && let Some(reference) = head.trim().strip_prefix("ref:")
    {
        let relative = reference.trim();
        for base in [git_dir, common_dir] {
            let path = base.join(relative);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
}

fn read_ref(git_dir: &Path, common_dir: &Path, reference: &str) -> Option<String> {
    for base in [git_dir, common_dir] {
        if let Ok(raw) = std::fs::read_to_string(base.join(reference)) {
            return Some(raw);
        }
    }
    let packed = std::fs::read_to_string(common_dir.join("packed-refs"))
        .or_else(|_| std::fs::read_to_string(git_dir.join("packed-refs")))
        .ok()?;
    packed.lines().find_map(|line| {
        let line = line.trim();
        if line.starts_with('#') || line.starts_with('^') {
            return None;
        }
        let mut parts = line.split_whitespace();
        let commit = parts.next()?;
        (parts.next()? == reference).then(|| commit.to_string())
    })
}

fn short_commit(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed
        .chars()
        .take_while(|ch| ch.is_ascii_hexdigit())
        .collect::<String>();
    if hex.len() >= 7 {
        return Some(hex.chars().take(7).collect());
    }
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(12).collect())
    }
}

fn resolve_commit() -> String {
    if let Ok(raw) = std::env::var("FCODE_GIT_COMMIT")
        && let Some(commit) = short_commit(&raw)
    {
        return commit;
    }
    if let Some(root) = repository_root()
        && let Some(git_dir) = resolve_git_dir(&root)
    {
        let common_dir = resolve_common_git_dir(&root, &git_dir);
        watch_git_refs(&git_dir, &common_dir);
        if let Ok(output) = Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["rev-parse", "--short=7", "HEAD"])
            .output()
            && output.status.success()
            && let Ok(text) = String::from_utf8(output.stdout)
            && let Some(commit) = short_commit(&text)
        {
            return commit;
        }
        if let Ok(head) = std::fs::read_to_string(git_dir.join("HEAD"))
            && let Some(reference) = head.trim().strip_prefix("ref:")
            && let Some(raw) = read_ref(&git_dir, &common_dir, reference.trim())
            && let Some(commit) = short_commit(&raw)
        {
            return commit;
        }
    }
    "unknown".to_string()
}

fn main() {
    println!("cargo:rerun-if-env-changed=FCODE_GIT_COMMIT");
    let commit = resolve_commit();
    println!("cargo:rustc-env=FCODE_GIT_COMMIT={commit}");
}
