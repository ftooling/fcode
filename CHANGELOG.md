# Changelog

All notable changes to fcode are documented here. Release entries are generated from categorized GitHub release notes on every tag.

## [1.2.0] - 2027-01-02

### Fixes & Security Hardening

- Repeated `/handoff` no longer stacks every earlier summary into the new session's system prompt. The child keeps your own appended instructions plus only the latest handoff summary (#236, #237 by @muminkoykiran).
- `fcode` now encodes session and resource ids in every daemon request path, so ids with reserved characters no longer break requests (#198, #234 by @kaniska-praba007).
- `fcode desktop` now includes `vite-env.d.ts` so CSS side-effect imports typecheck cleanly (#242).
- Remote daemon HTTP guard now allows authenticated remote hosts (#125, #195).
- Telemetry now emits an allowlisted `install_channel` property (#188, #192).
- TUI now encodes `/attach` session ids and localizes attach messages (#191).
- Tools refuse stale `write_file` overwrites instead of clobbering newer content (#183).
- Plugin toggles, reloads, and desktop plugin view behavior were polished (#140, #223).
- Plugin loader supports the `plugin/fcode-plugin.toml` subdirectory layout (#204, #206).
- CLI now clarifies pending plugin state, empty session lists, and the extensions hint (#202, #205).
- Release and packaging metadata were tightened: stable-pinned manifests stay aligned with release assets, preview/RC release handling is explicit, and version parity checks cover docs and website metadata (#190, #196, #203, #208).
- CI added a Gate aggregator job for skipped path-filtered matrices and faster Rust jobs (#240, #241).
- Desktop settings and provider setup screenshots were refreshed (#245).
- OpenAI-compatible provider SSE tool calls with empty arguments are normalized to an empty JSON object (#246).
- Isolated workspace sessions now use a sandbox-safe `CARGO_HOME` with native Win32 junctions, support custom cargo cache roots with `--ro`, and clean up worktree links (#249).

### New Features

- Repository `AGENTS.md` guidance is loaded into sessions, with a session toggle (#118).
- Remote pairing, device-key auth, and scope enforcement are wired into the daemon, with SPAKE2 pairing, Ed25519 device keys, and `fcode remote` CLI commands (#125, #201).
- Signed plugin catalog and `fcode packs` CLI (#200).
- `fcode doctor --fix` and `--yes` for guided local repairs (#122).
- Provider setup can sign in from `/connect`, and the provider stack adds capped jittered backoff, retry status events, and attempt counts (#149, #232).
- `models.dev` catalog sync CLI and scheduled workflow (#197).
- MCP startup uses cached manifests, non-blocking startup, and lazy reconnect (#228).
- Behavioral eval runner and shipped tool fidelity checks (#231).
- Memory search uses hybrid FTS5 and local trigram reranking (#173, #229).
- Tools enforce a default timeout and record every tool call in the journal (#150, #207).
- Plugin host UI extension points were expanded for vertical packs (#172).
- Plugin lifecycle hooks landed for plugin authors (#151, #226).
- Engine checks the workspace before starting a run and surfaces verification checks and status in the turn lifecycle (#185, #227).
- Discovered skills are exposed through the `skills` tool (#225).
- Desktop and website localization expanded: RTL infrastructure, Persian locale, Persian tray menu and native dialog wiring, and more Persian session, chat, git, and settings strings (#182, #184, #235 by @itsatnorz).
- Website adds a searchable `/providers` catalog directory (#186, #194).
- Docs and site updates include bilingual compare and changelog pages, README.tr.md, Persian README, and refreshed benchmark and stale v1.0.6 docs (#181, #211, #214, #230, #233).

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.1.0...v1.2.0

## [1.1.0] - 2026-12-30

### Fixes & Security Hardening

- **Installed plugins now stay off until you enable them.** A plugin in your user plugins folder starts only after you run `fcode plugins enable <id>`, and `fcode plugins list` shows the command when a plugin is off (#131).
- **Workspace plugins are listed but not started.** A plugin under `<workspace>/.fcode/plugins/` appears as off with the reason to install it for the user, and enabling it writes no state (#131).
- **Fast restarts wait for a dying journal owner.** The daemon waits up to five seconds for the previous engine to close the journal, then refuses a live owner with an error that names what holds it and how to stop it (#158).
- **One data folder and one config folder for every surface.** Desktop, CLI, TUI, daemon, and MCP server now agree on the same folders, so your sessions no longer depend on which program started the daemon; `fcode doctor` explains how to open a second old folder when both exist (#114).
- **Windows CLI commands that start the daemon no longer hang piped output.** The daemon starts detached from the caller's pipes and writes `daemon.pid` only after it is ready (#112).
- **Repository policy rules and hard deny paths.** `.fcode/policy.toml` can add workspace-relative write allowlists and `hard_deny` paths, while built-in denies for `.env*`, `.git`, `.fcode`, and `~/Library/Keychains` cannot be overridden (#90).
- **Linux sandbox denies TCP when network is off.** Landlock refuses TCP bind and connect when `allow_network` is false, while UDP and other socket families stay open (#89).
- **Plugin checks match between CLI and daemon.** Both use the same manifest validation, so a broken plugin is reported the same way everywhere (#131).
- **Desktop tray sends notices while the window is hidden.** Finished turns and approval requests notify from the background monitor even when the window is closed to the tray (#143).
- **Desktop installer no longer bundles the export-bindings helper.** Developer-only tooling is built as a Cargo example, so release installers contain only the desktop app (#95, #109 by @HamedBahrami).
- **Desktop list rows stay inside their lists.** Long provider catalog notes wrap instead of overlapping neighbouring rows, and provider, model, MCP, and extension lists contain their notes at desktop widths in English and Turkish (#166).

### New Features

- **Token-level assistant streaming.** OpenAI-compatible and Ollama replies stream into daemon SSE, IPC, ACP, TUI, and Desktop clients, and the journal remains the source of truth across retries and cancellations (#86).
- **Rich tray popover and live session rows.** The desktop tray lists up to five active or recent sessions with their status, opens or continues each in the terminal, and approves `ask` prompts from a quick panel (#91).
- **Single-session `--worktree` isolation.** Run `fcode --worktree` to work in a managed git worktree, review the diff, and apply it only after approval (#65).
- **Optional post-edit LSP diagnostics.** Set `FCODE_LSP=1` in the daemon environment to show diagnostics after edits when a language server is available and the session may run shell commands. Restart an already running daemon with `FCODE_LSP=1` set; setting it only for a later CLI call is not enough (#92).
- **ACP terminal sign-in.** `fcode acp` advertises a terminal sign-in method, `fcode acp --setup` runs provider setup in a terminal outside the ACP connection, and ACP v2 rejects `auth/login` requests with an invalid-params error while `auth/logout` ends the connection's authenticated state (#154).
- **Help for every command group.** Every command group answers `--help`, and a mistyped command suggests the closest match (#113).
- **Install from npm, Homebrew, or Scoop.** The released programs are packaged for npm with platform packages, Homebrew, and Scoop, and the install docs show each option (#146, #153).
- **Pictures and previews across the site.** Pages now have their own descriptions and preview images, the home page is shorter, and product screenshots were recaptured (#132, #135, #141, #145).
- **Clearer docs pictures.** Desktop screenshots are recropped without clipped text, and new screenshots and diagrams illustrate the English and Turkish guide pages where pictures help (#163).

## [1.0.10] - 2026-12-28

### Fixes & Security Hardening

- **Important for Linux users on Ubuntu 24.04:** fcode 1.0.5 to 1.0.9 could end other processes of the same user when an MCP server was closed or a plugin command timed out, because procps 4.0.4 misreads the external `kill -KILL -<pid>` form. Please update. Process-group teardown now uses the kernel `kill` syscall through one shared `fcode-winjob::kill_process_group` helper that refuses pid 0 and 1, so MCP client close/drop and plugin command timeouts signal only the child's own process group; timeout teardown no longer signals a process group after the child was reaped.
- Desktop on Windows: the daemon keeps a hidden console so its console children (`git`, `wsl.exe`, `ssh`) no longer open visible windows (#94, #98).
- Documentation: added FAQ (#88), SUPPORT.md (#93), and a docs index linking the vertical pack guide (#87), all by @zaiduuxd; corrected the local setup steps in CONTRIBUTING.md (#101).

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.9...v1.0.10

## [1.0.9] - 2026-12-26

### New Features

- Per-session and per-turn estimated USD spend caps enforced by the engine from journal-reconstructed spend with exact micro-USD accounting, `max_session_cost_usd` and `max_turn_cost_usd` on session creation and prompt requests, schema v6 `session_options` persistence, `GET /api/v1/sessions/{id}/spend`, CLI/TUI/Desktop spend readouts (TUI `/cost` and Desktop session info), and localized EN/TR cap errors.
- Session handoff: `POST /api/v1/sessions/{id}/handoff` with optional `title`, `summary_override`, and `model` creates a child session from a structured summary, inherits the parent's session options, permission mode, policy, and environment, and leaves the parent SQLite journal untouched; TUI `/handoff [title]` invokes it.
- MCP per-tool toggles: `disabled_tools` on each server and `POST /api/v1/mcp/{name}/tools/toggle`, with disabled tools filtered from tool definitions, calls, trust, status, and overview; TUI and Desktop render MCP server error status and reason.
- TUI `/attach <session_id>` for live attach to another daemon session.
- Desktop tray Lightweight Mode (default) destroys the WebView window on hide so WebView2 memory and GPU drop while the tray and daemon stay alive, prevents exit while active, and Continue latest session in Terminal (TUI) now passes the latest session id via `--resume`.
- Documentation website: privacy-configured Microsoft Clarity analytics with Do Not Track, Global Privacy Control, and localhost opt-out; EN/TR privacy policy updates; VHS terminal demo recordings with tape sources and a README Demonstration section; version and docs updates.

### Fixes & Security Hardening

- MCP `web_fetch` now follows redirects manually up to 5 hops, revalidates scheme, host, SSRF rules, DNS pinning, and redirect loops on every hop, keeps a 10-second time budget for the HTTP requests, and returns the final URL.

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.8...v1.0.9

## [1.0.8] - 2026-12-26

### New Features

- Multi-platform system tray integration for Desktop using Tauri v2 `tray-icon` (Open fcode, Minimize to tray / Lightweight, Continue in Terminal TUI, Quit, graceful fallback when no tray watcher is available).
- Live CLI-to-TUI session attach command (`fcode attach <SESSION_ID>`) and `fcode-tui --resume <ID>` alias.
- WebView2 idle GPU/CPU optimizations: pause CSS animations (`body.window-hidden`), working scanner timer, mascot animation loop, and non-essential background pollers when `document.hidden` is true.
- Complete crates.io ecosystem metadata (`homepage`, `documentation`, `readme`, `keywords`, `categories`) across all 15 workspace crates plus `docs/VERTICAL_PACK_QUICKSTART.md`.

### Fixes & Security Hardening

- Pinned execution environment (`env_id`) through remote active-repository validation and the remote dispatcher helpers (`read_file`, `search`, `list_dir`, `glob_files`, `git_read`, `project_diagnostics`, `run_command`) (partial #73; the full-dispatch environment-swap regression test is still open).
- Daemon network tools (`web_fetch` / `docs_lookup`): SSRF-safe manual redirect following (max 5 hops, re-validating scheme, host, and DNS pinning on every hop), bounded exponential backoff retries for 429/502/503/504/connect/timeout errors, and actionable HTTP error hints.
- Recorded unavailable static MCP servers in session state (`status: "error"`) instead of silently dropping them, and added single lazy reconnect on dropped MCP transport errors (partial #64; parallel startup, cached tool-list use in production, and mocked daemon integration tests remain).
- Fixed mixed EN/TR localization in Desktop (`working.ts`, `shell-chrome.ts`, `repos.count`, `repos.none`, `mode.*.label`) and replaced arbitrary multi-repo branch selection with a neutral count badge when unpinned.
- Updated stale `v1.0.6` Ratatui welcome alt text in `website/.vitepress/theme/locales/site.ts`.

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.7...v1.0.8

## [1.0.7] - 2026-12-26

### New Features

- Cross-platform OS-native shell sandboxing behind `fcode-daemon sandbox-exec`: Linux Landlock `HardRequirement` (filesystem confinement without socket filtering), macOS Seatbelt SBPL via `/usr/bin/sandbox-exec`, and Windows per-workspace AppContainer with ACL grants and a kill-on-close Job Object. Helper or setup failure exits 126 and never runs unsandboxed.
- Native zero-Python black-box evaluation suite (`crates/fcode-eval`) running `multi_repo`, `policy_denied`, `active_turn_queue`, `edit_verify_undo`, and `swarm_dedup` against real daemon and CLI binaries with CTRF JSON output.
- Multi-repo-aware active repository `cwd` routing, bounded multi-repo `project_diagnostics`, structured `ToolPolicyDenied` error taxonomy, and HTTP 409 `SessionBusy` prompt queueing with backoff and native Tauri `status: 0` handling.
- Bilingual `/fcode/` GEO updates (`robots.txt` AI crawler policy, `llms.txt` and `llms-full.txt` sandbox parity) and wider TR `.hero-install` layout.

### Fixes & Security Hardening

- Hardened `scripts/install.sh` and `scripts/install.ps1` checksum parsing to accept both bare and `./`-prefixed `SHA256SUMS.txt` filenames; normalized `release.yml` to emit bare filenames with deterministic Unix and Windows installer tests.
- Hardened `llamacpp` loopback probing to require HTTP 200 with a valid OpenAI `/v1/models` JSON `data` array and removed duplicate `model backend failed:` wrapping.
- Closed CWE-863 (`ask`-mode Python approval scoped strictly to live `ask` mode), CWE-693 (remote SSH/WSL Python approval exception denied), and CWE-61 (canonical active-repo containment revalidated before policy construction and `/undo`, including sibling symlink swaps).
- Preserved `SE_DACL_PROTECTED`, `SE_DACL_AUTO_INHERITED`, and present NULL DACLs in Windows AppContainer ACL grants and removed the execute bit from `\\.\NUL`.
- Added atomic multi-call checkpoint root pre-validation, remote default cwd canonicalization, `CancelGate`-wrapped `bind_invocation_cwd`, session-bound queue drains, Stop vs Send-now separation, and manual-send retry timer retirement.
- Fixed TUI welcome visuals (clean neutral path, no clipping, Obsidian Dark + Signal Red palette, non-blank opening frames) and upgraded `scripts/visuals/check-visuals.sh` anomaly gates.

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.6...v1.0.7

## [1.0.6] - 2026-12-23

### New Features

- Vertical Pack manifest v2 (`[vertical]`, `[[modes]]`, `[[ui_panels]]`) with strict validation, bounded declarative panels, safe escaped host rendering on Desktop and TUI, surgical accent theming, and `GET /api/v1/verticals`, `GET /api/v1/verticals/{id}/panels/{panel_id}`, and `POST /api/v1/sessions/{id}/vertical`.
- Per-session vertical/mode activation with validated system prompt injection, declared MCP bridge attachment, permission profiles, and vertical slash commands in Desktop, TUI, and the API.
- Native per-session notes: SQLite migration v5 `session_notes`, CLI `fcode notes list|add|delete|export`, session notes HTTP API, TUI `/note` and `/notes`, Desktop inspector Notes pane, and notes included in transcript exports.
- Detached daemon turns: prompts run in daemon-owned background tasks, optional `async: true` acknowledgement, turn status endpoint, and client-disconnect survival with journal/SSE replay on reconnect.
- Workspace-wide canonical repository mutation locks keyed by git worktree root, with bounded queued wait, `workspace_lock_busy` structured failures, cross-process advisory file locks, and crash-safe release.
- Windows Job Object (`KILL_ON_JOB_CLOSE`) assignment for external MCP and plugin child process trees.

### Bug Fixes

- Desktop daemon launch detaches on Unix and Windows so closing the window no longer interrupts active shared daemon turns; reopen re-attaches to the healthy daemon and replays journal state.
- Brand generator palette aligned with canonical ftooling tokens, website OG social preview image and `llms-full.txt` synced, and `fcode-docs` CLI topic synchronized with the real CLI help.
- Generic example vertical pack under `examples/plugins/example-vertical` proving modes, declarative panels, and the MCP bridge pipeline.

### Security & Hygiene

- Explicit `runtime_mode` is a permission ceiling for `/permission` and vertical mode profiles; panel MCP sources require trust in approval-required sessions; non-loopback HTTP binds require `FCODE_ALLOW_REMOTE_API=1` plus `FCODE_API_TOKEN` Bearer auth; panel/plugin workspaces reject the config/data directories; plugin deletion and prompt file reads harden canonical containment and `O_NOFOLLOW`.

### Documentation

- ADR 0017 (vertical packs and declarative UI panels) and ADR 0018 (detached turns and workspace mutation locks), plugin SDK and session notes documentation updates, plus security model updates for permission ceilings, panel MCP trust, remote bind opt-in, and path hardening.

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.5...v1.0.6

## [1.0.5] - 2026-12-22

### New Features

- Native Google Vertex AI dialect (`WireKind::Vertex`) with pure-Rust Google Cloud ADC/OAuth2 Bearer auth: service-account JWT exchange, authorized_user refresh token, gcloud print-access-token fallback, in-memory token caching, and global/regional endpoints.
- Shared Gemini body/response upgrades: native `functionResponse` tool parts, `thoughtSignature` round-trip across multi-turn function calls, `cachedContentTokenCount` and `thoughtsTokenCount` token usage, and `cached_input_tokens` on protocol `TokenUsage`.
- Two-step provider setup across CLI, TUI, and Desktop via shared daemon APIs: local loopback probe (Ollama, LM Studio, llama.cpp, vLLM) on top, searchable 330-provider catalog, paste-key / one-click connect, Connect & Test, and collapsible Advanced / Manual Edit for every manual control.
- Honest provider catalog metadata: `supported` and `unsupported_reason` fields, unsupported Bedrock/Azure/Vertex-Anthropic entries visibly marked in API and UI, and Vertex models filtered to Gemini-native models.
- Model-aware default `max_tokens` derived from catalog output limits (clamped 512..=65536) when not overridden per request or by `FCODE_MAX_TOKENS`.
- Per-session `max_steps`, `max_tokens`, `system_prompt_append`, `runtime_mode` (`approval-required`, `auto-accept-edits`, `auto`, `full-access`), and per-session/per-prompt `model#variant` selection across ACP and daemon HTTP APIs.
- Structured `StepCompleted` journal event plus ACP `ToolCall`/`ToolCallUpdate`/`UsageUpdate` notifications and daemon SSE events with tool arguments, duration, ok/error status, and per-step input/output/reasoning/cache-read tokens.
- Per-session external MCP client over stdio, Streamable HTTP, and HTTP+SSE: ephemeral `mcp_servers`, static `mcp.json`, headless trust policy, `mcp__<server>__<tool>` namespacing, per-server timeouts, and teardown on session end/delete/close.
- Opt-in anonymous PostHog `turn_completed` summary with aggregate token counts, step count, stop reason, duration, permission mode, surface, and masked provider (`custom` for custom providers); zero prompt/code/path/user data.
- Plugin `post_tool` middleware wiring in the dispatcher, generic bundle declarations for COMET slash commands (leading-slash names), tools, and MCP bridges, `/api/v1/commands` and `/api/v1/commands/run` parity across CLI/TUI/Desktop, and version/SHA-256 pin verification for plugin, skill, and MCP manifest installs.

### Bug Fixes

- Gemini multi-turn tool calls now use native `functionResponse` parts instead of plain user text and preserve `thoughtSignature` in journal history.
- Provider catalog no longer advertises unsupported wire dialects or non-Gemini models under the Vertex Gemini preset as connectable.
- ACP `systemPrompt` append and `_meta.system_prompt_append` now merge cleanly instead of overriding each other.

### Security & Hygiene

- Provider origin changes through connect, manage, and discover require explicit credentials and never carry stored keys or `api_key_env` across endpoints; provider and MCP HTTP transports pin SSRF-validated DNS answers.
- Untrusted static or ephemeral stdio MCP servers are rejected before spawn in `approval-required` mode; stdio children run in Unix process groups with drop-time teardown; SSE pending calls fail on stream close; MCP frames, bodies, tools, and outputs are bounded.
- Vertex ADC requires a project id for connect/test, explicit `GOOGLE_APPLICATION_CREDENTIALS` fails closed without ambient fallback, and gcloud fallback is async with a timeout.
- Plugin/skill installs reject symlinks and ignore hidden staging directories; plugin commands run with a 30s timeout, process-group kill, and bounded output.

### Documentation

- Updated provider, MCP/ACP, plugin SDK, architecture, security model, roadmap, privacy policy, and wiki for v1.0.5, with ADR 0014, ADR 0015, and ADR 0016.
- Updated `docs/PRIVACY.md` and `website/privacy.md` with the exact anonymous turn summary fields.

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.4...v1.0.5

## [1.0.4] - 2026-12-21

### New Features

- Configurable agent step budget (default 64, range 4..512) via settings, `FCODE_MAX_AGENT_STEPS`, daemon `--max-steps`, and `fcode run --max-steps`, with a graceful tool-less wrap-up summary and resumable pause.
- `TurnPaused` journal event and Desktop pause card with Continue action; TUI `/continue` command resumes with a fresh step budget.
- Typed daemon error semantics: controlled stop conditions map to clean status codes instead of HTTP 500, and errors are no longer double-wrapped.

### UX & Parity

- One structured localized error card with collapsed technical details and retry action; duplicate error emission removed.
- Settings and About layout fixes: full-width panels, single scroll container, sticky settings nav, reachable bottom cards, and no horizontal chat clipping.
- Canonical square brand mark and `fcode` / `f*ckcode` wordmark on About and onboarding; official brand assets stay theme-aware.
- Clearer sidebar and Settings navigation labels, external-link markers, static license metadata, and EN/TR copy polish.
- Stray markdown markers stripped from session and window titles.

### Bug Fixes

- Real short git commit SHA baked into every binary and About metadata; `COMMIT: dev` can no longer ship from local or release builds.
- Idempotent tool completion when a session ends mid-tool, preventing unmatched pending claims.
- Provider idle read timeout and safer cancellation path for stalled streams.
- Regenerated typed Tauri bindings for `create_worktree_at` and `open_external_url`, and removed the unused custom provider Tauri wrapper that could drop its key argument.

### Security & Hygiene

- Removed internal personal provider integrations, endpoints, environment variables, capability routes, and tests from the public source tree.
- English-only source language policy with a tested guard script wired into pre-commit and CI.
- Dependency, bindings drift, release metadata fidelity, and sitemap validation gates.
- Rust workspaces and provider manifests now agree on version 1.0.4 and publish clean metadata.

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.3...v1.0.4

## [1.0.3] - 2026-12-20

### New Features

* feat(v1.0.3): root-cause provider, desktop UX, privacy, and release polish by @furkankoykiran in https://github.com/ftooling/fcode/pull/21

### Bug Fixes

* fix(release): normalize checksum artifact names and record v1.0.2 changelog and feed by @furkankoykiran in https://github.com/ftooling/fcode/pull/19

### New Contributors

* @EarlVadim made their first contribution in https://github.com/ftooling/fcode/pull/20

### Other Changes

* Fix provider and session management in the desktop app by @EarlVadim in https://github.com/ftooling/fcode/pull/20

**Full Changelog**: https://github.com/ftooling/fcode/compare/v1.0.2...v1.0.3

## [1.0.2] - 2026-12-20

### Highlights

- Native desktop context menus, project and session hover actions, and WebView2 browser-menu lockdown.
- Git-tracked `@` file mentions with fuzzy picker, removable chips, and attached file context in Desktop and TUI.
- First-click popover placement for Model, Environment, Mode, and Repository pickers, plus a scrollable `@` mention picker.
- Top-right localized update pill with download, SHA-256 verification, and staged installer launch.
- Crisp `fcode` wordmark with an optional `f*ckcode` reveal across Desktop, TUI, docs, and the organization profile.
- Categorized release notes, release feed, and automated organization README refresh.
- Remote workspace path anchoring, session lifecycle locking, authorized workspace file APIs, EN/TR polish, and unified form styles.
