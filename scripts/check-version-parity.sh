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
  if [ ! -f "$file" ]; then
    echo "VERSION_PARITY_FAIL: missing $label file: $file" >&2
    fail=1
    return 1
  fi
  node -e "const fs=require('node:fs'); const data=JSON.parse(fs.readFileSync(process.argv[1],'utf8')); const value=(${expr})(data); if (typeof value !== 'string' || value.length === 0) { console.error('missing'); process.exit(2); } process.stdout.write(value);" "$file"
}

echo "Checking website/package.json version..."
pkg_version="$(json_string_field website/package.json 'd => d.version' 'website/package.json' || true)"
if [ -n "${pkg_version:-}" ]; then
  check_eq "website/package.json .version" "$pkg_version" "$version"
fi

echo "Checking website/public/releases.json top release..."
if [ -f website/public/releases.json ]; then
  release_version="$(json_string_field website/public/releases.json 'd => d.releases && d.releases[0] && d.releases[0].version' 'website/public/releases.json top version' || true)"
  release_tag="$(json_string_field website/public/releases.json 'd => d.releases && d.releases[0] && d.releases[0].tag' 'website/public/releases.json top tag' || true)"
  if [ -n "${release_version:-}" ]; then
    check_eq "website/public/releases.json releases[0].version" "$release_version" "$version"
  fi
  if [ -n "${release_tag:-}" ]; then
    check_eq "website/public/releases.json releases[0].tag" "$release_tag" "v$version"
  fi
else
  echo "VERSION_PARITY_FAIL: missing website/public/releases.json" >&2
  fail=1
fi

check_llms_file() {
  local file="$1"
  [ -f "$file" ] || return 0
  echo "Checking $file current-release references..."
  if grep -qE '^> Release v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?\.' "$file"; then
    local header
    header="$(grep -oE '^> Release v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?\.' "$file" | head -n 1 | sed -E 's/^> Release v([0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?)\.$/\1/')"
    check_eq "$file release header" "$header" "$version"
  fi
  # Current release links/descriptions may mention the latest version; stale
  # historical changelog blurbs (older versions) are allowed when they name
  # their own version explicitly.
  local bad
  bad="$(grep -nE "Release v[0-9]+\\.[0-9]+\\.[0-9]+|/releases/tag/v[0-9]+\\.[0-9]+\\.[0-9]+|changelog: v[0-9]+\\.[0-9]+\\.[0-9]+" "$file" \
    | grep -vE "v${version}([^0-9A-Za-z.-]|$)" || true)"
  if [ -n "$bad" ]; then
    echo "VERSION_PARITY_FAIL: $file contains current-release references that do not match v$version:" >&2
    printf '%s\n' "$bad" >&2
    fail=1
  else
    echo "ok: $file current-release references align with v$version"
  fi
}

check_llms_file website/public/llms.txt
check_llms_file website/public/llms-full.txt

echo "Checking docs and site copy for stale unlabelled current-version claims..."
stale_hits="$(
  grep -nE 'v1\.0\.7-rc\.2|v1\.0\.6' \
    docs/USE_CASES.md README.md README.tr.md website/.vitepress/theme/locales/site.ts \
    2>/dev/null \
  | grep -vE 'README(\.tr)?\.md:[0-9]+:v1\.0\.6 (evidence|kanıtı) ' \
  | grep -vE 'benchmark|Benchmark|run 51396888809|results\.json|harness-bench-v1\.0\.6\.json' \
  | grep -vE "website/\\.vitepress/theme/locales/site\\.ts:[0-9]+:.*(historical capture|[Rr]ecorded .*from v[0-9]+\\.[0-9]+\\.[0-9]+(-[0-9A-Za-z.-]+)?|v[0-9]+\\.[0-9]+\\.[0-9]+(-[0-9A-Za-z.-]+)? kayd(ı|i|ır|ir)|kaydı? v[0-9]+\\.[0-9]+\\.[0-9]+(-[0-9A-Za-z.-]+)?|welcome capture \\(v[0-9]+\\.[0-9]+\\.[0-9]+(-[0-9A-Za-z.-]+)?\\)|Ratatui TUI \\(v[0-9]+\\.[0-9]+\\.[0-9]+(-[0-9A-Za-z.-]+)?\\))" \
  || true
)"
if [ -n "$stale_hits" ]; then
  echo "VERSION_PARITY_FAIL: stale unlabelled version claim(s) found (keep explicit historical benchmark/evidence labels only):" >&2
  printf '%s\n' "$stale_hits" >&2
  fail=1
else
  echo "ok: no stale unlabelled v1.0.6/v1.0.7-rc.2 claims in current-version docs/site copy"
fi

# Guard against a common drift: a docs status line that names an old release as
# the current one without marking it as historical evidence.
status_drift="$(
  grep -nE '^Workflows the v1\.[0-9]+\.[0-9]+' docs/USE_CASES.md 2>/dev/null \
  | grep -vE "v${version}([^0-9A-Za-z.-]|$)" || true
)"
if [ -n "$status_drift" ]; then
  echo "VERSION_PARITY_FAIL: docs/USE_CASES.md status line does not match v$version:" >&2
  printf '%s\n' "$status_drift" >&2
  fail=1
fi

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "VERSION_PARITY_OK: current release references match v$version"
