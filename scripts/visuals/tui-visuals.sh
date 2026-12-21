#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Deterministic TUI screenshot capture with Charm VHS on a neutral `acme-api`
# fixture. Runs on GitHub Actions ubuntu runners; writes tui-welcome.png and
# an optional short demo GIF into the requested output directory.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
out_dir="${1:-$root/assets/demo}"
bin_dir="${FCODE_BIN_DIR:-$root/target/release}"
out_dir="$(mkdir -p "$out_dir" && cd "$out_dir" && pwd)"
bin_dir="$(cd "$bin_dir" 2>/dev/null && pwd)" || { echo "missing binary directory" >&2; exit 2; }

command -v vhs >/dev/null || { echo "vhs is required" >&2; exit 2; }
command -v ffmpeg >/dev/null || { echo "ffmpeg is required" >&2; exit 2; }
command -v node >/dev/null || { echo "node is required" >&2; exit 2; }

tui_bin="$bin_dir/fcode-tui"
daemon_bin="$bin_dir/fcode-daemon"
[ -x "$tui_bin" ] || { echo "missing $tui_bin (cargo build --release first)" >&2; exit 2; }
[ -x "$daemon_bin" ] || { echo "missing $daemon_bin (cargo build --release first)" >&2; exit 2; }

work="$(mktemp -d "${RUNNER_TEMP:-/tmp}/fcode-tui-visual.XXXXXX")"
cleanup() {
  if [ -n "${daemon_pid:-}" ]; then kill "$daemon_pid" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

workspace="$work/acme-api"
mkdir -p "$workspace/src" "$work/config" "$work/data" "$work/state"
cat >"$workspace/README.md" <<'EOF'
# acme-api

Neutral fixture service used to render deterministic screenshots.
EOF
cat >"$workspace/package.json" <<'EOF'
{
  "name": "acme-api",
  "private": true,
  "version": "1.0.4",
  "scripts": { "test": "node --test" }
}
EOF
cat >"$workspace/src/rateLimit.ts" <<'EOF'
export interface LimitOptions {
  capacity: number;
  refillPerSecond: number;
}

export function rateLimit({ capacity, refillPerSecond }: LimitOptions) {
  return (key: string) => ({ key, capacity, refillPerSecond });
}
EOF
git -C "$workspace" init -q -b main
git -C "$workspace" config user.name "Fixture"
git -C "$workspace" config user.email "fixture@example.invalid"
git -C "$workspace" add -A
git -C "$workspace" commit -q -m "fixture: acme-api baseline"

port="$(node -e 'const s=require("net").createServer();s.listen(0,"127.0.0.1",()=>{console.log(s.address().port);s.close()})')"
FCODE_CONFIG_DIR="$work/config" FCODE_DATA_DIR="$work/data" FCODE_HOME="$work/data" \
  FCODE_NO_UPDATE_CHECK=1 DO_NOT_TRACK=1 FCODE_TELEMETRY=0 \
  "$daemon_bin" --db "$work/visual.sqlite3" --http "127.0.0.1:$port" \
  >"$work/daemon.out" 2>"$work/daemon.err" &
daemon_pid=$!
ready=0
for _ in $(seq 1 80); do
  if curl -fsS "http://127.0.0.1:$port/healthz" >/dev/null 2>&1; then
    ready=1
    break
  fi
  sleep 0.25
done
[ "$ready" -eq 1 ] || { echo "visual daemon did not become healthy" >&2; cat "$work/daemon.err" >&2; exit 1; }

tape="$work/tui.tape"
cat >"$tape" <<EOF
Output "$work/tui-demo.gif"
Set Shell "bash"
Set FontSize 20
Set Width 1200
Set Height 720
Set Padding 16
Set Theme "Dracula"
Set WindowBar Colorful
Hide
Type "cd '$workspace' && clear"
Enter
Sleep 300ms
Show
Type "FCODE_HOME='$work/data' FCODE_CONFIG_DIR='$work/config' $tui_bin --daemon http://127.0.0.1:$port --cwd '$workspace' --model mock/acme-model"
Enter
Sleep 3s
Wait+Screen /Conversation|Sohbet/
Screenshot "$out_dir/tui-welcome.png"
Hide
Ctrl+C
EOF
vhs "$tape" >"$work/vhs.out" 2>"$work/vhs.err" || {
  echo "vhs failed" >&2
  cat "$work/vhs.out" >&2
  cat "$work/vhs.err" >&2
  exit 1
}
[ -s "$out_dir/tui-welcome.png" ] || { echo "missing tui-welcome.png" >&2; exit 1; }
if [ -s "$work/tui-demo.gif" ]; then cp "$work/tui-demo.gif" "$out_dir/tui-welcome.gif"; fi
printf 'TUI_VISUAL_OK: %s\n' "$out_dir/tui-welcome.png"
