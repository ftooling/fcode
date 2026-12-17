# ADR 0002 — Environment and Provider Adaptations

- Status: accepted
- Date: 2026-12-14
- Deciders: Furkan Köykıran + setup agent

## Context

The external plan targets Windows 11, 12 GB/8 vCPU WSL, mirrored networking,
private GitHub Actions minutes, and a cross-family OpenAI-compatible reviewer. The actual host is a
Windows 11 Pro 26H2 machine with a 4-core/8-thread Ryzen 5 3550H, 14 GB RAM, a
256 GB NVMe C: drive, and a 1 TB HDD D: drive. The repository is now private.

Live provider tests on 2026-12-14 produced the matrix in `docs/PROVIDER_MATRIX.md`.

## Decisions

1. **WSL budget:** keep 8 GB / 6 vCPU. The plan's 12 GB / 8 vCPU would starve
   Windows and Docker on this host.
2. **Networking:** keep `networkingMode=nat`. Mirrored mode risks Docker Desktop
   and the existing WSL distro; Tauri CDP verification will run with Windows-side
   Playwright against `127.0.0.1:9222`.
3. **Disk:** keep the distro on `D:\WSL\fcode-dev` per the plan; accept HDD build
   latency and use `sccache`. Source stays on ext4, never on `/mnt/c`.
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
