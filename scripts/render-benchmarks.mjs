// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Render neutral Markdown benchmark tables from merged GitHub Actions JSON
// evidence. Contains no local hardware identifiers.

import { readFileSync } from "node:fs";

const resultsPath = process.argv[2] ?? "dist/results.json";
const harnessPath = process.argv[3] ?? "dist/harness-bench-v1.0.6.json";
const results = JSON.parse(readFileSync(resultsPath, "utf8").replace(/^\uFEFF/, ""));
const harness = JSON.parse(readFileSync(harnessPath, "utf8").replace(/^\uFEFF/, ""));
const harnessName = harnessPath.split(/[\\/]/).pop() ?? "harness-bench.json";
const windows = results.windows ?? {};
const LEGACY_TOOLS = ["fcode", "opencode", "claude", "codex", "gemini", "aider"];
const ALL_TOOLS = ["fcode", "opencode", "claude", "codex", "gemini", "aider", "jcode", "dsh", "goose", "crush", "pi"];
const hasFairness = Number(results.schema_version ?? 1) >= 2 || results.interactive !== undefined || results.memory_per_session !== undefined;
const TOOLS = hasFairness ? ALL_TOOLS : LEGACY_TOOLS;

const fmtMs = (value) => (value === null || value === undefined ? "N/A" : `${Number(value).toFixed(2)} ms`);
const fmtMb = (bytes) => {
  if (bytes === null || bytes === undefined || Number.isNaN(Number(bytes))) return "N/A";
  return `${(Number(bytes) / 1024 / 1024).toFixed(1)} MB`;
};
const fmtRss = (bytes) => {
  if (bytes === null || bytes === undefined || Number.isNaN(Number(bytes))) return "N/A";
  return `${(Number(bytes) / 1024 / 1024).toFixed(1)} MiB`;
};
const startupRow = (rows, command) => (rows ?? []).find((row) => row.command === command);
const absentLabel = (info) => {
  const status = String(info?.status ?? "not_installed").replace(/_/g, " ");
  return `N/A (${status})`;
};
const competitorInfo = (tool, os) => {
  if (tool === "fcode") return { installed: true, status: "measured", version: results.release ?? windows.release ?? "local" };
  const data = os === "windows" ? windows : results;
  return data?.competitors?.[tool] ?? { installed: false, status: "not_installed" };
};
const startupCell = (tool, os, command, field = "median_ms") => {
  const info = competitorInfo(tool, os);
  if (!info.installed) return absentLabel(info);
  const rows = os === "windows" ? windows.warm_startup : results.warm_startup;
  const row = startupRow(rows, command);
  if (row?.exit_ok === false) return "N/A (command failed)";
  return row ? fmtMs(row[field]) : "N/A";
};
const coldCell = (tool, os, command) => {
  const info = competitorInfo(tool, os);
  if (!info.installed) return absentLabel(info);
  const rows = os === "windows" ? windows.cold_startup : results.cold_startup;
  const row = startupRow(rows, command);
  if (row?.exit_ok === false) return "N/A (command failed)";
  return row ? fmtMs(row.median_ms) : "N/A";
};
const rssCell = (tool, os) => {
  const info = competitorInfo(tool, os);
  if (!info.installed) return absentLabel(info);
  const rows = os === "windows" ? windows.warm_startup : results.warm_startup;
  const row = startupRow(rows, `${tool} --version`);
  return row ? fmtRss(row.peak_rss_bytes) : "N/A";
};
const sizeCell = (tool, os, field) => {
  const info = competitorInfo(tool, os);
  if (!info.installed) return absentLabel(info);
  if (tool === "fcode") {
    const sizes = os === "windows" ? windows.fcode_binary_bytes : results.fcode_binary_bytes;
    return fmtMb(sizes?.fcode);
  }
  return fmtMb(info[field]);
};
const versionCell = (tool, os) => {
  const info = competitorInfo(tool, os);
  if (!info.installed) return absentLabel(info);
  return info.version ?? "unknown";
};

const interactiveData = results.interactive ?? {};
const memoryData = results.memory_per_session ?? {};
const interactiveEntry = (tool, os) => {
  const data = os === "windows" ? windows.interactive : interactiveData;
  return data?.tools?.[tool] ?? { status: "not_measured", reason: "not recorded" };
};
const memoryEntry = (tool, os) => {
  const data = os === "windows" ? windows.memory_per_session : memoryData;
  return data?.tools?.[tool] ?? { status: "not_measured", reason: "not recorded" };
};
const fmtInteractiveMs = (entry) => (entry.status === "measured" ? fmtMs(entry.time_to_first_input_ms) : "N/A (not measured)");
const fmtInteractivePss = (entry) => (entry.status === "measured" ? fmtRss(entry.idle_pss_bytes) : "N/A (not measured)");
const fmtExtraPss = (entry) => (entry.status === "measured" && entry.additional_per_session_kib !== undefined ? fmtRss(Number(entry.additional_per_session_kib) * 1024) : "N/A (not measured)");

const CONTROL_PLANE_TOOLS = ["t3code"];
const controlPlane = results.control_plane ?? {};
const controlPlaneWindows = windows.control_plane ?? {};
const cpEntry = (tool, os) => {
  const data = os === "windows" ? controlPlaneWindows : controlPlane;
  return data?.tools?.[tool] ?? { category: "control_plane", installed: false, status: "not_measured", reason: "not recorded in this evidence file" };
};
const cpAbsentLabel = (info) => `N/A (${String(info.status ?? "not_measured").replace(/_/g, " ")})`;
const cpVersionCell = (tool, os) => {
  const info = cpEntry(tool, os);
  if (!info.installed) return cpAbsentLabel(info);
  return info.version ?? "unknown";
};
const cpSizeCell = (tool, os) => {
  const info = cpEntry(tool, os);
  if (!info.installed) return cpAbsentLabel(info);
  return fmtMb(info.binary_bytes);
};
const cpTreeCell = (tool, os) => {
  const info = cpEntry(tool, os);
  if (!info.installed) return cpAbsentLabel(info);
  return fmtMb(info.installed_tree_bytes);
};
const cpRows = (os, kind) => {
  const data = os === "windows" ? controlPlaneWindows : controlPlane;
  return data?.[kind] ?? [];
};
const cpHasStartup = ["ubuntu", "windows"].some((os) => ["warm_startup", "cold_startup"].some((kind) => cpRows(os, kind).length > 0));
const cpStartupCell = (tool, os, kind, command, field = "median_ms") => {
  const info = cpEntry(tool, os);
  if (!info.installed) return cpAbsentLabel(info);
  const row = startupRow(cpRows(os, kind), command);
  if (row?.exit_ok === false) return "N/A (command failed)";
  return row ? fmtMs(row[field]) : "N/A (not measured)";
};

const internal = results.internal ?? {};
const micro = internal.micro?.results ?? [];
const microValue = (name) => micro.find((row) => row.name === name)?.value;
const throughputValue = microValue("hash_edit_throughput");
const throughputCell = throughputValue === undefined || throughputValue === null ? "N/A" : `${Number(throughputValue).toFixed(0)} edits/s`;
const harnessCell = harness.passed === undefined || harness.total === undefined
  ? "N/A"
  : `${harness.passed}/${harness.total} (${harness.score_pct ?? 0}%)`;
const runnerUbuntu = results.environment?.runner ?? "GitHub-hosted ubuntu-latest";
const runnerWindows = windows.environment?.runner ?? "GitHub-hosted windows-latest";

const lines = [
  "# fcode neutral multi-competitor benchmark summary",
  "",
  `- Release: **${results.release ?? windows.release ?? "1.0.6"}**`,
  `- Commit: \`${results.commit ?? "unknown"}\``,
  `- Generated at: ${results.generated_at ?? "unknown"}`,
  `- Runners: ${runnerUbuntu} and ${runnerWindows}`,
  `- Workflow run: ${results.source_run ?? "workflow_dispatch on main"}`,
  "",
  "## Warm startup (`--version` median · peak RSS)",
  "",
  "| Tool | Ubuntu `--version` | Ubuntu RSS | Windows `--version` | Windows RSS |",
  "|---|---:|---:|---:|---:|",
  ...TOOLS.map((tool) => {
    const ubuntu = startupCell(tool, "ubuntu", `${tool} --version`);
    const win = startupCell(tool, "windows", `${tool} --version`);
    return `| \`${tool}\` | ${ubuntu} | ${rssCell(tool, "ubuntu")} | ${win} | ${rssCell(tool, "windows")} |`;
  }),
  "",
  "## Warm startup (`--help` median)",
  "",
  "| Tool | Ubuntu `--help` | Windows `--help` |",
  "|---|---:|---:|",
  ...TOOLS.map((tool) => `| \`${tool}\` | ${startupCell(tool, "ubuntu", `${tool} --help`)} | ${startupCell(tool, "windows", `${tool} --help`)} |`),
  "",
  "## Cold startup (`--version` / `--help` median)",
  "",
  "| Tool | Ubuntu `--version` | Ubuntu `--help` | Windows `--version` | Windows `--help` |",
  "|---|---:|---:|---:|---:|",
  ...TOOLS.map((tool) => `| \`${tool}\` | ${coldCell(tool, "ubuntu", `${tool} --version`)} | ${coldCell(tool, "ubuntu", `${tool} --help`)} | ${coldCell(tool, "windows", `${tool} --version`)} | ${coldCell(tool, "windows", `${tool} --help`)} |`),
  "",
  "## Installed footprint",
  "",
  "| Tool | Version (Ubuntu) | Ubuntu binary | Ubuntu package | Version (Windows) | Windows binary | Windows package |",
  "|---|---|---:|---:|---|---:|---:|",
  ...TOOLS.map((tool) => `| \`${tool}\` | ${versionCell(tool, "ubuntu")} | ${sizeCell(tool, "ubuntu", "binary_bytes")} | ${sizeCell(tool, "ubuntu", "installed_tree_bytes")} | ${versionCell(tool, "windows")} | ${sizeCell(tool, "windows", "binary_bytes")} | ${sizeCell(tool, "windows", "installed_tree_bytes")} |`),
  "",
  "## Separate control-plane reference (excluded from the single-binary CLI composite)",
  "",
  `- Category: \`${controlPlane.category ?? "control_plane"}\``,
  `- License: ${controlPlane.license ?? "MIT"}`,
  `- Trademark notice: ${controlPlane.trademark_notice ?? "Not affiliated with T3 Tools, Inc."}`,
  `- Note: ${controlPlane.note ?? "pingdotgg/t3code is an Electron and Node.js/TypeScript orchestration UI over external agent CLIs and ACP providers, not a standalone native agent loop."}`,
  "",
  "| Tool | Category | Ubuntu version | Ubuntu binary | Ubuntu package | Windows version | Windows binary | Windows package |",
  "|---|---|---|---:|---:|---|---:|---:|",
  ...CONTROL_PLANE_TOOLS.map((tool) => {
    const category = cpEntry(tool, "ubuntu").category ?? cpEntry(tool, "windows").category ?? "control_plane";
    return `| \`${tool}\` | ${category} | ${cpVersionCell(tool, "ubuntu")} | ${cpSizeCell(tool, "ubuntu")} | ${cpTreeCell(tool, "ubuntu")} | ${cpVersionCell(tool, "windows")} | ${cpSizeCell(tool, "windows")} | ${cpTreeCell(tool, "windows")} |`;
  }),
  "",
  ...(cpHasStartup
    ? [
        "### Control-plane startup (separate; not part of the agent CLI composite)",
        "",
        "| Tool | Ubuntu warm `--version` | Ubuntu warm `--help` | Windows warm `--version` | Windows warm `--help` | Ubuntu cold `--version` | Windows cold `--version` |",
        "|---|---:|---:|---:|---:|---:|---:|",
        ...CONTROL_PLANE_TOOLS.map((tool) => `| \`${tool}\` | ${cpStartupCell(tool, "ubuntu", "warm_startup", `${tool} --version`)} | ${cpStartupCell(tool, "ubuntu", "warm_startup", `${tool} --help`)} | ${cpStartupCell(tool, "windows", "warm_startup", `${tool} --version`)} | ${cpStartupCell(tool, "windows", "warm_startup", `${tool} --help`)} | ${cpStartupCell(tool, "ubuntu", "cold_startup", `${tool} --version`)} | ${cpStartupCell(tool, "windows", "cold_startup", `${tool} --version`)} |`),
        "",
      ]
    : []),
  ...(hasFairness
    ? [
        "## Time to first input and idle memory (Ubuntu)",
        "",
        "| Tool | Time to first input | Idle process-tree PSS |",
        "|---|---:|---:|",
        ...TOOLS.map((tool) => {
          const entry = interactiveEntry(tool, "ubuntu");
          return `| \`${tool}\` | ${fmtInteractiveMs(entry)} | ${fmtInteractivePss(entry)} |`;
        }),
        "",
        "## Memory per additional session (Ubuntu)",
        "",
        "| Tool | Additional PSS per session | Scope |",
        "|---|---:|---|",
        ...TOOLS.map((tool) => {
          const entry = memoryEntry(tool, "ubuntu");
          const scope = entry.status === "measured" ? (entry.scope ?? "") : (entry.reason ?? "");
          return `| \`${tool}\` | ${fmtExtraPss(entry)} | ${scope} |`;
        }),
        "",
        `Interactive method: ${interactiveData.method ?? "not recorded."}`,
        "",
        `Session memory method: ${memoryData.method ?? "not recorded."}`,
        "",
      ]
    : []),
  "## Internal engine metrics (Ubuntu runner)",
  "",
  "| Metric | Value |",
  "|---|---:|",
  `| Hash edit throughput | ${throughputCell} |`,
  `| MCP DuplexStream dispatch median | ${fmtMs(internal.mcp_dispatch?.median_ms)} |`,
  `| Hybrid memory median (1,000 events) | ${fmtMs(internal.hybrid_memory?.median_ms)} |`,
  `| Hermes Harness-Bench | ${harnessCell} |`,
  "",
  `Raw evidence: \`results.json\` and \`${harnessName}\` artifacts from this workflow run.`,
  "",
  "No workstation CPU, RAM, hostname, or personal paths are recorded. Numbers are from standard GitHub-hosted public runners (ubuntu-latest + windows-latest). Cells marked `N/A (not installed)` or `N/A (install failed)` mean the official CLI package was not measured on that runner.",
  "",
];

process.stdout.write(lines.join("\n"));
