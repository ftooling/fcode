// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Bake the git commit into the helper binary's `--version` output the same
//! way the other fcode binaries report it, so the release fidelity gate can
//! verify it. `FCODE_GIT_COMMIT` from CI wins when non-empty; otherwise the
//! script asks git. The fallback is `unknown` (never `dev`) so release
//! checks fail closed. The sibling `fcode-protocol` build script holds the
//! full ref-following implementation; the helper deliberately does not link
//! that crate, and this trimmed-down copy only needs the same answer on the
//! trees where releases are built.

fn main() {
    println!("cargo:rerun-if-env-changed=FCODE_GIT_COMMIT");
    let commit = std::env::var("FCODE_GIT_COMMIT")
        .ok()
        .map(|raw| raw.trim().to_string())
        .filter(|raw| !raw.is_empty())
        .or_else(|| {
            let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").ok()?;
            let output = std::process::Command::new("git")
                .current_dir(manifest_dir)
                .args(["rev-parse", "--short=7", "HEAD"])
                .output()
                .ok()?;
            if !output.status.success() {
                return None;
            }
            let text = String::from_utf8(output.stdout).ok()?;
            let trimmed = text.trim().to_string();
            (!trimmed.is_empty()).then_some(trimmed)
        })
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=FCODE_GIT_COMMIT={commit}");
}
