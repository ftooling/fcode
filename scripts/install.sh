#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# fcode installer for Linux and macOS.
#
# curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
#
# Environment:
#   FCODE_VERSION       release tag without the leading v (default: latest)
#   FCODE_PREFIX        install prefix (default: $HOME/.local)
#   FCODE_RELEASE_BASE  asset base URL override (default: GitHub Releases)
#   GITHUB_TOKEN        optional token for the private repository
#   FCODE_NO_PATH       set to 1 to skip shell rc updates

set -euo pipefail

repo="ftooling/fcode"
version="${FCODE_VERSION:-latest}"
prefix="${FCODE_PREFIX:-$HOME/.local}"
base="${FCODE_RELEASE_BASE:-https://github.com/${repo}/releases/download}"
case "$base" in
  https://*) ;;
  *) printf 'fcode: error: FCODE_RELEASE_BASE must be an https:// URL\n' >&2; exit 1 ;;
esac

say() { printf 'fcode: %s\n' "$*"; }
fail() { printf 'fcode: error: %s\n' "$*" >&2; exit 1; }

need() { command -v "$1" >/dev/null 2>&1 || fail "missing required command: $1"; }
need curl
need tar
need uname

os="$(uname -s | tr '[:upper:]' '[:lower:]')"
case "$os" in
  linux) os="unknown-linux-gnu" ;;
  darwin) os="apple-darwin" ;;
  *) fail "unsupported operating system: $os" ;;
esac

arch="$(uname -m)"
case "$arch" in
  x86_64 | amd64) arch="x86_64" ;;
  aarch64 | arm64) arch="aarch64" ;;
  *) fail "unsupported architecture: $arch" ;;
esac

if [ "$version" = "latest" ]; then
  api="https://api.github.com/repos/${repo}/releases/latest"
  headers=(-H "Accept: application/vnd.github+json")
  case "$base" in
    https://github.com/* | https://api.github.com/*)
      if [ -n "${GITHUB_TOKEN:-}" ]; then
        headers+=(-H "Authorization: Bearer ${GITHUB_TOKEN}")
      fi
      ;;
  esac
  version="$(curl -fsSL "${headers[@]}" "$api" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"v\{0,1\}\([^"]*\)".*/\1/p' | head -n1)"
  [ -n "$version" ] || fail "cannot resolve the latest release; set FCODE_VERSION"
fi

asset="fcode-v${version}-${arch}-${os}.tar.gz"
url="${base}/v${version}/${asset}"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

say "downloading ${asset}"
headers=()
case "$base" in
  https://github.com/* | https://api.github.com/*)
    if [ -n "${GITHUB_TOKEN:-}" ]; then
      headers=(-H "Authorization: Bearer ${GITHUB_TOKEN}")
    fi
    ;;
esac
curl -fL "${headers[@]}" -o "$tmp/$asset" "$url" || fail "download failed: $url"

if curl -fL "${headers[@]}" -o "$tmp/SHA256SUMS.txt" "${base}/v${version}/SHA256SUMS.txt" 2>/dev/null; then
  if command -v sha256sum >/dev/null 2>&1; then
    hash_cmd=(sha256sum)
  elif command -v shasum >/dev/null 2>&1; then
    hash_cmd=(shasum -a 256)
  else
    fail "missing required command: sha256sum or shasum"
  fi
  expected="$(grep " ${asset}\$" "$tmp/SHA256SUMS.txt" | awk '{print $1}' | head -n1)"
  [ -n "$expected" ] || fail "checksum for ${asset} is missing"
  actual="$("${hash_cmd[@]}" "$tmp/$asset" | awk '{print $1}')"
  [ "$expected" = "$actual" ] || fail "checksum mismatch for ${asset}"
  say "checksum verified"
else
  if [ "${FCODE_ALLOW_UNVERIFIED:-0}" = "1" ]; then
    say "warning: SHA256SUMS.txt is unavailable; FCODE_ALLOW_UNVERIFIED=1 accepted"
  else
    fail "SHA256SUMS.txt is unavailable; refusing an unverified install"
  fi
fi

mkdir -p "$tmp/out" "${prefix}/bin"
tar -xzf "$tmp/$asset" -C "$tmp/out"
for binary in fcode fcode-daemon fcode-tui fcode-mcp; do
  found="$(find "$tmp/out" -type f -name "$binary" | head -n1)"
  [ -n "$found" ] || fail "archive does not contain $binary"
  install -m 0755 "$found" "${prefix}/bin/$binary"
done

say "installed to ${prefix}/bin"
case ":${PATH}:" in
  *":${prefix}/bin:"*) ;;
  *)
    if [ "${FCODE_NO_PATH:-0}" != "1" ]; then
      line="export PATH=\"${prefix}/bin:\$PATH\""
      for rc in "$HOME/.bashrc" "$HOME/.zshrc"; do
        [ -f "$rc" ] || continue
        grep -F "$line" "$rc" >/dev/null 2>&1 || printf '\n# fcode\n%s\n' "$line" >>"$rc"
      done
      say "added ${prefix}/bin to shell rc; open a new terminal"
    fi
    ;;
esac

"${prefix}/bin/fcode" --version
