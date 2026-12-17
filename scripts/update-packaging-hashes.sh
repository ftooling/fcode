#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Fill the Homebrew/Scoop/Winget checksum placeholders from a release
# SHA256SUMS.txt file. Usage: scripts/update-packaging-hashes.sh path/to/SHA256SUMS.txt

set -euo pipefail

sums="${1:-}"
[[ -n "$sums" && -f "$sums" ]] || { echo "usage: $0 SHA256SUMS.txt" >&2; exit 2; }

lookup() {
  local asset="$1"
  awk -v asset="$asset" '$2 == asset || $2 == "./" asset { print $1; exit }' "$sums"
}

version="$(awk -F'"' '/^version =/{print $2; exit}' Cargo.toml)"
[[ -n "$version" ]] || { echo "could not read workspace version from Cargo.toml" >&2; exit 1; }

linux_x64="$(lookup "fcode-v${version}-x86_64-unknown-linux-gnu.tar.gz")"
win_x64="$(lookup "fcode-v${version}-x86_64-pc-windows-msvc.zip")"
mac_arm="$(lookup "fcode-v${version}-aarch64-apple-darwin.tar.gz")"
mac_x64="$(lookup "fcode-v${version}-x86_64-apple-darwin.tar.gz")"
installer="$(lookup "fcode_${version}_x64-setup.exe")"

[[ -n "$win_x64" ]] || { echo "missing Windows zip checksum" >&2; exit 1; }
[[ -n "$installer" ]] || { echo "missing NSIS installer checksum" >&2; exit 1; }

python3 - "$linux_x64" "$win_x64" "$mac_arm" "$mac_x64" "$installer" <<'PY'
import pathlib, sys
linux, win, mac_arm, mac_x64, installer = sys.argv[1:6]
formula = pathlib.Path("packaging/homebrew/fcode.rb")
text = formula.read_text()
# Placeholder order in the formula: macOS arm, macOS x64, Linux arm, Linux x64.
for value in (mac_arm, mac_x64, linux, linux):
    if value:
        text = text.replace("REPLACE_WITH_RELEASE_SHA256", value, 1)
if "REPLACE_WITH_RELEASE_SHA256" in text:
    raise SystemExit("homebrew formula still has an unresolved checksum placeholder")
formula.write_text(text)
scoop = pathlib.Path("packaging/scoop/fcode.json")
scoop.write_text(scoop.read_text().replace("REPLACE_WITH_RELEASE_SHA256", win))
winget = pathlib.Path("packaging/winget/FurkanKoykiran.fcode.installer.yaml")
winget.write_text(winget.read_text().replace("REPLACE_WITH_RELEASE_SHA256", installer))
PY

echo "packaging hashes updated from $sums"
