# ADR 0002 — Environment and Provider Adaptations

- Status: accepted
- Date: 2026-12-14
- Deciders: Furkan Köykıran

## Context

`fcode` targets Windows and Linux hosts (including WSL2 development workstations)
with conservative memory limits, NAT networking by default, multi-provider
routing, and automated multi-OS GitHub Actions CI.

Live provider tests produced the matrix in `docs/PROVIDER_MATRIX.md`.

## Decisions

1. **WSL budget:** default to 8 GB / 6 vCPU inside WSL configurations so host OS
   tools and container runtimes retain headroom.
2. **Networking:** keep `networkingMode=nat` for compatibility with Docker
   Desktop and existing WSL distributions; WebView2 CDP verification runs on
   `127.0.0.1:9222`.
3. **Storage layout:** keep WSL source trees on ext4 rather than `/mnt/c` for
   filesystem throughput and Landlock compatibility; use `sccache` where available.
4. **OpenCode config:** use V2-native fields (`providers`, `permissions`,
   `agents`, `commands`, `experimental.subagent_depth`), not the plan's V1-style
   sample. `opencode run --standalone` is the clean-session entrypoint.
5. **Reviewer:** use a cross-family OpenAI-compatible or Anthropic reviewer
   route through the OpenCode client profile. The fallback reviewer is an
   explicitly configured route (for example `anthropic/claude-sonnet-4#high`).
   Never switch silently.
6. **Brand:** keep the canonical existing SVG/PNG assets; only generate
   `banner.ansi` from them. Regenerate with the configured image route only if a
   real gap is found.
7. **Git:** no direct `main` push. Bootstrap and all task work stay on a branch;
   integration requires a PR and the full gate.
8. **CI:** lock cloud workflows to `workflow_dispatch` + `v*` tags while private;
   `just ci` in `fcode-dev` is authoritative.

## Consequences

- Faster, safer host operation and no Docker/WSL regressions.
- HDD build times may be higher; `sccache` and incremental builds mitigate.
- Reviewer routes require usable credentials; the fallback reviewer is explicit.
