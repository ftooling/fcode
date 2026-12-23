#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Deterministic validation for CI-generated neutral visuals: required files,
# sizes, non-blank histogram, and zero personal/local strings in file names.

set -euo pipefail
root_dir="${1:-visuals}"
fail=0

check_png() {
  local file="$1" width="$2" height="$3"
  [ -s "$file" ] || { echo "VISUAL_MISSING: $file" >&2; fail=1; return; }
  local dims
  dims="$(identify -format '%wx%h' "$file" 2>/dev/null || true)"
  if [ "$dims" != "${width}x${height}" ]; then
    echo "VISUAL_SIZE: $file expected ${width}x${height}, got $dims" >&2
    fail=1
  fi
  local colors
  colors="$(identify -format '%k' "$file" 2>/dev/null || echo 0)"
  if [ "${colors:-0}" -lt 32 ]; then
    echo "VISUAL_BLANK: $file has only ${colors:-0} colors" >&2
    fail=1
  fi
  echo "VISUAL_OK: $file ${dims} ${colors} colors"
}

for name in desktop-dark desktop-light desktop-swarm desktop-automations desktop-mcp desktop-settings desktop-verticals desktop-notes; do
  check_png "$root_dir/desktop/${name}.png" 1440 900
done
check_png "$root_dir/tui/tui-welcome.png" 1200 720

if find "$root_dir" -type f | grep -niE '/home/|/users/|c:[\\/]+users|epyc|ryzen|radeon' >/dev/null; then
  echo "VISUAL_LEAK: personal string in generated visual paths" >&2
  fail=1
fi
exit "$fail"
