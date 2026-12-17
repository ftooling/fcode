#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Git identity, secret, and campaign-hygiene gate.
#
# Usage:
#   scripts/git-guard.sh pre-commit
#   scripts/git-guard.sh commit-msg <path-to-message>

set -euo pipefail

mode="${1:-pre-commit}"
repo_root="$(git rev-parse --show-toplevel)"
cd "$repo_root"

fail() {
  echo "git-guard: DENY: $*" >&2
  exit 1
}

expected_name="$(git config --get user.name || true)"
expected_email="$(git config --get user.email || true)"

[[ -n "$expected_name" ]] || fail "git user.name is not configured"
[[ -n "$expected_email" ]] || fail "git user.email is not configured"

# The author identity must come from the verified repository configuration.
actual_author="$(git var GIT_AUTHOR_IDENT)"
case "$actual_author" in
  *"<${expected_email}>"*) ;;
  *) fail "author identity does not match git config user.email (${expected_email})" ;;
esac

if [[ -n "${GIT_AUTHOR_NAME:-}" && "${GIT_AUTHOR_NAME}" != "$expected_name" ]]; then
  fail "GIT_AUTHOR_NAME overrides the verified identity"
fi
if [[ -n "${GIT_AUTHOR_EMAIL:-}" && "${GIT_AUTHOR_EMAIL}" != "$expected_email" ]]; then
  fail "GIT_AUTHOR_EMAIL overrides the verified identity"
fi

if [[ "$mode" == "commit-msg" ]]; then
  message_file="${2:-}"
  [[ -n "$message_file" && -f "$message_file" ]] || fail "commit message file is missing"
  if grep -Eiq '^co-authored-by:' "$message_file"; then
    fail "Co-Authored-By trailers are not permitted in this repository"
  fi
  if grep -Eiq 'generated with .*(claude|codex|opencode|copilot)' "$message_file"; then
    fail "generated-by attribution trailers are not permitted"
  fi
  exit 0
fi

# Staged path hygiene: campaign artifacts never enter product history.
staged_paths="$(git diff --cached --name-only --diff-filter=ACMR)"
if [[ -n "$staged_paths" ]] && grep -Eq '(^|/)\.fcode-campaign/' <<<"$staged_paths"; then
  fail ".fcode-campaign/ files are internal campaign artifacts and must stay ignored"
fi

# Secret scan: only added lines are inspected.
staged_diff="$(git diff --cached --no-color --unified=0 -- . ':(exclude)*.lock' ':(exclude)pnpm-lock.yaml')"
if [[ -n "$staged_diff" ]]; then
  added="$(grep -E '^\+' <<<"$staged_diff" | grep -Ev '^\+\+\+' || true)"
  if [[ -n "$added" ]]; then
    if grep -Eq -- '(VULTR_INFERENCE_API_KEY|ARCEHUB_API_KEY|XINGCHI_API_KEY|XINGCHI_ASTRA_API_KEY)[[:space:]]*=[[:space:]]*[^<"$[:space:]]{12,}' <<<"$added"; then
      fail "a provider API key assignment is staged"
    fi
    if grep -Eq -- '(sk-[A-Za-z0-9_-]{20,}|ghp_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,}|xox[baprs]-[A-Za-z0-9-]{10,})' <<<"$added"; then
      fail "a token-shaped credential is staged"
    fi
    if grep -Eq -- '-----BEGIN (RSA |EC |OPENSSH )?PRIVATE KEY-----' <<<"$added"; then
      fail "a private key block is staged"
    fi
    if grep -Eq -- '(Authorization|authorization)["'"'"']?[[:space:]]*:[[:space:]]*["'"'"']?Bearer [A-Za-z0-9._~+/-]{24,}' <<<"$added"; then
      fail "a bearer token is staged"
    fi
  fi
fi

# Forbidden local-only directories.
for prefix in .fcode-campaign/ .fcode-loop/ .review/; do
  if grep -q "^${prefix}" <<<"$staged_paths" 2>/dev/null; then
    fail "${prefix} is local-only and must not be committed"
  fi
done

echo "git-guard: OK (${expected_name} <${expected_email}>)"
