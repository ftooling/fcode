// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Thin binary wrapper for the unified `fcode` CLI.

fn main() -> std::process::ExitCode {
    fcode_daemon::cli::main_entry()
}
