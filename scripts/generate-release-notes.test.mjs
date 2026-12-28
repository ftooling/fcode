// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { formatReleaseNotes } from "./generate-release-notes.mjs";

const script = resolve(fileURLToPath(import.meta.url), "../generate-release-notes.mjs");

test("release notes strip HTML comments and duplicate What's Changed headers", () => {
  const auto = `<!-- Release notes generated using configuration in .github/release.yml at v1.0.4 -->

## What's Changed
### Other Changes
* feat(providers): support imported custom providers by @contributor in https://github.com/ftooling/fcode/pull/20
* fix(desktop): repair branch switcher by @maintainer in https://github.com/ftooling/fcode/pull/21
* docs: refresh settings guide by @maintainer in https://github.com/ftooling/fcode/pull/22

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.2...v1.0.4`;
  const { notes, fullChangelog } = formatReleaseNotes(auto);
  assert.ok(!notes.includes("<!--"));
  assert.ok(!notes.includes("## What's Changed"));
  assert.equal((notes.match(/### New Features/g) ?? []).length, 1);
  assert.equal((notes.match(/### Bug Fixes/g) ?? []).length, 1);
  assert.equal((notes.match(/### Documentation/g) ?? []).length, 1);
  assert.ok(notes.includes("support imported custom providers"));
  assert.ok(notes.includes("repair branch switcher"));
  assert.ok(notes.includes("refresh settings guide"));
  assert.equal(fullChangelog, "https://github.com/ftooling/fcode/compare/v1.0.2...v1.0.4");
});

test("release notes keep New Contributors heading with contributor bullets", () => {
  const auto = `## What's Changed
### New Features
* feat: main change by @maintainer in https://github.com/ftooling/fcode/pull/21

## New Contributors
* @contributor made their first contribution in https://github.com/ftooling/fcode/pull/20

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.2...v1.0.4`;
  const { notes } = formatReleaseNotes(auto);
  assert.ok(notes.includes("### New Contributors"));
  assert.ok(notes.includes("@contributor made their first contribution"));
  assert.ok(!notes.includes("\n## New Contributors"));
});

test("release notes drop What's Changed heading from flat uncategorized lists", () => {
  const auto = `## What's Changed
- fix: repair flat notes by @contributor in https://github.com/ftooling/fcode/pull/27
**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.2...v1.0.4`;
  const { notes, fullChangelog } = formatReleaseNotes(auto);
  assert.ok(!notes.includes("## What's Changed"));
  assert.ok(notes.includes("### Bug Fixes"));
  assert.ok(notes.includes("@contributor"));
  assert.equal(fullChangelog, "https://github.com/ftooling/fcode/compare/v1.0.2...v1.0.4");
});

test("release notes command renders checksum table and updates changelog and feed once", () => {
  const dir = mkdtempSync(join(tmpdir(), "fcode-notes-"));
  const artifacts = join(dir, "artifacts");
  mkdirSync(artifacts);
  writeFileSync(
    join(artifacts, "SHA256SUMS.txt"),
    "a".repeat(64) + "  fcode-v1.0.4-x86_64-unknown-linux-gnu.tar.gz\n",
  );
  const notesPath = join(dir, "auto.md");
  writeFileSync(notesPath, "<!-- generated -->\n## What's Changed\n### New Features\n* feat: clean notes\n");
  const changelog = join(dir, "CHANGELOG.md");
  const feed = join(dir, "releases.json");
  writeFileSync(changelog, "# Changelog\n\nAll notable changes to fcode are documented here.\n\n## [Unreleased]\n");
  writeFileSync(feed, JSON.stringify({ schema_version: 1, releases: [] }) + "\n");
  const out = join(dir, "notes.md");
  execFileSync(process.execPath, [
    script,
    "--tag", "v1.0.4",
    "--repo", "ftooling/fcode",
    "--notes", notesPath,
    "--artifacts", artifacts,
    "--date", "2026-12-20",
    "--out", out,
    "--changelog", changelog,
    "--feed", feed,
  ]);
  const body = readFileSync(out, "utf8");
  assert.equal((body.match(/## What's Changed/g) ?? []).length, 1);
  assert.ok(!body.includes("<!--"));
  assert.ok(body.includes("fcode-v1.0.4-x86_64-unknown-linux-gnu.tar.gz"));
  assert.ok(body.includes("### New Features"));
  assert.ok(body.includes("## Install"));
  assert.ok(body.includes("scripts/install.sh"));
  assert.ok(body.includes("scripts/install.ps1"));
  assert.ok(!/brew|scoop|winget|package managers/i.test(body));
  const savedChangelog = readFileSync(changelog, "utf8");
  assert.ok(savedChangelog.includes("## [1.0.4] - 2026-12-20"));
  assert.ok(!savedChangelog.includes("<!--"));
  const savedFeed = JSON.parse(readFileSync(feed, "utf8"));
  assert.equal(savedFeed.releases[0].tag, "v1.0.4");
  assert.ok(!savedFeed.releases[0].notes.includes("<!--"));
});

test("release notes classify real v1.0.4 bullets and keep contributor attribution", () => {
  const auto = `## What's Changed
### Other Changes
* fix(providers): validate entries, skip corrupt records, and support custom provider deletion by @contributor in https://github.com/ftooling/fcode/pull/20
* feat(desktop): add branch switcher and markdown release notes by @maintainer in https://github.com/ftooling/fcode/pull/23
* perf(daemon): cache provider probes by @maintainer in https://github.com/ftooling/fcode/pull/24
* docs: publish privacy policy by @maintainer in https://github.com/ftooling/fcode/pull/25
* chore: refresh workflows by @maintainer in https://github.com/ftooling/fcode/pull/26

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.2...v1.0.4`;
  const { notes } = formatReleaseNotes(auto);
  assert.ok(notes.includes("### New Features"));
  assert.ok(notes.includes("### Bug Fixes"));
  assert.ok(notes.includes("### Performance & Benchmarks"));
  assert.ok(notes.includes("### Documentation"));
  assert.ok(notes.includes("### Other Changes"));
  assert.ok(notes.includes("@contributor"));
});

test("release notes skip duplicate changelog heading when date differs for same version", () => {
  const dir = mkdtempSync(join(tmpdir(), "fcode-notes-dup-"));
  const artifacts = join(dir, "artifacts");
  mkdirSync(artifacts);
  const changelog = join(dir, "CHANGELOG.md");
  writeFileSync(
    changelog,
    "# Changelog\n\n## [1.0.8] - 2026-12-26\n\n- existing entry\n",
  );
  execFileSync(process.execPath, [
    script,
    "--tag", "v1.0.8",
    "--repo", "ftooling/fcode",
    "--artifacts", artifacts,
    "--date", "2026-12-28",
    "--changelog", changelog,
  ]);
  const saved = readFileSync(changelog, "utf8");
  assert.equal((saved.match(/## \[1\.0\.8\]/g) ?? []).length, 1);
  assert.ok(saved.includes("## [1.0.8] - 2026-12-26"));
});
