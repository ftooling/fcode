#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Self-tests for scripts/check-version-parity.sh. Each case builds a disposable
# repository fixture, copies the gate into it, and runs the full gate.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
guard="$root/scripts/check-version-parity.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

write_fixture() {
  local dir="$1"
  local version="$2"
  rm -rf "$dir"
  mkdir -p \
    "$dir/scripts" \
    "$dir/docs" \
    "$dir/website/public" \
    "$dir/website/tr" \
    "$dir/website/.vitepress/theme/locales"
  cp "$guard" "$dir/scripts/check-version-parity.sh"
  cat >"$dir/Cargo.toml" <<EOF
[workspace.package]
version = "$version"
EOF
  cat >"$dir/website/package.json" <<EOF
{"version": "$version"}
EOF
  cat >"$dir/website/public/releases.json" <<EOF
{"releases": [{"version": "$version", "tag": "v$version"}]}
EOF
  cat >"$dir/website/.vitepress/theme/HomePage.vue" <<EOF
<a href="https://github.com/ftooling/fcode/releases/tag/v$version">v$version</a>
EOF
  cat >"$dir/website/.vitepress/theme/SiteHeader.vue" <<EOF
<a href="https://github.com/ftooling/fcode/releases/tag/v$version">v$version</a>
EOF
  cat >"$dir/website/.vitepress/pages.ts" <<'EOF'
export const pages = [];
EOF
  cat >"$dir/website/.vitepress/theme/locales/site.ts" <<'EOF'
export default {};
EOF
  cat >"$dir/website/.vitepress/theme/locales/home.ts" <<'EOF'
export default {};
EOF
  cat >"$dir/website/changelog.md" <<EOF
## v$version

Release notes for fcode v$version.
EOF
  cat >"$dir/website/tr/changelog.md" <<EOF
## v$version

Release notes for fcode v$version.
EOF
  cat >"$dir/docs/USE_CASES.md" <<EOF
# Use cases

Current release: fcode v$version.
EOF
  cat >"$dir/README.md" <<EOF
# fcode

Current release: fcode v$version.
EOF
  cp "$dir/README.md" "$dir/README.tr.md"
}

append_readme() {
  local dir="$1"
  local text="$2"
  printf '\n%s\n' "$text" >>"$dir/README.md"
}

run_gate() {
  local dir="$1"
  shift
  if bash "$dir/scripts/check-version-parity.sh" "$@" >"$dir/gate.out" 2>"$dir/gate.err"; then
    return 0
  fi
  return 1
}

expect_pass() {
  local label="$1"
  local dir="$2"
  shift 2
  if run_gate "$dir" "$@"; then
    echo "ok: $label"
    return 0
  fi
  echo "FAIL: $label should pass" >&2
  cat "$dir/gate.out" >&2
  cat "$dir/gate.err" >&2
  exit 1
}

expect_fail() {
  local label="$1"
  local dir="$2"
  local expected="$3"
  if run_gate "$dir"; then
    echo "FAIL: $label should fail" >&2
    cat "$dir/gate.out" >&2
    cat "$dir/gate.err" >&2
    exit 1
  fi
  if ! grep -qF "$expected" "$dir/gate.err"; then
    echo "FAIL: $label missing diagnostic: $expected" >&2
    cat "$dir/gate.out" >&2
    cat "$dir/gate.err" >&2
    exit 1
  fi
  echo "ok: $label"
}

# Archive-like canonical versions and matching release tags keep the full
# prerelease identifier instead of stripping the .zip suffix.
dir="$tmp/archive-canonical"
write_fixture "$dir" "1.2.0-rc.zip"
append_readme "$dir" "See https://github.com/ftooling/fcode/releases/tag/v1.2.0-rc.zip."
expect_pass "canonical archive-like prerelease matches tag link" "$dir"

# A release tag with archive-like suffix must not silently match a shorter
# canonical prerelease.
dir="$tmp/archive-tag-mismatch"
write_fixture "$dir" "1.2.0-rc"
append_readme "$dir" "See https://github.com/ftooling/fcode/releases/tag/v1.2.0-rc.zip."
expect_fail "archive-like tag suffix is checked against canonical prerelease" "$dir" "'v1.2.0-rc.zip' does not match v1.2.0-rc"

# Non-prerelease tag suffixes are also compared intact.
dir="$tmp/archive-tag-mismatch-stable"
write_fixture "$dir" "1.2.0"
append_readme "$dir" "See https://github.com/ftooling/fcode/releases/tag/v1.2.0.zip."
expect_fail "archive-like stable tag suffix is checked" "$dir" "'v1.2.0.zip' does not match v1.2.0"

# Published asset filenames still strip archive extensions in download paths
# and fcode-prefixed file names.
dir="$tmp/archive-assets"
write_fixture "$dir" "1.2.0-rc"
append_readme "$dir" "Download fcode-v1.2.0-rc.zip, fcode-v1.2.0-rc.tar.gz, fcode-v1.2.0-rc.deb, fcode-v1.2.0-rc.AppImage, fcode-v1.2.0-rc.rpm, fcode-v1.2.0-rc.pkg, or fcode-v1.2.0-rc.msi."
append_readme "$dir" "Asset: https://github.com/ftooling/fcode/releases/download/v1.2.0-rc/fcode-v1.2.0-rc-x86_64-unknown-linux-gnu.tar.gz"
append_readme "$dir" "Asset: https://github.com/ftooling/fcode/releases/download/v1.2.0-rc/fcode-v1.2.0-rc.zip"
expect_pass "published archive assets strip suffixes" "$dir"

# Runtime and dependency requirement versions are not fcode version claims.
dir="$tmp/runtime-requirements"
write_fixture "$dir" "1.2.0"
append_readme "$dir" "Requires Node.js v22.0.0 or newer."
append_readme "$dir" "Node v22 and Rust 1.85 and Python 3.12 are supported."
append_readme "$dir" "Requires Python v3.12.0 or newer, Rust v1.85.0 or newer, and Node.js >= v22.0.0."
expect_pass "explicit dependency and runtime requirements are ignored" "$dir"

# Stale fcode claims on the same line as a runtime requirement still fail.
dir="$tmp/runtime-plus-stale"
write_fixture "$dir" "1.2.0"
append_readme "$dir" "Requires Node.js v22.0.0 or newer; fcode v1.0.6 is stale."
expect_fail "stale fcode claim next to runtime requirement is rejected" "$dir" "'v1.0.6' does not match v1.2.0"

dir="$tmp/fcode-requirement-stale"
write_fixture "$dir" "1.2.0"
append_readme "$dir" "Requires fcode v1.0.6."
expect_fail "stale fcode requirement claim is rejected" "$dir" "'v1.0.6' does not match v1.2.0"

# Pinned third-party competitor versions are not fcode version claims.
dir="$tmp/third-party-competitors"
write_fixture "$dir" "1.2.0"
append_readme "$dir" "Pinned: \`jcode\` v1.12.0, DeepSeek Harness (\`dsh\`) v0.4.0-rc.1, Goose v1.64.0, Crush v1.2.1, and \`pi\` v1.12.0."
append_readme "$dir" "DeepSeek Harness v0.4.0-rc.1 and \`t3\` v0.1.18 are separate references."
append_readme "$dir" "Control plane: \`pingdotgg/t3code\` v0.1.18 is recorded separately."
cat >"$dir/website/benchmarks.md" <<'EOF'
# Benchmarks

`crush`
v1.2.1 is pinned for the control plane.
EOF
expect_pass "pinned third-party competitor versions are ignored" "$dir"

# A stale fcode claim next to a pinned third-party competitor still fails.
dir="$tmp/third-party-plus-fcode-stale"
write_fixture "$dir" "1.2.0"
append_readme "$dir" "Pinned \`jcode\` v1.12.0; fcode v1.0.6 is stale."
expect_fail "stale fcode claim next to third-party competitor is rejected" "$dir" "'v1.0.6' does not match v1.2.0"

# A wrapped fcode version after a line that only mentions a competitor must
# still be rejected (the version belongs to fcode, not the competitor).
dir="$tmp/third-party-wrap-fcode-stale"
write_fixture "$dir" "1.2.0"
cat >"$dir/website/benchmarks.md" <<'EOF'
# Benchmarks

Compared with Goose, fcode
v1.0.6 is the current release.
EOF
expect_fail "wrapped fcode version after competitor mention is rejected" "$dir" "'v1.0.6' does not match v1.2.0"

# A version after a parenthesized comparison belongs to fcode, not the
# competitor mentioned in the comparison.
dir="$tmp/third-party-parenthesized-comparison"
write_fixture "$dir" "1.2.0"
cat >"$dir/website/benchmarks.md" <<'EOF'
# Benchmarks

fcode (unlike Goose) v1.0.6 is the current release.
EOF
expect_fail "wrapped version after parenthesized comparison is rejected" "$dir" "'v1.0.6' does not match v1.2.0"

# A namespaced competitor reference on the previous line owns the version.
dir="$tmp/third-party-namespaced-previous-line"
write_fixture "$dir" "1.2.0"
cat >"$dir/website/benchmarks.md" <<'EOF'
# Benchmarks

`vendor/opencode`
v2.6.4 is pinned.
EOF
expect_pass "namespaced competitor previous line is ignored" "$dir"

# A product token ending with a competitor name is not a third-party reference.
dir="$tmp/third-party-api-suffix"
write_fixture "$dir" "1.2.0"
append_readme "$dir" "fcode API v1.0.6 is the current release."
expect_fail "competitor suffix inside product token is rejected" "$dir" "'v1.0.6' does not match v1.2.0"

# A wrapped version after a product token ending with a competitor name is rejected.
dir="$tmp/third-party-api-suffix-wrapped"
write_fixture "$dir" "1.2.0"
cat >"$dir/website/benchmarks.md" <<'EOF'
# fcode

Current release: fcode v1.2.0.

fcode API
v1.0.6 is the current release.
EOF
expect_fail "competitor suffix inside wrapped product token is rejected" "$dir" "'v1.0.6' does not match v1.2.0"

# A prerelease workspace keeps public current-release references and generated
# llms output on the latest stable release while website/package.json follows
# the workspace version.
dir="$tmp/prerelease-public-stable"
write_fixture "$dir" "1.1.0"
sed -i.bak 's/^version = "1\.1\.0"$/version = "1.2.0-rc.1"/' "$dir/Cargo.toml" && rm -f "$dir/Cargo.toml.bak"
sed -i.bak 's/"version": "1\.1\.0"/"version": "1.2.0-rc.1"/' "$dir/website/package.json" && rm -f "$dir/website/package.json.bak"
mkdir -p "$dir/website/.vitepress/dist"
cat >"$dir/website/.vitepress/dist/llms.txt" <<'EOF'
# fcode

- [Changelog](https://ftooling.dev/fcode/changelog): Release notes for fcode v1.1.0.
EOF
cat >"$dir/website/.vitepress/dist/llms-full.txt" <<'EOF'
# fcode full documentation

> Summary

> Release v1.1.0. License: AGPL-3.0-or-later. Publisher: ftooling.
> Source: https://github.com/ftooling/fcode
EOF
expect_pass "prerelease workspace accepts stable public release references" "$dir" --dist

dir="$tmp/prerelease-package-mismatch"
cp -R "$tmp/prerelease-public-stable" "$dir"
sed -i.bak 's/"version": "1\.2\.0-rc\.1"/"version": "1.1.0"/' "$dir/website/package.json" && rm -f "$dir/website/package.json.bak"
expect_fail "prerelease workspace requires website/package.json to match workspace" "$dir" \
  "website/package.json .version is '1.1.0', expected '1.2.0-rc.1'"

dir="$tmp/prerelease-public-mismatch"
write_fixture "$dir" "1.2.0-rc.1"
sed -i.bak 's/1\.2\.0-rc\.1/1.1.0-rc.1/g' "$dir/website/public/releases.json" && rm -f "$dir/website/public/releases.json.bak"
expect_fail "prerelease workspace rejects mismatched prerelease public release" "$dir" \
  "prerelease workspace must keep website/public/releases.json on a stable release or the workspace version (found '1.1.0-rc.1')"

echo "VERSION_PARITY_TESTS_OK"
