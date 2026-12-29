# ADR-0005: External Harness Bridge MCP Architecture

- Status: Accepted for v1.2.0
- Date: 2026-12-15
- Owners: Furkan Köykıran

## Context

fcode should be usable alongside OpenCode, Claude Code, Codex, Antigravity, and
JCode rather than forcing a migration. The v1.2.0 native MCP presets cover
filesystem, git, memory, web, and diagnostics inside one workspace. They do not
delegate work to another harness.

A future integration must not copy a competitor's proprietary runtime into
fcode, must not execute an arbitrary shell command from a manifest, and must not
pretend a companion bridge is installed when it is not. It also must not widen
the approval boundary: if a bridge wants to write a file or run a command, the
fcode engine still journals the request and asks the user.

## Decision

1. A harness bridge is a normal MCP server over stdio. fcode launches it without
   a shell, with a fixed argv, inside the session workspace.
2. Every bridge publishes a `BridgeManifest` with:
   - `schema_version` (1),
   - kebab-case `name` and `version`,
   - `protocol: "fcode-harness-bridge/1"`,
   - `transport: {kind: "stdio", command, args}`,
   - capabilities `task_delegation`, `streaming_progress`, `workspace_scope`,
     `approval_forwarding`.
3. `workspace_scope` is mandatory. A bridge that cannot scope every filesystem
   or process action to the session workspace is rejected.
4. `approval_forwarding` means the bridge must surface a mutating action to
   fcode as an approval request, not that it may auto-approve. The engine's
   `ApprovalGate` remains authoritative.
5. `fcode-mcp` validates the manifest before any `mcp.json` entry is written.
   Shell metacharacters in the command, NULs, duplicate capabilities, an unknown
   protocol, or a missing workspace capability are rejected.
6. The companion repositories `agy-bridge`, `codex-bridge`, and `claude-bridge`
   are **planned**. They are listed by `fcode mcp bridges` with status `planned`
   and are never presented as bundled binaries.
7. Installation paths:
   - native preset: `fcode mcp install fcode-filesystem`
   - validated third-party bridge: `fcode mcp install --manifest ./bridge.json`
   No remote code is fetched or executed by the installer.
8. Streaming progress uses MCP notifications and is bounded; approval requests
   use the fcode engine id, not a bridge-local id.

## Consequences

- A bridge can be developed outside this repository and installed from a
  reviewed manifest.
- fcode does not need to ship another harness or a language runtime.
- A future remote registry requires a separate ADR covering signing, revocation,
  and network policy.
- The planned bridge names remain ideas in the [Roadmap](../ROADMAP.md) until
  those repositories exist and pass the same manifest validation.
