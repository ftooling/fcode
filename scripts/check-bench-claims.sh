#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Fail when published benchmark tables drift from the raw JSON evidence.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
json="$root/benchmarks/results.json"
harness_json="$root/benchmarks/harness-bench-v1.0.2.json"
tables=(
  "$root/README.md"
  "$root/docs/BENCHMARKS.md"
  "$root/docs/wiki/Benchmarks-and-Standards.md"
  "$root/docs/wiki/FAQ.md"
  "$root/website/benchmarks.md"
  "$root/website/index.md"
)
all=("${tables[@]}")
competitor_tools=(opencode claude codex gemini aider)

release="$(jq -r '.release' "$json")"
version_median="$(jq -r '.warm_startup[] | select(.command == "fcode --version") | .median_ms' "$json")"
help_median="$(jq -r '.warm_startup[] | select(.command == "fcode --help") | .median_ms' "$json")"
opencode_version="$(jq -r '.warm_startup[] | select(.command == "opencode --version") | .median_ms' "$json")"
throughput="$(jq -r '.internal.micro.results[] | select(.name == "hash_edit_throughput") | .value' "$json")"
mcp_median="$(jq -r '.internal.mcp_dispatch.median_ms' "$json")"
memory_median="$(jq -r '.internal.hybrid_memory.median_ms' "$json")"
harness_score="$(jq -r '"\(.passed)/\(.total)"' "$harness_json")"
harness_duration="$(jq -r '.total_duration_ms' "$harness_json")"

version_str="$(printf '%.2f ms' "$version_median")"
help_str="$(printf '%.2f ms' "$help_median")"
opencode_version_str="$(printf '%.2f ms' "$opencode_version")"
throughput_int="$(awk -v n="$throughput" 'BEGIN { printf "%.0f", n }')"
throughput_commas="$(awk -v s="$throughput_int" 'BEGIN { out=""; len=length(s); for(i=1;i<=len;i++){ out=out substr(s,i,1); if((len-i)>0 && (len-i)%3==0) out=out "," } print out }')"
throughput_str="$throughput_commas edits/s"
mcp_str="$(printf '%.2f ms' "$mcp_median")"
memory_str="$(printf '%.2f ms' "$memory_median")"
harness_ms="$(printf '%.2f ms' "$harness_duration")"

printf 'evidence: release %s  fcode --version %s  fcode --help %s  opencode --version %s\n' \
  "$release" "$version_str" "$help_str" "$opencode_version_str"
printf 'evidence: hash_edit %s  MCP %s  hybrid %s  harness %s in %s\n' \
  "$throughput_str" "$mcp_str" "$memory_str" "$harness_score" "$harness_ms"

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
  local needle="$1" file escaped
  escaped="$(printf '%s' "$needle" | sed 's/[][\.*^$(){}?+|/]/\\&/g')"
  for file in "${all[@]}"; do
    if [ "$needle" = "$version_str" ] || [ "$needle" = "$help_str" ] || [ "$needle" = "$opencode_version_str" ] || [ "$needle" = "$throughput_str" ] || [ "$needle" = "$mcp_str" ] || [ "$needle" = "$memory_str" ]; then
      continue
    fi
    if grep -qE "(^|[^0-9A-Za-z_.])${escaped}([^0-9A-Za-z_.]|$)" "$file"; then
      echo "BENCH_DRIFT: $file still publishes stale '$needle'" >&2
      fail=1
    fi
  done
}

# Dynamic checks against the active benchmarks/results.json evidence.
expect_any "$release" "${tables[@]}"
expect_any "$version_str" "${tables[@]}"
expect_any "$help_str" "${tables[@]}"
expect_any "$opencode_version_str" "${tables[@]}"
expect_any "$throughput_str" "${tables[@]}"
expect_any "$mcp_str" "${tables[@]}"
expect_any "$memory_str" "${tables[@]}"
expect_any "$harness_score" "${tables[@]}"
expect_any "$harness_ms" "${tables[@]}"

# Every published table must carry the full multi-competitor roster and honest
# status for absent tools instead of guessed figures.
for tool in "${competitor_tools[@]}"; do
  if ! jq -e --arg tool "$tool" '(.competitors[$tool] | type == "object") and (.windows.competitors[$tool] | type == "object")' "$json" >/dev/null; then
    echo "BENCH_DRIFT: results.json is missing competitor '$tool' on one runner" >&2
    fail=1
  fi
  if ! jq -e --arg tool "$tool" '.competitors[$tool].installed == true and .windows.competitors[$tool].installed == true' "$json" >/dev/null; then
    status="$(jq -r --arg tool "$tool" '.competitors[$tool].status // "unset"' "$json")"
    case "$status" in
      install_failed|not_installed|"N/A (OS unsupported)") ;;
      *)
        echo "BENCH_DRIFT: absent competitor '$tool' has dishonest status '$status'" >&2
        fail=1
        ;;
    esac
    expect_any "N/A (${status//_/ })" "${tables[@]}"
  else
    version="$(jq -r --arg tool "$tool" '.competitors[$tool].version' "$json")"
    expect_any "$version" "${tables[@]}"
  fi
done

if [ "$(jq -r '.windows.release // empty' "$json")" != "$release" ]; then
  echo "BENCH_DRIFT: Windows merged evidence release does not match Ubuntu release" >&2
  fail=1
fi
if [ "$(jq -r '.version' "$harness_json")" != "$release" ]; then
  echo "BENCH_DRIFT: harness evidence version does not match release $release" >&2
  fail=1
fi

# Reject un-updated values from earlier baselines and local hardware leaks.
for stale in \
  "2.68 ms" "2.61 ms" "150.56 ms" "27,879 edits/s" "0.92 ms" "4.48 ms" \
  "2.78 ms" "2.22 ms" "152.83 ms" "28,718 edits/s" "0.73 ms" \
  "2.26 ms" "151.90 ms" "27,891 edits/s" "146.47 ms" "27,343 edits/s" \
  "results-v1.4.0.json" "results-v1.3.0.json" "results-v1.0.0.json" \
  "harness-bench-v1.4.0.json" "harness-bench-v1.0.0.json" \
  "Ryzen" "3550H" "Radeon Vega" "EPYC" "AMD EPYC"; do
  expect_none "$stale"
done
if grep -niE '\bAMD\b|EPYC|Ryzen|Radeon' "${all[@]}" >/dev/null; then
  echo "BENCH_DRIFT: local hardware identifier leaked into a published benchmark surface" >&2
  fail=1
fi

if grep -rnE 'benchmarks/(results|harness-bench)-v1\.[0-9]+\.[0-9]+\.json' \
  "$root/README.md" "$root/CONTRIBUTING.md" "$root/docs" "$root/website" \
  --include='*.md' --include='*.txt' \
  | grep -vF 'harness-bench-v1.0.2.json' >&2; then
  echo "BENCH_DRIFT: stale benchmark JSON reference found in markdown" >&2
  fail=1
fi

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "BENCH_CLAIMS_OK: 6 published surfaces match benchmarks/results.json"
