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
#   FCODE_CHANNEL       stable (default) or preview for pre-release builds
#   FCODE_PREFIX        install prefix (default: $HOME/.local)
#   FCODE_RELEASE_BASE  asset base URL override (default: GitHub Releases)
#   FCODE_API_BASE      GitHub API base URL override (default: api.github.com)
#   GITHUB_TOKEN        optional token for the private repository
#   FCODE_NO_PATH       set to 1 to skip shell rc updates
#
# Flags:
#   --preview           Resolve the newest rc/beta/preview pre-release
#   --stable            Resolve the latest stable release (default)
#   --channel <NAME>    stable or preview
#   --version <TAG>     Release version without the leading v

set -euo pipefail

repo="ftooling/fcode"
version="${FCODE_VERSION:-latest}"
channel="${FCODE_CHANNEL:-stable}"
prefix="${FCODE_PREFIX:-$HOME/.local}"
base="${FCODE_RELEASE_BASE:-https://github.com/${repo}/releases/download}"
api_base="${FCODE_API_BASE:-https://api.github.com}"

say() { printf 'fcode: %s\n' "$*"; }
fail() { printf 'fcode: error: %s\n' "$*" >&2; exit 1; }

case "$base" in
  https://*) ;;
  *) fail "FCODE_RELEASE_BASE must be an https:// URL" ;;
esac
case "$api_base" in
  https://*) ;;
  *) fail "FCODE_API_BASE must be an https:// URL" ;;
esac
api_base="${api_base%/}"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --preview) channel="preview"; shift ;;
    --stable) channel="stable"; shift ;;
    --channel)
      [ "$#" -ge 2 ] || fail "--channel requires stable or preview"
      channel="$2"
      shift 2
      ;;
    --channel=*) channel="${1#--channel=}"; shift ;;
    --version)
      [ "$#" -ge 2 ] || fail "--version requires a release tag"
      version="$2"
      shift 2
      ;;
    --version=*) version="${1#--version=}"; shift ;;
    -h | --help)
      printf 'usage: install.sh [--preview|--stable] [--channel stable|preview] [--version TAG]\n'
      exit 0
      ;;
    *) fail "unknown option: $1" ;;
  esac
done

channel="$(printf '%s' "$channel" | tr '[:upper:]' '[:lower:]')"
case "$channel" in
  stable) channel="stable" ;;
  preview | rc) channel="preview" ;;
  *) fail "FCODE_CHANNEL must be stable or preview (got: $channel)" ;;
esac

need() { command -v "$1" >/dev/null 2>&1 || fail "missing required command: $1"; }
need curl
need tar
need uname
need awk

# Resolve one archive's SHA-256 from SHA256SUMS.txt.
#
# Accepted second-column forms are the bare filename, `./filename`, the
# binary-mode `*filename`, and `*./filename`. The parser never fails silently
# under `set -euo pipefail`; callers receive a non-zero status that separates a
# missing entry (1), a malformed digest (2), or conflicting entries (3).
checksum_for_asset() {
  local sums_file="$1" wanted="$2"
  FCODE_TARGET="$wanted" awk '
    BEGIN { target = ENVIRON["FCODE_TARGET"] }
    {
      sub(/\r$/, "")
    }
    NF >= 2 {
      digest = tolower($1)
      name = $2
      sub(/^\*/, "", name)
      sub(/^\.\//, "", name)
      if (name == target) {
        if (digest !~ /^[0-9a-f]{64}$/) {
          malformed = 1
          next
        }
        if (!seen) {
          expected = digest
          seen = 1
        } else if (digest != expected) {
          conflict = 1
        }
      }
    }
    END {
      if (malformed) exit 2
      if (conflict) exit 3
      if (!seen) exit 1
      print expected
    }
  ' "$sums_file"
}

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

resolve_preview_version() {
  curl -fsSL --proto '=https' --tlsv1.2 ${headers[@]+"${headers[@]}"} "${api_base}/repos/${repo}/releases?per_page=30" | LC_ALL=C awk '
    function newer(a, b,   ai, bi, ac, bc, ap, bp, aa, bb, aparts, bparts, an, bn, n, i, x, y, nx, ny, k, cx, cy) {
      ai = index(a, "-")
      bi = index(b, "-")
      ac = ai > 0 ? substr(a, 1, ai - 1) : a
      bc = bi > 0 ? substr(b, 1, bi - 1) : b
      ap = ai > 0 ? substr(a, ai + 1) : ""
      bp = bi > 0 ? substr(b, bi + 1) : ""
      split(ac, aa, ".")
      split(bc, bb, ".")
      for (i = 1; i <= 3; i++) {
        if ((aa[i] + 0) != (bb[i] + 0)) return (aa[i] + 0) > (bb[i] + 0)
      }
      if (ap == "" && bp != "") return 1
      if (ap != "" && bp == "") return 0
      if (ap == "") return 0
      an = split(ap, aparts, ".")
      bn = split(bp, bparts, ".")
      n = an > bn ? an : bn
      for (i = 1; i <= n; i++) {
        if (i > an) return 0
        if (i > bn) return 1
        x = aparts[i]
        y = bparts[i]
        if (x ~ /^[0-9]+$/ && y ~ /^[0-9]+$/) {
          nx = x
          ny = y
          sub(/^0+/, "", nx)
          sub(/^0+/, "", ny)
          if (nx == "") nx = "0"
          if (ny == "") ny = "0"
          if (length(nx) != length(ny)) return length(nx) > length(ny)
          for (k = 1; k <= length(nx); k++) {
            cx = substr(nx, k, 1)
            cy = substr(ny, k, 1)
            if (cx != cy) return index("0123456789", cx) > index("0123456789", cy)
          }
          continue
        }
        if (x == y) continue
        if (x ~ /^[0-9]+$/) return 0
        if (y ~ /^[0-9]+$/) return 1
        return x > y
      }
      return 0
    }
    function consider(tag,   cleaned) {
      if (tag == "" || draft) return
      cleaned = tag
      sub(/^[vV]/, "", cleaned)
      if (cleaned !~ /^[0-9]+\.[0-9]+\.[0-9]+(-(rc|beta|preview)(\.[0-9A-Za-z-]+)*)?$/) return
      if (best == "" || newer(cleaned, best)) best = cleaned
    }
    BEGIN {
      brace = 0
      in_str = 0
      esc = 0
      token = ""
      after_string = 0
      last_string = ""
      waiting_key = ""
      want_value = 0
      current_tag = ""
      draft = 0
      best = ""
    }
    {
      line = $0
      len = length(line)
      for (pos = 1; pos <= len; pos++) {
        c = substr(line, pos, 1)
        if (in_str) {
          if (esc) {
            token = token c
            esc = 0
          } else if (c == "\\") {
            esc = 1
          } else if (c == "\"") {
            in_str = 0
            if (want_value) {
              if (waiting_key == "tag_name") current_tag = token
              if (waiting_key == "draft") draft = (token == "true")
              waiting_key = ""
              want_value = 0
            } else {
              after_string = 1
              last_string = token
            }
          } else {
            token = token c
          }
          continue
        }
        if (c == " " || c == "\t" || c == "\r" || c == "\n") continue
        if (after_string) {
          if (c == ":") {
            after_string = 0
            if (brace == 1 && (last_string == "tag_name" || last_string == "draft")) {
              waiting_key = last_string
            } else {
              waiting_key = ""
            }
            want_value = 1
            continue
          }
          after_string = 0
          last_string = ""
        }
        if (c == "\"") {
          in_str = 1
          token = ""
          esc = 0
          continue
        }
        if (want_value) {
          if (waiting_key == "draft" && (c == "t" || c == "f")) {
            draft = (c == "t")
            waiting_key = ""
            want_value = 0
            continue
          }
          waiting_key = ""
          want_value = 0
        }
        if (c == "{") {
          brace++
          if (brace == 1) {
            current_tag = ""
            draft = 0
          }
          continue
        }
        if (c == "}") {
          if (brace == 1) consider(current_tag)
          if (brace > 0) brace--
          continue
        }
      }
    }
    END {
      if (best != "") print best
    }
  '
}

if [ "$version" = "latest" ]; then
  headers=(-H "Accept: application/vnd.github+json")
  case "$api_base" in
    https://api.github.com | https://api.github.com/*)
      if [ -n "${GITHUB_TOKEN:-}" ]; then
        headers+=(-H "Authorization: Bearer ${GITHUB_TOKEN}")
      fi
      ;;
  esac
  if [ "$channel" = "preview" ]; then
    if ! version="$(resolve_preview_version)"; then
      fail "cannot resolve the latest preview release: GitHub API request failed"
    fi
    [ -n "$version" ] || fail "cannot resolve the latest preview release; set FCODE_VERSION or --version"
    say "resolved preview ${version}"
  else
    api="${api_base}/repos/${repo}/releases/latest"
    if ! latest_release="$(curl -fsSL --proto '=https' --tlsv1.2 ${headers[@]+"${headers[@]}"} "$api")"; then
      fail "cannot resolve the latest release: GitHub API request failed"
    fi
    version="$(printf '%s' "$latest_release" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"v\{0,1\}\([^"]*\)".*/\1/p' | head -n1)"
    [ -n "$version" ] || fail "cannot resolve the latest release; set FCODE_VERSION"
  fi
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
curl -fL --proto '=https' --tlsv1.2 ${headers[@]+"${headers[@]}"} -o "$tmp/$asset" "$url" || fail "download failed: $url"

if curl -fL --proto '=https' --tlsv1.2 ${headers[@]+"${headers[@]}"} -o "$tmp/SHA256SUMS.txt" "${base}/v${version}/SHA256SUMS.txt" 2>/dev/null; then
  if command -v sha256sum >/dev/null 2>&1; then
    hash_cmd=(sha256sum)
  elif command -v shasum >/dev/null 2>&1; then
    hash_cmd=(shasum -a 256)
  else
    fail "missing required command: sha256sum or shasum"
  fi
  expected=""
  checksum_status=0
  expected="$(checksum_for_asset "$tmp/SHA256SUMS.txt" "$asset")" || checksum_status=$?
  if [ "$checksum_status" -eq 2 ]; then
    fail "checksum entry for ${asset} is malformed in SHA256SUMS.txt (expected 64 hex digits)"
  fi
  if [ "$checksum_status" -eq 3 ]; then
    fail "conflicting checksum entries for ${asset} in SHA256SUMS.txt (multiple digests found); refusing an ambiguous install"
  fi
  if [ "$checksum_status" -ne 0 ] || [ -z "$expected" ]; then
    sums_lines="$(wc -l <"$tmp/SHA256SUMS.txt" 2>/dev/null || printf '0')"
    fail "checksum for ${asset} is missing from SHA256SUMS.txt (${sums_lines} lines; checked filename, ./filename, *filename, and *./filename formats)"
  fi
  actual="$("${hash_cmd[@]}" "$tmp/$asset" | awk '{print tolower($1)}')"
  if [ "$expected" != "$actual" ]; then
    fail "checksum mismatch for ${asset}: expected ${expected}, got ${actual} (the download may be truncated, corrupted, or tampered with; retry or verify the release)"
  fi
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
