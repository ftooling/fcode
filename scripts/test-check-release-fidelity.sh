#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Self-tests for scripts/check-release-fidelity.sh. Each case builds a
# disposable repository fixture with app manifests at one version and
# distribution packaging manifests at a stable version.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
guard="$root/scripts/check-release-fidelity.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

write_fixture() {
  local dir="$1" app_version="$2" packaging_version="$3"
  rm -rf "$dir"
  mkdir -p \
    "$dir/scripts" \
    "$dir/crates/fcode-protocol" \
    "$dir/apps/desktop/src-tauri" \
    "$dir/apps/desktop/src/brand" \
    "$dir/website" \
    "$dir/packaging/scoop" \
    "$dir/packaging/homebrew" \
    "$dir/packaging/winget" \
    "$dir/packaging/aur" \
    "$dir/packaging/npm/main"
  cp "$guard" "$dir/scripts/check-release-fidelity.sh"
  chmod +x "$dir/scripts/check-release-fidelity.sh"

  cat >"$dir/Cargo.toml" <<EOF
[workspace.package]
version = "$app_version"
EOF
  cat >"$dir/crates/fcode-protocol/Cargo.toml" <<EOF
[package]
name = "fcode-protocol"
version = "$app_version"
EOF
  cat >"$dir/apps/desktop/package.json" <<EOF
{"version": "$app_version"}
EOF
  cat >"$dir/apps/desktop/src-tauri/tauri.conf.json" <<EOF
{"version": "$app_version"}
EOF
  cat >"$dir/apps/desktop/src-tauri/Cargo.toml" <<EOF
[package]
name = "fcode-desktop"
version = "$app_version"
autobins = false

[[bin]]
name = "fcode-desktop"
path = "src/main.rs"
EOF
  cat >"$dir/website/package.json" <<EOF
{"version": "$app_version"}
EOF
  cat >"$dir/apps/desktop/src/brand/mascot-sprites.json" <<EOF
{"version": "$app_version"}
EOF
  cat >"$dir/packaging/scoop/fcode.json" <<EOF
{"version": "$packaging_version"}
EOF
  cat >"$dir/packaging/homebrew/fcode.rb" <<EOF
class Fcode < Formula
  on_macos do
    url "https://github.com/ftooling/fcode/releases/download/v${packaging_version}/fcode-v${packaging_version}-aarch64-apple-darwin.tar.gz"
    url "https://github.com/ftooling/fcode/releases/download/v${packaging_version}/fcode-v${packaging_version}-x86_64-apple-darwin.tar.gz"
  end
  on_linux do
    url "https://github.com/ftooling/fcode/releases/download/v${packaging_version}/fcode-v${packaging_version}-aarch64-unknown-linux-gnu.tar.gz"
    url "https://github.com/ftooling/fcode/releases/download/v${packaging_version}/fcode-v${packaging_version}-x86_64-unknown-linux-gnu.tar.gz"
  end
end
EOF
  for name in ftooling.fcode.yaml ftooling.fcode.installer.yaml ftooling.fcode.locale.en-US.yaml; do
    cat >"$dir/packaging/winget/$name" <<EOF
PackageIdentifier: ftooling.fcode
PackageVersion: $packaging_version
EOF
  done
  cat >"$dir/packaging/aur/PKGBUILD" <<EOF
pkgver=$packaging_version
EOF
  cat >"$dir/packaging/aur/.SRCINFO" <<EOF
	pkgver = $packaging_version
EOF
  cat >"$dir/packaging/npm/main/package.json" <<EOF
{
  "version": "$packaging_version",
  "optionalDependencies": {
    "@ftooling/fcode-linux-x64": "$packaging_version",
    "@ftooling/fcode-linux-arm64": "$packaging_version",
    "@ftooling/fcode-darwin-x64": "$packaging_version",
    "@ftooling/fcode-darwin-arm64": "$packaging_version",
    "@ftooling/fcode-win32-x64": "$packaging_version"
  }
}
EOF
  cat >"$dir/justfile" <<EOF
stage-win:
    cp target/fcode_${app_version}_x64-setup.exe /tmp/fcode-runtime/bin/
EOF
}

run_gate() {
  local dir="$1"
  shift
  local -a env_args=(-u GITHUB_REF_NAME -u GITHUB_REF_TYPE)
  if [ -n "${GATE_REF_NAME:-}" ]; then
    env_args+=("GITHUB_REF_NAME=${GATE_REF_NAME}" "GITHUB_REF_TYPE=${GATE_REF_TYPE:-tag}")
  fi
  if env "${env_args[@]}" bash "$dir/scripts/check-release-fidelity.sh" "$@" >"$dir/gate.out" 2>"$dir/gate.err"; then
    return 0
  fi
  return 1
}

expect_pass() {
  local label="$1" dir="$2" expected="${3:-}"
  shift 3 || true
  if run_gate "$dir" "$@"; then
    if [ -n "$expected" ] && ! grep -qF "$expected" "$dir/gate.out"; then
      echo "FAIL: $label missing output: $expected" >&2
      cat "$dir/gate.out" >&2
      exit 1
    fi
    echo "ok: $label"
    return 0
  fi
  echo "FAIL: $label should pass" >&2
  cat "$dir/gate.out" >&2
  cat "$dir/gate.err" >&2
  exit 1
}

expect_fail() {
  local label="$1" dir="$2" expected="$3"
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

dir="$tmp/stable"
write_fixture "$dir" "1.2.0" "1.2.0"
expect_pass "stable manifests enforce strict parity" "$dir" "manifests agree on 1.2.0"

dir="$tmp/stable-mismatch"
write_fixture "$dir" "1.2.0" "1.2.0"
sed -i.bak 's/"version": "1\.2\.0"/"version": "1.1.0"/' "$dir/packaging/scoop/fcode.json" && rm -f "$dir/packaging/scoop/fcode.json.bak"
expect_fail "stable tag rejects stale packaging manifest" "$dir" "scoop manifest version '1.1.0' != expected '1.2.0'"

dir="$tmp/tag-matches-stable"
write_fixture "$dir" "1.2.0" "1.2.0"
GATE_REF_NAME="v1.2.0" expect_pass "matching stable release tag accepted" "$dir" "manifests agree on 1.2.0"

dir="$tmp/tag-bypasses-prerelease"
write_fixture "$dir" "1.2.0-rc.1" "1.1.0"
GATE_REF_NAME="v1.2.0" expect_fail "stable tag rejects prerelease workspace tree" "$dir" \
  "release tag 'v1.2.0' (version '1.2.0') does not match Cargo.toml workspace version '1.2.0-rc.1'"

dir="$tmp/tag-matches-prerelease"
write_fixture "$dir" "1.2.0-rc.1" "1.1.0"
GATE_REF_NAME="v1.2.0-rc.1" expect_pass "matching prerelease tag accepted" "$dir" \
  "prerelease manifests agree on 1.2.0-rc.1; packaging remains pinned to 1.1.0"

for prerelease in "rc" "rc.1" "beta.2" "alpha.1" "preview.1"; do
  dir="$tmp/prerelease-$prerelease"
  version="1.2.0-$prerelease"
  write_fixture "$dir" "$version" "1.1.0"
  expect_pass "prerelease $prerelease accepts stable packaging manifests" "$dir" \
    "prerelease manifests agree on $version; packaging remains pinned to 1.1.0"
done

dir="$tmp/prerelease-justfile-mismatch"
write_fixture "$dir" "1.2.0-rc.1" "1.1.0"
sed -i.bak 's/fcode_1\.2\.0-rc\.1_x64-setup\.exe/fcode_1.1.0_x64-setup.exe/' "$dir/justfile" && rm -f "$dir/justfile.bak"
expect_fail "prerelease rejects stale justfile installer path" "$dir" \
  "justfile installer path 'fcode_1.1.0_x64-setup.exe' != fcode_1.2.0-rc.1_x64-setup.exe"

dir="$tmp/prerelease-packaging-drift"
write_fixture "$dir" "1.2.0-rc.1" "1.2.0-rc.1"
expect_fail "prerelease rejects prerelease packaging manifests" "$dir" \
  "packaging manifests must stay pinned to a stable version"

dir="$tmp/prerelease-app-mismatch"
write_fixture "$dir" "1.2.0-rc.1" "1.1.0"
sed -i.bak 's/"version": "1\.2\.0-rc\.1"/"version": "1.1.0"/' "$dir/apps/desktop/package.json" && rm -f "$dir/apps/desktop/package.json.bak"
expect_fail "prerelease rejects stale app manifest" "$dir" "desktop package.json version '1.1.0' != expected '1.2.0-rc.1'"

dir="$tmp/prerelease-binary"
write_fixture "$dir" "1.2.0-rc.1" "1.1.0"
mkdir -p "$dir/bin"
cat >"$dir/bin/fcode" <<'EOF'
#!/usr/bin/env bash
printf 'fcode 1.2.0-rc.1 (commit abc1234)\n'
EOF
chmod +x "$dir/bin/fcode"
if env -u GITHUB_REF_NAME -u GITHUB_REF_TYPE FCODE_EXPECTED_COMMIT="abc1234deadbeef" \
  bash "$dir/scripts/check-release-fidelity.sh" "$dir/bin/fcode" \
  >"$dir/bin.out" 2>"$dir/bin.err"; then
  if grep -qF "commit+version OK" "$dir/bin.out" && grep -qF "1.2.0-rc.1" "$dir/bin.out"; then
    echo "ok: prerelease binary commit and version check"
  else
    echo "FAIL: prerelease binary output missing expected markers" >&2
    cat "$dir/bin.out" >&2
    exit 1
  fi
else
  echo "FAIL: prerelease binary check should pass" >&2
  cat "$dir/bin.out" >&2
  cat "$dir/bin.err" >&2
  exit 1
fi

echo "RELEASE_FIDELITY_TESTS_OK"
