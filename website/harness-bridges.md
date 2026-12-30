---
description: "Learn how optional bridges hand a small, limited task to another coding agent while fcode keeps control of files, logs and approvals."
tagline: "Optional bridges let fcode hand a small task to another coding agent safely."
---

# Harness Bridges

fcode is a native harness, not a wrapper around another agent. A **harness
bridge** is an optional MCP server that delegates a bounded task to another
coding harness while fcode keeps the workspace scope, journal, and approval
boundary.

## Status

The bridge manifest contract and install path are operational in v1.0.10. The
three companion bridge repositories are planned and are not bundled; `fcode mcp
bridges` prints the current status:

| Bridge | Harness | Status |
|---|---|---|
| `agy-bridge` | Antigravity | planned |
| `codex-bridge` | Codex | planned |
| `claude-bridge` | Claude Code | planned |

Bridges are stdio-based MCP servers that respect the fcode journal and approval
forwarding. No bridge binary is fabricated or downloaded implicitly: they must
be staged locally or installed via `fcode mcp install --manifest`.

## Native presets (available now)

These are credential-free, workspace-scoped MCP servers inside fcode:

| Preset | Tools | Boundary |
|---|---|---|
| `fcode-filesystem` | anchored read, edit, search, policy | workspace root, schema lock |
| `fcode-git` | git status, git diff, managed worktrees | fixed git argv, no shell |
| `fcode-memory` | put/search `.fcode/memory.jsonl` | workspace-local |
| `fcode-web` | guarded HTTPS fetch | public addresses only, no redirects |
| `fcode-diagnostics` | workspace/toolchain probes | read-only, no build |
| `fcode-docs` | embedded documentation lookup | bundled docs only |

Run one directly:

```bash
fcode-mcp --preset fcode-git --root .
fcode mcp --preset fcode-filesystem
```

Install one into the daemon MCP registry:

```bash
fcode mcp install fcode-filesystem
```

## Bridge manifest

```json
{
  "schema_version": 1,
  "name": "agy-bridge",
  "version": "0.1.0",
  "protocol": "fcode-harness-bridge/1",
  "status": "installed",
  "transport": { "kind": "stdio", "command": "agy-bridge", "args": ["mcp"] },
  "capabilities": [
    "task_delegation",
    "streaming_progress",
    "workspace_scope",
    "approval_forwarding"
  ]
}
```

Validation rules:

- kebab-case name, bounded version;
- exact protocol string;
- stdio command without shell metacharacters and NUL-free argv;
- `workspace_scope` mandatory;
- no duplicate capabilities.

Install only after reviewing the manifest:

```bash
fcode mcp install --manifest ./agy-bridge.json
```

## Delegation contract

<figure class="shot">
  <picture class="dark-only">
    <source media="(max-width: 640px)" srcset="/diagrams/bridge-delegation-dark-phone.svg" width="360" height="640" />
    <img src="/diagrams/bridge-delegation-dark.svg" width="720" height="330" alt="Flow diagram: fcode sends a bounded task through a harness bridge over stdio MCP, the bridge delegates it to an external coding harness, results return, and mutating actions wait for approval in the fcode journal." loading="lazy" decoding="async" />
  </picture>
  <picture class="light-only">
    <source media="(max-width: 640px)" srcset="/diagrams/bridge-delegation-light-phone.svg" width="360" height="640" />
    <img src="/diagrams/bridge-delegation-light.svg" width="720" height="330" alt="Light-theme flow diagram: fcode sends a bounded task through a harness bridge over stdio MCP, the bridge delegates it to an external coding harness, results return, and mutating actions wait for approval in the fcode journal." loading="lazy" decoding="async" />
  </picture>
  <figcaption>fcode keeps the journal and approval boundary; the bridge only forwards the task and progress.</figcaption>
</figure>

1. fcode sends a task with the canonical workspace, model route, prompt, and a
   bounded context.
2. The bridge streams progress notifications with an fcode turn id.
3. A mutating action is forwarded as an fcode approval request. The bridge may
   not auto-approve it; it resumes only after the fcode engine journals
   `ApprovalResolved`.
4. The final result is a bounded text/artifact summary. The fcode journal remains
   the source of truth for what ran.
5. A bridge crash is a tool failure; fcode marks the turn failed and never
   re-executes an indeterminate side effect.

See [ADR-0005](https://github.com/ftooling/fcode/blob/main/docs/adr/0005-harness-bridge-mcp-architecture.md) for the decision record.
