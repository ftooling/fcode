#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Release metadata fidelity gate: version parity across every shippable
# manifest and package, plus baked commit verification for release binaries.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

fail=0
need_version() {
  local file="$1" pattern="$2" label="$3"
  if [ ! -f "$file" ]; then
    echo "RELEASE_FIDELITY_FAIL: missing $label at $file" >&2
    fail=1
    return
  fi
  if grep -qE '^version\.workspace[[:space:]]*=[[:space:]]*true' "$file"; then
    return
  fi
  local found
  found="$(grep -oE "$pattern" "$file" | head -n 1 | grep -oE '[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?' | head -n 1 || true)"
  if [ "$found" != "$version" ]; then
    echo "RELEASE_FIDELITY_FAIL: $label version '$found' != workspace '$version' in $file" >&2
    fail=1
  fi
}

version="$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)"
if [ -z "$version" ]; then
  echo "RELEASE_FIDELITY_FAIL: could not read workspace version from Cargo.toml" >&2
  exit 1
fi
echo "release version: $version"

need_version crates/fcode-protocol/Cargo.toml 'version = "[0-9][^"]*"' "fcode-protocol"
need_version apps/desktop/package.json '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' "desktop package.json"
need_version apps/desktop/src-tauri/tauri.conf.json '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' "tauri.conf.json"
need_version apps/desktop/src-tauri/Cargo.toml 'version = "[0-9][^"]*"' "fcode-desktop Cargo.toml"
need_version website/package.json '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' "website package.json"
need_version packaging/scoop/fcode.json '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' "scoop manifest"
need_version packaging/homebrew/fcode.rb 'version "[0-9][^"]*"' "homebrew formula"
need_version packaging/winget/ftooling.fcode.yaml 'PackageVersion:[[:space:]]*[0-9][^[:space:]]*' "winget manifest"
need_version packaging/winget/ftooling.fcode.installer.yaml 'PackageVersion:[[:space:]]*[0-9][^[:space:]]*' "winget installer"
need_version packaging/winget/ftooling.fcode.locale.en-US.yaml 'PackageVersion:[[:space:]]*[0-9][^[:space:]]*' "winget locale"
need_version apps/desktop/src/brand/mascot-sprites.json '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' "mascot sprites"

# Version-coupled build paths must derive from the same field.
if grep -qE 'fcode_[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?_x64-setup\.exe' justfile; then
  coupled="$(grep -oE 'fcode_[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?_x64-setup\.exe' justfile | head -n 1)"
  if [ "$coupled" != "fcode_${version}_x64-setup.exe" ]; then
    echo "RELEASE_FIDELITY_FAIL: justfile installer path '$coupled' != fcode_${version}_x64-setup.exe" >&2
    fail=1
  fi
else
  echo "RELEASE_FIDELITY_FAIL: justfile must reference the versioned NSIS installer path" >&2
  fail=1
fi

# Verify every provided binary reports a real short commit SHA.
check_commit() {
  local binary="$1"
  need_bin="$binary"
  if [ ! -x "$need_bin" ]; then
    echo "RELEASE_FIDELITY_FAIL: binary not executable: $need_bin" >&2
    fail=1
    return
  fi
  local output
  if ! output="$("$need_bin" --version 2>&1)"; then
    echo "RELEASE_FIDELITY_FAIL: $need_bin --version failed: $output" >&2
    fail=1
    return
  fi
  if echo "$output" | grep -qiE 'commit (dev|unknown)\b'; then
    echo "RELEASE_FIDELITY_FAIL: $need_bin reports a placeholder commit: $output" >&2
    fail=1
    return
  fi
  if ! echo "$output" | grep -qE 'commit [0-9a-f]{7,40}'; then
    echo "RELEASE_FIDELITY_FAIL: $need_bin --version lacks a baked commit SHA: $output" >&2
    fail=1
    return
  fi
  local expected="${FCODE_EXPECTED_COMMIT:-${GITHUB_SHA:-}}"
  if [ -n "$expected" ]; then
    local expected_lower commit
    expected_lower="$(printf '%s' "$expected" | tr '[:upper:]' '[:lower:]')"
    commit="$(echo "$output" | grep -oE 'commit [0-9a-f]{7,40}' | head -n 1 | awk '{print $2}')"
    case "$expected_lower" in
      "$commit"*) ;;
      *)
        echo "RELEASE_FIDELITY_FAIL: $need_bin commit '$commit' does not match expected '$expected_lower'" >&2
        fail=1
        return
        ;;
    esac
  fi
  if ! echo "$output" | grep -qF "$version"; then
    echo "RELEASE_FIDELITY_FAIL: $need_bin --version does not report $version: $output" >&2
    fail=1
    return
  fi
  echo "commit+version OK: $need_bin -> $output"
}

if [ "$#" -gt 0 ]; then
  for binary in "$@"; do
    check_commit "$binary"
  done
fi

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "RELEASE_FIDELITY_OK: manifests agree on $version"
