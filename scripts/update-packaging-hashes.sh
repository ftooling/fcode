#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Update Homebrew/Scoop/WinGet/AUR packaging metadata from a release
# SHA256SUMS.txt file. Usage: scripts/update-packaging-hashes.sh path/to/SHA256SUMS.txt [YYYY-MM-DD]

set -euo pipefail

sums="${1:-}"
[[ -n "$sums" && -f "$sums" ]] || { echo "usage: $0 SHA256SUMS.txt [YYYY-MM-DD]" >&2; exit 2; }
release_date="${2:-$(date -u +%Y-%m-%d)}"
if [[ ! "$release_date" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]]; then
  echo "release date must be YYYY-MM-DD: $release_date" >&2
  exit 2
fi
if ! python3 -c 'import datetime, sys; datetime.date.fromisoformat(sys.argv[1])' "$release_date" 2>/dev/null; then
  echo "release date is not a valid calendar date: $release_date" >&2
  exit 2
fi

lookup() {
  local asset="$1"
  awk -v asset="$asset" '$2 == asset || $2 == "./" asset { print $1; exit }' "$sums"
}

version="$(awk -F'"' '/^version = /{print $2; exit}' Cargo.toml)"
[[ -n "$version" ]] || { echo "could not read workspace version from Cargo.toml" >&2; exit 1; }

linux_x64="$(lookup "fcode-v${version}-x86_64-unknown-linux-gnu.tar.gz")"
linux_arm="$(lookup "fcode-v${version}-aarch64-unknown-linux-gnu.tar.gz")"
win_x64="$(lookup "fcode-v${version}-x86_64-pc-windows-msvc.zip")"
mac_arm="$(lookup "fcode-v${version}-aarch64-apple-darwin.tar.gz")"
mac_x64="$(lookup "fcode-v${version}-x86_64-apple-darwin.tar.gz")"
installer="$(lookup "fcode_${version}_x64-setup.exe")"

for name in linux_x64 linux_arm win_x64 mac_arm mac_x64 installer; do
  if [[ -z "${!name}" ]]; then
    echo "missing checksum: $name" >&2
    exit 1
  fi
done

python3 - "$version" "$linux_x64" "$linux_arm" "$win_x64" "$mac_arm" "$mac_x64" "$installer" "$release_date" <<'PY'
import json
import pathlib
import re
import sys

version, linux_x64, linux_arm, win_x64, mac_arm, mac_x64, installer, release_date = sys.argv[1:9]
for digest in (linux_x64, linux_arm, win_x64, mac_arm, mac_x64, installer):
    if not re.fullmatch(r"[0-9a-f]{64}", digest):
        raise SystemExit(f"malformed checksum: {digest}")

formula = pathlib.Path("packaging/homebrew/fcode.rb")
assets = {
    "aarch64-apple-darwin": mac_arm,
    "x86_64-apple-darwin": mac_x64,
    "aarch64-unknown-linux-gnu": linux_arm,
    "x86_64-unknown-linux-gnu": linux_x64,
}
lines = formula.read_text().splitlines(keepends=True)
pending = None
seen = set()
for index, line in enumerate(lines):
    if 'url "https://github.com/' in line and '/releases/download/' in line:
        matched = None
        for suffix in assets:
            pattern = re.compile(
                r'(releases/download/)v[^/"\']+(/fcode-v)[^/"\']+-('
                + re.escape(suffix)
                + r'\.tar\.gz")'
            )
            if pattern.search(line):
                matched = (suffix, pattern)
                break
        if matched is not None:
            suffix, pattern = matched
            lines[index] = pattern.sub(
                rf"\g<1>v{version}\g<2>{version}-\g<3>", line
            )
            pending = suffix
        continue
    if pending is not None and 'sha256 "' in line:
        indent = line[: len(line) - len(line.lstrip())]
        lines[index] = f'{indent}sha256 "{assets[pending]}"\n'
        seen.add(pending)
        pending = None
missing = sorted(set(assets) - seen)
if missing:
    raise SystemExit("could not update homebrew formula block(s): " + ", ".join(missing))
formula.write_text("".join(lines))

scoop_path = pathlib.Path("packaging/scoop/fcode.json")
scoop = json.loads(scoop_path.read_text())
scoop["version"] = version
arch = scoop["architecture"]["64bit"]
arch["url"] = (
    "https://github.com/ftooling/fcode/releases/download/"
    f"v{version}/fcode-v{version}-x86_64-pc-windows-msvc.zip"
)
arch["hash"] = win_x64
arch["extract_dir"] = f"fcode-v{version}-x86_64-pc-windows-msvc"
scoop_path.write_text(json.dumps(scoop, indent=2) + "\n")

winget_dir = pathlib.Path("packaging/winget")
for name in (
    "ftooling.fcode.yaml",
    "ftooling.fcode.installer.yaml",
    "ftooling.fcode.locale.en-US.yaml",
):
    path = winget_dir / name
    text = path.read_text()
    text = re.sub(r"^PackageVersion: .*$", f"PackageVersion: {version}", text, flags=re.M)
    path.write_text(text)

installer_path = winget_dir / "ftooling.fcode.installer.yaml"
text = installer_path.read_text()
text = re.sub(
    r"releases/download/v[^/]+/fcode_[^_]+_x64-setup\.exe",
    f"releases/download/v{version}/fcode_{version}_x64-setup.exe",
    text,
)
text = re.sub(r"^(\s*InstallerSha256: ).*$", rf"\g<1>{installer}", text, flags=re.M)
text = re.sub(r"^ReleaseDate: .*$", f'ReleaseDate: "{release_date}"', text, flags=re.M)
installer_path.write_text(text)

locale_path = winget_dir / "ftooling.fcode.locale.en-US.yaml"
text = locale_path.read_text()
text = re.sub(
    r"releases/tag/v[^\s]+",
    f"releases/tag/v{version}",
    text,
)
locale_path.write_text(text)

pkgbuild_path = pathlib.Path("packaging/aur/PKGBUILD")
text = pkgbuild_path.read_text()
text = re.sub(r"^pkgver=.*$", f"pkgver={version}", text, flags=re.M)
text = re.sub(
    r"releases/download/v\$\{pkgver\}/fcode-v\$\{pkgver\}-",
    "releases/download/v${pkgver}/fcode-v${pkgver}-",
    text,
)
text = re.sub(
    r"^(sha256sums_x86_64=\(')[^']*('\))$",
    rf"\g<1>{linux_x64}\g<2>",
    text,
    flags=re.M,
)
text = re.sub(
    r"^(sha256sums_aarch64=\(')[^']*('\))$",
    rf"\g<1>{linux_arm}\g<2>",
    text,
    flags=re.M,
)
pkgbuild_path.write_text(text)

srcinfo_path = pathlib.Path("packaging/aur/.SRCINFO")
text = srcinfo_path.read_text()
text = re.sub(r"^(\tpkgver = ).*$", rf"\g<1>{version}", text, flags=re.M)
text = re.sub(
    r"releases/download/v[^/]+/fcode-v[^/]+-(x86_64|aarch64)-unknown-linux-gnu\.tar\.gz",
    lambda m: (
        f"releases/download/v{version}/fcode-v{version}-{m.group(1)}-unknown-linux-gnu.tar.gz"
    ),
    text,
)
text = re.sub(
    r"^(\tsha256sums_x86_64 = ).*$", rf"\g<1>{linux_x64}", text, flags=re.M
)
text = re.sub(
    r"^(\tsha256sums_aarch64 = ).*$", rf"\g<1>{linux_arm}", text, flags=re.M
)
srcinfo_path.write_text(text)
PY

echo "packaging metadata updated from $sums"
