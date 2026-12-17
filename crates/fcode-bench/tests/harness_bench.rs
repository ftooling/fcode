// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

use fcode_bench::run_harness_bench;

#[test]
fn harness_bench_passes_all_seven_tasks_and_serializes() {
    let report = run_harness_bench();
    assert_eq!(report.total, 7, "expected exactly seven tasks");
    assert_eq!(report.total, report.tasks.len());
    for task in &report.tasks {
        assert!(task.passed, "task {} failed: {}", task.id, task.detail);
    }
    assert_eq!(
        report.passed, report.total,
        "expected every harness benchmark task to pass"
    );
    assert!((report.score_pct - 100.0).abs() < f64::EPSILON);

    let json = serde_json::to_string_pretty(&report).expect("report serializes to JSON");
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
    assert_eq!(parsed["total"], 7);
    assert_eq!(parsed["passed"], 7);
    assert_eq!(parsed["tasks"].as_array().map(Vec::len), Some(7));
    assert_eq!(parsed["tasks"][0]["id"], "hash_edit_precision");
    assert_eq!(parsed["tasks"][6]["id"], "dispatch_overhead_throughput");
}
