#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Deterministic TUI screenshot and concise interactive demo capture with Charm
# VHS on a neutral `acme-api` fixture. Runs on GitHub Actions ubuntu runners;
# writes fcode-tui-welcome.webp into the requested output directory. The
# recording stays hidden until the welcome screen is ready so the still never
# captures blank or shell frames.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
out_dir="${1:-$root/website/public/demo}"
bin_dir="${FCODE_BIN_DIR:-$root/target/release}"
out_dir="$(mkdir -p "$out_dir" && cd "$out_dir" && pwd)"
bin_dir="$(cd "$bin_dir" 2>/dev/null && pwd)" || { echo "missing binary directory" >&2; exit 2; }

command -v vhs >/dev/null || { echo "vhs is required" >&2; exit 2; }
command -v ffmpeg >/dev/null || { echo "ffmpeg is required" >&2; exit 2; }
command -v convert >/dev/null || { echo "imagemagick convert is required" >&2; exit 2; }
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
cat >"$workspace/README.md" <<'FIXTURE'
# acme-api

Neutral fixture service used to render deterministic screenshots.
FIXTURE
cat >"$workspace/package.json" <<'FIXTURE'
{
  "name": "acme-api",
  "private": true,
  "version": "1.0.4",
  "scripts": { "test": "node --test" }
}
FIXTURE
cat >"$workspace/src/rateLimit.ts" <<'FIXTURE'
export interface LimitOptions {
  capacity: number;
  refillPerSecond: number;
}

export function rateLimit({ capacity, refillPerSecond }: LimitOptions) {
  return (key: string) => ({ key, capacity, refillPerSecond });
}
FIXTURE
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
cat >"$tape" <<TAPE
Output "$work/tui-demo.gif"
Set Shell "bash"
Set FontSize 16
Set Width 1200
Set Height 720
Set Padding 16
Set Framerate 15
Set TypingSpeed 40ms
Set Theme { "name": "Obsidian Dark", "black": "#090D12", "red": "#E5484D", "green": "#7DD3A8", "yellow": "#F5C451", "blue": "#58C4DC", "magenta": "#B48EAD", "cyan": "#7DD3A8", "white": "#D7E0EA", "brightBlack": "#7C8FA5", "brightRed": "#FF6B6B", "brightGreen": "#7DD3A8", "brightYellow": "#F5C451", "brightBlue": "#58C4DC", "brightMagenta": "#B48EAD", "brightCyan": "#7DD3A8", "brightWhite": "#F4F5F7", "background": "#090D12", "foreground": "#D7E0EA", "selection": "#243040", "cursor": "#E5484D" }
Env TERM "xterm-256color"
Env COLORTERM "truecolor"
Env FCODE_NO_UPDATE_CHECK "1"
Env DO_NOT_TRACK "1"
Env FCODE_TELEMETRY "0"
Hide
Type "cd '$workspace' && clear"
Enter
Sleep 300ms
Type "FCODE_HOME='$work/data' FCODE_CONFIG_DIR='$work/config' $tui_bin --daemon http://127.0.0.1:$port --cwd '$workspace' --model mock/acme-model"
Enter
Wait+Screen /Conversation|Sohbet/
Sleep 600ms
Show
Screenshot "$work/tui-welcome.png"
Sleep 350ms
Type "/help"
Enter
Sleep 900ms
Escape
Sleep 300ms
Type "Plan a rate-limit test"
Sleep 900ms
Hide
Ctrl+C
TAPE
env -u NO_COLOR vhs "$tape" >"$work/vhs.out" 2>"$work/vhs.err" || {
  echo "vhs failed" >&2
  cat "$work/vhs.out" >&2
  cat "$work/vhs.err" >&2
  exit 1
}
[ -s "$work/tui-welcome.png" ] || { echo "missing tui-welcome.png" >&2; exit 1; }
convert "$work/tui-welcome.png" -strip -define webp:method=6 -quality 88 "$out_dir/fcode-tui-welcome.webp"
[ -s "$out_dir/fcode-tui-welcome.webp" ] || { echo "missing fcode-tui-welcome.webp" >&2; exit 1; }
printf 'TUI_VISUAL_OK: %s\n' "$out_dir/fcode-tui-welcome.webp"
