#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Independent same-machine competitor benchmark. Only tools actually installed
# on this host are measured in an isolated temporary HOME/XDG environment;
# missing competitors are recorded as absent rather than replaced with guessed numbers.
#
# Usage: scripts/bench-compare.sh [output.json]
# Default output: benchmarks/results.json

set -euo pipefail

root="$(git rev-parse --show-toplevel)"
cd "$root"
out="${1:-benchmarks/results.json}"
mkdir -p "$(dirname "$out")" benchmarks

command -v hyperfine >/dev/null || { echo "hyperfine is required" >&2; exit 2; }
command -v jq >/dev/null || { echo "jq is required" >&2; exit 2; }

say() { printf '\n== %s ==\n' "$*"; }

orig_home="${HOME:-}"
RUSTUP_HOME="${RUSTUP_HOME:-${orig_home}/.rustup}"
CARGO_HOME="${CARGO_HOME:-${orig_home}/.cargo}"
export RUSTUP_HOME CARGO_HOME

scrub_home() {
  local p="$1"
  if [ -n "$orig_home" ] && [[ "$p" == "$orig_home"* ]]; then
    printf '~%s\n' "${p#"$orig_home"}"
  else
    printf '%s\n' "$p"
  fi
}

say "release build"
cargo build --release -p fcode-cli -p fcode-tui -p fcode-mcp -p fcode-bench --quiet

commit="$(git rev-parse HEAD)"
branch="$(git rev-parse --abbrev-ref HEAD)"
generated="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
os="$(uname -srm)"
kernel="$(uname -r)"
cpu="$(lscpu 2>/dev/null | sed -n 's/^Model name:[[:space:]]*//p' | head -1)"
cores="$(nproc)"
memory_gib="$(awk '/MemTotal/ {printf "%.1f", $2/1024/1024}' /proc/meminfo)"
rustc_version="$(rustc --version)"
cargo_version="$(cargo --version)"
hyperfine_version="$(hyperfine --version)"

say "competitor discovery"
competitors_json='{}'
has_opencode=false
extra_path="$root/target/release"
if opencode_path="$(type -P opencode 2>/dev/null)" && [ -n "$opencode_path" ]; then
  opencode_version="$(opencode --version 2>/dev/null | head -1 || true)"
  if [ -n "$opencode_version" ]; then
    has_opencode=true
    extra_path="$extra_path:$(dirname "$opencode_path")"
    opencode_bytes="$(stat -Lc%s "$opencode_path")"
    opencode_dir="$(dirname "$opencode_path")"
    opencode_tree_bytes="$(du -sb "$opencode_dir" 2>/dev/null | awk '{print $1}')"
    competitors_json="$(jq -n \
      --arg path "$(scrub_home "$opencode_path")" \
      --arg version "$opencode_version" \
      --argjson binary_bytes "$opencode_bytes" \
      --argjson installed_tree_bytes "${opencode_tree_bytes:-0}" \
      '{opencode:{installed:true,path:$path,version:$version,binary_bytes:$binary_bytes,installed_tree_bytes:$installed_tree_bytes}}')"
    printf 'opencode %s at %s\n' "$opencode_version" "$(scrub_home "$opencode_path")"
  else
    competitors_json='{"opencode":{"installed":false}}'
    printf 'opencode found on PATH but failed --version; marking absent\n'
  fi
else
  competitors_json='{"opencode":{"installed":false}}'
  printf 'opencode not installed\n'
fi
for tool in claude codex cline continue zed aider; do
  if tool_path="$(type -P "$tool" 2>/dev/null)" && [ -n "$tool_path" ]; then
    version="$("$tool_path" --version 2>/dev/null | head -1 || true)"
    competitors_json="$(jq --arg tool "$tool" --arg version "$version" --arg path "$(scrub_home "$tool_path")" '.[$tool]={installed:true,path:$path,version:$version}' <<<"$competitors_json")"
    printf '%s %s\n' "$tool" "$version"
  else
    competitors_json="$(jq --arg tool "$tool" '. + {($tool):{installed:false}}' <<<"$competitors_json")"
  fi
done

isolated_home="$(mktemp -d)"
mkdir -p "$isolated_home/.config" "$isolated_home/.local/share" "$isolated_home/.local/state"
startup_json="$(mktemp)"
cold_json="$(mktemp)"
internal_json="$(mktemp)"
trap 'rm -rf "$isolated_home"; rm -f "$startup_json" "$cold_json" "$internal_json"' EXIT

export HOME="$isolated_home"
export XDG_CONFIG_HOME="$isolated_home/.config"
export XDG_DATA_HOME="$isolated_home/.local/share"
export XDG_STATE_HOME="$isolated_home/.local/state"
export FCODE_NO_UPDATE_CHECK=1
export DO_NOT_TRACK=1
export FCODE_TELEMETRY=0
export PATH="$extra_path:$PATH"

commands=(--command-name "fcode --version" "fcode --version" --command-name "fcode --help" "fcode --help")
if $has_opencode; then
  commands+=(--command-name "opencode --version" "opencode --version" --command-name "opencode --help" "opencode --help")
fi
say "warm startup (hyperfine, 3 warmups, 10 runs, isolated HOME)"
hyperfine --warmup 3 --runs 10 --export-json "$startup_json" "${commands[@]}" --ignore-failure >/dev/null
jq -c '.results[] | {command, median_ms:(.summary.time_wall_clock.median*1000), mean_ms:(.summary.time_wall_clock.mean*1000), p95_ms:((.measurements|map(.time_wall_clock.value)|sort|.[((length*0.95|ceil)-1)])*1000), max_ms:(.summary.time_wall_clock.max*1000), stddev_ms:(.summary.time_wall_clock.stddev*1000), peak_rss_bytes:.summary.memory_peak_resident.median}' "$startup_json"

say "cold process startup (hyperfine, no warmup, 5 runs, isolated HOME)"
hyperfine --runs 5 --export-json "$cold_json" "${commands[@]}" --ignore-failure >/dev/null

say "internal fcode benchmarks"
FCODE_BENCH_OUT="$internal_json" scripts/bench.sh >/tmp/fcode-bench-internal.log 2>&1 || {
  echo "internal benchmark failed; see /tmp/fcode-bench-internal.log" >&2
  exit 1
}

say "footprint"
sizes_json="$(jq -n \
  --argjson fcode "$(stat -c%s target/release/fcode)" \
  --argjson daemon "$(stat -c%s target/release/fcode-daemon)" \
  --argjson tui "$(stat -c%s target/release/fcode-tui)" \
  --argjson mcp "$(stat -c%s target/release/fcode-mcp)" \
  '{fcode:$fcode,"fcode-daemon":$daemon,"fcode-tui":$tui,"fcode-mcp":$mcp}')"

jq -n \
  --argjson schema_version 1 \
  --arg release "1.0.1" \
  --arg generated_at "$generated" \
  --arg commit "$commit" \
  --arg branch "$branch" \
  --arg os "$os" \
  --arg kernel "$kernel" \
  --arg cpu "$cpu" \
  --argjson cores "$cores" \
  --argjson memory_gib "$memory_gib" \
  --arg rustc "$rustc_version" \
  --arg cargo "$cargo_version" \
  --arg hyperfine "$hyperfine_version" \
  --argjson competitors "$competitors_json" \
  --argjson warm "$(jq '.results | map({command, median_ms:(.summary.time_wall_clock.median*1000), mean_ms:(.summary.time_wall_clock.mean*1000), max_ms:(.summary.time_wall_clock.max*1000), p95_ms:((.measurements|map(.time_wall_clock.value)|sort|.[((length*0.95|ceil)-1)])*1000), stddev_ms:(.summary.time_wall_clock.stddev*1000), peak_rss_bytes:.summary.memory_peak_resident.median})' "$startup_json")" \
  --argjson cold "$(jq '.results | map({command, median_ms:(.summary.time_wall_clock.median*1000), mean_ms:(.summary.time_wall_clock.mean*1000), max_ms:(.summary.time_wall_clock.max*1000), p95_ms:((.measurements|map(.time_wall_clock.value)|sort|.[((length*0.95|ceil)-1)])*1000), stddev_ms:(.summary.time_wall_clock.stddev*1000), peak_rss_bytes:.summary.memory_peak_resident.median})' "$cold_json")" \
  --argjson sizes "$sizes_json" \
  --argjson internal "$(jq --arg orig_home "$orig_home" 'if ($orig_home != "" and (.micro.workspace? // "" | startswith($orig_home))) then .micro.workspace |= ("~" + ltrimstr($orig_home)) else . end' "$internal_json")" \
  --arg reproduction "scripts/bench-compare.sh benchmarks/results.json" \
  '{schema_version:$schema_version, release:$release, generated_at:$generated_at, commit:$commit, branch:$branch, environment:{os:$os,kernel:$kernel,cpu:$cpu,cores:$cores,memory_gib:$memory_gib,rustc:$rustc,cargo:$cargo,hyperfine:$hyperfine},competitors:$competitors, warm_startup:$warm, cold_startup:$cold, fcode_binary_bytes:$sizes, internal:$internal, reproduction:$reproduction, notes:["Competitors are measured live in an isolated temporary HOME/XDG directory; absent tools are marked installed:false.","warm_startup uses 3 warmups and 10 runs; cold_startup uses no warmup and 5 runs.","peak_rss_bytes is hyperfine memory_peak_resident for one process, not a daemon idle RSS."]}' \
  >"$out"

say "done"
printf 'wrote %s\n' "$out"
jq -c '{commit,competitors,warm_startup,fcode_binary_bytes,internal:{rss_kib:.internal.rss_kib,mcp_dispatch:.internal.mcp_dispatch,hybrid_memory:.internal.hybrid_memory}}' "$out" | head -c 1600
printf '\n'
