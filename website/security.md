---
description: "Read the rules that keep fcode safe: model allowlists, restricted commands and files, network checks, permissions and a code signing policy; v1.2.0 unsigned."
tagline: "Isolated commands, permissions, allowlists and a code signing policy; v1.2.0 is unsigned."
---

# Security Model

This page describes boundaries that exist in the code of v1.2.0: not
aspirational controls. The full contract lives in
[`docs/SECURITY_MODEL.md`](https://github.com/ftooling/fcode/blob/main/docs/SECURITY_MODEL.md).

## Code signing policy

- **Roles:** maintainers own source, release workflow, and signing approvals; GitHub Actions builds tagged release artifacts; SignPath Foundation reviews and approves code signing.
- **Pipeline:** `.github/workflows/release.yml` builds release artifacts on tagged commits with pinned actions, least-privilege permissions, and published `SHA256SUMS.txt` checksums.
- **Status:** SignPath Foundation has approved fcode for free code signing through [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/). Test-signing CI (`.github/workflows/signpath-test.yml`, `workflow_dispatch` only) is active with the self-signed test certificate. Production Authenticode signing turns on once the SignPath HSM release certificate is issued and the `SIGNPATH_RELEASE_ENABLED` release variable is enabled. v1.2.0 release artifacts are unsigned and verified with SHA-256 checksums (`SHA256SUMS.txt`).
- **Privacy:** [https://ftooling.dev/fcode/privacy](https://ftooling.dev/fcode/privacy).

## Trust boundaries

```text
untrusted:    model output, provider responses, repository content,
              MCP tool schemas, fetched web pages, plugin manifests,
              natural-language automation plans
semi-trusted: local user, editor/ACP client, desktop webview
trusted:      daemon process, journal, built-in allowlist, policy root
```

The model is **not** trusted to choose paths, commands, or models freely. Every
side effect passes through a daemon-side gate. Path policy, shell allowlist and
sandbox, SSRF checks, plugin capability checks, and automation planning all fail
closed: a denied resolution or missing capability stops the operation rather than
falling back to a weaker path.

<figure class="shot">
  <picture class="dark-only">
    <source media="(max-width: 640px)" srcset="/diagrams/tool-call-path-dark-phone.svg" width="360" height="754" />
    <img src="/diagrams/tool-call-path-dark.svg" alt="Diagram titled Five steps of every tool call: five steps on the left: write-ahead claim, approval (ask mode), role, mode and plugins, policy and sandbox, and journal outcome; with notes on the right for plan and deny, fail closed, and recovery. Model output is untrusted; what cannot be checked is refused." width="1120" height="760" loading="eager" decoding="async" />
  </picture>
  <picture class="light-only">
    <source media="(max-width: 640px)" srcset="/diagrams/tool-call-path-light-phone.svg" width="360" height="754" />
    <img src="/diagrams/tool-call-path-light.svg" alt="Light-theme diagram titled Five steps of every tool call: five steps on the left: write-ahead claim, approval (ask mode), role, mode and plugins, policy and sandbox, and journal outcome; with notes on the right for plan and deny, fail closed, and recovery. Model output is untrusted; what cannot be checked is refused." width="1120" height="760" loading="eager" decoding="async" />
  </picture>
  <figcaption>The request is journaled first; user denials stop before dispatch, plan denials come from the dispatcher, sandbox setup failure exits 126 without running the command, and interrupted requests close indeterminate and are never re-executed.</figcaption>
</figure>

## Credentials

- Keys come from environment variables (a preset's variable such as
  `OPENAI_API_KEY` or `ANTHROPIC_API_KEY`, or a custom provider's env name).
- `ApiKey` has a redacted `Debug` and no serialization.
- Provider HTTP errors withhold the response body, so an upstream cannot echo a
  credential into logs.
- Shell child processes get a sanitized environment: variables containing
  `API_KEY`, `TOKEN`, `SECRET`, `PASSWORD`, `CREDENTIAL`, `SSH_AUTH_SOCK`, or
  `OPENCODE*` are removed.
- `~/.config/fcode/secrets.env` is operator-owned mode `600`; the daemon reads
  it only as an operator-owned credential lookup for configured env-var names
  (never from a workspace, and it is never committed). `DO_NOT_TRACK=1` and
  `FCODE_TELEMETRY=0` disable diagnostics egress globally.
- Multi-key isolation: every configured provider key is tracked as a secret and
  redacted across logs, errors, journal excerpts, telemetry, and plugin output,
  not only the key for the active route.
- Provider, plugin, and automation configuration is isolated in fcode's
  data/config directories outside `workspace/.fcode/`; repository files cannot
  inject host configuration or read keys.

## Model allowlist

- Every provider carries an explicit model list; the policy is built at config
  load and checked again before every request.
- A denied model produces `ModelNotAllowed` before an HTTP request is built.
- A custom provider cannot use a built-in provider name and must declare its own
  explicit model list.
- Presets register only with your own credential (or on loopback) and are
  editable defaults, never a security boundary. `FCODE_DISABLE_PRESETS=1` turns
  them off.
- No silent fallback: a route change is an explicit `RouteChanged` event or a
  user-visible error.

## Cordis plugin capability sandbox

Plugins run inside the `crates/fcode-plugin` Cordis dependency injection
container:

- Each plugin declares a capability manifest; only manifest-declared and
  host-granted capabilities are injected.
- Undeclared or ungranted capability access fails closed.
- Plugin tools and hooks still pass the workspace path policy, shell boundary,
  SSRF guard, session permission mode, and approval gate.
- Plugin configuration and state live outside `workspace/.fcode/`; provider keys
  are never injected into plugin context and remain redacted.

## Natural-language automations

Natural-language automation requests are planned into an explicit job spec before
anything is registered:

- The planner resolves and displays the proposed `cwd`; it must be an existing,
  canonical directory inside an approved workspace root. Traversal, symlink
  escapes, and canonicalization failures fail closed.
- Registering, updating, or enabling an automation requires explicit user
  approval; planning never silently schedules or executes work.
- Scheduled runs still use the session permission mode and approval gate, and
  malformed schedules or corrupt automation files fail closed.

## Filesystem policy

Every tool invocation carries the canonical session workspace. The dispatcher:

1. builds a `Policy` for that root;
2. resolves the target with `canonicalize` for existing paths: a denial fails
   closed instead of falling back to an unresolved lexical path;
3. lexically normalizes `..` against the root and rejects any traversal that
   would leave it;
4. rejects broken symlinks and symlink targets outside the root;
5. performs the operation only after authorization.

Writes are atomic and preserve CRLF. Tool output is bounded. Session workspaces
must exist and be canonically resolvable. Remote WSL/SSH sessions keep the
target POSIX workspace in the journal and route `run_command`, `git_*`,
`read_file`, `search`, `list_dir`, and `glob_files` through the bound target
environment with shell-quoted arguments and path clamping to that workspace.

Regression tests cover `newdir/../../outside.txt` where `newdir` does not exist,
absolute and relative traversal, symlink escapes, broken symlinks used as write
escapes, and writes-disabled mode.

## Session permission modes

Each session carries one of four modes, held in `PermissionRegistry` and read or
written through `GET`/`POST /api/v1/sessions/{id}/permission`. The dispatcher
checks the mode after the swarm-role check and before it resolves any tool:

| Mode | Read tools | `edit_file` / `write_file` | `run_command` / `project_diagnostics` |
|---|---|---|---|
| `ask` | allowed | **interactive approval** | **interactive approval** |
| `plan` | allowed | denied | denied |
| `auto-edit` | allowed | allowed | allowed |
| `swarm-auto` | allowed | allowed | allowed |

- The read tools are `read_file`, `search`, `web_fetch`, `docs_lookup`.
- A session with no recorded mode defaults to `auto-edit`, so a daemon upgrade
  never silently locks an in-flight workflow.
- The API accepts `auto` / `auto_edit` for `auto-edit` and `swarm` /
  `swarm_auto` for `swarm-auto`; anything else fails with
  ``unknown permission mode `<value>` ``.
- In `ask` mode the engine journals `ApprovalRequested` with the exact arguments
  and waits for Allow once / Allow session / Deny. Deny journals a failed tool
  completion and never calls the dispatcher. `plan` denials remain visible tool
  errors the model can see; the turn continues.
- The swarm read-only role check runs **first**, so a planner or critic session
  marked read-only cannot write even if its mode is `auto-edit`.

::: info Approval engine boundary
`ask` is a real per-tool round trip: the engine journals `ApprovalRequested`,
the session becomes `awaiting_approval`, and dispatch happens only after
`ApprovalResolved`. HTTP and IPC resolve by id. Daemon restart durably denies
orphaned requests. The permission mode and the approval are not a replacement for
the sandbox; both still apply.
:::

## Shell

`run_command` is deliberately restricted:

- the program must be a **bare allowlisted name** (`cargo`, `rustc`, `git`,
  `gh`, `just`, `make`, `pnpm`, `npm`, `ls`, `cat`, `grep`, `rg`, `od`, `wc`, `diff`,
  …);
- absolute paths and workspace binaries are rejected;
- direct interpreters (`bash`, `sh`, `cmd`, `powershell`, `python`, `node`,
  `perl`, `ruby`, `php`) and network fetchers (`curl`, `wget`) are denied by
  default;
- `FCODE_SHELL_ALLOWLIST` extends the list explicitly (comma separated);
- destructive patterns are rejected;
- a hard 180-second timeout with `kill_on_drop`;
- the child environment is sanitized;
- local shell commands run through the `fcode-daemon sandbox-exec` helper:
  - on Linux, Landlock restricts writes to the workspace and read-only system
    roots;
  - on macOS, a Seatbelt SBPL profile via `/usr/bin/sandbox-exec` denies writes
    outside the workspace, `workspace/.fcode-tmp`, and the null/terminal
    devices, denies reads of SSH/cloud credential directories and fcode config
    stores, and denies networking when `allow_network` is false;
  - on Windows, a per-workspace AppContainer profile grants write ACLs only for
    the workspace and scoped temp directory plus optional `internetClient`
    capability, launches with
    `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES`, and tears down with a
    kill-on-close Job Object. Standard AppContainer access to its own profile
    storage and locations granting `ALL APPLICATION PACKAGES` remains; the CI
    escape test verifies ordinary user temp locations outside the granted
    workspace are denied;
  - missing helpers or native sandbox setup failures exit 126 without running
    the command unsandboxed;
- `FCODE_DENY_SHELL` fails closed: any value other than `0`, `false`, `no`,
  `off`, or `allow` disables shell.

Cancellation is best-effort for an operation that has already started. An
interrupted claim is closed as `indeterminate` and is never re-executed; a
synchronous filesystem mutation may still have completed. The journal says the
outcome is unknown rather than claiming the change was rolled back.

::: warning Residual risk
Allowlisted build tools (`cargo`, `pnpm`, `git`) can execute project-defined
build scripts. Landlock, Seatbelt, and AppContainer limit filesystem and
network reach but do not review code. Treat
untrusted repositories as untrusted input and use a VM or container for
adversarial code.
:::

## Web tools

`web_fetch` and `docs_lookup` are read-only network tools behind an SSRF guard:

- `https://` only; URLs with embedded credentials are rejected;
- blocked hosts: `localhost`, `metadata*`, `instance-data*`, `*.local`,
  `*.internal`, and blocked IP literals (loopback, link-local, private, IMDS);
- DNS is resolved first, the addresses pass the shared guard, and the connection
  is **pinned to the validated address**, so a later DNS answer cannot rebind the
  request;
- redirects are disabled; connect timeout 10 s, overall timeout 20 s;
- the body is capped at 1 MiB and converted to Markdown for HTML;
- `docs_lookup` only reaches `crates.io`, `docs.rs`, `registry.npmjs.org`,
  `pypi.org`, and `api.github.com`, with package-name validation
  (`owner/repo` for GitHub).

Read-only swarm roles may call `read_file`, `search`, `web_fetch`, and
`docs_lookup`: nothing else.

## Read-only swarm roles

`ReadOnlyRegistry` is session-keyed. Planner, critic, architect, scout, reviewer,
and researcher sessions are marked read-only. The dispatcher uses an allowlist of
`read_file`, `search`, `web_fetch`, and `docs_lookup`; every other tool is denied
with a visible tool error the model can see. Coder and tester sessions may write,
inside their worktree.

## Swarm isolation

- Workers can run in separate git worktrees.
- File claims are keyed by repository-relative logical paths, normalized for
  separators and `..`, so two worktrees editing the same declared file collide.
- A conflict fails the challenger worker and emits `ConflictDetected`; there is
  no automatic rollback.
- Shared-workspace runs are serial. Undeclared paths discovered after execution
  are reported, not rolled back; the conflict bus is per-run, not a distributed
  transaction.
- Worktrees are retained; fcode never auto-merges or force-removes dirty
  worktrees.
- Critic veto stops all workers.

## Network

- Provider redirects are disabled; TLS is rustls. Built-in providers require
  HTTPS; custom providers allow HTTPS or loopback HTTP.
- The desktop `add_custom_provider` command rejects private, link-local, and
  metadata IP literals (other than loopback) and metadata-like hostnames.
- MCP OAuth resource metadata is HTTPS, same-origin, and private/IMDS addresses
  are blocked. Remote MCP servers pass the same same-origin and private-address
  validation before the first connection.
- The daemon HTTP API accepts only loopback `Host` values by default. With
  authenticated remote mode (`FCODE_ALLOW_REMOTE_API=1` and a non-blank
  `FCODE_API_TOKEN`), it also accepts well-formed non-loopback `Host` values
  such as Tailscale names, LAN IPs, and custom hostnames. It rejects malformed
  Host headers, explicit non-loopback `Origin` values, and cross-site browser
  requests. Every bind requires `Authorization: Bearer <token>` when
  `FCODE_API_TOKEN` holds a non-blank value, and non-loopback binds also require
  `FCODE_ALLOW_REMOTE_API=1`. The daemon sends no permissive CORS header, so a
  browser cannot read responses.
- SSRF, filesystem-boundary, and shell policy failures all fail closed; DNS
  validation is pinned to the request address and a denied canonicalization never
  falls back to an unresolved lexical path.

::: warning Residual risk
On loopback the HTTP API needs no token unless `FCODE_API_TOKEN` holds a non-blank value. Remote mode requires `FCODE_ALLOW_REMOTE_API=1` plus a non-blank `FCODE_API_TOKEN`, and it still enforces the bearer token, `Sec-Fetch-Site`, and `Origin` checks with no permissive CORS headers. Run one daemon per user on a single-user machine, and do not expose port `8899` to a network.
:::

## Desktop boundary

- The Tauri webview talks to a fixed loopback daemon URL; `daemon_get/post/delete`
  accept only `/healthz` and `/api/v1/...` paths, and reject `..`, `://`, and
  whitespace.
- The PTY uses a fixed program (`powershell.exe` on Windows, `bash` elsewhere) in
  a user-selected workspace; callers cannot inject a program path.
- `set_workspace` canonicalizes an existing directory.
- `list_files` uses a bounded ignore-aware walk and filters `.git`, `target`,
  and `node_modules`.
- Tauri custom commands are privileged even though the capability file only
  grants `core:default`; the frontend is trusted code and the CSP must stay
  tight. `img-src` is limited to self/asset, `data:`/`blob:` for local image
  attachments, and `http:`/`https:` for markdown inline images; scripts stay
  restricted to `'self'` with no `'unsafe-eval'`.

::: warning Residual risk
An XSS in the webview could drive the custom commands, including the terminal.
The frontend escapes all model and repository text before inserting it into the
DOM; do not add unsanitized HTML.
:::

## Privacy

Telemetry is local-first and opt-in, with nothing to undo afterwards:

- Token usage and provider/model counters live in a local SQLite store
  (`/usage` reads it); there is no default network exporter.
- OTLP export and prompt/output capture (`FCODE_OTEL_PROMPT_CAPTURE`) are two
  separate switches, both off by default and visible where you set them.
- Every configured provider key is redacted from logs, spans, journal excerpts,
  and stored telemetry.

## Journal and IPC

- One writer lock per journal, including symlink aliases.
- IPC frames are capped at 4 MiB.
- The Unix socket is created with mode `0600`; socket type and dev/ino are
  checked before removal.
- Windows named pipes rely on the default user security descriptor in v1.x; a
  dedicated ACL is listed in the [Roadmap](https://github.com/ftooling/fcode/blob/main/docs/ROADMAP.md).
- A crash never re-executes an orphaned tool side effect; the claim is closed as
  failed.

## Reporting a vulnerability

See [`SECURITY.md`](https://github.com/ftooling/fcode/blob/main/SECURITY.md).
Do not open a public issue: use GitHub Private Vulnerability Reporting.

## v1.0.6 boundaries

- Vertical pack manifests validate colors, relative prompt files (traversal and
  symlinks rejected), capability requirements, and content bounds. Declarative
  panels are data-only JSON validated before escaped host rendering.
- Canonical repository mutation locks serialize file writes/edits/deletes and
  mutating git commands with bounded wait and structured `workspace_lock_busy`
  errors; advisory file locks release on SIGKILL.
- Windows MCP and plugin children run in a `KILL_ON_JOB_CLOSE` Job Object.
- Session notes strip control sequences and are local to the database and
  explicit exports. Detached turns keep the existing approval, sandbox, and
  write-ahead claim guarantees.
