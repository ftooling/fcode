#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Neutral same-runner competitor benchmark. Measures fcode and every
# officially installed CLI competitor in an isolated HOME/XDG directory;
# tools that could not be installed or found are recorded honestly as
# `install_failed` / `not_installed` instead of guessed numbers.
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

say "release build"
cargo build --release -p fcode-cli -p fcode-tui -p fcode-mcp -p fcode-bench --quiet

version="$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)"
commit="$(git rev-parse HEAD)"
branch="$(git rev-parse --abbrev-ref HEAD)"
generated="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
# Record only the standard runner identity; never capture workstation CPU, RAM,
# hostname, or kernel details in public benchmark evidence.
runner="${BENCH_RUNNER:-ubuntu-latest}"
platform="Linux x86_64"
rustc_version="$(rustc --version)"
cargo_version="$(cargo --version)"
hyperfine_version="$(hyperfine --version)"

say "competitor discovery"
competitor_tools=(opencode claude codex gemini aider)
declare -A tool_paths=()
competitors_json='{}'
extra_path="$root/target/release"
for tool in "${competitor_tools[@]}"; do
  tool_path="$(type -P "$tool" 2>/dev/null || true)"
  version_text=""
  if [ -n "$tool_path" ]; then
    version_text="$("$tool_path" --version 2>/dev/null | head -1 | tr -d '\r' || true)"
  fi
  if [ -n "$tool_path" ] && [ -n "$version_text" ]; then
    tool_paths[$tool]="$tool_path"
    extra_path="$extra_path:$(dirname "$tool_path")"
    binary_bytes="$(stat -Lc%s "$tool_path" 2>/dev/null || echo 0)"
    tree_var="FCODE_BENCH_TREE_$(printf '%s' "$tool" | tr '[:lower:]' '[:upper:]')"
    tree_root="${!tree_var:-$(dirname "$tool_path")}"
    installed_tree_bytes="$(du -sb "$tree_root" 2>/dev/null | awk '{print $1}' || echo 0)"
    competitors_json="$(jq \
      --arg tool "$tool" \
      --arg version "$version_text" \
      --arg path "$(basename "$tool_path")" \
      --argjson binary_bytes "$binary_bytes" \
      --argjson installed_tree_bytes "${installed_tree_bytes:-0}" \
      '.[$tool]={installed:true,status:"measured",path:$path,version:$version,binary_bytes:$binary_bytes,installed_tree_bytes:$installed_tree_bytes}' \
      <<<"$competitors_json")"
    printf 'measured %s %s\n' "$tool" "$version_text"
  else
    failed_tools="${FCODE_BENCH_INSTALL_FAILED:-}"
    if [[ " ${failed_tools} " == *" ${tool} "* ]]; then
      status="install_failed"
    else
      status="not_installed"
    fi
    competitors_json="$(jq \
      --arg tool "$tool" \
      --arg status "$status" \
      '.[$tool]={installed:false,status:$status}' \
      <<<"$competitors_json")"
    printf '%s unavailable on this runner · %s\n' "$tool" "$status"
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
for tool in "${competitor_tools[@]}"; do
  if [ -n "${tool_paths[$tool]:-}" ]; then
    commands+=(--command-name "$tool --version" "$tool --version" --command-name "$tool --help" "$tool --help")
  fi
done

say "warm startup (hyperfine, 3 warmups, 10 runs, isolated HOME)"
hyperfine --warmup 3 --runs 10 --export-json "$startup_json" "${commands[@]}" --ignore-failure >/dev/null
jq -c '.results[] | {command, median_ms:(.summary.time_wall_clock.median*1000), mean_ms:(.summary.time_wall_clock.mean*1000), p95_ms:((.measurements|map(.time_wall_clock.value)|sort|.[((length*0.95|ceil)-1)])*1000), max_ms:(.summary.time_wall_clock.max*1000), stddev_ms:(.summary.time_wall_clock.stddev*1000), peak_rss_bytes:.summary.memory_peak_resident.median, exit_ok: ((.exit_codes // [0]) | all(. == 0))}' "$startup_json"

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

summarize_startup() {
  jq '.results | map({command, median_ms:(.summary.time_wall_clock.median*1000), mean_ms:(.summary.time_wall_clock.mean*1000), max_ms:(.summary.time_wall_clock.max*1000), p95_ms:((.measurements|map(.time_wall_clock.value)|sort|.[((length*0.95|ceil)-1)])*1000), stddev_ms:(.summary.time_wall_clock.stddev*1000), peak_rss_bytes:.summary.memory_peak_resident.median, exit_ok: ((.exit_codes // [0]) | all(. == 0))})' "$1"
}

jq -n \
  --argjson schema_version 1 \
  --arg release "$version" \
  --arg generated_at "$generated" \
  --arg commit "$commit" \
  --arg branch "$branch" \
  --arg runner "$runner" \
  --arg platform "$platform" \
  --arg rustc "$rustc_version" \
  --arg cargo "$cargo_version" \
  --arg hyperfine "$hyperfine_version" \
  --argjson competitors "$competitors_json" \
  --argjson warm "$(summarize_startup "$startup_json")" \
  --argjson cold "$(summarize_startup "$cold_json")" \
  --argjson sizes "$sizes_json" \
  --argjson internal "$(jq 'del(.cpu, .cores, .memory, .os) | if (.micro | type) == "object" then .micro.workspace = "<isolated-workspace>" else . end' "$internal_json")" \
  --arg reproduction "scripts/bench-compare.sh benchmarks/results.json" \
  '{schema_version:$schema_version, release:$release, generated_at:$generated_at, commit:$commit, branch:$branch, environment:{runner:$runner,platform:$platform,rustc:$rustc,cargo:$cargo,hyperfine:$hyperfine},competitors:$competitors, warm_startup:$warm, cold_startup:$cold, fcode_binary_bytes:$sizes, internal:$internal, reproduction:$reproduction, notes:["fcode and every installed CLI competitor run in the same job in an isolated temporary HOME/XDG directory.","Absent competitors are recorded honestly as installed:false with status install_failed or not_installed.","warm_startup uses 3 warmups and 10 runs; cold_startup uses no warmup and 5 runs; exit_ok records whether every timed probe exited with status 0.","peak_rss_bytes is hyperfine memory_peak_resident for one process, not a daemon idle RSS.","Run on GitHub-hosted standard runners; no local hardware identifiers are recorded."]}' \
  >"$out"

say "done"
printf 'wrote %s\n' "$out"
jq -c '{release,competitors,warm_startup,fcode_binary_bytes,internal:{rss_kib:.internal.rss_kib,mcp_dispatch:.internal.mcp_dispatch,hybrid_memory:.internal.hybrid_memory}}' "$out" | head -c 2200
printf '\n'
