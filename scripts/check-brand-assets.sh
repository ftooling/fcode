#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Deterministic brand-asset verification. No image is opened as model context.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
brand="$root/assets/brand"
fail=0

need() {
  local file="$1"
  if [ ! -s "$file" ]; then
    echo "BRAND_MISSING: $file" >&2
    fail=1
  fi
}

check_geometry() {
  local file="$1" width="$2" height="$3"
  local geometry
  geometry="$(identify -format '%wx%h' "$file")"
  if [ "$geometry" != "${width}x${height}" ]; then
    echo "BRAND_GEOMETRY: $file is $geometry, expected ${width}x${height}" >&2
    fail=1
  fi
  local sd
  sd="$(identify -format '%[fx:standard_deviation]' "$file")"
  awk -v sd="$sd" 'BEGIN { exit !(sd > 0.02) }' || {
    echo "BRAND_BLANK: $file standard deviation $sd" >&2
    fail=1
  }
  local colors
  colors="$(identify -format '%k' "$file")"
  if [ "$colors" -lt 2 ]; then
    echo "BRAND_FLAT: $file has $colors colors" >&2
    fail=1
  fi
}

for svg in \
  fcode-mascot-canonical.svg fcode-mascot.svg \
  fcode-mascot-on-dark.svg fcode-mascot-on-light.svg fcode-mark.svg \
  fcode-mark-light.svg fcode-mark-on-dark.svg fcode-mark-on-light.svg; do
  need "$brand/$svg"
done

for obsolete in \
  "$brand/fcode-lockup.svg" "$brand/fcode-lockup-on-light.svg" \
  "$brand/f-generic-mark.svg" "$brand/f-generic-mark-on-light.svg" \
  "$brand/fcode-tool-emblem.svg" "$brand/fcode-tool-emblem-on-light.svg" \
  "$brand/fcode-mark-master.svg" "$brand/fcode-mascot-master.svg" \
  "$brand/fcode-wordmark.svg" "$brand/fcode-motion-pulse.svg" \
  "$root/apps/desktop/public/fcode-lockup.svg" "$root/apps/desktop/public/fcode-lockup-on-light.svg" \
  "$root/apps/desktop/public/f-generic-mark.svg" "$root/apps/desktop/public/fcode-tool-emblem.svg" \
  "$root/website/public/fcode-lockup.svg" "$root/website/public/fcode-lockup-on-light.svg" \
  "$root/website/public/f-generic-mark.svg" "$root/website/public/fcode-tool-emblem.svg"; do
  if [ -e "$obsolete" ]; then
    echo "BRAND_OBSOLETE_ASSET: $obsolete must remain deleted" >&2
    fail=1
  fi
done

for png in \
  fcode-mascot.png fcode-mascot-on-dark.png fcode-mascot-on-light.png \
  fcode-mark.png fcode-mark-on-dark.png favicon-16x16.png favicon-32x32.png apple-touch-icon.png; do
  need "$brand/$png"
done

check_geometry "$brand/fcode-mascot.png" 512 512
check_geometry "$brand/fcode-mascot-on-dark.png" 512 512
check_geometry "$brand/fcode-mascot-on-light.png" 512 512
check_geometry "$brand/fcode-mark.png" 512 512
check_geometry "$brand/fcode-mark-on-dark.png" 512 512
check_geometry "$root/assets/installer/header.bmp" 150 57
check_geometry "$root/assets/installer/sidebar.bmp" 164 314
check_geometry "$brand/favicon-16x16.png" 16 16
check_geometry "$brand/favicon-32x32.png" 32 32

# The canonical SVG and Desktop sprite sheet must share the exact spec-sha256
# generated from crates/fcode-brand.
spec_hash="$(sed -n 's/.*spec-sha256: \([0-9a-f]\{64\}\).*/\1/p' "$brand/fcode-mascot-canonical.svg" | head -n 1)"
if [ -z "$spec_hash" ]; then
  echo "BRAND_SPEC: fcode-mascot-canonical.svg is missing spec-sha256 provenance" >&2
  fail=1
else
  for svg in fcode-mascot.svg fcode-mascot-on-dark.svg fcode-mascot-on-light.svg; do
    if ! grep -qF "spec-sha256: $spec_hash" "$brand/$svg"; then
      echo "BRAND_SPEC: $svg spec-sha256 drifted from canonical SVG" >&2
      fail=1
    fi
  done
  if ! grep -qF "\"specSha256\": \"$spec_hash\"" "$root/apps/desktop/src/brand/mascot-sprites.json"; then
    echo "BRAND_SPEC: desktop mascot-sprites.json specSha256 drifted from canonical SVG" >&2
    fail=1
  fi
fi
if ! grep -q 'fcode_brand::mascot' "$root/crates/fcode-tui/src/app/mascot.rs" 2>/dev/null; then
  echo "BRAND_SPEC: TUI mascot.rs must render directly from fcode_brand::mascot" >&2
  fail=1
fi

if ! grep -q 'id="fcode-mark"' "$brand/fcode-mark.svg"; then
  echo "BRAND_LAYERING: solid brand geometry missing id=\"fcode-mark\" in fcode-mark.svg" >&2
  fail=1
fi

for name in fcode-mascot.svg fcode-mascot-on-light.svg fcode-mark.svg fcode-mark-light.svg; do
  need "$root/apps/desktop/public/$name"
done
for name in fcode-mascot.svg fcode-mark.svg fcode-mark-on-dark.svg; do
  need "$root/website/public/$name"
done

# Verify 32-bit RGBA transparent corners (alpha == 0) on rounded-squircle PNGs and all 7 ICO layers.
python3 - "$root" <<'PYEOF'
import struct, subprocess, sys
from pathlib import Path

root = Path(sys.argv[1])

def check_corners(label, src, data=None):
    cmd = [
        "identify", "-format",
        "%[channels]|%[pixel:p{0,0}]|%[pixel:p{w-1,0}]|%[pixel:p{0,h-1}]|%[pixel:p{w-1,h-1}]",
        src,
    ]
    out = subprocess.check_output(cmd, input=data).decode().strip()
    parts = out.split("|")
    if "srgba" not in parts[0] and "rgba" not in parts[0]:
        raise SystemExit(f"BRAND_ALPHA_CHANNEL: {label} is {parts[0]}, expected srgba")
    for idx, corner in enumerate(parts[1:]):
        if corner != "srgba(0,0,0,0)":
            raise SystemExit(f"BRAND_ALPHA_CORNER: {label} corner {idx} is {corner}, expected srgba(0,0,0,0)")

for rel in [
    "apps/desktop/src-tauri/icons/32x32.png",
    "apps/desktop/src-tauri/icons/64x64.png",
    "apps/desktop/src-tauri/icons/128x128.png",
    "apps/desktop/src-tauri/icons/128x128@2x.png",
    "apps/desktop/src-tauri/icons/icon.png",
    "assets/brand/favicon-16x16.png",
    "assets/brand/favicon-32x32.png",
    "apps/desktop/public/favicon.png",
    "assets/brand/fcode-mark.png",
    "assets/brand/fcode-mark-on-dark.png",
]:
    check_corners(rel, str(root / rel))

for ico_rel in [
    "apps/desktop/src-tauri/icons/icon.ico",
    "assets/brand/favicon.ico",
    "assets/brand/fcode-mark.ico",
    "website/public/favicon.ico",
]:
    ico_bytes = (root / ico_rel).read_bytes()
    _, _, count = struct.unpack_from("<HHH", ico_bytes, 0)
    dims = []
    for i in range(count):
        w, _, _, _, _, bpp, size, off = struct.unpack_from("<BBBBHHII", ico_bytes, 6 + i * 16)
        dim = 256 if w == 0 else w
        dims.append(dim)
        if bpp != 32:
            raise SystemExit(f"BRAND_ICO_BPP: {ico_rel} layer {dim} has bpp={bpp}, expected 32")
        check_corners(f"{ico_rel}#{dim}px", "png:-", ico_bytes[off:off + size])
    if sorted(dims) != [16, 24, 32, 48, 64, 128, 256]:
        raise SystemExit(f"BRAND_ICO_LAYERS: {ico_rel} has {dims}, expected [16, 24, 32, 48, 64, 128, 256]")
PYEOF

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "BRAND_ASSETS_OK: canonical SVG geometry, solid Option A marks, 32-bit RGBA PNG/ICO corners, installer tiles"
