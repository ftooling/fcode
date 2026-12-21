#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Self-tests for scripts/check-source-language.sh. Fixtures are generated at
# runtime with escaped Unicode code points so this test itself stays ASCII and
# remains compliant with the guard it exercises.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
guard="$root/scripts/check-source-language.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

python3 - "$tmp" <<'PYEOF'
from pathlib import Path
import sys

base = Path(sys.argv[1])

def write(rel: str, lines: list[str]) -> None:
    path = base / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")

# Positive fixture: English source plus symbols, box drawing, and emoji-free
# UI icons must pass.
write("crates/demo/src/lib.rs", [
    "//! Demo module with English comments.",
    "/// Box drawing: ┌──┐ │ ✓ ✗ ▸ ⚙ ◎ ◈",
    "pub fn ok() -> &'static str { \"ready · ↑ ↓ →\" }",
])
write("apps/desktop/src/i18n/tr.json", [
    "{\"greeting\": \"Merhaba dünya\"}",
])
# Allowlisted localization directory can carry any script.
write("locales/demo.json", [
    "{\"label\": \"\u041f\u0440\u0438\u0432\u0435\u0442\"}",
])
write("docs/localized/note.md", [
    "\u4f60\u597d\uff0c\u4e16\u754c",
])
# Negative fixture: Cyrillic comment in source must fail.
write("crates/demo/src/cyrillic.rs", [
    "// \u041f\u0440\u043e\u0432\u0435\u0440\u043a\u0430 \u043a\u043e\u043c\u043c\u0435\u043d\u0442\u0430\u0440\u0438\u044f",
])
write("MIXED_MARKER.rs", [
    "// mixed-marker: should not pass",
])
PYEOF

if ! bash "$guard" "$tmp" >"$tmp/guard.out" 2>"$tmp/guard.err"; then
  echo "test-source-language: guard correctly rejected the Cyrillic fixture" >&2
  grep -q "LANGUAGE_FAIL: non-English script (Cyrillic)" "$tmp/guard.err" || {
    echo "test-source-language: missing Cyrillic diagnostic" >&2
    cat "$tmp/guard.err" >&2
    exit 1
  }
else
  echo "test-source-language: guard accepted a non-English fixture" >&2
  cat "$tmp/guard.out" >&2
  exit 1
fi

python3 - "$tmp" <<'PYEOF'
from pathlib import Path
import sys

base = Path(sys.argv[1])
for rel in ("crates/demo/src/cyrillic.rs", "MIXED_MARKER.rs"):
    path = base / rel
    if path.exists():
        path.unlink()
PYEOF

if ! bash "$guard" "$tmp" >"$tmp/guard.out" 2>"$tmp/guard.err"; then
  echo "test-source-language: guard rejected the clean fixture" >&2
  cat "$tmp/guard.err" >&2
  exit 1
fi
grep -q "SOURCE_LANGUAGE_OK" "$tmp/guard.out" || {
  echo "test-source-language: missing success marker" >&2
  cat "$tmp/guard.out" >&2
  exit 1
}

# Additional negative fixtures: Arabic, CJK, Hangul, Kana, Thai, Devanagari.
for pair in \
  "arabic:\u0645\u0631\u062d\u0628\u0627" \
  "cjk:\u4e2d\u6587" \
  "hangul:\uc548\ub155" \
  "kana:\u3053\u3093\u306b\u3061\u306f" \
  "thai:\u0e2a\u0e27\u0e31\u0e2a\u0e14\u0e35" \
  "devanagari:\u0928\u092e\u0938\u094d\u0924\u0947"; do
  name="${pair%%:*}"
  value="${pair#*:}"
  rm -rf "$tmp/negative"
  mkdir -p "$tmp/negative/src"
  python3 - "$tmp/negative/src/sample.rs" "$value" <<'PYEOF'
from pathlib import Path
import sys

text = bytes(sys.argv[2], "ascii").decode("unicode_escape")
Path(sys.argv[1]).write_text(f"// {text}\n", encoding="utf-8")
PYEOF
  if bash "$guard" "$tmp/negative" >/dev/null 2>"$tmp/negative.err"; then
    echo "test-source-language: guard accepted $name fixture" >&2
    exit 1
  fi
  grep -q "LANGUAGE_FAIL: non-English script" "$tmp/negative.err" || {
    echo "test-source-language: missing script diagnostic for $name" >&2
    cat "$tmp/negative.err" >&2
    exit 1
  }
done

echo "SOURCE_LANGUAGE_TESTS_OK"
