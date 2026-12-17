// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Local-first telemetry and usage CLI command (`fcode usage`).

use super::*;

pub(super) async fn cmd_usage(args: Vec<String>) -> Result<(), String> {
    let as_otlp = args.iter().any(|a| a == "--otlp");
    let as_json = args.iter().any(|a| a == "--json");
    let api = ensure_daemon().await?;

    if as_otlp {
        let otlp = api.get("/api/v1/telemetry/export?limit=200").await?;
        println!(
            "{}",
            serde_json::to_string_pretty(&otlp).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    let data = api.get("/api/v1/telemetry/summary").await?;
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    let summary = &data["summary"];
    println!(
        "fcode usage ({} spans)",
        data["span_count"].as_u64().unwrap_or(0)
    );
    println!(
        "  requests : {}  (errors: {}, tool_calls: {}, key_rotations: {})",
        summary["total_requests"].as_u64().unwrap_or(0),
        summary["total_errors"].as_u64().unwrap_or(0),
        summary["total_tool_calls"].as_u64().unwrap_or(0),
        summary["total_key_rotations"].as_u64().unwrap_or(0),
    );
    println!(
        "  tokens   : {} in / {} out  (~${:.4} est)",
        summary["total_input_tokens"].as_u64().unwrap_or(0),
        summary["total_output_tokens"].as_u64().unwrap_or(0),
        summary["total_estimated_cost_usd"].as_f64().unwrap_or(0.0),
    );
    println!(
        "  latency  : p50 {}ms · p95 {}ms",
        summary["p50_latency_ms"].as_u64().unwrap_or(0),
        summary["p95_latency_ms"].as_u64().unwrap_or(0),
    );
    println!(
        "  otlp     : {}",
        if data["otlp_enabled"].as_bool().unwrap_or(false) {
            data["otlp_endpoint"].as_str().unwrap_or("configured")
        } else {
            "disabled (local-only)"
        }
    );
    Ok(())
}
