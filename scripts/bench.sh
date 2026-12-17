#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Reproducible local benchmark harness. Every number it prints was measured on
# the current machine; competitor ranges belong in docs, not here.
#
# Usage: scripts/bench.sh
# Env:   FCODE_BENCH_OUT (default: .fcode-campaign/bench-results.json)

set -euo pipefail

root="$(git rev-parse --show-toplevel)"
cd "$root"
out="${FCODE_BENCH_OUT:-.fcode-campaign/bench-results.json}"
mkdir -p "$(dirname "$out")"

say() { printf '\n== %s ==\n' "$*"; }

say "build"
cargo build --release -p fcode-cli -p fcode-tui -p fcode-mcp --quiet
bin="target/release/fcode"

say "environment"
commit="$(git rev-parse HEAD)"
os="$(uname -srm)"
cpu="$(lscpu 2>/dev/null | sed -n 's/^Model name:[[:space:]]*//p' | head -1)"
cores="$(nproc)"
mem="$(awk '/MemTotal/ {printf "%.1f GiB", $2/1024/1024}' /proc/meminfo 2>/dev/null || echo unknown)"
rustc_version="$(rustc --version)"
printf 'commit     %s\nos         %s\ncpu        %s\ncores      %s\nmemory     %s\nrustc      %s\n' \
  "$commit" "$os" "$cpu" "$cores" "$mem" "$rustc_version"

say "binary footprint"
printf '%-22s %12s\n' binary bytes
for name in fcode fcode-daemon fcode-tui fcode-mcp; do
  printf '%-22s %12s\n' "$name" "$(stat -c%s "target/release/$name")"
done

startup_json="$(mktemp)"
say "startup latency (hyperfine, 10 runs, 3 warmups)"
hyperfine --warmup 3 --runs 10 --export-json "$startup_json" \
  --command-name "fcode --version" "$bin --version" \
  --command-name "fcode --help" "$bin --help" \
  --command-name "fcode doctor" "$bin doctor" \
  --ignore-failure >/dev/null
jq -c '.results[] | {command, median: .summary.time_wall_clock.median, mean: .summary.time_wall_clock.mean, stddev: .summary.time_wall_clock.stddev, min: .summary.time_wall_clock.min, max: .summary.time_wall_clock.max}' "$startup_json"

say "daemon RSS"
data="$(mktemp -d)"
socket="$data/ipc/fcode.sock"
"target/release/fcode-daemon" --db "$data/bench.sqlite3" --http 127.0.0.1:8907 --socket "$socket" \
  >"$data/daemon.log" 2>&1 &
pid=$!
cleanup() { kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true; rm -rf "$data"; }
trap cleanup EXIT
for _ in $(seq 1 100); do
  curl -fsS http://127.0.0.1:8907/healthz >/dev/null 2>&1 && break
  sleep 0.1
done
curl -fsS http://127.0.0.1:8907/healthz >/dev/null
rss() { awk '/VmRSS/ {print $2}' "/proc/$pid/status"; }
rss_idle="$(rss)"
create_sessions() {
  local count="$1" i
  for ((i = 0; i < count; i += 1)); do
    curl -fsS -X POST http://127.0.0.1:8907/api/v1/sessions \
      -H 'content-type: application/json' \
      -d "{\"cwd\":\"$root\",\"model\":\"anthropic/claude-sonnet-4-6\",\"title\":\"bench-$i\",\"prompt\":null}" \
      >/dev/null
  done
}
create_sessions 1
rss_one="$(rss)"
create_sessions 4
rss_five="$(rss)"
create_sessions 5
rss_ten="$(rss)"
printf 'idle_kib %s\none_session_kib %s\nfive_sessions_kib %s\nten_sessions_kib %s\n' \
  "$rss_idle" "$rss_one" "$rss_five" "$rss_ten"

say "fcode micro-benchmarks"
bench_json="$("$bin" bench --json)"
printf '%s\n' "$bench_json"

say "in-process MCP dispatch"
mcp_json="$(cargo run --release --quiet -p fcode-mcp --example latency -- 500)"
printf '%s\n' "$mcp_json"

say "hybrid memory query (FTS5 + sqlite-vec + RRF k=60)"
memory_json="$(cargo run --release --quiet -p fcode-memory --example hybrid-latency -- 1000 100)"
printf '%s\n' "$memory_json"

jq -n \
  --arg commit "$commit" \
  --arg os "$os" \
  --arg cpu "$cpu" \
  --arg cores "$cores" \
  --arg machine_memory "$mem" \
  --arg rustc "$rustc_version" \
  --argjson startup "$(jq '.results | map({command, median: .summary.time_wall_clock.median, mean: .summary.time_wall_clock.mean, stddev: .summary.time_wall_clock.stddev, min: .summary.time_wall_clock.min, max: .summary.time_wall_clock.max})' "$startup_json")" \
  --argjson rss "{\"idle_kib\":$rss_idle,\"one_session_kib\":$rss_one,\"five_sessions_kib\":$rss_five,\"ten_sessions_kib\":$rss_ten}" \
  --argjson micro "$bench_json" \
  --argjson mcp "$mcp_json" \
  --argjson hybrid_memory "$memory_json" \
  --argjson sizes "$(jq -n --argjson f "$(stat -c%s target/release/fcode)" --argjson d "$(stat -c%s target/release/fcode-daemon)" --argjson t "$(stat -c%s target/release/fcode-tui)" --argjson m "$(stat -c%s target/release/fcode-mcp)" '{fcode:$f,"fcode-daemon":$d,"fcode-tui":$t,"fcode-mcp":$m}')" \
  '{commit:$commit, os:$os, cpu:$cpu, cores:$cores, memory:$machine_memory, rustc:$rustc, sizes:$sizes, startup:$startup, rss_kib:$rss, micro:$micro, mcp_dispatch:$mcp, hybrid_memory:$hybrid_memory}' \
  >"$out"
printf '\nwrote %s\n' "$out"
