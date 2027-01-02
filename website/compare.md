---
description: "Architectural and workflow comparison of fcode v1.2.0 with OpenCode, Claude Code, Codex CLI, Zed Agent, and Goose, with honest trade-offs."
tagline: "How fcode v1.2.0 compares with OpenCode, Claude Code, Codex CLI, Zed Agent, and Goose."
---

# Compare

As of fcode v1.2.0, this page compares how fcode is built and how it fits a
workflow against OpenCode, Claude Code, Codex CLI, Zed Agent, and Goose. It
describes shipped behavior from the repository documentation, not roadmap
promises. Competitor columns follow the architecture table checked against
upstream documentation on 2026-12-23 in [Benchmarks](/benchmarks); upstream
products move often, so confirm current details with each vendor before you
standardize on a tool.

Measured startup and RSS numbers are not repeated here. The
[Benchmarks](/benchmarks) page carries the paired same-runner measurements,
environment, method, and caveats. The current published run was recorded on
v1.0.6, and no v1.2.0 benchmark run has been recorded yet.

## Architecture at a glance

| Tool | Runtime and surfaces | Providers | Edit safety | Multi-agent | Protocols and extensions |
|---|---|---|---|---|---|
| **fcode** | Single native Rust workspace; CLI, Ratatui TUI, Tauri v2 Desktop | 330+ catalog (`/connect`), local loopback probes, Vertex AI ADC, explicit model allowlist | `LINE#HASH` atomic anchors and checkpoints; `/undo` | Built-in `/swarm` orchestrator with planner, critic, worktrees, and file locks | CoALA SQLite/FTS5/vector memory; MCP client and server; ACP v1 and v2; Cordis plugin container; vertical packs v2 |
| **OpenCode** | TypeScript (Bun) with a Rust desktop client; TUI, Desktop, CLI, IDE/ACP | `models.dev` catalog (`/connect`), local Ollama, LM Studio, vLLM, Vertex AI ADC | File read/edit with diff review | Build and plan agents plus subagents | `AGENTS.md`, LSP, MCP, ACP v1 |
| **Claude Code** | Native binary installed through npm, with no Node runtime; CLI, IDE extensions, Desktop app | Anthropic, Bedrock, Vertex AI through ADC, Foundry | String replacement with rewind checkpoints | Subagents and Agent Teams | `CLAUDE.md`, MCP, Agent SDK; ACP through an external adapter |
| **Codex CLI** | Rust native binary with an npm wrapper; CLI, Desktop app, IDE extension | OpenAI, Vertex AI through ADC, Bedrock, custom Responses providers, local Ollama and LM Studio | Patch application, git diff, and sandboxing | Subagents plus cloud and local threads | `AGENTS.md`, MCP; ACP through an external adapter |
| **Zed Agent** | Native Rust editor; built into the Zed IDE | Zed, bring-your-own-key, and local providers | Editor buffer edits with review | Agent threads in the editor | Zed context, ACP, MCP |
| **Goose** | Rust core with an Electron desktop app; CLI, Desktop, ACP server | 85+ providers including Vertex AI, local Ollama, and in-process local models | Approval modes and tool permissions | Subagents and recipes | `.goosehints`, MCP-native integration, ACP |

## Where fcode takes a different path

### One local daemon and shared journal

fcode keeps one loopback daemon and one SQLite journal behind the CLI, Ratatui
TUI, Tauri v2 desktop app, and MCP server. A session started in the terminal can
continue in the desktop app, and detached turns keep running in the daemon when a
client disconnects, with journal and SSE replay on reconnect. The daemon listens
on loopback with strict host and origin checks; non-loopback binds require both
`FCODE_ALLOW_REMOTE_API=1` and a non-empty `FCODE_API_TOKEN`. This is a
local-first design with no cross-machine journal sync and no hosted team control
plane.

### Fail-closed gates and an OS sandbox

fcode treats model output, provider responses, repository content, MCP tool
schemas, fetched web pages, plugin manifests, and natural-language automation
plans as untrusted. The model does not choose paths, commands, or models freely:
every side effect passes through a daemon-side gate that fails closed.

- Path policy canonicalizes targets, rejects traversal and symlink escapes, and
  enforces built-in hard denies for credential stores, key material, `.env*`,
  `.git`, and `.fcode`. The built-in policy explicitly permits `.env.example`,
  `.env.sample`, and `.env.template` templates while real `.env*` secret files
  stay blocked. A repository can tighten the boundary with
  `.fcode/policy.toml` write allowlists and hard deny rules, but cannot widen it.
- Shell commands must be bare allowlisted names, run with a sanitized
  environment and a 180 second timeout, and execute through the OS sandbox:
  Landlock on Linux, Seatbelt on macOS, and AppContainer on Windows. Missing
  helpers or sandbox setup failures exit 126 instead of running unsandboxed.
- Web fetch tools require HTTPS, block private, loopback, link-local, and
  metadata hosts, pin DNS answers to the validated address, and reject redirects
  in the MCP fetch path. MCP remote endpoints pass the same validation, frames
  and bodies are bounded, and untrusted stdio servers are rejected before spawn
  in `approval-required` sessions.
- Every provider has an explicit model list checked again before every request,
  and there is no silent fallback to another route: a route change is a visible
  event or an error.

The [Security Model](./security.md) lists the boundaries and residual risks in
full. Remote WSL and SSH sessions have no OS sandbox yet, Linux Landlock network
rules cover TCP only, and allowlisted build tools can still run project-defined
build scripts, so untrusted repositories should still run in a VM or container.

### Anchored edits, reviewable worktrees, and built-in swarm

fcode's edit path uses `LINE#HASH` anchors, so an edit is refused when the
referenced line changed since it was read, and `/undo` restores the previous
state. A single-session `fcode --worktree` run works in a managed git worktree,
exposes the diff for review, and applies the exact reviewed bytes only after
explicit approval bound to the reviewed digest.

For parallel work, `/swarm` builds a plan, lets a critic question it, then
splits work across workers with repository-relative file claims. Workers can use
separate git worktrees; conflicting claims fail the challenger and emit a
visible event instead of being silently merged. Worktrees are retained, never
auto-merged, and dirty worktrees are not force-removed.

### MCP, ACP, plugins, and vertical packs

fcode speaks MCP as both client and server. The stdio MCP server uses SHA-256
locked tool schemas, and the external client supports stdio, Streamable HTTP,
and HTTP+SSE with per-server timeouts and output bounds. ACP v1 and v2 are
implemented over stdio, including terminal sign-in setup through
`fcode acp --setup`, structured tool call and usage updates, and journal
reconciliation for streamed text.

Plugins run in the Cordis dependency injection container with a capability
manifest: undeclared or ungranted capabilities fail closed, middlewares can only
tighten a decision, and installed plugins stay off until you run
`fcode plugins enable <id>`. Vertical packs v2 add validated modes, prompts, and
declarative JSON panels rendered as escaped text by the host; no plugin HTML,
CSS, or JavaScript executes.

Harness bridges are an optional MCP delegation contract for handing a bounded
task to another harness. fcode validates `workspace_scope` and capabilities in
the bridge manifest at install time and stores a standard stdio MCP server
entry; tool calls forward the tool name and JSON arguments, and runtime
enforcement belongs to the bridge process. The three companion bridge
repositories (`agy-bridge`, `codex-bridge`, and `claude-bridge`) are planned and
not bundled in v1.2.0; the manifest and
install path exist, and the six native MCP presets work today. See
[Harness Bridges](./harness-bridges.md) and [Extensions](./extensions.md).

## Honest trade-offs

- **Age and ecosystem.** fcode's first public release was v1.0.0 on 2026-12-18,
  and v1.1.0 followed on 2026-12-30. It is newer than the other tools here, so
  expect a smaller third-party ecosystem and fewer long-lived integrations.
- **License.** fcode is licensed under AGPL-3.0-or-later. If your organization
  cannot adopt a copyleft license, another tool in this comparison may fit
  better.
- **Maintenance.** ftooling is maintained by Furkan Köykıran solo with a few
  outside contributors. There is no large vendor support organization behind
  fcode.
- **Local-first scope.** fcode focuses on a local-first daemon, OS sandboxing,
  and vertical packs rather than a cloud-managed team SaaS control plane. It has
  no cross-machine journal sync and no hosted team dashboard. Codex CLI lists
  cloud and local threads in the comparison table; if you need a hosted
  service or managed procurement, verify each vendor's current offering.
- **Platform boundaries.** Remote WSL and SSH sessions have no OS sandbox yet,
  Linux Landlock network rules cover TCP only, and fcode release artifacts are
  currently unsigned while SignPath production Authenticode signing waits for the
  HSM release certificate. See the [Security Model](./security.md).
- **Delegation bridges.** Companion harness bridge repositories are planned, not
  bundled in v1.2.0. You can install a reviewed third-party manifest today, but
  there is no prebuilt bridge shipped by fcode.

## Workflow fit

- **Choose fcode** for a native Rust tool with a local daemon, one session across
  terminal and desktop, fail-closed OS sandboxing, hash-anchored edits, and
  vertical workbench packs.
- **Choose OpenCode** for a TypeScript and Bun stack with TUI, desktop, CLI, and
  IDE/ACP surfaces and a `models.dev` catalog.
- **Choose Claude Code** if you are already on Anthropic models or Bedrock,
  Vertex AI, or Foundry and want subagents and Agent Teams.
- **Choose Codex CLI** if you are already on OpenAI or want its patch, git diff,
  and sandbox flow with cloud and local threads.
- **Choose Zed Agent** if you want the agent inside the Zed editor with editor
  buffer review and ACP.
- **Choose Goose** if you want an MCP-native CLI and desktop with recipes and
  approval modes.

Related pages: [Getting Started](./getting-started.md),
[Security Model](./security.md), [Open Standards](./standards.md), and
[Benchmarks](/benchmarks).
