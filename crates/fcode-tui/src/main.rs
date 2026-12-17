// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Thin entrypoint for `fcode-tui`.

mod runner;

fn main() -> std::process::ExitCode {
    runner::main_entry()
}
