// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Print the tool schema lock after an intentional contract change.
//!
//! `cargo run -p fcode-mcp --example schema-lock > crates/fcode-mcp/schema-lock.json`
//! then review the diff before committing.

fn main() {
    print!(
        "{}",
        fcode_mcp::registry::render_lock(&fcode_mcp::tool_specs())
    );
}
