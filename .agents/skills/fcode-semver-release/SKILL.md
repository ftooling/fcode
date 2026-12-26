---
name: fcode-semver-release
description: Enforce fcode SemVer policy, synchronize all release manifests and website versions, run release fidelity and adversarial review, and prepare a clean release PR.
---

# fcode SemVer Release

Never push directly to `main` and never inflate patch hardening into a minor version bump.

## Procedure
1. Verify scope against `.antigravity-ops/RELEASE_POLICY.md`:
   - `1.0.x`: bug fixes, security hardening, i18n, incremental CLI/tray ergonomics.
   - `1.x.0`: complete, verified architectural milestones (streaming deltas, `--worktree`, LSP, swarm synthesis).
2. Update all versioned manifests atomically:
   - `Cargo.toml` + `Cargo.lock`
   - `apps/desktop/package.json`, `apps/desktop/src-tauri/Cargo.toml`, `Cargo.lock`, `tauri.conf.json`, `apps/desktop/src/brand/mascot-sprites.json`
   - `website/package.json`, `website/.vitepress/config.mts`, EN/TR markdown pages, `website/public/llms*.txt`
   - `packaging/scoop/fcode.json`, `packaging/homebrew/fcode.rb`, `packaging/winget/ftooling.fcode*.yaml`
   - `justfile` NSIS path and `CHANGELOG.md`
3. Run `bash scripts/check-release-fidelity.sh` and `just ci`.
4. Run an adversarial security and concurrency review of `git diff main...HEAD`.
5. Push to a feature/release branch, open or update the PR, confirm all GitHub Actions jobs pass (including `Docs/Build`), and leave tag/merge for explicit human sign-off.
