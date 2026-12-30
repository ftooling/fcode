# Changelog

All notable changes to fcode are documented here. Release entries are generated from categorized GitHub release notes on every tag.

## [Unreleased]

### Fixes & Security Hardening

- The journal writer lock waits up to five seconds with short polls for a previous engine to release the journal during a fast restart, then refuses a live owner with an error that names what holds the journal and how to stop it (#158).
- One data folder and one config folder for every surface (#114): the daemon, CLI, TUI, Desktop app, and MCP server now agree on one data rule (Windows `%LOCALAPPDATA%\fcode`, elsewhere `$XDG_DATA_HOME/fcode` when set, else `~/.local/share/fcode`) and one config rule (the `fcode-provider` rule: `%APPDATA%\fcode`, `$XDG_CONFIG_HOME/fcode`, else `~/.config/fcode`), both with the profile suffix, so your session history no longer depends on which program started the daemon. fcode never moves or merges data: if only the old `~/.local/share/fcode` folder holds a journal it stays in use, and when both folders hold one `fcode doctor` names both and explains how to open the other: end fcode and its daemon, set `FCODE_DATA_DIR` to the other folder and start fcode again.
- On Windows, a CLI command that starts the daemon no longer keeps the caller's stdout and stderr pipes open, so pipelines such as `fcode doctor | Out-Null` reach the end of their output (#112). The daemon starts detached from the caller's input, output and process group, with its own `daemon.log`. The daemon writes `daemon.pid` next to its database only after binding its port and IPC listener, so a concurrent start cannot replace the running daemon's pid.
- Linux shell sandbox: Landlock now also refuses TCP bind/connect when network access is denied; UDP and other socket families remain uncovered.

### New Features

- ACP authentication: `fcode acp` v1/v2 initialize responses advertise a `terminal` auth method with `args: ["--setup"]` only when the client opts into terminal authentication, backed by the existing interactive provider connect flow (`fcode acp --setup`; non-TTY callers get the non-interactive `fcode providers connect` commands instead). ACP v2 implements `auth/login` and `auth/logout`, and its prompt lifecycle keeps pre-insertion rejections error responses and post-insertion authentication failures as successful `messageId` responses plus an error idle state. Without a usable model the server stays up and returns `AUTH_REQUIRED` (`-32000`) on prompts until setup completes and the client restarts the server, while a reachable keyless local model or an environment-keyed built-in provider counts as usable.
- Token-level assistant streaming: OpenAI-compatible and Ollama SSE deltas propagate through `EngineNotification::Delta` into daemon SSE `event: delta` frames, IPC `AssistantDelta` notifications, ACP `AgentMessageChunk` updates, TUI provisional bubbles, and batched Desktop rendering. Non-streaming providers degrade to a single final message without errors or duplicate text on retry. The authoritative journal reply is reconciled against the streamed text: suppression only on an exact match, the missing tail under the same per-message id for a truncated stream, and the whole reply for a divergent one. Cancelled and failed turns journal their streamed partial text before the terminal event, within the journal's event size budget, so every client reloads to what the journal records.

### Fixes & Security Hardening

- **Behaviour change: installed plugins no longer start by themselves.** On earlier releases the daemon started every plugin found in `~/.config/fcode/plugins/` even while `fcode plugins list` showed it as `off`. The CLI and the daemon now obey one shared enabled-state file, and a user plugin runs only after you explicitly enable it: run `fcode plugins enable <name>` for each plugin you want started. Plugins installed before this change are off until you run that command; `fcode plugins list` and `GET /api/v1/plugins` say so and name the command. `fcode plugins list` reads enabled state from the running daemon when one is reachable at the same URL `enable` and `disable` use, so the listing matches what a toggle changes; with no daemon it reads the file.
- **Workspace plugins are listed but not started yet.** `fcode plugins list` and `GET /api/v1/extensions` show a plugin under `<workspace>/.fcode/plugins/` as `off` with the reason `workspace plugins are not started yet; install it for the user`. Enabling a workspace plugin is refused with that reason and writes no state, `fcode plugins install --workspace` prints that same reason, and a workspace plugin never replaces a user plugin of the same name. A plugin name in the shared enabled-state file enables only the user plugin of that name; older state files with `workspace_enabled` entries stay readable and unknown keys are preserved.
- `fcode plugins list` and the daemon now run the same plugin file validation (existence, containment, symlink, size and UTF-8 checks for `vertical.system_prompt_file`) through the one shared `fcode-plugin` function, so a manifest the daemon refuses is reported broken by the CLI too; `no plugins installed` is no longer printed when only broken plugin directories exist.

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
