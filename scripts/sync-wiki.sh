#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Publish docs/wiki/*.md to the GitHub wiki.
#
# The wiki is a mirror, never the source of truth: edit the pages under
# docs/wiki/ and run this script. A *.md page that exists on the wiki but not
# in docs/wiki/ is removed so the two cannot drift apart; non-Markdown assets
# are left alone.
#
# Usage:
#   scripts/sync-wiki.sh            copy, commit, and push
#   scripts/sync-wiki.sh --check    copy and diff only; never pushes
#   scripts/sync-wiki.sh --help     show this text
#
# Environment:
#   WIKI_REPO   clone URL override
#               (default: https://github.com/ftooling/fcode.wiki.git)
#
# Authentication uses the normal git credential helper. Configure it first
# (`gh auth login`, or a credential store); no token is read by this script.

set -euo pipefail

expected_email="furkankoykiran@gmail.com"
source_dir="docs/wiki"
wiki_repo="${WIKI_REPO:-https://github.com/ftooling/fcode.wiki.git}"
check_only=0

fail() {
  printf 'sync-wiki: DENY: %s\n' "$*" >&2
  exit 1
}

say() {
  printf 'sync-wiki: %s\n' "$*"
}

usage() {
  awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"
}

for arg in "$@"; do
  case "$arg" in
    --check) check_only=1 ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      printf 'sync-wiki: unknown argument: %s\n' "$arg" >&2
      printf 'sync-wiki: run scripts/sync-wiki.sh --help\n' >&2
      exit 2
      ;;
  esac
done

# ---------------------------------------------------------------------------
# 1. Repository root
# ---------------------------------------------------------------------------
repo_root="$(git rev-parse --show-toplevel 2>/dev/null)" ||
  fail "not inside a git repository"
cd "$repo_root"

# ---------------------------------------------------------------------------
# 2. Maintainer identity — refuse to publish as anyone else
# ---------------------------------------------------------------------------
user_name="$(git config --get user.name || true)"
user_email="$(git config --get user.email || true)"

[[ -n "$user_name" ]] || fail "git user.name is not configured"
[[ -n "$user_email" ]] || fail "git user.email is not configured"
[[ "$user_email" == "$expected_email" ]] ||
  fail "git user.email is ${user_email}; expected ${expected_email}"

# An environment override must not change the identity git-guard would see.
if [[ -n "${GIT_AUTHOR_NAME:-}" && "${GIT_AUTHOR_NAME}" != "$user_name" ]]; then
  fail "GIT_AUTHOR_NAME overrides the verified identity"
fi
if [[ -n "${GIT_AUTHOR_EMAIL:-}" && "${GIT_AUTHOR_EMAIL}" != "$user_email" ]]; then
  fail "GIT_AUTHOR_EMAIL overrides the verified identity"
fi

# ---------------------------------------------------------------------------
# 3. Source pages
# ---------------------------------------------------------------------------
[[ -d "$source_dir" ]] || fail "missing ${source_dir}/"
[[ -f "${source_dir}/Home.md" ]] || fail "missing ${source_dir}/Home.md"

shopt -s nullglob
pages=("${source_dir}"/*.md)
shopt -u nullglob
((${#pages[@]} > 0)) || fail "no .md pages found in ${source_dir}/"

say "source ${source_dir}/ (${#pages[@]} pages)"

# ---------------------------------------------------------------------------
# 4. Temporary clone, removed on any exit
# ---------------------------------------------------------------------------
workdir="$(mktemp -d "${TMPDIR:-/tmp}/fcode-wiki.XXXXXX")"
cleanup() {
  rm -rf "$workdir"
}
trap cleanup EXIT

say "cloning ${wiki_repo}"
git clone --quiet "$wiki_repo" "${workdir}/wiki"
wiki_dir="${workdir}/wiki"
git -C "$wiki_dir" rev-parse --is-inside-work-tree >/dev/null 2>&1 ||
  fail "clone did not produce a git repository"

branch="$(git -C "$wiki_dir" rev-parse --abbrev-ref HEAD)"
[[ "$branch" != "HEAD" ]] || fail "clone is in a detached HEAD state"

# ---------------------------------------------------------------------------
# 5. Mirror the pages
# ---------------------------------------------------------------------------
stale=0
shopt -s nullglob
for existing in "${wiki_dir}"/*.md; do
  base="$(basename "$existing")"
  if [[ ! -f "${source_dir}/${base}" ]]; then
    say "removing stale page ${base}"
    rm -f "$existing"
    stale=$((stale + 1))
  fi
done
shopt -u nullglob

for page in "${pages[@]}"; do
  cp "$page" "${wiki_dir}/$(basename "$page")"
done

git -C "$wiki_dir" add -A

if git -C "$wiki_dir" diff --cached --quiet; then
  say "no changes; the wiki already matches ${source_dir}/"
  exit 0
fi

say "stale pages removed: ${stale}"
git -C "$wiki_dir" diff --cached --stat

if ((check_only == 1)); then
  say "--check: changes staged, nothing pushed"
  exit 0
fi

# ---------------------------------------------------------------------------
# 6. Commit as the verified identity, then push
# ---------------------------------------------------------------------------
message="docs(wiki): sync ${#pages[@]} pages from ${source_dir}/"

GIT_AUTHOR_NAME="$user_name" \
  GIT_AUTHOR_EMAIL="$user_email" \
  GIT_COMMITTER_NAME="$user_name" \
  GIT_COMMITTER_EMAIL="$user_email" \
  git -C "$wiki_dir" commit --quiet -m "$message"

say "committed $(git -C "$wiki_dir" rev-parse --short HEAD) on ${branch}"

git -C "$wiki_dir" push origin "HEAD:refs/heads/${branch}"
say "pushed ${branch} to ${wiki_repo}"
