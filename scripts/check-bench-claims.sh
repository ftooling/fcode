#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Fail when published benchmark tables drift from the raw JSON evidence.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
json="$root/benchmarks/results-v1.0.0.json"
harness_json="$root/benchmarks/harness-bench-v1.0.0.json"
tables=(
  "$root/README.md"
  "$root/docs/BENCHMARKS.md"
  "$root/docs/wiki/Benchmarks-and-Standards.md"
  "$root/docs/wiki/FAQ.md"
  "$root/website/benchmarks.md"
  "$root/website/index.md"
)
all=("${tables[@]}")

version_median="$(jq -r '.warm_startup[] | select(.command | endswith("fcode --version")) | .median_ms' "$json")"
help_median="$(jq -r '.warm_startup[] | select(.command | endswith("fcode --help")) | .median_ms' "$json")"
opencode_version="$(jq -r '.warm_startup[] | select(.command == "opencode --version") | .median_ms' "$json")"
throughput="$(jq -r '.internal.micro.results[] | select(.name == "hash_edit_throughput") | .value' "$json")"
mcp_median="$(jq -r '.internal.mcp_dispatch.median_ms' "$json")"
memory_median="$(jq -r '.internal.hybrid_memory.median_ms' "$json")"
harness_score="$(jq -r '"\(.passed)/\(.total)"' "$harness_json")"

version_str="$(printf '%.2f ms' "$version_median")"
help_str="$(printf '%.2f ms' "$help_median")"
opencode_version_str="$(printf '%.2f ms' "$opencode_version")"
throughput_int="$(awk -v n="$throughput" 'BEGIN { printf "%.0f", n }')"
throughput_commas="$(awk -v s="$throughput_int" 'BEGIN { out=""; len=length(s); for(i=1;i<=len;i++){ out=out substr(s,i,1); if((len-i)>0 && (len-i)%3==0) out=out "," } print out }')"
throughput_str="$throughput_commas edits/s"
mcp_str="$(printf '%.2f ms' "$mcp_median")"
memory_str="$(printf '%.2f ms' "$memory_median")"

printf 'evidence: fcode --version %s  fcode --help %s  opencode --version %s\n' \
  "$version_str" "$help_str" "$opencode_version_str"
printf 'evidence: hash_edit %s  MCP %s  hybrid %s  harness %s\n' \
  "$throughput_str" "$mcp_str" "$memory_str" "$harness_score"

fail=0
expect_any() {
  local needle="$1"
  shift
  local file found=0
  for file in "$@"; do
    if grep -qF -- "$needle" "$file"; then
      found=1
    fi
  done
  if [ "$found" -eq 0 ]; then
    echo "BENCH_DRIFT: no published surface contains '$needle'" >&2
    fail=1
  fi
}

expect_none() {
  local needle="$1" file
  for file in "${all[@]}"; do
    if [ "$needle" = "$version_str" ] || [ "$needle" = "$help_str" ] || [ "$needle" = "$opencode_version_str" ] || [ "$needle" = "$throughput_str" ] || [ "$needle" = "$mcp_str" ] || [ "$needle" = "$memory_str" ]; then
      continue
    fi
    if grep -qF -- "$needle" "$file"; then
      echo "BENCH_DRIFT: $file still publishes stale '$needle'" >&2
      fail=1
    fi
  done
}

# Dynamic checks against the active benchmarks/results-v1.0.0.json evidence.
expect_any "$version_str" "${tables[@]}"
expect_any "$help_str" "${tables[@]}"
expect_any "$opencode_version_str" "${tables[@]}"
expect_any "$throughput_str" "${tables[@]}"
expect_any "$mcp_str" "${tables[@]}"
expect_any "$memory_str" "${tables[@]}"
expect_any "$harness_score" "${tables[@]}"

# Reject un-updated values from earlier v1.2/v1.3/v1.4 baselines.
for stale in \
  "2.68 ms" "2.61 ms" "150.56 ms" "27,879 edits/s" "0.92 ms" "4.48 ms" \
  "2.78 ms" "2.22 ms" "152.83 ms" "28,718 edits/s" "0.73 ms" "4.18 ms" \
  "146.47 ms" "27,343 edits/s" \
  "results-v1.4.0.json" "results-v1.3.0.json" "harness-bench-v1.4.0.json"; do
  expect_none "$stale"
done

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "BENCH_CLAIMS_OK: 6 published surfaces match benchmarks/results-v1.0.0.json"
