# fcode Roadmap

Status: v1.0.4 shipped. The milestones below are future work; none of them exist
today.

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
- Real short git commit SHA baked into every binary plus About metadata, and
  release metadata fidelity, bindings drift, source-language, and sitemap CI
  guards.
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

## After 1.0: platform, distribution, and remaining engine milestones

Still-future engine items:

1. **Token-level streaming**
   - incremental SSE deltas into `EngineNotification::Delta`;
   - TUI/desktop append provisional text;
   - durable final message replaces the provisional stream.

2. **External MCP tool invocation**
   - stdio client to `mcp.json` servers;
   - schema lock verification before advertising tools;
   - per-server permissions and timeouts;
   - explicit tool approval for network-capable servers.

3. **Swarm synthesis and review**
   - orchestrator reads worker results and produces a synthesis;
   - optional patch extraction from worktrees;
   - human-approved apply/merge flow;
   - no automatic merge.

4. **Durable multi-process swarm**
   - shared lock registry outside one daemon process;
   - cross-process conflict events;
   - recovery for interrupted swarm runs.

5. **Harness bridge companions**
   - publish `agy-bridge`, `codex-bridge`, and `claude-bridge` repositories;
   - signed manifests and revocation;
   - no remote code execution without a reviewed manifest.

Platform and distribution hardening:

- Windows AppContainer helper for shell execution (currently fails closed).
- macOS Seatbelt helper.
- Signed Windows installer and release provenance (SLSA-style attestations).
- Reproducible builds and SBOM.
- Larger-session pagination and compaction strategy in the TUI.
- Remote daemon mode with token auth and explicit origin policy (never default).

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
