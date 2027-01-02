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

say "daemon memory (RSS and PSS, 5 fresh trials, 1 vs 10 headless sessions)"
pss_kib_tree() {
  local root_pid="$1" total=0 pid child pss
  local queue=("$root_pid")
  local -A seen=()
  while ((${#queue[@]} > 0)); do
    pid="${queue[0]}"
    queue=("${queue[@]:1}")
    [ -n "${seen[$pid]:-}" ] && continue
    seen[$pid]=1
    if [ ! -r "/proc/$pid/smaps_rollup" ]; then
      echo "BENCH_ERROR: cannot read /proc/$pid/smaps_rollup" >&2
      return 1
    fi
    pss="$(awk '/^Pss:/ {print $2; exit}' "/proc/$pid/smaps_rollup")"
    if [ -z "$pss" ]; then
      echo "BENCH_ERROR: no PSS in /proc/$pid/smaps_rollup" >&2
      return 1
    fi
    total=$((total + pss))
    if [ -r "/proc/$pid/task/$pid/children" ]; then
      for child in $(cat "/proc/$pid/task/$pid/children" 2>/dev/null || true); do
        queue+=("$child")
      done
    fi
  done
  printf '%s' "$total"
}
create_sessions_at() {
  local port="$1" count="$2" i
  for ((i = 0; i < count; i += 1)); do
    if ! curl -fsS -X POST "http://127.0.0.1:$port/api/v1/sessions" \
      -H 'content-type: application/json' \
      -d "{\"cwd\":\"$root\",\"model\":\"anthropic/claude-sonnet-4-6\",\"title\":\"bench-$i\",\"prompt\":null}" \
      >/dev/null; then
      echo "BENCH_ERROR: failed to create session $i at port $port" >&2
      return 1
    fi
  done
}
measure_daemon() {
  local sessions="$1" data port=8907 pid rss_value pss_value i
  data="$(mktemp -d)"
  target/release/fcode-daemon --db "$data/bench.sqlite3" --http "127.0.0.1:$port" \
    --socket "$data/ipc/fcode.sock" >"$data/daemon.log" 2>&1 &
  pid=$!
  for i in $(seq 1 100); do
    if curl -fsS "http://127.0.0.1:$port/healthz" >/dev/null 2>&1; then
      break
    fi
    sleep 0.1
  done
  if ! curl -fsS "http://127.0.0.1:$port/healthz" >/dev/null 2>&1; then
    echo "BENCH_ERROR: daemon health check failed" >&2
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    rm -rf "$data"
    return 1
  fi
  if [ "$sessions" -gt 0 ]; then
    if ! create_sessions_at "$port" "$sessions"; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
      rm -rf "$data"
      return 1
    fi
  fi
  sleep 0.2
  rss_value="$(awk '/^VmRSS:/ {print $2; exit}' "/proc/$pid/status" 2>/dev/null || true)"
  if ! pss_value="$(pss_kib_tree "$pid")"; then
    echo "BENCH_ERROR: failed to read PSS for daemon trial" >&2
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    rm -rf "$data"
    return 1
  fi
  kill "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
  rm -rf "$data"
  if [ -z "$rss_value" ] || [ -z "$pss_value" ]; then
    echo "BENCH_ERROR: failed to read RSS/PSS for daemon trial" >&2
    return 1
  fi
  printf '%s %s\n' "$rss_value" "$pss_value"
}
median_kib() {
  printf '%s\n' "$@" | sort -n | awk '{ a[NR] = $1 } END { if (NR == 0) print 0; else print a[int((NR + 1) / 2)] }'
}
json_list() {
  local IFS=,
  printf '%s' "$*"
}
idle_rss_samples=()
idle_pss_samples=()
one_rss_samples=()
one_pss_samples=()
ten_rss_samples=()
ten_pss_samples=()
extra_pss_samples=()
for _trial in $(seq 1 5); do
  if ! measure_output="$(measure_daemon 0)"; then
    echo "BENCH_ERROR: measure_daemon failed for 0-session trial" >&2
    exit 1
  fi
  read -r r p <<<"$measure_output"
  idle_rss_samples+=("$r")
  idle_pss_samples+=("$p")

  if ! measure_output="$(measure_daemon 1)"; then
    echo "BENCH_ERROR: measure_daemon failed for 1-session trial" >&2
    exit 1
  fi
  read -r r p <<<"$measure_output"
  one_rss_samples+=("$r")
  one_pss_samples+=("$p")

  if ! measure_output="$(measure_daemon 10)"; then
    echo "BENCH_ERROR: measure_daemon failed for 10-session trial" >&2
    exit 1
  fi
  read -r r10 p10 <<<"$measure_output"
  ten_rss_samples+=("$r10")
  ten_pss_samples+=("$p10")
  extra_pss_samples+=("$(( (p10 - p) / 9 ))")
done
rss_idle="$(median_kib "${idle_rss_samples[@]}")"
rss_one="$(median_kib "${one_rss_samples[@]}")"
rss_ten="$(median_kib "${ten_rss_samples[@]}")"
pss_idle="$(median_kib "${idle_pss_samples[@]}")"
pss_one="$(median_kib "${one_pss_samples[@]}")"
pss_ten="$(median_kib "${ten_pss_samples[@]}")"
pss_extra="$(median_kib "${extra_pss_samples[@]}")"
printf 'idle_kib %s\none_session_kib %s\nten_sessions_kib %s\nidle_pss_kib %s\none_session_pss_kib %s\nten_sessions_pss_kib %s\nadditional_per_session_pss_kib %s\n' \
  "$rss_idle" "$rss_one" "$rss_ten" "$pss_idle" "$pss_one" "$pss_ten" "$pss_extra"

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
  --argjson rss "{\"idle_kib\":$rss_idle,\"one_session_kib\":$rss_one,\"ten_sessions_kib\":$rss_ten}" \
  --argjson pss "{\"idle_kib\":$pss_idle,\"one_session_kib\":$pss_one,\"ten_sessions_kib\":$pss_ten,\"additional_per_session_kib\":$pss_extra,\"trials\":5,\"samples\":{\"idle_kib\":[$(json_list "${idle_pss_samples[@]}")],\"one_session_kib\":[$(json_list "${one_pss_samples[@]}")],\"ten_sessions_kib\":[$(json_list "${ten_pss_samples[@]}")],\"additional_per_session_kib\":[$(json_list "${extra_pss_samples[@]}")]}}" \
  --argjson micro "$bench_json" \
  --argjson mcp "$mcp_json" \
  --argjson hybrid_memory "$memory_json" \
  --argjson sizes "$(jq -n --argjson f "$(stat -c%s target/release/fcode)" --argjson d "$(stat -c%s target/release/fcode-daemon)" --argjson t "$(stat -c%s target/release/fcode-tui)" --argjson m "$(stat -c%s target/release/fcode-mcp)" '{fcode:$f,"fcode-daemon":$d,"fcode-tui":$t,"fcode-mcp":$m}')" \
  '{commit:$commit, os:$os, cpu:$cpu, cores:$cores, memory:$machine_memory, rustc:$rustc, sizes:$sizes, startup:$startup, rss_kib:$rss, pss_kib:$pss, micro:$micro, mcp_dispatch:$mcp, hybrid_memory:$hybrid_memory}' \
  >"$out"
printf '\nwrote %s\n' "$out"
