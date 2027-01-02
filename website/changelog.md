---
description: "Release notes for fcode v1.2.0 and v1.1.0, with highlights, fixes, security hardening, and links to GitHub Releases."
tagline: "Web release notes for fcode v1.2.0 and v1.1.0 with links to GitHub Releases."
---

# Changelog

fcode release notes for the web, derived from
[`CHANGELOG.md`](https://github.com/ftooling/fcode/blob/main/CHANGELOG.md).
The canonical changelog and every tagged build live on
[GitHub Releases](https://github.com/ftooling/fcode/releases). This page reflects
fcode v1.2.0.

## v1.2.0 (2027-01-02)

[v1.2.0 release](https://github.com/ftooling/fcode/releases/tag/v1.2.0) ·
[Full diff from v1.1.0](https://github.com/ftooling/fcode/compare/v1.1.0...v1.2.0)

### New features

- **Repository `AGENTS.md` guidance.** Sessions load repository guidance from `AGENTS.md`, with a session toggle.
- **Remote pairing and scoped device access.** The daemon supports SPAKE2 pairing, Ed25519 device keys, scope enforcement, and `fcode remote` CLI commands.
- **Signed plugin catalog and `fcode packs`.** Install reviewed vertical packs from a signed catalog.
- **`fcode doctor --fix`.** Guided local repairs with an optional `--yes` confirmation flow.
- **Provider setup sign-in and resilient requests.** `/connect` can complete sign-in flows, and provider requests use capped jittered backoff with retry status events and attempt counts.
- **`models.dev` catalog sync.** A sync CLI and scheduled workflow keep provider model metadata current.
- **Faster, safer MCP startup.** Startup uses cached manifests, non-blocking startup, and lazy reconnect.
- **Behavioral evals and tool fidelity checks.** The eval runner covers shipped tool fidelity scenarios.
- **Hybrid memory search.** Memory search combines FTS5 ranking with local trigram reranking.
- **Tool timeouts and journaled tool calls.** Tools enforce a default timeout and every tool call is recorded in the journal.
- **Plugin host and lifecycle extensions.** Vertical packs gain UI extension points and plugin lifecycle hooks.
- **Workspace preflight and verification status.** The engine checks the workspace before a run and surfaces verification checks in turn status.
- **Skills tool.** Discovered skills are exposed through the `skills` tool.
- **Localization and provider directory.** Desktop and website gained RTL infrastructure, broader Persian coverage, and a searchable `/providers` catalog directory.

### Fixes and security hardening

- **Handoff summaries stay bounded.** Repeated `/handoff` keeps only the latest handoff summary in the child session prompt.
- **Safe daemon request paths.** Session and resource ids are encoded in every daemon request path.
- **Desktop typecheck fix.** `fcode desktop` includes `vite-env.d.ts` for CSS side-effect imports.
- **Remote HTTP guard.** Authenticated remote hosts are accepted by the remote daemon HTTP guard.
- **Telemetry channel metadata.** Telemetry emits an allowlisted `install_channel` property.
- **TUI attach and localization.** `/attach` session ids are encoded and attach messages are localized.
- **Stale write protection.** `write_file` refuses stale overwrites instead of clobbering newer content.
- **Plugin workflow polish.** Plugin toggles, reloads, desktop plugin view behavior, and subdirectory manifest loading were fixed.
- **CLI clarity.** CLI output clarifies pending plugin state, empty session lists, and the extensions hint.
- **Release metadata and CI gates.** Release manifests stay aligned, prerelease handling is explicit, version parity checks cover docs and website metadata, and CI adds a Gate aggregator job.
- **Provider and workspace reliability.** OpenAI-compatible SSE tool calls with empty arguments normalize to an empty JSON object, and isolated workspace sessions use a sandbox-safe `CARGO_HOME` with native Win32 junctions, custom cargo cache roots with `--ro`, and worktree link cleanup.

## v1.1.0 (2026-12-30)

[v1.1.0 release](https://github.com/ftooling/fcode/releases/tag/v1.1.0) ·
[Full diff from v1.0.10](https://github.com/ftooling/fcode/compare/v1.0.10...v1.1.0)

### New features

- **Token-level assistant streaming.** OpenAI-compatible and Ollama replies
  stream into daemon SSE, IPC, ACP, TUI, and Desktop clients, while the journal
  remains the source of truth across retries and cancellations.
- **Rich tray popover and live session rows.** The desktop tray lists up to five
  active or recent sessions with status, opens or continues each in the
  terminal, and approves `ask` prompts from a quick panel. Finished turns and
  approval requests notify while the window is hidden.
- **Single-session `--worktree` isolation.** Run `fcode --worktree` in a managed
  git worktree, review the diff, and apply it only after approval.
- **Optional post-edit LSP diagnostics.** Set `FCODE_LSP=1` in the daemon
  environment to show diagnostics after edits when a language server is
  available and the session may run shell commands. Restart an already running
  daemon with the variable set.
- **ACP terminal sign-in.** `fcode acp` advertises a terminal sign-in method,
  `fcode acp --setup` runs provider setup in a terminal outside the ACP
  connection, and ACP v2 rejects `auth/login` with an invalid-params error while
  `auth/logout` ends the connection's authenticated state.
- **Help for every command group.** Every command group answers `--help`, and a
  mistyped command suggests the closest match.
- **Install from npm, Homebrew, or Scoop.** Released programs are packaged for
  npm with platform packages, Homebrew, and Scoop.
- **Site and docs previews.** Pages have unique descriptions and preview images,
  product screenshots were recaptured, and new screenshots and diagrams
  illustrate the English and Turkish guide pages.

### Fixes and security hardening

- **Installed plugins stay off until enabled.** A plugin in the user plugins
  folder starts only after you run `fcode plugins enable <id>`. Workspace
  plugins under `<workspace>/.fcode/plugins/` are listed as off with the reason
  to install for the user, and enabling one writes no state.
- **Fast restarts wait for a dying journal owner.** The daemon waits up to five
  seconds for the previous engine to close the journal, then refuses a live
  owner with an error naming what holds it and how to stop it.
- **One data folder and one config folder for every surface.** Desktop, CLI,
  TUI, daemon, and MCP server agree on the same folders; `fcode doctor` explains
  how to open a second old folder when both exist.
- **Windows CLI commands that start the daemon no longer hang piped output.**
  The daemon starts detached from the caller's pipes and writes `daemon.pid` only
  after it is ready.
- **Repository policy rules and hard deny paths.** `.fcode/policy.toml` can add
  workspace-relative write allowlists and `hard_deny` paths, while built-in
  denies for `.env*`, `.git`, `.fcode`, and `~/Library/Keychains` cannot be
  overridden; template files (`.env.example`, `.env.sample`, `.env.template`)
  remain allowed.
- **Linux sandbox denies TCP when network is off.** Landlock refuses TCP bind
  and connect when `allow_network` is false, while UDP and other socket families
  stay open.
- **Plugin checks match between CLI and daemon.** Both use the same manifest
  validation, so a broken plugin is reported the same way everywhere.
- **Desktop installer no longer bundles the export-bindings helper.**
  Developer-only tooling is built as a Cargo example, so release installers
  contain only the desktop app (contributed by @HamedBahrami).
- **Desktop list rows stay inside their lists.** Long provider catalog notes
  wrap instead of overlapping neighboring rows, and provider, model, MCP, and
  extension lists contain their notes at desktop widths in English and Turkish.

## v1.0.10 (2026-12-28)

[v1.0.10 release](https://github.com/ftooling/fcode/releases/tag/v1.0.10) ·
[Full diff from v1.0.9](https://github.com/ftooling/fcode/compare/v1.0.9...v1.0.10)

::: warning Linux users on Ubuntu 24.04
Some earlier fcode releases, up to and including 1.0.9, could end other
processes of the same user when an MCP server was closed or a plugin command
timed out, because procps 4.0.4 misreads the external `kill -KILL -<pid>` form.
Update to 1.0.10.
:::

- **Process-group teardown uses one shared helper.** Process-group teardown now
  uses the kernel `kill` syscall through one shared
  `fcode-winjob::kill_process_group` helper that refuses pid 0 and 1, so MCP
  client close/drop and plugin command timeouts signal only the child's own
  process group. Timeout teardown no longer signals a process group after the
  child was reaped.
- **Windows desktop keeps a hidden console.** The daemon keeps a hidden console
  so its console children (`git`, `wsl.exe`, `ssh`) no longer open visible
  windows.
- **Documentation.** Added an FAQ, `SUPPORT.md`, and a docs index linking the
  vertical pack guide (by @zaiduuxd), and corrected the local setup steps in
  `CONTRIBUTING.md`.

## v1.0.6 (2026-12-23)

[v1.0.6 release](https://github.com/ftooling/fcode/releases/tag/v1.0.6)

### New features

- **Vertical Pack manifest v2.** Strict validation, bounded declarative panels,
  safe escaped host rendering on Desktop and TUI, surgical accent theming, and
  API endpoints for active packs, panels, and per-session vertical activation.
- **Per-session vertical and mode activation.** Validated system prompt
  injection, declared MCP bridge attachment, permission profiles, and vertical
  slash commands in Desktop, TUI, and the API.
- **Native per-session notes.** SQLite migration v5 `session_notes`, CLI
  `fcode notes list|add|delete|export`, session notes HTTP API, TUI `/note` and
  `/notes`, Desktop inspector Notes pane, and notes included in transcript
  exports.
- **Detached daemon turns.** Prompts run in daemon-owned background tasks with
  optional `async: true` acknowledgement, a turn status endpoint, and
  client-disconnect survival with journal and SSE replay on reconnect.
- **Workspace-wide repository mutation locks.** Canonical repository mutation
  locks keyed by git worktree root, with bounded queued wait,
  `workspace_lock_busy` structured failures, cross-process advisory file locks,
  and crash-safe release.
- **Windows Job Object for child process trees.** External MCP and plugin child
  process trees get `KILL_ON_JOB_CLOSE`.

### Bug fixes

- Desktop daemon launch detaches on Unix and Windows, so closing the window no
  longer interrupts active shared daemon turns; reopening re-attaches to the
  healthy daemon and replays journal state.
- Brand palette aligned with canonical ftooling tokens, website OG social
  preview and `llms-full.txt` synced, and the `fcode-docs` CLI topic synchronized
  with real CLI help.
- Generic example vertical pack under `examples/plugins/example-vertical` proving
  modes, declarative panels, and the MCP bridge pipeline.

### Security and hygiene

- Explicit `runtime_mode` is a permission ceiling for `/permission` and vertical
  mode profiles; panel MCP sources require trust in approval-required sessions;
  non-loopback HTTP binds require `FCODE_ALLOW_REMOTE_API=1` plus a
  `FCODE_API_TOKEN` Bearer token; panel and plugin workspaces reject the config
  and data directories; plugin deletion and prompt file reads harden canonical
  containment and `O_NOFOLLOW`.
- ADR 0017 for vertical packs and declarative UI panels, ADR 0018 for detached
  turns and workspace mutation locks, plus plugin SDK, session notes, and
  security model documentation updates.

## Selected earlier releases

See [GitHub Releases](https://github.com/ftooling/fcode/releases) for the
complete list, including every patch release.

| Version | Date | Summary | Release |
|---|---|---|---|
| v1.0.9 | 2026-12-26 | Spend caps, session handoff, MCP per-tool toggles, TUI `/attach`, tray Lightweight Mode | [v1.0.9](https://github.com/ftooling/fcode/releases/tag/v1.0.9) |
| v1.0.8 | 2026-12-26 | System tray integration, `fcode attach`, WebView2 idle optimizations, SSRF-safe redirects | [v1.0.8](https://github.com/ftooling/fcode/releases/tag/v1.0.8) |
| v1.0.7 | 2026-12-26 | OS-native sandbox helper, native zero-Python eval suite, multi-repo routing, hardened installers | [v1.0.7](https://github.com/ftooling/fcode/releases/tag/v1.0.7) |
| v1.0.4 | 2026-12-21 | Step budget, pause and continue, typed daemon errors, UI polish, public tree cleanup | [v1.0.4](https://github.com/ftooling/fcode/releases/tag/v1.0.4) |
| v1.0.3 | 2026-12-20 | Provider, desktop UX, privacy, and release polish | [v1.0.3](https://github.com/ftooling/fcode/releases/tag/v1.0.3) |
| v1.0.2 | 2026-12-20 | Desktop context menus, `@` file mentions, update pill, release notes feed | [v1.0.2](https://github.com/ftooling/fcode/releases/tag/v1.0.2) |
| v1.0.1 | 2026-12-19 | Reproducible benchmarks workflow and Windows measurement fixes | [v1.0.1](https://github.com/ftooling/fcode/releases/tag/v1.0.1) |
| v1.0.0 | 2026-12-18 | First public release: native Rust daemon, TUI, desktop app, MCP/ACP, memory, `/swarm` | [v1.0.0](https://github.com/ftooling/fcode/releases/tag/v1.0.0) |

For source notes and download checksums, see
[GitHub Releases](https://github.com/ftooling/fcode/releases) and the canonical
[`CHANGELOG.md`](https://github.com/ftooling/fcode/blob/main/CHANGELOG.md).
