// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! In-process MCP dispatch latency benchmark.
//!
//! Run with:
//!   cargo run --release -p fcode-mcp --example latency -- 500

use std::time::Instant;

use fcode_mcp::{FcodeMcpServer, READ_TOOL, connect_in_process};
use rmcp::model::CallToolRequestParams;
use serde_json::{Map, Value, json};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let samples = std::env::args()
        .nth(1)
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(500)
        .max(20);
    let temp = tempfile::tempdir()?;
    let mut body = String::new();
    for index in 0..100 {
        body.push_str(&format!("pub fn item_{index}() -> usize {{ {index} }}\n"));
    }
    std::fs::write(temp.path().join("fixture.rs"), body)?;
    let server = FcodeMcpServer::new(temp.path())?;
    let (client, server_task) = connect_in_process(server, 64 * 1024).await?;
    let arguments: Map<String, Value> = json!({"path": "fixture.rs"})
        .as_object()
        .cloned()
        .expect("object");
    // Warm the channel and the file cache.
    for _ in 0..10 {
        client
            .call_tool(CallToolRequestParams::new(READ_TOOL).with_arguments(arguments.clone()))
            .await?;
    }
    let mut timings = Vec::with_capacity(samples);
    for _ in 0..samples {
        let started = Instant::now();
        let response = client
            .call_tool(CallToolRequestParams::new(READ_TOOL).with_arguments(arguments.clone()))
            .await?;
        if response.is_error == Some(true) {
            return Err("read_file returned an error".into());
        }
        timings.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    timings.sort_by(f64::total_cmp);
    let median = timings[timings.len() / 2];
    let p95 = timings[(timings.len() * 95 / 100).min(timings.len() - 1)];
    drop(client);
    drop(server_task);
    println!(
        "{}",
        serde_json::json!({
            "samples": samples,
            "median_ms": median,
            "p95_ms": p95,
            "mean_ms": timings.iter().sum::<f64>() / timings.len() as f64,
        })
    );
    Ok(())
}
