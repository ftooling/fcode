#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Source-language guard: fails when tracked source, scripts, workflows, or docs
# contain comments or strings written in non-Latin scripts such as Cyrillic,
# Arabic, Hebrew, CJK, Kana, Hangul, Thai, or Devanagari. Localization tables
# and explicit localized documentation directories are allowlisted. Unicode
# box-drawing characters, symbols, and UI icons are not script letters and are
# always allowed.
#
# Usage: scripts/check-source-language.sh [ROOT]
# ROOT defaults to the repository root. When ROOT is inside a git work tree,
# tracked files are checked; otherwise all regular files under ROOT are checked
# so the guard can be unit-tested against temporary fixtures.
set -euo pipefail

root="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)}"

python_cmd=()
if command -v python3 >/dev/null 2>&1; then
  python_cmd=(python3)
elif command -v python >/dev/null 2>&1; then
  python_cmd=(python)
elif command -v py >/dev/null 2>&1; then
  python_cmd=(py -3)
else
  echo "SOURCE_LANGUAGE_FAILED: Python 3 is required to run the source language guard" >&2
  exit 1
fi

"${python_cmd[@]}" - "$root" <<'PYEOF'
import os
import subprocess
import sys

root = os.path.abspath(sys.argv[1])

# Script letter ranges that must not appear outside localization files.
# Punctuation, box drawing, geometric shapes, and UI icons are intentionally
# not listed so those symbols remain valid in English source and UI copy.
DISALLOWED_RANGES = [
    (0x0400, 0x052F, "Cyrillic"),
    (0x0530, 0x058F, "Armenian"),
    (0x0590, 0x05FF, "Hebrew"),
    (0x0600, 0x06FF, "Arabic"),
    (0x0700, 0x074F, "Syriac"),
    (0x0750, 0x077F, "Arabic Supplement"),
    (0x0780, 0x07BF, "Thaana"),
    (0x07C0, 0x07FF, "NKo"),
    (0x0900, 0x097F, "Devanagari"),
    (0x0980, 0x09FF, "Bengali"),
    (0x0A00, 0x0A7F, "Gurmukhi"),
    (0x0A80, 0x0AFF, "Gujarati"),
    (0x0B00, 0x0B7F, "Oriya"),
    (0x0B80, 0x0BFF, "Tamil"),
    (0x0C00, 0x0C7F, "Telugu"),
    (0x0C80, 0x0CFF, "Kannada"),
    (0x0D00, 0x0D7F, "Malayalam"),
    (0x0D80, 0x0DFF, "Sinhala"),
    (0x0E00, 0x0E7F, "Thai"),
    (0x0E80, 0x0EFF, "Lao"),
    (0x0F00, 0x0FFF, "Tibetan"),
    (0x1000, 0x109F, "Myanmar"),
    (0x10A0, 0x10FF, "Georgian"),
    (0x1100, 0x11FF, "Hangul Jamo"),
    (0x1200, 0x137F, "Ethiopic"),
    (0x13A0, 0x13FF, "Cherokee"),
    (0x1780, 0x17FF, "Khmer"),
    (0x1800, 0x18AF, "Mongolian"),
    (0x1B00, 0x1B7F, "Balinese"),
    (0x1C00, 0x1C4F, "Lepcha"),
    (0x1CD0, 0x1CFF, "Vedic"),
    (0x2D30, 0x2D7F, "Tifinagh"),
    (0x3040, 0x309F, "Hiragana"),
    (0x30A0, 0x30FF, "Katakana"),
    (0x3130, 0x318F, "Hangul Compat Jamo"),
    (0x31F0, 0x31FF, "Katakana Phonetic"),
    (0x3400, 0x4DBF, "CJK Extension A"),
    (0x4E00, 0x9FFF, "CJK Unified Ideographs"),
    (0xA000, 0xA4CF, "Yi"),
    (0xA960, 0xA97F, "Hangul Jamo Extended A"),
    (0xAC00, 0xD7AF, "Hangul Syllables"),
    (0xD7B0, 0xD7FF, "Hangul Jamo Extended B"),
    (0xF900, 0xFAFF, "CJK Compatibility Ideographs"),
    (0xFE30, 0xFE4F, "CJK Compatibility Forms"),
    (0xFF21, 0xFF3A, "Fullwidth Latin"),
    (0xFF41, 0xFF5A, "Fullwidth Latin"),
    (0xFF66, 0xFF9F, "Halfwidth Katakana"),
    (0x20000, 0x2FA1F, "CJK Extension B+"),
]

# Localization tables and explicitly localized documentation directories may
# contain non-Latin scripts. Keep this narrow so a stray comment cannot hide.
ALLOWLIST_PREFIXES = (
    "apps/desktop/src/i18n/",
    "crates/fcode-tui/src/i18n/",
    "locales/",
    "docs/localized/",
    "website/.vitepress/theme/locales/",
)
BINARY_SUFFIXES = (
    ".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".bmp", ".pdf",
    ".zip", ".gz", ".tar", ".tgz", ".xz", ".zst", ".woff", ".woff2",
    ".ttf", ".otf", ".db", ".sqlite", ".sqlite3", ".exe", ".dll", ".so",
    ".dylib", ".wasm",
)


def is_allowlisted(rel: str) -> bool:
    normalized = rel.replace(os.sep, "/")
    return any(normalized.startswith(prefix) for prefix in ALLOWLIST_PREFIXES)


def iter_files() -> list[str]:
    if os.path.isdir(os.path.join(root, ".git")):
        try:
            output = subprocess.check_output(
                ["git", "-C", root, "ls-files", "-z"], stderr=subprocess.DEVNULL
            )
            return [entry for entry in output.decode("utf-8").split("\0") if entry]
        except (OSError, subprocess.CalledProcessError):
            pass
    collected = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = sorted(
            name for name in dirnames if name not in {".git", "node_modules", "target"}
        )
        for name in sorted(filenames):
            path = os.path.join(dirpath, name)
            collected.append(os.path.relpath(path, root))
    return collected


def script_name(code_point: int) -> str | None:
    for start, end, label in DISALLOWED_RANGES:
        if start <= code_point <= end:
            return label
    return None


failures = []
for rel in iter_files():
    if is_allowlisted(rel):
        continue
    if rel.lower().endswith(BINARY_SUFFIXES):
        continue
    path = os.path.join(root, rel)
    if not os.path.isfile(path):
        continue
    try:
        data = open(path, "rb").read()
    except OSError:
        continue
    if b"\0" in data[:4096]:
        continue
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        continue
    for line_number, line in enumerate(text.splitlines(), 1):
        for ch in line:
            label = script_name(ord(ch))
            if label:
                failures.append((rel, line_number, label, line.strip()[:160]))
                break

if failures:
    for rel, line_number, label, preview in failures:
        print(
            f"LANGUAGE_FAIL: non-English script ({label}) in {rel}:{line_number}: {preview}",
            file=sys.stderr,
        )
    print(
        f"SOURCE_LANGUAGE_FAILED: {len(failures)} line(s) violate the English-only source policy",
        file=sys.stderr,
    )
    sys.exit(1)

print("SOURCE_LANGUAGE_OK: source, scripts, workflows, and docs are English-only")
PYEOF
