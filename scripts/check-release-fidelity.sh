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
  local file="$1" pattern="$2" label="$3" expected="${4:-$version}"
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
  if [ "$found" != "$expected" ]; then
    echo "RELEASE_FIDELITY_FAIL: $label version '$found' != expected '$expected' in $file" >&2
    fail=1
  fi
}

need_all_versions() {
  local file="$1" pattern="$2" label="$3" expected_count="$4" expected_version="${5:-$version}"
  if [ ! -f "$file" ]; then
    echo "RELEASE_FIDELITY_FAIL: missing $label at $file" >&2
    fail=1
    return
  fi
  local matches count=0 match found
  matches="$(grep -oE "$pattern" "$file" || true)"
  if [ -z "$matches" ]; then
    echo "RELEASE_FIDELITY_FAIL: $label version missing in $file" >&2
    fail=1
    return
  fi
  while IFS= read -r match; do
    count=$((count + 1))
    found="$(printf '%s\n' "$match" | grep -oE '[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?' | head -n 1 || true)"
    if [ "$found" != "$expected_version" ]; then
      echo "RELEASE_FIDELITY_FAIL: $label version '$found' != expected '$expected_version' in $file" >&2
      fail=1
    fi
  done <<< "$matches"
  if [ "$count" -ne "$expected_count" ]; then
    echo "RELEASE_FIDELITY_FAIL: $label expected $expected_count versioned URLs in $file, found $count" >&2
    fail=1
  fi
}

is_prerelease_version() {
  printf '%s\n' "$1" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*$'
}

is_stable_version() {
  printf '%s\n' "$1" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+$'
}

version="$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)"
if [ -z "$version" ]; then
  echo "RELEASE_FIDELITY_FAIL: could not read workspace version from Cargo.toml" >&2
  exit 1
fi
prerelease=false
if is_prerelease_version "$version"; then
  prerelease=true
fi
echo "release version: $version ($([ "$prerelease" = true ] && echo "prerelease" || echo "stable"))"

# A release tag must match the workspace version exactly. This prevents a
# stable tag such as v1.2.0 from being pushed on a prerelease workspace tree
# and bypassing strict manifest parity to publish prerelease binaries as
# latest. Branch CI runs have GITHUB_REF_TYPE=branch and are not constrained.
tag_ref=""
if [ "${GITHUB_REF_TYPE:-}" = "tag" ]; then
  tag_ref="${GITHUB_REF_NAME:-}"
  if [ -z "$tag_ref" ]; then
    echo "RELEASE_FIDELITY_FAIL: GITHUB_REF_TYPE=tag requires GITHUB_REF_NAME" >&2
    fail=1
  fi
elif [ -z "${GITHUB_REF_TYPE:-}" ] && [ -n "${GITHUB_REF_NAME:-}" ] &&
  printf '%s\n' "$GITHUB_REF_NAME" | grep -qE '^v[0-9]+\.[0-9]+\.[0-9]+'; then
  tag_ref="$GITHUB_REF_NAME"
fi
if [ -n "$tag_ref" ]; then
  if ! printf '%s\n' "$tag_ref" | grep -qE '^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$'; then
    echo "RELEASE_FIDELITY_FAIL: release tag '$tag_ref' is not a valid v-prefixed SemVer tag" >&2
    fail=1
  else
    tag_version="${tag_ref#v}"
    if [ "$tag_version" != "$version" ]; then
      echo "RELEASE_FIDELITY_FAIL: release tag '$tag_ref' (version '$tag_version') does not match Cargo.toml workspace version '$version'" >&2
      fail=1
    fi
  fi
fi

need_version crates/fcode-protocol/Cargo.toml 'version = "[0-9][^"]*"' "fcode-protocol"
need_version apps/desktop/package.json '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' "desktop package.json"
need_version apps/desktop/src-tauri/tauri.conf.json '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' "tauri.conf.json"
need_version apps/desktop/src-tauri/Cargo.toml 'version = "[0-9][^"]*"' "fcode-desktop Cargo.toml"
need_version website/package.json '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' "website package.json"
need_version apps/desktop/src/brand/mascot-sprites.json '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' "mascot sprites"

# Distribution manifests must stay pinned to stable releases. On a stable
# release they must equal the workspace version; on a prerelease they must
# remain internally consistent on a stable version.
packaging_version="$version"
if [ "$prerelease" = true ]; then
  packaging_version="$(grep -oE '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' packaging/scoop/fcode.json 2>/dev/null | head -n 1 | grep -oE '[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?' | head -n 1 || true)"
  if ! is_stable_version "$packaging_version"; then
    echo "RELEASE_FIDELITY_FAIL: packaging manifests must stay pinned to a stable version (found '$packaging_version')" >&2
    fail=1
  fi
fi
need_version packaging/scoop/fcode.json '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' "scoop manifest" "$packaging_version"
need_all_versions packaging/homebrew/fcode.rb 'releases/download/v[0-9][^/"]*' "homebrew formula" 4 "$packaging_version"
need_version packaging/winget/ftooling.fcode.yaml 'PackageVersion:[[:space:]]*[0-9][^[:space:]]*' "winget manifest" "$packaging_version"
need_version packaging/winget/ftooling.fcode.installer.yaml 'PackageVersion:[[:space:]]*[0-9][^[:space:]]*' "winget installer" "$packaging_version"
need_version packaging/winget/ftooling.fcode.locale.en-US.yaml 'PackageVersion:[[:space:]]*[0-9][^[:space:]]*' "winget locale" "$packaging_version"
need_version packaging/aur/PKGBUILD 'pkgver=[0-9][^[:space:]]*' "AUR PKGBUILD" "$packaging_version"
need_version packaging/aur/.SRCINFO 'pkgver = [0-9][^[:space:]]*' "AUR .SRCINFO" "$packaging_version"
need_version packaging/npm/main/package.json '"version"[[:space:]]*:[[:space:]]*"[0-9][^"]*"' "npm package.json" "$packaging_version"

for platform in linux-x64 linux-arm64 darwin-x64 darwin-arm64 win32-x64; do
  if ! grep -qE "\"@ftooling/fcode-${platform}\"[[:space:]]*:[[:space:]]*\"${packaging_version}\"" packaging/npm/main/package.json; then
    echo "RELEASE_FIDELITY_FAIL: npm optional dependency fcode-${platform} != ${packaging_version} in packaging/npm/main/package.json" >&2
    fail=1
  fi
done

# Version-coupled build paths must derive from the same workspace version on all tags.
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

# Prevent developer-only binaries from being auto-discovered and bundled into
# desktop installers (for example, export-bindings.exe).
desktop_cargo="apps/desktop/src-tauri/Cargo.toml"
python_cmd=()
if command -v python3 >/dev/null 2>&1; then
  python_cmd=(python3)
elif command -v python >/dev/null 2>&1; then
  python_cmd=(python)
elif command -v py >/dev/null 2>&1; then
  python_cmd=(py -3)
fi

check_desktop_manifest() {
  if [ "${#python_cmd[@]}" -eq 0 ]; then
    echo "RELEASE_FIDELITY_FAIL: Python 3.11+ (tomllib) or tomli is required to validate $desktop_cargo" >&2
    return 1
  fi
  "${python_cmd[@]}" - "$desktop_cargo" <<'PYEOF'
import sys

cargo_toml = sys.argv[1]
try:
    import tomllib
except ModuleNotFoundError:
    try:
        import tomli as tomllib
    except ModuleNotFoundError:
        print(
            f"RELEASE_FIDELITY_FAIL: Python 3.11+ (tomllib) or tomli is required to validate {cargo_toml}",
            file=sys.stderr,
        )
        sys.exit(1)

try:
    with open(cargo_toml, "rb") as fh:
        data = tomllib.load(fh)
except (OSError, tomllib.TOMLDecodeError) as exc:
    print(f"RELEASE_FIDELITY_FAIL: could not parse {cargo_toml}: {exc}", file=sys.stderr)
    sys.exit(1)

package = data.get("package") or {}
if package.get("autobins") is not False:
    print(f"RELEASE_FIDELITY_FAIL: {cargo_toml} must set package.autobins = false", file=sys.stderr)
    sys.exit(1)

bins = [entry.get("name") for entry in (data.get("bin") or []) if isinstance(entry, dict)]
if bins != ["fcode-desktop"]:
    found = ", ".join(str(name) for name in bins) if bins else "none"
    print(
        f"RELEASE_FIDELITY_FAIL: {cargo_toml} must declare only fcode-desktop as [[bin]] (found: {found})",
        file=sys.stderr,
    )
    sys.exit(1)
PYEOF
}

if ! check_desktop_manifest; then
  fail=1
fi
if [ -d "apps/desktop/src-tauri/src/bin" ]; then
  if ! extra_bins="$(find apps/desktop/src-tauri/src/bin -type f -name '*.rs')"; then
    echo "RELEASE_FIDELITY_FAIL: failed to scan apps/desktop/src-tauri/src/bin" >&2
    fail=1
  elif [ -n "$extra_bins" ]; then
    echo "RELEASE_FIDELITY_FAIL: unexpected Rust binary target(s) under apps/desktop/src-tauri/src/bin: $extra_bins" >&2
    fail=1
  fi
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
if [ "$prerelease" = true ]; then
  echo "RELEASE_FIDELITY_OK: prerelease manifests agree on $version; packaging remains pinned to $packaging_version"
else
  echo "RELEASE_FIDELITY_OK: manifests agree on $version"
fi
