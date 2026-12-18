// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Render neutral Markdown benchmark tables from merged GitHub Actions JSON
// evidence. Contains no local hardware identifiers.

import { readFileSync } from "node:fs";

const resultsPath = process.argv[2] ?? "dist/results.json";
const harnessPath = process.argv[3] ?? "dist/harness-bench-v1.0.1.json";
const results = JSON.parse(readFileSync(resultsPath, "utf8"));
const harness = JSON.parse(readFileSync(harnessPath, "utf8"));

const fmtMs = (value) => `${Number(value ?? 0).toFixed(2)} ms`;
const startup = (rows, command) =>
  (rows ?? []).find((row) => row.command === command)?.median_ms;
const internal = results.internal ?? {};
const micro = internal.micro?.results ?? [];
const microValue = (name) => micro.find((row) => row.name === name)?.value;
const windowsStartup = results.windows?.startup ?? {};
const competitorStatus = Object.entries(results.competitors ?? {})
  .map(([name, info]) => `${name}: ${info?.installed ? `installed (${info.version ?? "unknown"})` : "absent"}`)
  .join(", ");

const lines = [
  "# fcode neutral benchmark summary",
  "",
  `- Release: **${results.release ?? "1.0.1"}**`,
  `- Commit: \`${results.commit ?? "unknown"}\``,
  `- Generated at: ${results.generated_at ?? "unknown"}`,
  `- Runners: ${results.environment?.runner ?? "GitHub-hosted ubuntu-24.04"} and ${results.windows?.environment?.runner ?? "GitHub-hosted windows-latest"}`,
  `- Competitors: ${competitorStatus}`,
  `- Workflow run: ${results.source_run ?? "workflow_dispatch on main"}`,
  "",
  "## Startup (median)",
  "",
  "| Command | Ubuntu runner | Windows runner |",
  "|---|---:|---:|",
  `| \`fcode --version\` | ${fmtMs(startup(results.warm_startup, "fcode --version"))} | ${fmtMs(windowsStartup["fcode --version"]?.median_ms)} |`,
  `| \`fcode --help\` | ${fmtMs(startup(results.warm_startup, "fcode --help"))} | ${fmtMs(windowsStartup["fcode --help"]?.median_ms)} |`,
  `| \`opencode --version\` | ${fmtMs(startup(results.warm_startup, "opencode --version"))} | ${fmtMs(windowsStartup["opencode --version"]?.median_ms)} |`,
  `| \`opencode --help\` | ${fmtMs(startup(results.warm_startup, "opencode --help"))} | ${fmtMs(windowsStartup["opencode --help"]?.median_ms)} |`,
  "",
  "## Internal engine metrics (Ubuntu runner)",
  "",
  "| Metric | Value |",
  "|---|---:|",
  `| Hash edit throughput | ${Number(microValue("hash_edit_throughput") ?? 0).toFixed(0)} edits/s |`,
  `| MCP DuplexStream dispatch median | ${fmtMs(internal.mcp_dispatch?.median_ms)} |`,
  `| Hybrid memory median (1,000 events) | ${fmtMs(internal.hybrid_memory?.median_ms)} |`,
  `| Hermes Harness-Bench | ${harness.passed}/${harness.total} (${harness.score_pct ?? 0}%) |`,
  "",
  "Raw evidence: `results.json` and `harness-bench-v1.0.1.json` artifacts from this workflow run.",
  "",
  "No workstation CPU, RAM, hostname, or personal paths are recorded. Numbers are from standard GitHub-hosted public runners (ubuntu-24.04 + windows-latest).",
  "",
];

process.stdout.write(lines.join("\n"));
