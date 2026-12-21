# MCP and ACP

Status: v1.0.4.

---

## 1. MCP server (`fcode mcp serve`)

`crates/fcode-mcp` is a real MCP `2026-07-28` server over stdio, backed by the
same `fcode-tools` policy engine as the daemon.

### Tools

| Tool | Purpose |
|---|---|
| `read` | read a file with `LINE#HASH` anchors |
| `edit` | atomic anchored replace/delete/insert |
| `search` | gitignore-aware path/content search |
| `policy` | report workspace boundaries |
| `tool_search` | session-local deferred tool discovery |
| `worktree_create` / `worktree_list` / `worktree_remove` | managed worktrees |
| `git_status` / `git_diff` | fixed, read-only git commands |
| `memory_put` / `memory_search` | workspace-local CoALA memory |
| `web_fetch` | SSRF-guarded public HTTPS fetch |
| `diagnostics` | workspace and toolchain probes |

### Security

- Tool schemas are SHA-256 locked in `schema-lock.json`; the embedded lock is
  validated at build/test time.
- Deferred tools unlock per MCP session, not globally.
- Every path is canonicalized and confined to the workspace root.
- Reads are policy-gated; writes are disabled in read-only mode.
- OAuth resource metadata is HTTPS, same-origin, and private/IMDS addresses are
  rejected (`ssrf.rs`).
- The stdio server never writes protocol noise to stdout.

### Native presets

Six credential-free, workspace-scoped presets are available over stdio, the
in-process `DuplexStream`, and `fcode mcp --preset <name>`:

| Preset | Tools |
|---|---|
| `fcode-filesystem` | read, edit, search, policy, tool_search |
| `fcode-git` | git status/diff, policy, worktrees |
| `fcode-memory` | memory put/search, policy |
| `fcode-web` | guarded HTTPS fetch, policy |
| `fcode-diagnostics` | diagnostics, policy |
| `fcode-docs` | documentation lookup, policy |

The subset is validated against the full SHA-256 schema lock. `fcode mcp presets`
lists them and `fcode mcp install fcode-git` writes the mcp.json entry.

### Harness bridges

`fcode mcp bridges` lists the planned `agy-bridge`, `codex-bridge`, and
`claude-bridge` companion repositories with status `planned`; they are not
bundled. A reviewed third-party manifest can be installed with
`fcode mcp install --manifest ./bridge.json`. See
[HARNESS_BRIDGES.md](HARNESS_BRIDGES.md) and ADR-0005.

### Manage servers

```bash
fcode mcp list
fcode mcp add local-tools --command /usr/local/bin/my-mcp --scope global
fcode mcp add project-tools --command ./bin/mcp --scope project --project ~/repo
fcode mcp toggle local-tools
fcode mcp inspect local-tools
fcode mcp remove local-tools
```

Configuration: `~/.local/share/fcode/mcp.json`.

```json
{
  "servers": [
    {
      "name": "project-tools",
      "command": "./bin/mcp",
      "scope": "project",
      "project": "/home/user/repo",
      "enabled": true
    }
  ]
}
```

Global servers are available to every workspace; project-scoped servers are
intended only for the declared project path. The desktop MCP panel edits the same
store through `/api/v1/mcp`.

### Runtime boundary

v1.0.4 ships the MCP **server**, native presets, schema lock, SSRF guard, bridge
contract, and management surface. The daemon's default agent tool loop still uses
the native `fcode-tools` set. External MCP tool invocation from inside a provider
turn is not shipped. See `docs/ROADMAP.md`.

---

## 2. ACP server (`fcode acp`)

`crates/fcode-acp` implements ACP v1 and v2 over stdio.

```bash
fcode acp --protocol 1
fcode acp --protocol 2
```

### Engine executor

`EngineAcpExecutor` maps each ACP session to a real fcode session:

- canonical workspace from `NewSessionRequest`;
- per-session id map;
- one foreground turn at a time;
- cooperative `CancelToken` watcher calls `SessionEngine::cancel_turn`;
- real provider + tool loop, journaled in `fcode-acp.sqlite3`.

There is no echo executor on the product path. Test fixtures remain in the
protocol test suite only.

### Protocol behavior

- Version negotiation rejects mismatches explicitly.
- A busy session returns a protocol error, not a queue.
- Cancellation returns the user message id and a cancelled/idle terminal state.
- Close releases the session; a later prompt is rejected.
- Streamed agent text is emitted as chunks; tool execution stays inside the
  engine.

### Editor configuration

Point the editor's ACP client at:

```text
command: fcode
args: ["acp", "--protocol", "1"]
```

The desktop application does not depend on ACP; it uses HTTP/SSE directly.

---

## 3. Choosing a transport

| Need | Use |
|---|---|
| Editor integration | ACP |
| Repository tools in another agent | MCP stdio |
| fcode TUI/desktop | loopback HTTP + SSE |
| Scripted automation | `fcode run --json` |
| Multi-agent orchestration | `fcode swarm` / `/swarm` |
