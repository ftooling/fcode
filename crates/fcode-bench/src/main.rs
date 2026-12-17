// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! `fcode-bench` command-line entry point.

use std::env;
use std::fs;
use std::process::ExitCode;

use fcode_bench::{HarnessBenchReport, run_harness_bench};

const USAGE: &str = "Usage: fcode-bench [--json] [--out <PATH>]";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut json = false;
    let mut out: Option<String> = None;
    let mut index = 0usize;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => json = true,
            "--out" => {
                index += 1;
                let Some(path) = args.get(index) else {
                    eprintln!("Missing path after --out\n{USAGE}");
                    return ExitCode::from(2);
                };
                out = Some(path.clone());
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("Unknown argument: {other}\n{USAGE}");
                return ExitCode::from(2);
            }
        }
        index += 1;
    }

    let report = run_harness_bench();
    let serialized = match serde_json::to_string_pretty(&report) {
        Ok(value) => value,
        Err(error) => {
            eprintln!("Failed to serialize report: {error}");
            return ExitCode::from(1);
        }
    };

    if let Some(path) = &out
        && let Err(error) = fs::write(path, format!("{serialized}\n"))
    {
        eprintln!("Failed to write {path}: {error}");
        return ExitCode::from(1);
    }

    if json {
        println!("{serialized}");
    } else {
        print_table(&report);
    }

    if report.passed < report.total {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn print_table(report: &HarnessBenchReport) {
    println!("{} v{}", report.harness, report.version);
    for task in &report.tasks {
        let status = if task.passed { "PASS" } else { "FAIL" };
        println!(
            "  {status}  {:<32} {:<8} {:>9} us  {}",
            task.id, task.category, task.duration_us, task.detail
        );
    }
    println!(
        "  {}/{} passed · score {:.1}% · {:.2} ms total",
        report.passed, report.total, report.score_pct, report.total_duration_ms
    );
}
