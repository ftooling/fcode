#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Install pinned benchmark competitors into an isolated prefix. No upstream
# installer script is executed. Release downloads are verified against pinned
# SHA-256 hashes, npm tarballs against the registry SHA-512 integrity, and the
# pinned aider wheel against its PyPI SHA-256 before anything is installed.
#
# Usage: scripts/bench-install-competitors.sh <ubuntu|windows> <prefix>
# Exports discovered bin directories via GITHUB_PATH and installed tree sizes
# via FCODE_BENCH_TREE_<TOOL> in GITHUB_ENV when those files are present.

set -euo pipefail

platform="${1:?usage: scripts/bench-install-competitors.sh <ubuntu|windows> <prefix>}"
root="${2:?usage: scripts/bench-install-competitors.sh <ubuntu|windows> <prefix>}"
mkdir -p "$root" "$root/dl"
if [ "$platform" = "ubuntu" ]; then
  root="$(cd "$root" && pwd)"
else
  root="${root%/}"
  root="${root//\\//}"
fi

NODE_VERSION="24.22.3"
NODE_LINUX_SHA256="4f2b175a6d53a5c617a80dba2676238a0688cef28c6da4eba35c7d844e66fcfb"
NODE_WINDOWS_SHA256="e612af99f626ab415ea225af6bce5c971feb448cb5cae250bb1c3fa50c5f7d9f"

failed_tools=""

say() { printf '%s\n' "$*" >&2; }

append_path() {
  local dir="$1"
  case ":${PATH:-}:" in
    *":$dir:"*) ;;
    *) PATH="$dir:${PATH:-}" ;;
  esac
  export PATH
  if [ -n "${GITHUB_PATH:-}" ]; then
    printf '%s\n' "$dir" >>"$GITHUB_PATH"
  fi
}

record_tree() {
  local tool="$1" tree="$2"
  local var="FCODE_BENCH_TREE_$(printf '%s' "$tool" | tr '[:lower:]' '[:upper:]')"
  if [ -n "${GITHUB_ENV:-}" ]; then
    printf '%s=%s\n' "$var" "$tree" >>"$GITHUB_ENV"
  fi
}

sha256_file() {
  sha256sum "$1" | awk '{print $1}'
}

sha512_b64_file() {
  node -e '
const crypto = require("node:crypto");
const fs = require("node:fs");
const hash = crypto.createHash("sha512");
hash.update(fs.readFileSync(process.argv[1]));
process.stdout.write(hash.digest("base64"));
' "$1"
}

download_verified() {
  local url="$1" expected="$2" out="$3"
  curl -fsSL --proto '=https' --tlsv1.2 --retry 3 --connect-timeout 15 "$url" -o "$out"
  local actual
  actual="$(sha256_file "$out")"
  if [ "$actual" != "$expected" ]; then
    say "checksum mismatch for $out: expected $expected, got $actual"
    return 1
  fi
}

extract_archive() {
  local kind="$1" archive="$2" dest="$3"
  mkdir -p "$dest"
  case "$kind" in
    tar.gz) tar -xzf "$archive" -C "$dest" ;;
    tar.bz2) tar -xjf "$archive" -C "$dest" ;;
    zip)
      if command -v 7z >/dev/null 2>&1; then
        7z x -y "-o$dest" "$archive" >/dev/null
      else
        unzip -q "$archive" -d "$dest"
      fi
      ;;
    *) say "unknown archive kind: $kind"; return 1 ;;
  esac
}

find_file() {
  local dir="$1" name="$2"
  find "$dir" -maxdepth 5 -type f -name "$name" -print -quit 2>/dev/null || true
}

install_node() {
  local dest="$root/node"
  rm -rf "$dest"
  if [ "$platform" = "ubuntu" ]; then
    local archive="$root/dl/node.tar.xz"
    download_verified \
      "https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-linux-x64.tar.xz" \
      "$NODE_LINUX_SHA256" "$archive"
    mkdir -p "$dest"
    tar -xJf "$archive" -C "$dest" --strip-components=1
    append_path "$dest/bin"
  elif [ "$platform" = "windows" ]; then
    local archive="$root/dl/node.zip"
    download_verified \
      "https://nodejs.org/dist/v${NODE_VERSION}/node-v${NODE_VERSION}-win-x64.zip" \
      "$NODE_WINDOWS_SHA256" "$archive"
    extract_archive zip "$archive" "$dest"
    local extracted="$dest/node-v${NODE_VERSION}-win-x64"
    if [ -d "$extracted" ]; then
      mv "$extracted"/* "$dest"/
      rmdir "$extracted"
    fi
    append_path "$dest"
  else
    say "unsupported platform: $platform"
    return 1
  fi
  node --version
}

npm_bin() {
  if [ "$platform" = "windows" ]; then
    printf '%s\n' "$root/node/npm"
  else
    printf '%s\n' "$root/node/bin/npm"
  fi
}

install_npm_tool() {
  local tool="$1" url="$2" integrity="$3"
  local prefix="$root/tools/$tool"
  local archive="$root/dl/${tool}.tgz"
  mkdir -p "$prefix"
  curl -fsSL --proto '=https' --tlsv1.2 --retry 3 --connect-timeout 15 "$url" -o "$archive"
  local expected="${integrity#sha512-}"
  local actual
  actual="$(sha512_b64_file "$archive")"
  if [ "$actual" != "$expected" ]; then
    say "integrity mismatch for $tool tarball"
    return 1
  fi
  if ! "$(npm_bin)" install --prefix "$prefix" --no-audit --no-fund "$archive" >/dev/null 2>&1; then
    say "npm install failed for $tool"
    return 1
  fi
  if [ "$platform" = "windows" ]; then
    [ -f "$prefix/node_modules/.bin/$tool.cmd" ] || [ -f "$prefix/node_modules/.bin/$tool" ] || return 1
  else
    [ -x "$prefix/node_modules/.bin/$tool" ] || return 1
  fi
  append_path "$prefix/node_modules/.bin"
  record_tree "$tool" "$prefix"
}

install_release_tool() {
  local tool="$1" url="$2" sha256="$3" kind="$4" executable="$5"
  local prefix="$root/tools/$tool"
  rm -rf "$prefix"
  mkdir -p "$prefix"
  local suffix="archive"
  case "$kind" in
    tar.gz) suffix="tar.gz" ;;
    tar.bz2) suffix="tar.bz2" ;;
    zip) suffix="zip" ;;
    exe) suffix="exe" ;;
  esac
  local archive="$root/dl/${tool}.${suffix}"
  if ! download_verified "$url" "$sha256" "$archive"; then
    return 1
  fi
  if [ "$kind" = "exe" ]; then
    if ! mv "$archive" "$prefix/$executable"; then
      return 1
    fi
    if ! chmod +x "$prefix/$executable"; then
      return 1
    fi
    [ -x "$prefix/$executable" ] || return 1
    append_path "$prefix"
    record_tree "$tool" "$prefix"
    return 0
  fi
  if ! extract_archive "$kind" "$archive" "$prefix"; then
    return 1
  fi

  local binary
  case "$tool" in
    jcode)
      if [ "$platform" = "windows" ]; then
        binary="$(find_file "$prefix" "jcode.exe")"
        [ -n "$binary" ] || return 1
        if [ "$binary" != "$prefix/jcode.exe" ]; then
          if ! mv "$binary" "$prefix/jcode.exe"; then
            return 1
          fi
        fi
        if ! chmod +x "$prefix/jcode.exe"; then
          return 1
        fi
        append_path "$prefix"
      else
        local launcher
        launcher="$(find "$prefix" -maxdepth 1 -type f -name 'jcode-linux-x86_64' -print -quit 2>/dev/null || true)"
        [ -n "$launcher" ] || return 1
        if ! mv "$launcher" "$prefix/jcode"; then
          return 1
        fi
        find "$prefix" -maxdepth 1 -type f \( -name '*.bin' -o -name 'libssl.so*' -o -name 'libcrypto.so*' \) -exec chmod +x {} +
        if ! chmod +x "$prefix/jcode"; then
          return 1
        fi
        append_path "$prefix"
      fi
      ;;
    opencode)
      binary="$(find_file "$prefix" "$executable")"
      [ -n "$binary" ] || return 1
      if [ "$binary" != "$prefix/$executable" ]; then
        if ! mv "$binary" "$prefix/$executable"; then
          return 1
        fi
      fi
      if ! chmod +x "$prefix/$executable"; then
        return 1
      fi
      append_path "$prefix"
      ;;
    t3code)
      # Keep the t3 bundle intact: the executable stays next to its bundled
      # lib/, node_modules/ and client/ so its $ORIGIN/lib RUNPATH keeps
      # resolving libatomic.so.1.
      binary="$(find_file "$prefix" "$executable")"
      [ -n "$binary" ] || return 1
      if ! chmod +x "$binary"; then
        return 1
      fi
      append_path "$(dirname "$binary")"
      ;;
    crush)
      binary="$(find_file "$prefix" "$executable")"
      [ -n "$binary" ] || return 1
      if [ "$binary" != "$prefix/$executable" ]; then
        if ! mv "$binary" "$prefix/$executable"; then
          return 1
        fi
      fi
      if ! chmod +x "$prefix/$executable"; then
        return 1
      fi
      append_path "$prefix"
      ;;
    goose)
      binary="$(find_file "$prefix" "$executable")"
      [ -n "$binary" ] || return 1
      if [ "$binary" != "$prefix/$executable" ]; then
        if ! mv "$binary" "$prefix/$executable"; then
          return 1
        fi
      fi
      if ! chmod +x "$prefix/$executable"; then
        return 1
      fi
      append_path "$prefix"
      ;;
    pi)
      if [ "$platform" = "ubuntu" ] && [ -f "$prefix/pi/pi" ]; then
        binary="$prefix/pi/pi"
      else
        binary="$(find_file "$prefix" "$executable")"
      fi
      [ -n "$binary" ] || return 1
      if [ "$platform" = "windows" ] && [ "$binary" != "$prefix/$executable" ]; then
        if ! mv "$binary" "$prefix/$executable"; then
          return 1
        fi
        binary="$prefix/$executable"
      fi
      if ! chmod +x "$binary"; then
        return 1
      fi
      append_path "$(dirname "$binary")"
      ;;
    *)
      say "unknown release tool: $tool"
      return 1
      ;;
  esac
  record_tree "$tool" "$prefix"
}

install_aider() {
  local venv="$root/tools/aider-venv"
  local wheel="$root/dl/aider_chat-0.86.2-py3-none-any.whl"
  local wheel_sha256="64f6a0c66c9f4633ad9f479bca3e64ebcba02b9da03c6b604b74a44736b2416e"
  local wheel_url="https://files.pythonhosted.org/packages/75/f7/e20749d9a510673e7adf910b005e3efe4ceaf9c194f1dd40d6931a3f34b9/aider_chat-0.86.2-py3-none-any.whl"
  local python_candidates=()
  if [ "$platform" = "ubuntu" ]; then
    python_candidates=(
      /opt/hostedtoolcache/Python/3.12.*/x64/bin/python3
      /opt/hostedtoolcache/Python/3.11.*/x64/bin/python3
      "$(command -v python3.12 || true)"
      "$(command -v python3.11 || true)"
      "$(command -v python3.10 || true)"
      "$(command -v python3 || true)"
    )
  else
    python_candidates=(
      "$(ls -d /c/hostedtoolcache/windows/Python/3.12.*/x64/python.exe 2>/dev/null | tail -n 1 || true)"
      "$(ls -d /c/hostedtoolcache/windows/Python/3.11.*/x64/python.exe 2>/dev/null | tail -n 1 || true)"
      "$(command -v python || true)"
    )
  fi
  download_verified "$wheel_url" "$wheel_sha256" "$wheel" || return 1
  local py py_exe script_dir
  for candidate in "${python_candidates[@]}"; do
    [ -n "$candidate" ] || continue
    [ -x "$candidate" ] || continue
    if ! "$candidate" -c 'import sys; raise SystemExit(0 if (3,10) <= sys.version_info[:2] < (3,13) else 1)' >/dev/null 2>&1; then
      continue
    fi
    rm -rf "$venv"
    if ! "$candidate" -m venv "$venv" >/dev/null 2>&1; then
      continue
    fi
    if [ "$platform" = "windows" ]; then
      py_exe="$venv/Scripts/python.exe"
      script_dir="$venv/Scripts"
    else
      py_exe="$venv/bin/python"
      script_dir="$venv/bin"
    fi
    [ -x "$py_exe" ] || continue
    if ! "$py_exe" -m pip install --quiet setuptools wheel >/dev/null 2>&1; then
      continue
    fi
    if ! "$py_exe" -m pip install --quiet "$wheel" >/dev/null 2>&1; then
      continue
    fi
    if [ ! -f "$script_dir/aider" ] && [ ! -f "$script_dir/aider.exe" ]; then
      continue
    fi
    append_path "$script_dir"
    record_tree aider "$venv"
    return 0
  done
  return 1
}

install_failed() {
  local tool="$1"
  failed_tools="${failed_tools:+$failed_tools }$tool"
  say "install failed for $tool; it will be recorded as install_failed"
}

say "installing pinned Node.js ${NODE_VERSION} for npm competitors"
install_node

say "installing pinned release competitors"
if ! install_release_tool "opencode" \
  "https://github.com/anomalyco/opencode/releases/download/v2.6.4/$([ "$platform" = windows ] && echo opencode-windows-x64.zip || echo opencode-linux-x64.tar.gz)" \
  "$([ "$platform" = windows ] && echo 7c4144022253c815081f220c9a41ec1dd0177f731b3c82a433d581aea9d7b760 || echo df2551f1e95cb7f2a2582643303693faf09d0cda16689d5f9f7b1ff380bdd170)" \
  "$([ "$platform" = windows ] && echo zip || echo tar.gz)" \
  "$([ "$platform" = windows ] && echo opencode.exe || echo opencode)"; then
  install_failed opencode
fi

if ! install_release_tool "jcode" \
  "https://github.com/1jehuang/jcode/releases/download/v1.12.0/$([ "$platform" = windows ] && echo jcode-windows-x86_64.exe || echo jcode-linux-x86_64.tar.gz)" \
  "$([ "$platform" = windows ] && echo 720f537ff0061a99f62a7ffe744adeb71f1dff0ff98c0bf1462b0bc4562780c9 || echo eef849b09705cf414eb81b6ebda7458caa5500c48113cda91393c6e053f4dc3c)" \
  "$([ "$platform" = windows ] && echo exe || echo tar.gz)" \
  "$([ "$platform" = windows ] && echo jcode.exe || echo jcode)"; then
  install_failed jcode
fi

if ! install_release_tool "crush" \
  "https://github.com/charmbracelet/crush/releases/download/v1.2.1/$([ "$platform" = windows ] && echo crush_1.2.1_Windows_x86_64.zip || echo crush_1.2.1_Linux_x86_64.tar.gz)" \
  "$([ "$platform" = windows ] && echo 9df6cf3880bb82dc3bdb63588090217e77c6780a4b49882436b42a9fbc1b2ae3 || echo 08ce8cb885c354d0a6585b48e6cfc188229b192efe31547581cd55a3827908f3)" \
  "$([ "$platform" = windows ] && echo zip || echo tar.gz)" \
  "$([ "$platform" = windows ] && echo crush.exe || echo crush)"; then
  install_failed crush
fi

if ! install_release_tool "goose" \
  "https://github.com/aaif-goose/goose/releases/download/v1.64.0/$([ "$platform" = windows ] && echo goose-x86_64-pc-windows-msvc.zip || echo goose-x86_64-unknown-linux-gnu.tar.bz2)" \
  "$([ "$platform" = windows ] && echo a02da1200886369806c601bc0772acfdd8da6814d20b936a6ff3928b6537ba60 || echo 60d18abe7a93a38b4986192e317e11346761c4d25a5bd6faf831a1fc3246f4ad)" \
  "$([ "$platform" = windows ] && echo zip || echo tar.bz2)" \
  "$([ "$platform" = windows ] && echo goose.exe || echo goose)"; then
  install_failed goose
fi

if ! install_release_tool "pi" \
  "https://github.com/earendil-works/pi/releases/download/v1.12.0/$([ "$platform" = windows ] && echo pi-windows-x64.zip || echo pi-linux-x64.tar.gz)" \
  "$([ "$platform" = windows ] && echo e5a6085dabaeb534bf3893efab2976c56513dc14b61434e8e70c62af624950ee || echo 993e539ef8b49a0b90e6ea2bf343521af1f340917e4bbeef66c30b71711a0966)" \
  "$([ "$platform" = windows ] && echo zip || echo tar.gz)" \
  "$([ "$platform" = windows ] && echo pi.exe || echo pi)"; then
  install_failed pi
fi

# t3code is a separate control_plane orchestration UI over external agent CLIs
# and ACP providers, not a standalone agent CLI. It is MIT-licensed; this is
# factual attribution only, not affiliated with T3 Tools, Inc., with no T3
# branding. The verified CLI archive is used because the npm launcher requires
# Node >=24.24 while the runner pins Node 24.22.3.
if ! install_release_tool "t3code" \
  "https://github.com/pingdotgg/t3code/releases/download/v0.1.18/$([ "$platform" = windows ] && echo t3-0.1.18-win32-x64.zip || echo t3-0.1.18-linux-x64.tar.gz)" \
  "$([ "$platform" = windows ] && echo beb0551cc980ea54c04901d3f4266510efa307d27b03fd7f8048a7a41784d26e || echo f0e117ca1fd9319a6161db432f99db7f51ef26d59e1efdb5dd3001eab97f75b2)" \
  "$([ "$platform" = windows ] && echo zip || echo tar.gz)" \
  "$([ "$platform" = windows ] && echo t3.exe || echo t3)"; then
  install_failed t3code
fi

say "installing pinned npm competitors from verified registry tarballs"
if ! install_npm_tool "claude" \
  "https://registry.npmjs.org/@anthropic-ai/claude-code/-/claude-code-2.1.357.tgz" \
  "sha512-FURqRAJvE7gh6YCTYqwDacKOzvd16MTTddCtRtzD0tkE6zg4Bnpm/NIFAE5XWtiNKXE34LTcsfNLmVXkqTSlhw=="; then
  install_failed claude
fi
if ! install_npm_tool "codex" \
  "https://registry.npmjs.org/@openai/codex/-/codex-0.180.0.tgz" \
  "sha512-zzTQhaseqFwVMeOSQmZEsNfdB/WfNwntpu2AQ9LBpolgdCPJswsdPSbjqT4e4jzrUjM/bcNyCtzoVEfk3UUNXA=="; then
  install_failed codex
fi
if ! install_npm_tool "gemini" \
  "https://registry.npmjs.org/@google/gemini-cli/-/gemini-cli-0.74.1.tgz" \
  "sha512-QeBEtT+qh/1nqv+MxV6gGlGNzitJ0X5B2cy77vmAz35vlcwxYYGua1H7KsSn38MUsEceL7IqV7Ok/kgoAb/ZJg=="; then
  install_failed gemini
fi
if ! install_npm_tool "dsh" \
  "https://registry.npmjs.org/@deepseek-ai/dsh/-/dsh-0.4.0-rc.1.tgz" \
  "sha512-Z255EeeCHrUA7b/4Wp2nR0NvlpqN/rG2Yd3Axci4/7ddnvGd/gsjLcnGjVSIEDp07eav5ZRci3g16hSOmHbJfQ=="; then
  install_failed dsh
fi

say "installing pinned aider wheel in isolated Python venv"
if ! install_aider; then
  install_failed aider
fi

if [ -n "${GITHUB_ENV:-}" ]; then
  printf 'FCODE_BENCH_INSTALL_FAILED=%s\n' "$failed_tools" >>"$GITHUB_ENV"
fi
say "competitor installation complete (failed: ${failed_tools:-none})"
