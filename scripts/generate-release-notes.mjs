#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

// Build categorized, human-readable release notes from GitHub auto-generated
// notes, the release artifact checksum table, and install snippets. Also
// optionally updates CHANGELOG.md and the website release feed.
//
// The formatter is intentionally defensive: it strips leaked GitHub HTML
// comments, removes duplicate "## What's Changed" headings, and reclassifies
// unlabeled conventional-commit bullets from "Other Changes" into the right
// section so release notes stay clean even when a PR has no labels.

import { existsSync, mkdirSync, readFileSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const CATEGORY_ORDER = [
  "New Features",
  "UX & Parity",
  "Bug Fixes",
  "Performance & Benchmarks",
  "Security & Hygiene",
  "Documentation",
  "New Contributors",
  "Other Changes",
];

function parseArgs(argv) {
  const args = {
    tag: "v1.0.0",
    repo: "ftooling/fcode",
    notes: "",
    artifacts: "artifacts",
    date: new Date().toISOString().slice(0, 10),
    out: "",
    changelog: "",
    feed: "",
    dryRun: argv.includes("--dry-run"),
  };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    const value = argv[index + 1];
    if (flag === "--tag") { args.tag = value; index += 1; }
    else if (flag === "--repo") { args.repo = value; index += 1; }
    else if (flag === "--notes") { args.notes = value; index += 1; }
    else if (flag === "--artifacts") { args.artifacts = value; index += 1; }
    else if (flag === "--date") { args.date = value; index += 1; }
    else if (flag === "--out") { args.out = value; index += 1; }
    else if (flag === "--changelog") { args.changelog = value; index += 1; }
    else if (flag === "--feed") { args.feed = value; index += 1; }
  }
  return args;
}

function clean(text) {
  return String(text ?? "")
    .replace(/^\uFEFF/, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\r\n/g, "\n")
    .replace(/\s*\u2014\s*/g, ": ")
    .replace(/\s*\u2013\s*/g, "- ")
    .replace(/[ \t]+$/gm, "")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

function versionFromTag(tag) {
  return String(tag ?? "").replace(/^v/i, "");
}

function classifyConventional(title) {
  const plain = String(title ?? "").trim().toLowerCase();
  const match = /^([a-z]+)(?:\([^)]*\))?!?:/.exec(plain);
  if (match) {
    const kind = match[1];
    if (["feat", "feature"].includes(kind)) return "New Features";
    if (kind === "fix") return "Bug Fixes";
    if (kind === "perf") return "Performance & Benchmarks";
    if (kind === "docs" || kind === "doc") return "Documentation";
    if (kind === "security") return "Security & Hygiene";
    if (["ux", "ui", "style"].includes(kind)) return "UX & Parity";
  }
  if (/\b(security|vulnerab|cve)\b/.test(plain)) return "Security & Hygiene";
  if (/\b(docs?|documentation)\b/.test(plain)) return "Documentation";
  return "Other Changes";
}

function canonicalCategory(heading) {
  const lower = String(heading ?? "").trim().toLowerCase();
  if (lower === "new features" || lower === "features" || lower === "highlights") return "New Features";
  if (lower === "ux & parity" || lower === "ux and parity" || lower === "ux") return "UX & Parity";
  if (lower === "bug fixes" || lower === "fixes") return "Bug Fixes";
  if (lower === "performance & benchmarks" || lower === "performance" || lower === "benchmarks") {
    return "Performance & Benchmarks";
  }
  if (lower === "security & hygiene" || lower === "security" || lower === "hygiene") {
    return "Security & Hygiene";
  }
  if (lower === "documentation" || lower === "docs") return "Documentation";
  if (lower === "new contributors") return "New Contributors";
  return "Other Changes";
}

/**
 * Normalize auto-generated GitHub release notes into a clean, categorized
 * bullet layout. Returns `{ notes, fullChangelog }`.
 */
export function formatReleaseNotes(autoNotes) {
  const cleaned = clean(autoNotes);
  if (!cleaned) return { notes: "See the commit history for this release.", fullChangelog: "" };
  const lines = cleaned.split("\n");
  const sections = new Map(CATEGORY_ORDER.map((title) => [title, []]));
  const extraLines = [];
  let fullChangelog = "";
  let current = "Other Changes";
  let sawHeading = false;

  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line) continue;
    if (/^##\s+What'?s Changed\s*$/i.test(line)) continue;
    if (/^\*\*Full Changelog\*\*:/i.test(line)) {
      fullChangelog = line.replace(/^\*\*Full Changelog\*\*:\s*/i, "").trim();
      continue;
    }
    const heading = /^#{2,3}\s+(.+)$/.exec(line);
    if (heading) {
      sawHeading = true;
      current = canonicalCategory(heading[1]);
      continue;
    }
    if (/^[-*]\s+/.test(line)) {
      const target = current === "Other Changes"
        ? classifyConventional(line.replace(/^[-*]\s+/, "").split(/\s+by\s+@/i)[0])
        : current;
      sections.set(target, [...(sections.get(target) ?? []), line]);
      continue;
    }
    extraLines.push(line);
  }

  if (!sawHeading) {
    // Flat bullet list: classify each entry by conventional title.
    for (const line of lines) {
      if (/^##\s+What'?s Changed\s*$/i.test(line)) continue;
      if (/^\*\*Full Changelog\*\*:/i.test(line)) continue;
      if (/^[-*]\s+/.test(line)) {
        const target = classifyConventional(line.replace(/^[-*]\s+/, "").split(/\s+by\s+@/i)[0]);
        sections.set(target, [...(sections.get(target) ?? []), line]);
      } else if (line) {
        extraLines.push(line);
      }
    }
  }

  const out = [];
  if (extraLines.length > 0) {
    out.push(...extraLines);
    out.push("");
  }
  for (const title of CATEGORY_ORDER) {
    const items = sections.get(title) ?? [];
    if (items.length === 0) continue;
    out.push(`### ${title}`, "", ...items, "");
  }
  if (out.length === 0) out.push("See the commit history for this release.", "");
  if (fullChangelog) out.push(`**Full Changelog**: ${fullChangelog}`);
  return { notes: out.join("\n").trim(), fullChangelog };
}

function parseChecksums(artifactsDir) {
  const sumsPath = resolve(artifactsDir, "SHA256SUMS.txt");
  if (!existsSync(sumsPath)) return [];
  return readFileSync(sumsPath, "utf8")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line) => {
      const match = /^([0-9a-fA-F]{64})\s+\*?(.+)$/.exec(line);
      if (!match) return null;
      const name = match[2].trim().replace(/^\.\//, "");
      return { hash: match[1].toLowerCase(), name };
    })
    .filter(Boolean);
}

function renderBody(args, autoNotes, checksums) {
  const version = versionFromTag(args.tag);
  const releaseUrl = `https://github.com/${args.repo}/releases/tag/${args.tag}`;
  const { notes } = formatReleaseNotes(autoNotes);
  const lines = [];
  lines.push("## What's Changed", "", notes, "");
  lines.push("## Downloads and checksums", "");
  lines.push("`SHA256SUMS.txt` covers every artifact in this release. Verify downloads before running them.");
  lines.push("");
  if (checksums.length > 0) {
    lines.push("| Artifact | SHA-256 |", "|---|---|");
    for (const entry of checksums) {
      const assetUrl = `https://github.com/${args.repo}/releases/download/${args.tag}/${encodeURIComponent(entry.name)}`;
      lines.push(`| [\`${entry.name}\`](${assetUrl}) | \`${entry.hash}\` |`);
    }
    lines.push("");
  } else {
    lines.push(`See the [release assets](${releaseUrl}) for binaries, installers, and \`SHA256SUMS.txt\`.`);
    lines.push("");
  }
  lines.push("## Install", "");
  lines.push("### Linux and macOS", "", "```bash");
  lines.push(`curl -fsSL https://raw.githubusercontent.com/${args.repo}/main/scripts/install.sh | FCODE_VERSION=${version} bash`);
  lines.push("```", "");
  lines.push("### Windows PowerShell", "", "```powershell");
  lines.push(`$env:FCODE_VERSION = "${version}"; irm https://raw.githubusercontent.com/${args.repo}/main/scripts/install.ps1 | iex`);
  lines.push("```", "");
  lines.push("### Package managers", "", "```bash");
  lines.push("brew tap ftooling/tap");
  lines.push("brew install fcode");
  lines.push("```", "");
  lines.push("## Verify the checksums", "", "```bash");
  lines.push(`curl -fsSLO https://github.com/${args.repo}/releases/download/${args.tag}/SHA256SUMS.txt`);
  lines.push("sha256sum -c SHA256SUMS.txt");
  lines.push("```", "");
  lines.push(`Release page: ${releaseUrl}`);
  return `${lines.join("\n").trim()}\n`;
}

function changelogNotes(autoNotes) {
  const { notes } = formatReleaseNotes(autoNotes);
  return notes;
}

function updateChangelog(path, args, autoNotes) {
  const version = versionFromTag(args.tag);
  const entryHeader = `## [${version}] - ${args.date}`;
  const existing = existsSync(path) ? readFileSync(path, "utf8") : "# Changelog\n\nAll notable changes to fcode are documented here.\n";
  const escapedVersion = version.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  if (new RegExp(`^## \\[${escapedVersion}\\](?:\\s+-\\s+\\S+)?$`, "m").test(existing)) return false;
  const notes = clean(autoNotes)
    ? changelogNotes(autoNotes)
    : "Release notes are published on the GitHub Releases page.";
  const entry = `${entryHeader}\n\n${notes}\n\n`;
  const marker = "## [Unreleased]";
  let next;
  if (existing.includes(marker)) {
    const index = existing.indexOf(marker);
    const afterLine = existing.indexOf("\n", index);
    next = `${existing.slice(0, afterLine + 1)}\n${entry}${existing.slice(afterLine + 1).replace(/^\n+/, "")}`;
  } else {
    const firstHeading = existing.indexOf("\n## ");
    next = firstHeading === -1
      ? `${existing.trimEnd()}\n\n${entry}`
      : `${existing.slice(0, firstHeading + 1)}${entry}${existing.slice(firstHeading + 1)}`;
  }
  writeFileSync(path, next, "utf8");
  return true;
}

function updateFeed(path, args, autoNotes) {
  let feed = { schema_version: 1, releases: [] };
  if (existsSync(path)) {
    try {
      const parsed = JSON.parse(readFileSync(path, "utf8"));
      if (parsed && Array.isArray(parsed.releases)) feed = parsed;
    } catch {
      feed = { schema_version: 1, releases: [] };
    }
  }
  if (feed.releases.some((entry) => entry.tag === args.tag)) return false;
  const notes = clean(autoNotes)
    ? changelogNotes(autoNotes)
    : "Release notes are published on the GitHub Releases page.";
  feed.releases.unshift({
    tag: args.tag,
    version: versionFromTag(args.tag),
    name: `fcode ${args.tag}`,
    published_at: `${args.date}T00:00:00Z`,
    url: `https://github.com/${args.repo}/releases/tag/${args.tag}`,
    notes,
  });
  feed.releases = feed.releases.slice(0, 20);
  writeFileSync(path, `${JSON.stringify(feed, null, 2)}\n`, "utf8");
  return true;
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  let autoNotes = "";
  if (args.notes) {
    autoNotes = existsSync(args.notes) ? readFileSync(args.notes, "utf8") : args.notes;
  }
  const checksums = parseChecksums(args.artifacts);
  const body = renderBody(args, autoNotes, checksums);

  if (args.dryRun) {
    process.stdout.write(body);
    const dryRunSuffix = `.dry-run-${process.pid}-${Date.now()}`;
    if (args.changelog) {
      mkdirSync(dirname(resolve(args.changelog)), { recursive: true });
      const tmp = `${args.changelog}${dryRunSuffix}`;
      writeFileSync(tmp, existsSync(args.changelog) ? readFileSync(args.changelog, "utf8") : "# Changelog\n");
      const changed = updateChangelog(tmp, args, autoNotes);
      console.error(`DRY_RUN: changelog would ${changed ? "change" : "stay unchanged"} (${tmp})`);
      try { unlinkSync(tmp); } catch { /* ignore */ }
    }
    if (args.feed) {
      mkdirSync(dirname(resolve(args.feed)), { recursive: true });
      const tmp = `${args.feed}${dryRunSuffix}`;
      if (existsSync(args.feed)) writeFileSync(tmp, readFileSync(args.feed, "utf8"));
      else writeFileSync(tmp, `${JSON.stringify({ schema_version: 1, releases: [] }, null, 2)}\n`);
      const changed = updateFeed(tmp, args, autoNotes);
      console.error(`DRY_RUN: feed would ${changed ? "change" : "stay unchanged"} (${tmp})`);
      try { unlinkSync(tmp); } catch { /* ignore */ }
    }
  } else {
    if (args.out) {
      mkdirSync(dirname(resolve(args.out)), { recursive: true });
      writeFileSync(args.out, body, "utf8");
    } else {
      process.stdout.write(body);
    }
    if (args.changelog && updateChangelog(args.changelog, args, autoNotes)) {
      console.error(`Updated ${args.changelog}`);
    }
    if (args.feed && updateFeed(args.feed, args, autoNotes)) {
      console.error(`Updated ${args.feed}`);
    }
  }
}

const invokedDirectly = process.argv[1] && resolve(process.argv[1]) === resolve(fileURLToPath(import.meta.url));
if (invokedDirectly) {
  main();
}
