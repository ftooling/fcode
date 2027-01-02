#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Fail when published benchmark tables drift from the raw JSON evidence.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
json="$root/benchmarks/results.json"
release="$(jq -r '.release' "$json")"
harness_json="$root/benchmarks/harness-bench-v${release}.json"
tables=(
  "$root/README.md"
  "$root/docs/BENCHMARKS.md"
  "$root/docs/wiki/Benchmarks-and-Standards.md"
  "$root/docs/wiki/FAQ.md"
  "$root/website/benchmarks.md"
  "$root/website/index.md"
)
all=("${tables[@]}")
schema_version="$(jq -r '.schema_version // 1' "$json")"
if [ "$schema_version" -ge 2 ]; then
  competitor_tools=(opencode claude codex gemini aider jcode dsh goose crush pi)
else
  competitor_tools=(opencode claude codex gemini aider)
fi

version="$(awk -F'"' '/^version = / {print $2; exit}' "$root/Cargo.toml")"
if [ "$release" != "$version" ]; then
  # Benchmark evidence may come from an older release when a patch release does
  # not rerun the full competitor suite. Published surfaces must still label it
  # as historical evidence; evidence newer than the workspace version is drift.
  oldest="$(printf '%s\n%s\n' "$release" "$version" | sort -V | head -n1)"
  if [ "$oldest" != "$release" ]; then
    echo "BENCH_DRIFT: results.json release $release is newer than Cargo.toml version $version" >&2
    exit 1
  fi
  echo "BENCH_NOTICE: benchmark evidence recorded on release $release; current version is $version" >&2
fi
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
    continue
  fi

  for runner in ubuntu windows; do
    if [ "$runner" = "ubuntu" ]; then
      runner_prefix=""
      runner_name="ubuntu"
    else
      runner_prefix=".windows"
      runner_name="windows"
    fi
    installed="$(jq -r --arg tool "$tool" "${runner_prefix}.competitors[\$tool].installed // false" "$json")"
    status="$(jq -r --arg tool "$tool" "${runner_prefix}.competitors[\$tool].status // \"unset\"" "$json")"
    reason="$(jq -r --arg tool "$tool" "${runner_prefix}.competitors[\$tool].reason // empty" "$json")"

    if [ "$installed" = "true" ]; then
      if [ "$status" != "measured" ]; then
        echo "BENCH_DRIFT: $runner_name competitor '$tool' is installed but status is '$status'" >&2
        fail=1
      fi
      if [ -n "$reason" ]; then
        echo "BENCH_DRIFT: $runner_name measured competitor '$tool' must not carry a reason" >&2
        fail=1
      fi
    else
      case "$status" in
        install_failed|not_installed|"N/A (OS unsupported)") ;;
        not_measured)
          if [ "$schema_version" -lt 2 ]; then
            echo "BENCH_DRIFT: $runner_name absent competitor '$tool' has dishonest status '$status'" >&2
            fail=1
          elif [ -z "$reason" ]; then
            echo "BENCH_DRIFT: $runner_name not_measured competitor '$tool' has no reason" >&2
            fail=1
          fi
          ;;
        *)
          echo "BENCH_DRIFT: $runner_name absent competitor '$tool' has dishonest status '$status'" >&2
          fail=1
          ;;
      esac
      expect_any "N/A (${status//_/ })" "${tables[@]}"
    fi
  done

  if jq -e --arg tool "$tool" '.competitors[$tool].installed == true or .windows.competitors[$tool].installed == true' "$json" >/dev/null; then
    version="$(jq -r --arg tool "$tool" 'if .competitors[$tool].installed == true then .competitors[$tool].version else .windows.competitors[$tool].version end' "$json")"
    if [ -z "$version" ] || [ "$version" = "null" ]; then
      echo "BENCH_DRIFT: measured competitor '$tool' is missing a version" >&2
      fail=1
    else
      expect_any "$version" "${tables[@]}"
    fi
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

# Failing probes must not be published as measured timings.
for os in ubuntu windows; do
  if [ "$os" = "ubuntu" ]; then rows_expr='.warm_startup[], .cold_startup[]'; else rows_expr='.windows.warm_startup[], .windows.cold_startup[]'; fi
  failed="$(jq -r "[${rows_expr} | select(.exit_ok == false) | .command] | join(\", \")" "$json")"
  if [ -n "$failed" ]; then
    echo "BENCH_DRIFT: $os probes exited non-zero: $failed" >&2
    fail=1
  fi
done

# Check cold timings, RSS and footprint cells for every tool/OS against JSON.
check_ms() {
  local value="$1"
  shift
  [ "$value" = "null" ] && return 0
  expect_any "$(printf '%.2f ms' "$value")" "$@"
}
check_mib() {
  local bytes="$1"
  shift
  [ "$bytes" = "null" ] && return 0
  expect_any "$(awk -v b="$bytes" 'BEGIN { printf "%.1f MiB", b / 1048576 }')" "$@"
}
check_mb() {
  local bytes="$1"
  shift
  [ "$bytes" = "null" ] && return 0
  expect_any "$(awk -v b="$bytes" 'BEGIN { printf "%.1f MB", b / 1000000 }')" "$@"
}
for os in ubuntu windows; do
  prefix=""; [ "$os" = "windows" ] && prefix=".windows"
  for tool in fcode "${competitor_tools[@]}"; do
    if [ "$tool" = "fcode" ]; then
      for kind in warm cold; do
        if [ "$kind" = "warm" ]; then rows=".warm_startup"; else rows=".cold_startup"; fi
        for probe in version help; do
          value="$(jq -r "${prefix}${rows}[] | select(.command == \"fcode --${probe}\") | .median_ms" "$json")"
          check_ms "$value" "${tables[@]}"
        done
      done
      binary="$(jq -r "${prefix}.fcode_binary_bytes.fcode" "$json")"
      check_mb "$binary" "${tables[@]}"
    else
      status="$(jq -r "${prefix}.competitors[\"$tool\"].status // empty" "$json")"
      if [ "$status" = "measured" ]; then
        for kind in warm cold; do
          if [ "$kind" = "warm" ]; then rows=".warm_startup"; else rows=".cold_startup"; fi
          for probe in version help; do
            value="$(jq -r "${prefix}${rows}[] | select(.command == \"${tool} --${probe}\") | .median_ms" "$json")"
            check_ms "$value" "${tables[@]}"
          done
        done
        rss="$(jq -r "${prefix}.warm_startup[] | select(.command == \"${tool} --version\") | .peak_rss_bytes" "$json")"
        check_mib "$rss" "${tables[@]}"
        binary="$(jq -r "${prefix}.competitors[\"$tool\"].binary_bytes" "$json")"
        tree="$(jq -r "${prefix}.competitors[\"$tool\"].installed_tree_bytes" "$json")"
        check_mb "$binary" "${tables[@]}"
        check_mb "$tree" "${tables[@]}"
      fi
    fi
  done
done
# Ubuntu-only internal RSS values.
for key in idle_kib ten_sessions_kib; do
  value="$(jq -r ".internal.rss_kib.${key}" "$json")"
  if [ "$value" != "null" ]; then
    expect_any "$(awk -v k="$value" 'BEGIN { printf "%.1f MiB", k / 1024 }')" "${tables[@]}"
  fi
done

if [ "$schema_version" -ge 2 ]; then
  # Schema 2 adds interactive time to first input, idle PSS, and PSS per
  # additional session. Every tool must be present with a measured value or an
  # explicit not_measured reason; measured figures must appear in the tables.
  for os in ubuntu windows; do
    prefix=""
    [ "$os" = "windows" ] && prefix=".windows"
    for tool in fcode "${competitor_tools[@]}"; do
      for section in interactive memory_per_session; do
        if ! jq -e "${prefix}.${section}.tools[\"${tool}\"] | type == \"object\"" "$json" >/dev/null; then
          echo "BENCH_DRIFT: $os ${section} is missing tool '$tool'" >&2
          fail=1
          continue
        fi
        status="$(jq -r "${prefix}.${section}.tools[\"$tool\"].status // \"unset\"" "$json")"
        if [ "$os" = "ubuntu" ] && [ "$tool" = "fcode" ] && [ "$status" != "measured" ]; then
          echo "BENCH_DRIFT: ubuntu ${section} fcode must be measured" >&2
          fail=1
        fi
        case "$status" in
          measured)
            if [ "$section" = "interactive" ]; then
              time_ms="$(jq -r "${prefix}.interactive.tools[\"$tool\"].time_to_first_input_ms" "$json")"
              idle_pss="$(jq -r "${prefix}.interactive.tools[\"$tool\"].idle_pss_bytes" "$json")"
              if ! printf '%s' "$time_ms" | grep -Eq '^[0-9]+([.][0-9]+)?$' || ! printf '%s' "$idle_pss" | grep -Eq '^[0-9]+$'; then
                echo "BENCH_DRIFT: $os interactive '$tool' has a non-numeric measured value" >&2
                fail=1
              else
                check_ms "$time_ms" "${tables[@]}"
                check_mib "$idle_pss" "${tables[@]}"
              fi
            else
              extra_kib="$(jq -r "${prefix}.memory_per_session.tools[\"$tool\"].additional_per_session_kib" "$json")"
              if ! printf '%s' "$extra_kib" | grep -Eq '^-?[0-9]+([.][0-9]+)?$'; then
                echo "BENCH_DRIFT: $os memory_per_session '$tool' has a non-numeric measured value" >&2
                fail=1
              else
                expect_any "$(awk -v k="$extra_kib" 'BEGIN { printf "%.1f MiB", k / 1024 }')" "${tables[@]}"
              fi
            fi
            ;;
          not_measured)
            reason="$(jq -r "${prefix}.${section}.tools[\"$tool\"].reason // empty" "$json")"
            if [ -z "$reason" ]; then
              echo "BENCH_DRIFT: $os ${section} '$tool' is not_measured without a reason" >&2
              fail=1
            fi
            ;;
          *)
            echo "BENCH_DRIFT: $os ${section} '$tool' has dishonest status '$status'" >&2
            fail=1
            ;;
        esac
      done
    done
  done
  if ! jq -e '.internal.pss_kib | type == "object"' "$json" >/dev/null; then
    echo "BENCH_DRIFT: schema 2 results.json is missing internal.pss_kib" >&2
    fail=1
  else
    for key in idle_kib one_session_kib ten_sessions_kib additional_per_session_kib; do
      value="$(jq -r ".internal.pss_kib.${key}" "$json")"
      if ! printf '%s' "$value" | grep -Eq '^-?[0-9]+([.][0-9]+)?$'; then
        echo "BENCH_DRIFT: internal.pss_kib.${key} is not numeric" >&2
        fail=1
      fi
    done
    memory_extra="$(jq -r '.memory_per_session.tools.fcode.additional_per_session_kib' "$json")"
    internal_extra="$(jq -r '.internal.pss_kib.additional_per_session_kib' "$json")"
    if [ "$memory_extra" != "$internal_extra" ]; then
      echo "BENCH_DRIFT: fcode memory_per_session drifts from internal.pss_kib" >&2
      fail=1
    fi
  fi
fi

# Reject un-updated values from earlier baselines and local hardware leaks.
for stale in \
  "2.68 ms" "2.61 ms" "150.56 ms" "27,879 edits/s" "0.92 ms" "4.48 ms" \
  "2.78 ms" "2.22 ms" "152.83 ms" "28,718 edits/s" "0.73 ms" \
  "2.26 ms" "151.90 ms" "27,891 edits/s" "146.47 ms" "27,343 edits/s" \
  "1.10 ms" "1.01 ms" "1.03 ms" "31.27 ms" "31.29 ms" "23.5 MB" "17.2 MB" \
  "13.6 MiB" "14.3 MiB" "57,201 edits/s" "33,720 edits/s" "0.33 ms" "2.18 ms" "4.63 ms" \
  "1.29 ms" "1.28 ms" "15.69 ms" "15.57 ms" "15.46 ms" "15.65 ms" \
  "44,373 edits/s" "32,881 edits/s" "0.38 ms" "2.75 ms" "5.32 ms" \
  "2.14 ms" "1.54 ms" "4.51 ms" "6.08 ms" "34.45 ms" "1.34 ms" \
  "26.0 MB" "19.5 MB" "14.7 MiB" "15.2 MiB" \
  "results-v1.4.0.json" "results-v1.3.0.json" "results-v1.0.0.json" \
  "harness-bench-v1.4.0.json" "harness-bench-v1.0.5.json" "harness-bench-v1.0.0.json" \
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
  | grep -vF "harness-bench-v${release}.json" >&2; then
  echo "BENCH_DRIFT: stale benchmark JSON reference found in markdown" >&2
  fail=1
fi

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "BENCH_CLAIMS_OK: 6 published surfaces match benchmarks/results.json"
