#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Version parity gate: the workspace package version in Cargo.toml is the
# single source of truth for the current release version. Generated sites,
# package manifests, release metadata, and current-version docs must agree.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

fail=0

version="$(
  awk '
    /^\[workspace\.package\]$/ { in_pkg = 1; next }
    /^\[/ { in_pkg = 0 }
    in_pkg && $1 == "version" {
      gsub(/"/, "", $3)
      print $3
      exit
    }
  ' Cargo.toml
)"
if [ -z "$version" ]; then
  echo "VERSION_PARITY_FAIL: could not read [workspace.package].version from Cargo.toml" >&2
  exit 1
fi
echo "canonical version: $version"

is_prerelease_version() {
  printf '%s\n' "$1" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*$'
}

is_stable_version() {
  printf '%s\n' "$1" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+$'
}

check_eq() {
  local label="$1" actual="$2" expected="$3"
  if [ "$actual" != "$expected" ]; then
    echo "VERSION_PARITY_FAIL: $label is '$actual', expected '$expected'" >&2
    fail=1
  else
    echo "ok: $label = $actual"
  fi
}

json_string_field() {
  local file="$1" expr="$2" label="$3"
  if [ ! -f "$file" ] || [ ! -r "$file" ]; then
    echo "VERSION_PARITY_FAIL: missing or unreadable $label file: $file" >&2
    return 1
  fi
  node -e "const fs=require('node:fs'); const data=JSON.parse(fs.readFileSync(process.argv[1],'utf8')); const value=(${expr})(data); if (typeof value !== 'string' || value.length === 0) { console.error('VERSION_PARITY_FAIL: missing or non-string ' + process.argv[2] + ' in ' + process.argv[1]); process.exit(2); } process.stdout.write(value);" "$file" "$label"
}

# Shared Node scanner for every current-release check. It extracts each
# semantic-version claim independently so a line mentioning the current
# version cannot hide a stale claim next to it.
node_parity() {
  node - "$@" <<'NODE'
const fs = require('node:fs');
const path = require('node:path');

const mode = process.argv[2];
const version = process.argv[3];
const currentTag = `v${version}`;
const args = process.argv.slice(4);

const ARCHIVE_EXTENSIONS = String.raw`(?:tar\.(?:gz|xz|bz2|zst)|tgz|zip|deb|AppImage|rpm|pkg|msi)`;
const TARGET_SUFFIX = String.raw`-(?:x86_64|aarch64)-(?:unknown-linux-gnu|apple-darwin|pc-windows-msvc)(?![0-9A-Za-z_-])`;
const ARCHIVE_SUFFIX = String.raw`\.${ARCHIVE_EXTENSIONS}(?![0-9A-Za-z])`;
const ARCHIVE_SUFFIX_AT_END_RE = new RegExp(String.raw`(?:${ARCHIVE_SUFFIX})$`);
const VERSION_BOUNDARY = String.raw`(?=${TARGET_SUFFIX}|(?![0-9A-Za-z-]|\.[0-9A-Za-z]))`;
const PRERELEASE_ID = String.raw`(?:[0-9A-Za-z]|(?!${TARGET_SUFFIX})-)+`;
const VERSION_CORE = String.raw`\d+\.\d+\.\d+(?:(?!${TARGET_SUFFIX})-${PRERELEASE_ID}(?:\.${PRERELEASE_ID})*)?(?:${ARCHIVE_SUFFIX})?`;
const VERSION_RE = new RegExp(String.raw`(?<![0-9A-Za-z])v(${VERSION_CORE})${VERSION_BOUNDARY}`, 'g');
const UNPREFIXED_FCODE_VERSION_RE = new RegExp(
  String.raw`(?<=\bfcode[ _-])(${VERSION_CORE})${VERSION_BOUNDARY}`,
  'gi',
);
const RUNTIME_NAME = String.raw`(?:node(?:\.js)?|nodejs|rust(?:c)?|python3?|go(?:lang)?|deno|bun|npm|pnpm|yarn|git|tauri|webview2|cargo|typescript|vite|vue(?:press)?|vitepress|webkitgtk|gtk|docker|dotnet|java|jdk|jre|ruby|php|perl|cmake|ninja|clang|gcc|llvm|msvc|bash|zsh|powershell|windows|macos|linux|ubuntu|debian|fedora|android|ios)`;
const RUNTIME_REQUIREMENT_BEFORE_RE = new RegExp(
  String.raw`(?:^|[^0-9A-Za-z_.-])${RUNTIME_NAME}(?:\s*(?:(?:version|lts|minimum|min|at least)\b|>=?|<=?|~|\^|=|@|\(|\[|:|,|\|))*\s*$`,
  'i',
);
const TOKEN_DELIMITERS = /[\s"'\x60<>()\[\]{}]/;
const THIRD_PARTY_TOOL_PATTERN =
  'opencode|sqlite-vec|claude(?:-code)?|codex(?:-cli)?|gemini(?:-cli)?|aider|continue|jcode|goose|crush|pi|t3code|t3|dsh|deepseek\\s+harness';
// Competitor names may be namespaced, as in `vendor/opencode`.
const THIRD_PARTY_TOOL_NAME_PATTERN = `(?:${THIRD_PARTY_TOOL_PATTERN}|[A-Za-z0-9_.-]+/(?:${THIRD_PARTY_TOOL_PATTERN}))`;
const THIRD_PARTY_TOOL_NAME_ONLY_RE = new RegExp(
  `^(?:${THIRD_PARTY_TOOL_NAME_PATTERN})$`,
  'i',
);
const THIRD_PARTY_NAME_TAIL_RE = new RegExp(
  '(?:^|[^0-9A-Za-z_.-])`?' + THIRD_PARTY_TOOL_NAME_PATTERN + '`?$',
  'i',
);
const THIRD_PARTY_ALIAS_TAIL_RE = /`([^`]+)`\)$/;

function isThirdPartyToolName(name) {
  return THIRD_PARTY_TOOL_NAME_ONLY_RE.test(name);
}

// True when a backtick-wrapped alias at the end of text is a competitor name.
function endsWithThirdPartyAliasReference(text) {
  const aliasMatch = THIRD_PARTY_ALIAS_TAIL_RE.exec(text);
  if (!aliasMatch || !isThirdPartyToolName(aliasMatch[1])) return false;
  const before = text.slice(0, aliasMatch.index);
  return /(?:^|[^0-9A-Za-z_.-])$/.test(before);
}

// True when text ends with a third-party competitor reference. A closing
// parenthesis is only accepted for an explicitly backtick-wrapped alias.
function endsWithThirdPartyReference(text) {
  if (endsWithThirdPartyAliasReference(text)) return true;
  return THIRD_PARTY_NAME_TAIL_RE.test(text);
}

function isThirdPartyPrefix(prefix) {
  let text = prefix.replace(/\s+$/, '');
  // A trailing "(" is allowed, as in "`sqlite-vec` (v0.1.9)".
  if (text.endsWith('(')) {
    text = text.slice(0, -1).replace(/\s+$/, '');
  }
  return endsWithThirdPartyReference(text);
}

function isThirdPartyPreviousLine(previousLine) {
  return endsWithThirdPartyReference(previousLine.replace(/\s+$/, ''));
}

function fail(message) {
  console.error(`VERSION_PARITY_FAIL: ${message}`);
  process.exitCode = 1;
}

function readRequired(file) {
  try {
    const stat = fs.statSync(file);
    if (!stat.isFile()) throw new Error('not a regular file');
    return fs.readFileSync(file, 'utf8');
  } catch (error) {
    fail(`required input is missing or unreadable: ${file} (${error.message})`);
    return null;
  }
}

function surroundingTokenBounds(line, start, end) {
  let left = start;
  while (left > 0 && !TOKEN_DELIMITERS.test(line[left - 1])) left -= 1;
  let right = end;
  while (right < line.length && !TOKEN_DELIMITERS.test(line[right])) right += 1;
  while (right > end && /[.,;:!?]/.test(line[right - 1])) right -= 1;
  return { left, right };
}

function isArchiveFilenameContext(line, start, end) {
  const bounds = surroundingTokenBounds(line, start, end);
  const prefix = line.slice(bounds.left, start);
  if (/\/releases\/tag\//.test(prefix)) return false;
  const downloadMarker = '/releases/download/';
  const downloadIndex = prefix.lastIndexOf(downloadMarker);
  if (downloadIndex !== -1) {
    return prefix.slice(downloadIndex + downloadMarker.length).includes('/');
  }
  const token = line.slice(bounds.left, bounds.right);
  if (token.includes('/')) return true;
  return /[A-Za-z0-9][-_]$/.test(prefix);
}

function normalizeArchiveSuffix(core, line, start, end) {
  const suffixMatch = ARCHIVE_SUFFIX_AT_END_RE.exec(core);
  if (!suffixMatch || !isArchiveFilenameContext(line, start, end)) {
    return { core, end };
  }
  const trimmed = core.slice(0, core.length - suffixMatch[0].length);
  return { core: trimmed, end: end - (core.length - trimmed.length) };
}

function isDependencyRequirementVersion(line, start) {
  return RUNTIME_REQUIREMENT_BEFORE_RE.test(line.slice(0, start));
}

function versionTokens(line) {
  const out = [];
  for (const pattern of [VERSION_RE, UNPREFIXED_FCODE_VERSION_RE]) {
    pattern.lastIndex = 0;
    let match;
    while ((match = pattern.exec(line)) !== null) {
      const core = pattern === VERSION_RE ? match[1] : match[0];
      const normalized = normalizeArchiveSuffix(core, line, match.index, match.index + match[0].length);
      if (isDependencyRequirementVersion(line, match.index)) continue;
      out.push({ tag: `v${normalized.core}`, start: match.index, end: normalized.end });
    }
  }
  out.sort((left, right) => left.start - right.start);
  return out;
}

function parseVersion(tag) {
  const match = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?$/.exec(tag);
  if (!match) return null;
  return {
    core: [Number(match[1]), Number(match[2]), Number(match[3])],
    prerelease: match[4] ? match[4].split('.') : [],
  };
}

function compareNumericIdentifiers(left, right) {
  const leftNormalized = left.replace(/^0+(?=\d)/, '');
  const rightNormalized = right.replace(/^0+(?=\d)/, '');
  if (leftNormalized.length !== rightNormalized.length) {
    return leftNormalized.length < rightNormalized.length ? -1 : 1;
  }
  if (leftNormalized === rightNormalized) return 0;
  return leftNormalized < rightNormalized ? -1 : 1;
}

function comparePrerelease(left, right) {
  if (left.length === 0 && right.length === 0) return 0;
  if (left.length === 0) return 1;
  if (right.length === 0) return -1;
  const length = Math.max(left.length, right.length);
  for (let index = 0; index < length; index += 1) {
    if (index >= left.length) return -1;
    if (index >= right.length) return 1;
    const leftIdentifier = left[index];
    const rightIdentifier = right[index];
    const leftNumeric = /^\d+$/.test(leftIdentifier);
    const rightNumeric = /^\d+$/.test(rightIdentifier);
    if (leftNumeric && rightNumeric) {
      const numericOrder = compareNumericIdentifiers(leftIdentifier, rightIdentifier);
      if (numericOrder !== 0) return numericOrder;
    } else if (leftNumeric) {
      return -1;
    } else if (rightNumeric) {
      return 1;
    } else if (leftIdentifier !== rightIdentifier) {
      return leftIdentifier < rightIdentifier ? -1 : 1;
    }
  }
  return 0;
}

function isOlder(tag, base) {
  const left = parseVersion(tag);
  const right = parseVersion(base);
  if (!left || !right) return false;
  for (let index = 0; index < 3; index += 1) {
    if (left.core[index] !== right.core[index]) return left.core[index] < right.core[index];
  }
  return comparePrerelease(left.prerelease, right.prerelease) < 0;
}

function escapeRegExp(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function insideRanges(token, ranges) {
  return ranges.some(([start, end]) => token.start >= start && token.end <= end);
}

function isHistoricalBenchmarkToken(token, line, previousLine, nextLine, flags) {
  if (!flags.isBenchmarkPage && !flags.isComparePage && !flags.isStandardsPage && !flags.isReadme) {
    return false;
  }
  const before = line.slice(0, token.start);
  const after = line.slice(token.end);
  const afterTrim = after.trimStart();

  // Explicit evidence labels attached to the version token itself.
  if (/^evidence(?![A-Za-z])/i.test(afterTrim) || /^kanıtı/.test(afterTrim)) return true;
  if (/^\(?`benchmarks\/results\.json`/.test(afterTrim)) return true;
  if (/(?:recorded on|kaydedildi)\s*$/i.test(previousLine) && before.trim() === '') return true;
  if (/^üzerinde kaydedildi/.test(afterTrim)) return true;

  // Measurement-vintage disclaimers attached to this specific token.
  if (/has been recorded on\s+$/i.test(before) && /^yet\b/.test(afterTrim)) return true;
  if (/\bno\s+$/.test(before) && /^benchmark run has been recorded\b/i.test(afterTrim)) return true;
  if (/^üzerinde henüz bir kıyaslama çalıştırması kaydedilmedi/.test(afterTrim)) return true;
  if (
    /henüz\s+$/.test(before) &&
    /^için bir kıyaslama çalıştırması/.test(afterTrim) &&
    /kaydedilmedi/.test(nextLine)
  ) {
    return true;
  }

  // Verified benchmark runs and recorded evidence artifacts.
  if (/(?:verified|doğrulanmış)\s+$/i.test(before) && /^(?:run|çalıştırmasında)\b/i.test(afterTrim)) return true;
  if (/^run\b/.test(afterTrim) && /\brecorded in\b/i.test(line)) return true;
  if (
    /^çalıştırması/.test(afterTrim) &&
    /kayıtlıdır/.test(line) &&
    /benchmarks\/results\.json|harness-bench-v\d/.test(line)
  ) {
    return true;
  }

  // Measurement-vintage labels in benchmark chart alt text and captions.
  if (
    flags.isBenchmarkPage &&
    /(?:alt=|<figcaption>|figcaption)/.test(line) &&
    /^(?:in MiB\b|\(MiB\)|CI\b)/.test(afterTrim)
  ) {
    return true;
  }

  return false;
}

function discoverMarkdown(rootDir) {
  const found = [];
  function walk(dir) {
    let entries;
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch (error) {
      throw new Error(`cannot read directory ${dir}: ${error.message}`);
    }
    entries.sort((left, right) => (left.name < right.name ? -1 : left.name > right.name ? 1 : 0));
    for (const entry of entries) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        if (entry.name === 'node_modules' || entry.name === 'dist' || entry.name === 'cache') continue;
        walk(full);
      } else if (entry.isFile() && entry.name.endsWith('.md')) {
        found.push(full);
      }
    }
  }
  walk(rootDir);
  return found.sort();
}

function scanClaims(file, text, options = {}) {
  const findings = [];
  const lines = text.split(/\r?\n/);
  let inDatedHistoricalSection = false;
  let currentPage = file;

  for (let index = 0; index < lines.length; index += 1) {
    const line = lines[index];
    const lineNo = index + 1;
    let ruleFile = file;

    if (options.llmsFull) {
      const marker = /^<!-- page: .*\/fcode\/(.+\.md) -->$/.exec(line.trim());
      if (marker) {
        currentPage = `website/${marker[1]}`;
        inDatedHistoricalSection = false;
        continue;
      }
      ruleFile = currentPage;
    }

    const fileNorm = ruleFile.replace(/\\/g, '/');
    const isChangelog = /(?:^|\/)changelog\.md$/.test(fileNorm);

    // Section boundaries must be processed even when a heading line has no
    // version token, so a non-release heading clears historical state.
    if (isChangelog && /^##\s/.test(line)) {
      const heading = /^##\s+.*\bv(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\s+\(\d{4}-\d{2}-\d{2}\)/.exec(line);
      if (heading) {
        const headingTag = `v${heading[1]}`;
        inDatedHistoricalSection = headingTag !== currentTag && isOlder(headingTag, currentTag);
      } else {
        inDatedHistoricalSection = false;
      }
    }

    const tokens = versionTokens(line);
    if (tokens.length === 0) continue;
    if (isChangelog && inDatedHistoricalSection) continue;

    const isBenchmarkPage = /(?:^|\/)benchmarks\.md$/.test(fileNorm);
    const isComparePage = /(?:^|\/)compare\.md$/.test(fileNorm);
    const isStandardsPage = /(?:^|\/)standards\.md$/.test(fileNorm);
    const isReadme = /(?:^|\/)README(?:\.tr)?\.md$/.test(fileNorm);
    const previousLine = index > 0 ? lines[index - 1] : '';
    const nextLine = index + 1 < lines.length ? lines[index + 1] : '';
    const benchmarkFlags = { isBenchmarkPage, isComparePage, isStandardsPage, isReadme };

    // Only explicit changelog diff links are historical metadata: the
    // "Full diff from vX" / "vX ile tam fark" label and the compare URL
    // target itself. Every other version token on the line is still checked.
    const isChangelogSurface = isChangelog || Boolean(options.llmsPlain) || Boolean(options.llmsFull);
    const exemptRanges = [];
    if (isChangelogSurface) {
      const diffLinkPatterns = [
        /\[Full diff from v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?\]\(https:\/\/github\.com\/ftooling\/fcode\/compare\/v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?\.\.\.v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?\)/g,
        /\[v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)? ile tam fark\]\(https:\/\/github\.com\/ftooling\/fcode\/compare\/v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?\.\.\.v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?\)/g,
      ];
      for (const pattern of diffLinkPatterns) {
        for (const match of line.matchAll(pattern)) {
          exemptRanges.push([match.index, match.index + match[0].length]);
        }
      }
      for (const match of line.matchAll(/https:\/\/github\.com\/ftooling\/fcode\/compare\/[^\s)"']+/g)) {
        exemptRanges.push([match.index, match.index + match[0].length]);
      }
    }

    const firstTag = tokens[0].tag;
    const isChangelogMetadata =
      (isChangelog && /^(?:description|tagline):/.test(line)) ||
      (options.llmsPlain &&
        /\[(?:Changelog|Sürüm Notları)\]\(/.test(line) &&
        /(?:Release notes for fcode|: fcode v)/.test(line) &&
        !/\bRelease v\d/.test(line));
    const isChangelogTableRow =
      isChangelog &&
      /^\|\s*v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?\s*\|/.test(line) &&
      /\|\s*\d{4}-\d{2}-\d{2}\s*\|/.test(line) &&
      /\/releases\/tag\//.test(line);
    const isHistoricalCaptureCopy =
      /website\/\.vitepress\/theme\/locales\/(?:site|home)\.ts$/.test(fileNorm) &&
      /(?:historical|tarihsel)/i.test(line);
    const isHistoricalWarningTitle =
      /^::: warning (?:What )?v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)? (?:ships|ne sunar)\b/.test(line);

    for (const token of tokens) {
      if (token.tag === currentTag) continue;

      const before = line.slice(0, token.start);
      const after = line.slice(token.end);

      if (insideRanges(token, exemptRanges)) continue;

      if (isChangelogMetadata && token.tag !== firstTag && isOlder(token.tag, currentTag)) continue;

      if (isChangelogTableRow && isOlder(token.tag, currentTag)) continue;

      if (isHistoricalCaptureCopy && isOlder(token.tag, currentTag)) continue;

      if (before.endsWith('harness-bench-')) continue;

      const immediatePrefix = before;
      if (isThirdPartyPrefix(immediatePrefix)) {
        continue;
      }

      if (
        isBenchmarkPage &&
        before.trim() === '' &&
        /^(?:v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)(?:[.,)]|\s)/.test(line.trim()) &&
        isThirdPartyPreviousLine(previousLine)
      ) {
        continue;
      }

      if (isOlder(token.tag, currentTag)) {
        if (isHistoricalBenchmarkToken(token, line, previousLine, nextLine, benchmarkFlags)) continue;
        const isFirstPublicReleaseMention =
          /first public release was (?:fcode[ _-])?$/i.test(before) ||
          /ilk genel sürümü \d{4}-\d{2}-\d{2}'de (?:fcode[ _-])?$/i.test(before);
        if (isFirstPublicReleaseMention) continue;
        const isDatedHistoricalRelease =
          (/\band\s+$/i.test(before) &&
            /^\s*followed on \d{4}-\d{2}-\d{2}(?:\b|[,.;])/.test(after)) ||
          ((/\bve\s+$/i.test(before) ||
            (before.trim() === '' && /\bve\s*$/i.test(previousLine))) &&
            /^\s+\d{4}-\d{2}-\d{2}'(?:da|de|ta|te)\s+(?:geldi|yayımlandı|yayınlandı|çıktı)(?![A-Za-zÇĞİÖŞÜçğıöşü])/i.test(after)) ||
          /\d{4}-\d{2}-\d{2}\s+tarihli\s+$/.test(before);
        if (isDatedHistoricalRelease) continue;
        if (
          new RegExp(`^#{2,}\\s+${escapeRegExp(token.tag)}\\b`).test(line)
        ) {
          continue;
        }
        if (isHistoricalWarningTitle) continue;
      }

      findings.push({ file, lineNo, tag: token.tag, line: line.trim() });
    }
  }
  return findings;
}

function reportFindings(header, findings) {
  if (findings.length === 0) return;
  fail(header);
  for (const finding of findings) {
    console.error(
      `  ${finding.file}:${finding.lineNo}: '${finding.tag}' does not match ${currentTag}: ${finding.line}`,
    );
  }
}

if (mode === 'components') {
  for (const file of args) {
    const text = readRequired(file);
    if (text === null) continue;
    const findings = [];
    let hrefLinkForCurrent = false;
    let badgeForCurrent = false;
    const lines = text.split(/\r?\n/);
    for (let index = 0; index < lines.length; index += 1) {
      const line = lines[index];
      const hrefRanges = [];
      for (const match of line.matchAll(/href="[^"]*"/g)) {
        hrefRanges.push([match.index, match.index + match[0].length]);
        if (match[0].includes(`releases/tag/${currentTag}`)) hrefLinkForCurrent = true;
      }
      for (const token of versionTokens(line)) {
        const insideHref = insideRanges(token, hrefRanges);
        if (!insideHref) badgeForCurrent = true;
        if (token.tag !== currentTag) {
          findings.push({ file, lineNo: index + 1, tag: token.tag, line: line.trim() });
        }
      }
    }
    reportFindings(`${file} contains stale badge or release-link version(s):`, findings);
    if (!hrefLinkForCurrent) {
      fail(`${file} is missing a release link to https://github.com/ftooling/fcode/releases/tag/${currentTag}`);
    }
    if (!badgeForCurrent) {
      fail(`${file} is missing a current-release badge label for ${currentTag}`);
    }
    if (findings.length === 0 && hrefLinkForCurrent && badgeForCurrent) {
      console.log(`ok: ${file} badges and release links match ${currentTag}`);
    }
  }
}

if (mode === 'pages') {
  const file = args[0];
  const text = readRequired(file);
  if (text !== null) {
    const findings = [];
    const lines = text.split(/\r?\n/);
    for (let index = 0; index < lines.length; index += 1) {
      const line = lines[index];
      if (/HISTORICAL_RELEASES|historical release/.test(line)) continue;
      for (const token of versionTokens(line)) {
        if (token.tag !== currentTag) {
          findings.push({ file, lineNo: index + 1, tag: token.tag, line: line.trim() });
        }
      }
    }
    reportFindings(
      `${file} contains stale version reference(s) (mark intentional historical lists with HISTORICAL_RELEASES):`,
      findings,
    );
    if (findings.length === 0) {
      console.log(`ok: ${file} has no stale version references`);
    }
  }
}

if (mode === 'claims') {
  const findings = [];
  let websiteMarkdown = [];
  try {
    websiteMarkdown = discoverMarkdown('website');
  } catch (error) {
    fail(`website markdown discovery failed: ${error.message}`);
  }
  if (websiteMarkdown.length === 0 && process.exitCode !== 1) {
    fail('no website markdown pages found');
  }
  const seen = new Set();
  for (const file of [...args, ...websiteMarkdown]) {
    if (seen.has(file)) continue;
    seen.add(file);
    const text = readRequired(file);
    if (text === null) continue;
    findings.push(...scanClaims(file, text));
  }
  reportFindings(
    'stale or mismatched current-version claim(s) found (keep explicit historical evidence/capture labels and dated changelog sections only):',
    findings,
  );
  if (findings.length === 0 && process.exitCode !== 1) {
    console.log(`ok: documentation and site copy version claims align with ${currentTag}`);
  }
}

if (mode === 'llms') {
  const kind = args[0];
  const file = args[1];
  const text = readRequired(file);
  if (text !== null) {
    const findings = [];
    if (!text.includes(currentTag)) {
      fail(`${file} does not mention current version ${currentTag}`);
    }
    const header = /^> Release (v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\./m.exec(text);
    if (header) {
      if (header[1] !== currentTag) {
        fail(`${file} release header is '${header[1]}', expected '${currentTag}'`);
      }
    } else if (kind === 'full') {
      fail(`missing '> Release v...' header in ${file}`);
    } else {
      console.log(`ok: ${file} has no release header (not required)`);
    }
    findings.push(...scanClaims(file, text, { llmsPlain: kind === 'plain', llmsFull: kind === 'full' }));
    reportFindings(`generated ${file} contains current-release reference(s) that do not match ${currentTag}:`, findings);
    if (findings.length === 0 && text.includes(currentTag) && (header ? header[1] === currentTag : kind !== 'full')) {
      console.log(`ok: generated ${file} current-release references align with ${currentTag} (historical changelog entries/links allowed)`);
    }
  }
}

if (mode === 'status') {
  const file = args[0];
  const text = readRequired(file);
  if (text !== null) {
    const drift = [];
    const lines = text.split(/\r?\n/);
    for (let index = 0; index < lines.length; index += 1) {
      const match = /^Workflows the (v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)\b/.exec(lines[index]);
      if (match && match[1] !== currentTag) {
        drift.push(`${file}:${index + 1}: ${lines[index].trim()}`);
      }
    }
    if (drift.length > 0) {
      fail(`${file} status line does not match ${currentTag}:`);
      for (const entry of drift) console.error(`  ${entry}`);
    }
  }
}
NODE
}

echo "Checking website/package.json version..."
pkg_version="$(json_string_field website/package.json 'd => d.version' 'website/package.json .version')"
check_eq "website/package.json .version" "$pkg_version" "$version"

echo "Checking website/public/releases.json top release..."
release_version="$(json_string_field website/public/releases.json 'd => d.releases && d.releases[0] && d.releases[0].version' 'website/public/releases.json releases[0].version')"
release_tag="$(json_string_field website/public/releases.json 'd => d.releases && d.releases[0] && d.releases[0].tag' 'website/public/releases.json releases[0].tag')"
# Prerelease workspace versions are not published as the public current
# release, so the public site stays on the latest stable release.
public_version="$version"
if is_prerelease_version "$version"; then
  public_version="$release_version"
  if [ "$release_version" != "$version" ] && ! is_stable_version "$release_version"; then
    echo "VERSION_PARITY_FAIL: prerelease workspace must keep website/public/releases.json on a stable release or the workspace version (found '$release_version')" >&2
    fail=1
  fi
  check_eq "website/public/releases.json releases[0].tag" "$release_tag" "v$release_version"
else
  check_eq "website/public/releases.json releases[0].version" "$release_version" "$version"
  check_eq "website/public/releases.json releases[0].tag" "$release_tag" "v$version"
fi

check_dist=0
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dist)
      check_dist=1
      ;;
    -h|--help)
      echo "Usage: bash scripts/check-version-parity.sh [--dist]"
      exit 0
      ;;
    *)
      echo "VERSION_PARITY_FAIL: unknown argument: $1" >&2
      exit 2
      ;;
  esac
  shift
done

echo "Checking website components and pages for current-release references..."
if ! node_parity components "$public_version" \
  website/.vitepress/theme/HomePage.vue \
  website/.vitepress/theme/SiteHeader.vue; then
  fail=1
fi
if ! node_parity pages "$public_version" website/.vitepress/pages.ts; then
  fail=1
fi

check_changelog_heading() {
  local file="$1"
  echo "Checking $file top release heading..."
  if [ ! -f "$file" ] || [ ! -r "$file" ]; then
    echo "VERSION_PARITY_FAIL: missing or unreadable $file" >&2
    fail=1
    return
  fi
  local heading="" status=0
  heading="$(grep -m1 -oE '^## v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?' "$file")" || status=$?
  if [ "$status" -gt 1 ]; then
    echo "VERSION_PARITY_FAIL: could not read top release heading in $file" >&2
    fail=1
    return
  fi
  if [ "$status" -ne 0 ] || [ -z "$heading" ]; then
    echo "VERSION_PARITY_FAIL: could not find top release heading in $file" >&2
    fail=1
    return
  fi
  heading="${heading#\#\# v}"
  check_eq "$file top release heading" "$heading" "$public_version"
}

check_changelog_heading website/changelog.md
check_changelog_heading website/tr/changelog.md

check_dist_llms_file() {
  local file="$1"
  local kind="$2"
  echo "Checking generated $file current-release references..."
  if ! node_parity llms "$public_version" "$kind" "$file"; then
    fail=1
  fi
}

if [ "$check_dist" -eq 1 ]; then
  check_dist_llms_file website/.vitepress/dist/llms.txt plain
  check_dist_llms_file website/.vitepress/dist/llms-full.txt full
fi

echo "Checking docs and site copy for stale or mismatched current-version claims..."
if ! node_parity claims "$public_version" \
  docs/USE_CASES.md \
  README.md \
  README.tr.md \
  website/.vitepress/theme/locales/site.ts \
  website/.vitepress/theme/locales/home.ts \
  website/.vitepress/theme/HomePage.vue \
  website/.vitepress/theme/SiteHeader.vue \
  website/.vitepress/pages.ts \
  website/changelog.md \
  website/tr/changelog.md; then
  fail=1
fi

# Guard against a common drift: a docs status line that names another release
# as the current one without marking it as historical evidence.
if ! node_parity status "$public_version" docs/USE_CASES.md; then
  fail=1
fi

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "VERSION_PARITY_OK: current release references match v$public_version"
