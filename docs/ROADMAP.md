# fcode Roadmap

Status: latest release is v1.1.0 ([Releases](https://github.com/ftooling/fcode/releases)). The milestones below are upcoming work.

---

## v1.1.0: shipped

Milestone: [v1.1.0](https://github.com/ftooling/fcode/milestone/3)

Done (merged):

- Token-level assistant streaming for OpenAI-compatible and Ollama providers, through daemon SSE, IPC, ACP, TUI, and Desktop ([#86](https://github.com/ftooling/fcode/pull/86)).
- Repository-scoped policy rules and hard deny paths ([#90](https://github.com/ftooling/fcode/pull/90), closes [#60](https://github.com/ftooling/fcode/issues/60)).
- Optional post-edit LSP diagnostics ([#92](https://github.com/ftooling/fcode/pull/92)).
- `--worktree` single-session isolation and the SIGKILL/WAL lock test ([#89](https://github.com/ftooling/fcode/pull/89), [#65](https://github.com/ftooling/fcode/issues/65)).
- Rich tray popover, live session rows, ask notifications, and tray notices while the window is hidden ([#91](https://github.com/ftooling/fcode/pull/91), [#144](https://github.com/ftooling/fcode/pull/144)).
- One data folder and one config folder for every surface ([#136](https://github.com/ftooling/fcode/pull/136), [#114](https://github.com/ftooling/fcode/issues/114)).
- Windows daemon start detached from caller pipes ([#134](https://github.com/ftooling/fcode/pull/134), [#112](https://github.com/ftooling/fcode/issues/112)).
- Shared plugin manifest validation and explicit plugin enable state ([#131](https://github.com/ftooling/fcode/pull/131), [#111](https://github.com/ftooling/fcode/issues/111)).
- `--help` in every command group and closest-command hints ([#133](https://github.com/ftooling/fcode/pull/133), [#113](https://github.com/ftooling/fcode/issues/113)).
- Environment-swap regression test during remote repository validation ([#137](https://github.com/ftooling/fcode/pull/137), [#73](https://github.com/ftooling/fcode/issues/73)).
- Desktop crate formatting, lint, and test CI ([#142](https://github.com/ftooling/fcode/pull/142), [#97](https://github.com/ftooling/fcode/issues/97)).
- Real product pictures and per-page descriptions and preview images ([#135](https://github.com/ftooling/fcode/pull/135), [#132](https://github.com/ftooling/fcode/pull/132), [#155](https://github.com/ftooling/fcode/pull/155), [#128](https://github.com/ftooling/fcode/issues/128), [#127](https://github.com/ftooling/fcode/issues/127)).
- ACP terminal sign-in ([#154](https://github.com/ftooling/fcode/pull/154)).
- npm, Homebrew, and Scoop install paths ([#146](https://github.com/ftooling/fcode/pull/146), [#153](https://github.com/ftooling/fcode/pull/153)).
- Fast restart waits for a dying journal owner ([#159](https://github.com/ftooling/fcode/pull/159), [#158](https://github.com/ftooling/fcode/issues/158)).

Open:

- Website pages show the product with real pictures ([#163](https://github.com/ftooling/fcode/issues/163), [PR #165](https://github.com/ftooling/fcode/pull/165)).
- Amazon Bedrock row overlaps the Anthropic row in Connect a provider ([#166](https://github.com/ftooling/fcode/issues/166)).

## v1.2.0: next

Milestone: [v1.2.0](https://github.com/ftooling/fcode/milestone/2)

- Follow a project's `AGENTS.md` without granting permissions ([#118](https://github.com/ftooling/fcode/issues/118)).
- Let the agent load enabled installed skills ([#119](https://github.com/ftooling/fcode/issues/119)).
- Keep long sessions inside the model context window ([#120](https://github.com/ftooling/fcode/issues/120)).
- Start sessions without waiting for offline MCP servers, use cached tool lists, and cover offline startup, reconnect, and disabled tools with mocked daemon tests ([#64](https://github.com/ftooling/fcode/issues/64)).
- Review and edit the handoff summary before the new session starts, plus a CLI command, parent link, pre-compaction hint, and tests ([#62](https://github.com/ftooling/fcode/issues/62)).
- Set spend caps in CLI, TUI, and Desktop, with a typed budget error and a soft warning before the hard stop ([#63](https://github.com/ftooling/fcode/issues/63)).
- Install a plugin's programs together with the plugin ([#115](https://github.com/ftooling/fcode/issues/115)).
- Import sessions from other coding agents ([#121](https://github.com/ftooling/fcode/issues/121)).
- Sign in to remote MCP servers with OAuth ([#124](https://github.com/ftooling/fcode/issues/124)).
- Ask to widen file access when the OS sandbox denies a command ([#61](https://github.com/ftooling/fcode/issues/61)).
- Repair common problems with `fcode doctor --fix` ([#122](https://github.com/ftooling/fcode/issues/122)).
- `.deb` and AppImage packages for Linux ([#123](https://github.com/ftooling/fcode/issues/123)).
- Publish WinGet submission and AUR package ([#66](https://github.com/ftooling/fcode/issues/66)).
- crates.io OIDC Trusted Publishing, MCP Registry `server.json`, and Zed ACP check ([#67](https://github.com/ftooling/fcode/issues/67)).

---

## v1.3.0: later

Milestone: [v1.3.0](https://github.com/ftooling/fcode/milestone/4)

- Pair another device with your own daemon, off by default and end-to-end encrypted ([#125](https://github.com/ftooling/fcode/issues/125)).
- Web client for paired devices ([#126](https://github.com/ftooling/fcode/issues/126)).

---

## v1.0.7: shipped

- Native OS shell sandboxing across all three platforms (ADR-0019): Linux
  Landlock (filesystem confinement), macOS Seatbelt SBPL, and Windows
  per-workspace AppContainer with kill-on-close Job Objects and CI escape tests.
- Isolated `dev` / `rc` / `stable` profiles (`FCODE_PROFILE`, `--profile`).
- Background SHA-256 verified update download, restore state persistence, and
  multi-window desktop sessions.
- Zero-Python Rust black-box eval harness (`crates/fcode-eval`, CTRF JSON).
- Hardened installers (`install.sh` / `install.ps1`) with bare `SHA256SUMS.txt`
  verification and strict local loopback probing (`ollama`, `lmstudio`,
  `llamacpp`, `vllm`).
- Localized EN/TR What's New dialog and contextual scrubbed GitHub bug reports.

---

## v1.0.6: shipped

- Vertical Pack manifest v2 (`[vertical]`, `[[modes]]`, `[[ui_panels]]`) with
  strict validation, bounded schema_version=1 declarative panels, escaped host
  rendering on Desktop and TUI, surgical accent theming, and per-session
  activation across CLI, TUI, Desktop, and API.
- Canonical repository mutation locks with bounded queueing, structured
  `workspace_lock_busy` errors, SIGKILL-safe advisory release, and Windows Job
  Object child-tree teardown for external MCP and plugin processes.
- Vertical MCP bridges inherit the canonical session workspace `cwd`;
  SignPath Foundation test-signing CI is active pending the HSM release
  certificate.

---

## v1.0.5: shipped

- Honest 330-provider catalog with supported/unsupported wire metadata, 25
  presets including `google-vertex`, and local Ollama/LM Studio/llama.cpp/vLLM
  detection.
- Two-step provider setup (pick provider, paste key or 1-click local/ADC,
  Connect & Test) with Collapsible Advanced / Manual Edit parity across CLI,
  TUI, and Desktop via shared daemon APIs.
- Enriched opt-in anonymous PostHog `turn_completed` metrics (aggregate tokens,
  steps, stop reason, duration, permission mode, surface, masked provider) with
  zero PII.
- Plugin `post_tool` hook wiring, generic bundle manifests registering slash
  commands/tools/MCP declarations across CLI/TUI/Desktop, and version/SHA-256
  install pin verification. No `fmath` or `fsecurity` code is bundled.

---

## v1.0.4: shipped

- Configurable agent step budget (default 64, range 4..512, settings, env,
  daemon and CLI flags) with a graceful tool-less wrap-up summary and a
  resumable `TurnPaused` / `max_steps_reached` pause card plus Continue action
  in Desktop and `/continue` in TUI.
- Typed daemon error semantics: backed errors map to 502/429/504/400/409
  instead of 500, error prefixes are no longer double-wrapped, and Desktop
  renders one structured localized error card with collapsed technical details.
- Project-wide Settings/About layout fixes: no nested 68vh modal scroller,
  full-width panels, reachable bottom cards, and no horizontal chat overflow.
- Canonical square brand mark and `fcode` / `f*ckcode` wordmark on About and
  onboarding, with no text-letter logo fallback.
- English-only source language policy with a tested guard; Russian comments
  removed from source, tests, and docs.

---

## v1.0.3: shipped

- Provider lifecycle root-cause fixes: corrupt or empty custom provider records
  no longer abort reload, stale entries can be deleted, readiness accounts for
  inline keys, key pools, and `secrets.env`, and wire-specific `/models`
  discovery uses the right auth headers.
- OpenCode config import understands nested `settings.baseURL`/`apiKey`,
  object-shaped models, and `env` arrays, and reloads the backend after apply.
- Desktop Settings/Automations navigation, spacing rhythm, Privacy & Telemetry
  panel, About panel with Copy System Info, safe Markdown release notes modal,
  external URL opener, provider deletion, stable hover grid, body-level portal
  menus, richer remote explorer, branch/repository picker, reasoning popover,
  and Tauri-backed clone/worktree flows.
- Shared display-path normalization across Desktop, TUI, daemon, and CLI;
  `fcode doctor --redact`; git branch list/switch APIs routed to local, WSL,
  and SSH environments.
- Strict anonymous telemetry boundary: allowed structured events only, strict
  property filtering, separate crash-report opt-in, scrubbing, OTLP separation,
  and `DO_NOT_TRACK=1` / `FCODE_TELEMETRY=0` overrides.
- Repository hygiene and GitHub Free-Tier automation: issue forms, path
  labeler, safe `/assign`, categorized release notes with tests, gitleaks in
  CI and local hooks, generic path/secret guards, umbrella org profile, and
  privacy documentation.

---

## v1.0.2: shipped

- Prompt-derived session titles with background model refinement, manual rename
  precedence, `SessionRenamed` provenance journal events, and rename across CLI,
  TUI, and Desktop.
- Desktop parity for Models, MCP raw configuration, Plugins/Skills separation,
  Memory actions, Settings/Automations/Palette localization, and session search.
- Native desktop context menus for projects, sessions, messages, selections,
  and text fields; WebView2 browser-menu lockdown; project/session hover actions;
  and a non-destructive workspace-list removal flow.
- Git-tracked `@` file mentions with fuzzy matching, highlighted paths, chips,
  and attached file context in the Desktop composer and TUI picker.
- Central `shared/brand-copy.json` wordmark contract (`fcode`/`f*ckcode`,
  `ftooling`/`f*cktooling`) with zero-shift hover/click reveal across Desktop,
  TUI, docs site, and org profile.
- Remote WSL/SSH path anchoring for `.`/`./` across tools, navigation sync from
  every shell page, localized session/env badges, unified typography, and modern
  form controls.
- Automated organization README refresh, categorized release notes, changelog
  and release-feed generation, and repository hygiene gates for em-dashes and
  AI-slop phrasing.
- Multi-competitor neutral CI benchmarks across Ubuntu and Windows, website
  Playwright E2E wired into local CI, and bounded Cargo build-artifact pruning.

---

## v1.0.1: shipped

- Compact Desktop redesign, collapsible project tree, drawer inspector, two-tier
  composer, dark/light/system themes, real engine approval card.
- Full-screen TUI with unified half-block mascot, fast crimson/neutral wordmark
  beat, working scanner, hidden-when-idle swarm pane, searchable `/help`, 31
  parity commands, bounded event channel, and individual reasoning cycling.
- Engine-hosted interactive approvals: journaled request, HTTP/IPC resolve,
  Allow once / Allow session / Deny, restart denial for orphaned requests.
- Five native MCP presets and the External Harness Bridge manifest contract
  (ADR-0005). `agy-bridge`, `codex-bridge`, and `claude-bridge` are planned
  companion repositories, not bundled.
- Cordis plugin runtime in `crates/fcode-plugin`: DI container, capability
  manifest, capability-scoped host APIs, and fail-closed sandbox integration.
- Natural-language automation planner with canonical `cwd` validation inside
  approved workspace roots and explicit approval before registration or execution.
- Multi-key credential redaction across all configured providers and config
  isolation outside `workspace/.fcode/`.
- Local SQLite `TelemetryStore`, `/usage` reporting, and opt-in OTLP export
  (disabled by default; prompt capture remains opt-in).
- `crates/fcode-bench` with Hermes Harness-Bench `7/7 (100.0%)` and the verified
  `benchmarks/results.json` baseline.
- Branded installer with a corrected User PATH tokenizer for beginning, middle,
  and end positions.
- Independent same-machine opencode benchmark, Playwright geometry/functional
  suite, WebView2 live approval E2E, ConPTY smoke.
- Linux Landlock fix for `/dev/null` and read-only git/toolchain config.

---

## Ideas, not planned yet

- Swarm synthesis and review: orchestrator reads worker results and produces a
  synthesis, with optional patch extraction from worktrees and a human-approved
  apply/merge flow; no automatic merge.
- Durable multi-process swarm: shared lock registry outside one daemon process,
  cross-process conflict events, and recovery for interrupted runs.
- Harness bridge companions: publish `agy-bridge`, `codex-bridge`, and
  `claude-bridge` repositories with signed manifests and revocation; no remote
  code execution without a reviewed manifest.
- Desktop terminal sandboxing on Windows and macOS.
- Release provenance (SLSA-style attestations).
- Reproducible builds and SBOM.
- Pagination for very large sessions in the TUI.
- Dedicated ACLs for Windows named pipes.

---

## Explicit non-goals

- Auto-merging generated code to a protected branch.
- A hosted multi-tenant control plane.
- Python/LiteLLM runtime dependencies.
- Silent provider fallback.
- Claiming model parity without live evidence.
- Fabricated competitor benchmarks or fake bridge binaries.

---

## How roadmap work is accepted

Every milestone must include:

1. a failing test or a live reproduction;
2. the smallest correct change;
3. `just ci` green;
4. a clean-context reviewer;
5. documentation updated to match the shipped behavior.
