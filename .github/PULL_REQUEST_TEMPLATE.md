## Summary

- Briefly explain the bug or feature and the root cause or design decision.
- Link the related issue (for example: `Closes #18`).

## Root cause and scope

- [ ] I identified and fixed the root cause, not only a symptom.
- [ ] I audited sibling occurrences of the same bug class where relevant.
- [ ] Changes stay scoped to one atomic concern.
- [ ] Linked issue: the pull request references the issue it closes whenever behaviour changes.

## Verification

- [ ] `just ci` passes locally (or the relevant checks are listed below).
- [ ] New behavior includes automated tests and runnable evidence.
- [ ] Desktop and TUI parity considered (or explained why only one surface changed).
- [ ] Docs / ADR updated for schema, provider routing, tool boundary, swarm protocol, or new crates.
- [ ] No credentials, personal paths, private URLs, or local machine hardware details are included.
- [ ] No dead controls were introduced; new buttons/links have a live handler or href.
- [ ] Commits follow Conventional Commits with no bot/AI attribution trailers.

## Test plan

Describe the exact commands or manual clicks used to verify the change.
