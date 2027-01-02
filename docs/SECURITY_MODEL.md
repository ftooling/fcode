# fcode Security Model

Status: v1.1.0. Only boundaries implemented in the code are listed here.

---

## 1. Trust boundaries

```text
untrusted: model output, provider responses, repository content, workspace skill files, MCP tool schemas, plugin manifests, natural-language automation plans
semi-trusted: local user, editor/ACP client, desktop webview
trusted: daemon process, journal, built-in allowlist, policy root
```

The model is **not** trusted to choose paths, commands, or models freely. Every
side effect passes through a daemon-side gate.

---

## 2. Credentials

- Keys come from environment variables (`OPENAI_API_KEY`,
  `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, or a custom provider's env name).
- `ApiKey` has a redacted `Debug` and no serialization.
- Provider HTTP errors withhold the response body, so an upstream cannot echo a
  credential into logs. A bounded non-PII category hint (for example
  `unsupported_image` or `invalid_request`) and the HTTP status may be retained
  for diagnostics without echoing raw body text.
- Shell child processes get a sanitized environment: variables containing
  `API_KEY`, `TOKEN`, `SECRET`, `PASSWORD`, `CREDENTIAL`, `SSH_AUTH_SOCK`, or
  `OPENCODE*` are removed.
- `~/.config/fcode/secrets.env` is operator-owned mode `600`; the daemon reads
  it only as an operator-owned credential lookup for configured env-var names
  (never from a workspace, and it is never committed). `DO_NOT_TRACK=1` and
  `FCODE_TELEMETRY=0` disable diagnostics egress globally.
- Multi-key redaction covers every configured provider key, not only the active
  route: all configured key values are redacted from logs, errors, journal
  excerpts, telemetry, and plugin output.
- Provider, plugin, and automation configuration is isolated in fcode's
  data/config directories outside `workspace/.fcode/`; repository content cannot
  inject or override credentials or host configuration, and secrets are never
  serialized into workspace metadata.

---

### Repository instruction files

`AGENTS.md` and its per-directory fallback `CLAUDE.md` are repository content
and therefore untrusted. The engine reads them from the repository or workspace
root down to the active working directory, capped at 16 KiB per file and 32 KiB
combined with UTF-8 safe truncation. Symlinks must resolve inside the root,
working directories outside an explicit root are rejected, and truncated or
skipped entries emit warnings.

Instruction text is injected only inside an explicit untrusted guidance fence
that prohibits it from changing permissions, approval policy, sandbox rules,
tool allowlists, or trust boundaries. It is guidance for style and workflow, not
a policy source. A session can disable repository instructions with
`workspace_instructions: false`, and the built-in `plugins.workspace_instructions`
toggle in `plugins.json` supplies the default for new sessions.

## 3. Model allowlist

- Built-in providers have a static allowlist in `fcode-provider/src/policy.rs`.
- The policy is built at config load and checked again before every request.
- A denied model produces `ModelNotAllowed` before an HTTP request is built.
- A custom provider cannot use a built-in provider name; it has its own explicit
  model list.
- No silent fallback: a route change is an explicit event (`RouteChanged`) or a
  user-visible error.

---

## 4. Filesystem policy

Every tool invocation carries the canonical session workspace. The dispatcher:

1. builds a `Policy` for that root;
2. resolves the target with `canonicalize` for existing paths; a denial fails
   closed rather than falling back to an unresolved lexical path (a transient
   open denial (anti-malware or parent-ACL races around freshly created
   sandbox directories on Windows) is retried a few times first; only a path
   that actually resolves is ever authorised);
3. lexically normalizes `..` against the root and rejects any traversal that
   would leave it;
4. rejects broken symlinks and symlink targets outside the root;
5. performs the operation only after authorization.

Writes are atomic and preserve CRLF. Tool output is bounded. Session workspaces
must exist and be canonically resolvable.

Regression tests cover:

- `newdir/../../outside.txt` where `newdir` does not exist;
- absolute and relative traversal;
- symlink escapes;
- broken symlinks used as write escapes;
- writes disabled.

Built-in hard deny patterns cover credential stores and key material (`~/.ssh`,
`~/.aws`, `~/.gnupg`, `~/.kube`, `~/.docker`, `~/.config/gh`, fcode config
directories, `.npmrc`, `.netrc`, `.pypirc`, `.git-credentials`, password stores),
key and certificate files (`*.pem`, `*.key`, `*.ppk`, `*.p12`, `*.pfx`, `*.kdbx`,
`id_rsa`, `id_dsa`, `id_ecdsa`, `id_ed25519`), and `.git`/`.fcode` directories at
every depth. Basename patterns such as `.env*` deny protected directory
ancestors as well as the leaf file, so a public template inside `.env/` stays
denied. `.env*` denies the leaf only for the public, secret-free convention
names `.env.example`, `.env.sample`, and `.env.template` when no ancestor is
protected. On Windows, hard deny matching rejects NTFS alternate data stream
suffixes (`name::$DATA`, `name:stream`) on both existing and missing leaves,
and normalizes trailing dots and spaces of path names so a deny rule cannot be
bypassed through such a spelling.

The same built-in hard deny names are applied to WSL and SSH paths using POSIX
path semantics: requested paths are normalized, clamped to the session workspace
root, and matched lexically before dispatch. For explicit remote file,
directory, diagnostics, and command working-directory paths, the daemon also
canonicalizes the workspace root and target on the remote host (`cd -P` /
`readlink -f`), then repeats containment and hard-deny checks on the canonical
target and returns `ToolPolicyDenied` with the calling tool name. Remote
symlinks that resolve to a protected or outside path are therefore rejected for
those explicit paths. Remote paths whose names contain a newline or carriage
return are refused outright: the canonicalization round-trip is line-framed, so
such a name could otherwise be authorized as a different path.

Remote limits: canonicalization and the subsequent remote operation are separate
remote calls, so a concurrent writer on the remote host can still swap a path
between the check and the operation; remote checks are not tied to one remote
file handle. Remote `search` runs `grep -RIn` inside the target environment
without hard-deny filtering, remote `glob_files` and `list_dir` list names
without per-entry hard-deny checks, and an allowlisted remote shell command can
read hard-denied files. Remote hard links are not detected. Repository
`.fcode/policy.toml` rules are not read from the remote workspace and do not
apply to remote checks. Use remote filesystem permissions, OS-level sandboxing,
or a VM for adversarial remote workspaces.

### Repository policy (`.fcode/policy.toml`)

A workspace may add repo-scoped rules in `.fcode/policy.toml`. The file must be
a regular file in a real `.fcode` directory (neither may be a symlink; FIFOs,
devices, and directories are rejected without blocking, and the opened handle is
rechecked as a regular file), must not be larger than 256 KiB, and fails closed
when malformed. Repository policy can only tighten the boundary: it adds hard
deny patterns and can restrict writes to workspace paths. It cannot remove
built-in hard deny patterns, widen path access, or grant shell commands;
`allow_shell`/command allowlist entries from the repository are ignored. Hard
deny entries from the repository file must be relative to the workspace:
absolute paths, `~` patterns, and `..` components are rejected with an error.
Saving refuses to replace the existing file when the serialized policy would
exceed the 256 KiB limit, when a hard deny rule cannot be persisted, or when
the serialized text fails the same loader that reads it back (empty or
overlong patterns); absolute in-workspace hard deny rules are converted to
workspace-relative rules on save.

Schema:

- `hard_deny = ["..."]` or `[hard_deny] paths = ["..."]` (alias `patterns`):
  workspace-relative hard deny patterns supporting path component prefixes and
  `*`/`?`/`**` globs.
- `allowlist = ["..."]` or `[allowlist]`: `paths`, `write`, or `writes` lists of
  workspace-relative patterns; when any non-shell entry is present, writes are
  limited to matching entries. `restrict_writes = true` restricts writes to the
  listed entries (an empty list denies all writes). `entries`/`rules` accept
  strings or tables with `pattern`, `allow_write`, and `allow_shell`; the
  top-level `allow` key accepts the same entries. Reads remain allowed for
  workspace files outside the write allowlist except for hard deny matches.

Example:

```toml
# .fcode/policy.toml
[hard_deny]
paths = ["secrets", "*.vault"]

[allowlist]
paths = ["src/**", "tests/**"]
```

Not covered: hard deny checks apply to tool path authorization, not to file
access performed by an allowed shell command, so an allowlisted command can
still read a hard-denied file inside the workspace. A hard link to a hard-denied
file is not detected. Local authorization and the filesystem operation are
separate steps, so a concurrent local writer can replace an authorized path with
a symlink or different file between the check and the operation; file reads are
not tied to a handle verified against the authorization result. Use OS-level
sandboxing, permissions, or a VM for adversarial repositories.

---

## 5. Shell

`run_command` is deliberately restricted:

- the program must be a **bare allowlisted name** (`cargo`, `rustc`, `git`,
  `gh`, `just`, `make`, `pnpm`, `npm`, `ls`, `cat`, `grep`, `rg`, `od`, `wc`,
  `diff`, etc.);
- in a WSL (`wsl:<distro>`) or SSH (`ssh:<host>`) session, already-authorized
  argv and remote read/search/glob/git tools run inside that target environment
  (`wsl.exe -d <distro>` or `ssh -o BatchMode=yes`) with POSIX-quoted arguments
  and sanitized environment; remote paths are normalized, clamped to the
  session workspace root, and checked lexically against the built-in hard deny
  names with POSIX path semantics; explicit remote tool targets are also
  canonicalized on the remote host and rechecked before use (see section 4 for
  remote limits);
- absolute paths and workspace binaries are rejected;
- direct interpreters (`bash`, `sh`, `cmd`, `powershell`, `python`, `node`,
  `perl`, `ruby`, `php`) and network fetchers (`curl`, `wget`) are denied by
  default;
- `FCODE_SHELL_ALLOWLIST` can extend the list explicitly;
- in interactive approval mode (`ask`), an explicit human approval for a
  `run_command` call permits the `python` and `python3` interpreters to run
  inside the same OS sandbox; the default raw allowlist still denies them,
  shell wrappers and network fetchers remain denied, and `swarm-auto` requires
  an explicit `FCODE_SHELL_ALLOWLIST` entry;
- policy denials are reported as structured `ToolPolicyDenied` errors with the
  blocked command, active mode, reason, and remediation hint, never as
  `model backend failed:`;
- destructive patterns are rejected;
- a hard 180-second timeout and `kill_on_drop`;
- the child environment is sanitized;
- local shell commands run through the sandbox helper: the `fcode-sandbox`
  binary, or `fcode-daemon sandbox-exec` on installs that predate ADR 0021
  (the same launcher and policy behind a smaller image):
  - on Linux, Landlock (`HardRequirement`) restricts writes to the workspace
    and read-only system roots;
  - on macOS, a Seatbelt SBPL profile executed with `/usr/bin/sandbox-exec`
    denies writes outside the canonical workspace, `workspace/.fcode-tmp`, and
    the standard null/terminal devices, denies reads of `~/.ssh`, `~/.aws`,
    `~/.gnupg`, and fcode config stores, and denies networking when
    `allow_network` is false;
  - on Windows, a per-workspace AppContainer profile
    (`fcode-ws-<workspace hash>`) grants write ACLs only for the workspace and
    scoped temp directory plus read/execute access and an optional
    `internetClient` capability, launches the child with
    `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES`, and assigns it to a
    kill-on-close Job Object. When the daemon has `WRITE_DAC` access, it
    best-effort grants only its per-workspace AppContainer SID read/write
    access to the data-less `NUL` device so Git for Windows and compiler
    subprocesses can open `/dev/null` on Windows builds that omit the package
    SID from the device DACL; without that permission the host DACL is left
    untouched. It also best-effort grants the AppContainer SID only
    `FILE_TRAVERSE` and `FILE_READ_ATTRIBUTES` on ancestor directories
    (non-inheriting, without list or data rights) and minimal read/query
    access on the mount-manager NT objects so MSYS2 tools such as Git for
    Windows can resolve the granted workspace path. The child also keeps
    standard AppContainer access (its own
    profile storage and locations that grant `ALL APPLICATION PACKAGES`); the
    escape test verifies ordinary user temp locations outside the granted
    workspace are denied;
  - if the helper or native sandbox setup fails, the command exits 126 and
    never runs unsandboxed.

Cancellation is best-effort for an operation that has already started. An
interrupted claim is closed as `indeterminate` and is never re-executed; a
synchronous filesystem mutation may still have completed. The journal explicitly
says the outcome is unknown rather than claiming the change was rolled back.

`FCODE_DENY_SHELL` fails closed: any value other than `0`, `false`, `no`, `off`,
or `allow` disables shell.

### Post-edit LSP diagnostics

`FCODE_LSP` enables optional post-edit diagnostics only when set to a truthy
value (`1`, `true`, `yes`, `on`, or `enabled`); it is off by default.

- After a successful local `edit_file` or `write_file`, the dispatcher
  considers `rust-analyzer`, `typescript-language-server`, or
  `pyright-langserver`/`pyright` from absolute `PATH` directories outside the
  workspace.
- The dispatcher starts or reuses a server only when the same authorization as
  `run_command` permits shell execution without an interactive question: shell
  is enabled (`FCODE_DENY_SHELL` does not disable it), the session permission
  mode allows prompt-free shell (`swarm-auto`, or a dispatcher without a
  permission registry; `ask`, `plan`, and `auto-edit` do not), and the resolved
  server program name is on the `run_command` allowlist (the default list or
  `FCODE_SHELL_ALLOWLIST`). Otherwise no server is started, no approval question
  or tool error is produced, no diagnostics text is appended, and any warm
  server for that workspace and language is terminated instead of reused.
- When allowed, the server runs through the sandbox helper (`fcode-sandbox`,
  or `fcode-daemon sandbox-exec` before ADR 0021) with the same workspace and read-only toolchain/system access as
  `run_command`, and with `allow_network = false`. On Linux, Landlock denies
  writes outside the workspace and refuses TCP bind/connect; UDP and other
  socket families are not covered by Landlock and remain reachable there
  (closing that gap needs a socket filter or network namespace and is tracked
  separately). Seatbelt denies `network*` and writes outside the workspace on
  macOS, and AppContainer omits the `internetClient` capability and grants
  writes only to the workspace and scoped temp directory on Windows. If the
  helper, native sandbox, or platform support is missing or setup fails, no
  server starts and the edit proceeds without diagnostics; there is no
  unsandboxed fallback.
- The child environment is cleared to an explicit allowlist, `PATH` is filtered
  to absolute non-workspace directories, and `TMPDIR`/`TMP`/`TEMP` point at
  `workspace/.fcode-tmp`.
- rust-analyzer receives settings disabling `cargo.buildScripts.enable`,
  `procMacro.enable`, and `checkOnSave` through `initializationOptions`,
  `workspace/didChangeConfiguration`, and `workspace/configuration` replies.
  This is a second layer only: TypeScript plugins and pyright's project
  interpreter can still run repository code inside the sandbox.
- A Unix server runs in its own process group; a self-exited leader is detected
  with `waitid(WNOWAIT)` and the group is killed before the child is reaped. On
  Windows the process is created suspended, assigned to a kill-on-close Job
  Object, then resumed. A diagnostics timeout retires the server instead of
  reusing it for the next edit. A result accepted from a publication without
  a `version` also retires it, and an exchange cancelled before completion
  poisons its server, so an unattributable late publication can never be
  reported for a later edit; an edit that finds a poisoned entry retries
  once against a fresh server.
- Diagnostics text is bounded in size and stripped of control characters
  before it is appended to the tool result, so a compromised server cannot
  inject terminal escape sequences; dropped or malformed server messages
  never surface as a clean file.

Known residual risk: allowlisted build tools (`cargo`, `pnpm`, `git`) can execute
project-defined build scripts. Landlock, Seatbelt, and AppContainer limit
filesystem/network reach but do not review code. Treat untrusted repositories as untrusted input and use a VM or
container for adversarial code.

---

## 6. Read-only swarm roles

`ReadOnlyRegistry` is session-keyed. Planner, critic, architect, scout, reviewer,
and researcher sessions are marked read-only. The dispatcher permits read-only
repository and public-document tools (`read_file`, `search`, `list_dir`,
`glob_files`, `git_status`, `git_diff`, `git_log`, `web_fetch`, `docs_lookup`);
everything else is denied with a visible tool error. Coder/tester sessions may
write inside their worktree.

`PermissionRegistry` adds a user-selected mode per session. `Plan` is read-only.
`Ask` requires an interactive engine approval for every mutating tool and shell
call. `Auto-Edit` allows file mutations; the shell remains `Swarm-Auto`-only.
`Swarm-Auto` is the explicit autonomous mode. A new TUI session mirrors the
daemon default (`Ask`) and keeps the footer pill synchronized from the daemon;
API clients choose a mode explicitly. The `/undo` endpoint is denied in read-only
modes.

### Interactive approval gate

In `Ask` mode the engine appends `ApprovalRequested` with the exact tool
arguments, sets the session to `awaiting_approval`, and awaits a decision from
the daemon `ApprovalBroker`. HTTP and IPC resolve by approval id. The engine
appends `ApprovalResolved` before dispatch. Deny journals a failed
`ToolCallCompleted` and never invokes the dispatcher. `ApproveForSession` marks
the session in the broker. Recovery appends a durable Deny for orphaned
requests, so a restart cannot silently execute a privileged call.

---

## 7. Swarm isolation

- Workers can run in separate git worktrees.
- File claims are keyed by repository-relative logical paths, normalized for
  separators and `..`, so two worktrees editing the same declared file collide.
- A conflict fails the challenger worker and emits `ConflictDetected`; no
  automatic rollback.
- Shared-workspace runs are serial. Undeclared paths discovered after execution
  are reported, not rolled back; the conflict bus is per-run, not a distributed
  transaction across independent runs.
- Worktrees are retained; fcode never auto-merges or force-removes dirty
  worktrees.
- Critic veto stops all workers.

### Worktree isolation and patch application

- Session worktree isolation (`--worktree` and `POST /api/v1/sessions` with a
  `worktree` selection) is local-only; remote environments are rejected, and a
  worktree session is bound to the local environment so switching the active
  environment later cannot move it onto a remote host.
  Worktrees live under the shared sibling directory
  `<repo-parent>/.fcode-worktrees/<name>` on branch `fcode/<name>`.
- Managed worktree git commands run through the sandbox helper
  (`fcode-sandbox`, or `fcode-daemon sandbox-exec` before ADR 0021) with
  networking restricted (fully denied by Seatbelt on macOS and by the absent
  `internetClient` capability under the Windows AppContainer; on Linux Landlock
  network rules deny every TCP connect and bind, but Landlock's network class
  covers TCP only, so UDP, ICMP and raw sockets remain reachable inside a
  `--no-network` managed git call on Linux); the repository root and shared
  `.fcode-worktrees` directory are the only writable roots. The `.fcode-worktrees` directory sits
  outside the repository workspace, so on Windows its explicit write ACE exists
  only while a managed command is running: the last sandbox launch that
  requested the root revokes it. A helper killed before it could revoke leaves
  its entry behind; the next managed command requesting the same root strips
  that leftover entry before re-granting (its usage-lock probe proves no other
  command is using the root), and a root no command ever requests again keeps
  the entry until the workspace profile is removed. When the sandbox helper is
  unavailable the same git-native hardening still applies. Every managed invocation starts
  from a cleared environment and re-adds only safe platform variables, drops
  inherited `GIT_*` variables (so an inherited `GIT_DIR`/`GIT_INDEX_FILE` cannot
  redirect a managed call), ignores global and system git configuration
  (`GIT_CONFIG_GLOBAL`/`GIT_CONFIG_SYSTEM`/`GIT_CONFIG_NOSYSTEM`,
  `GIT_ATTR_NOSYSTEM`) except for the operator's own `safe.directory` values and
  the repository root, each read or verified outside the repository and passed
  verbatim so a folder the user already owns or trusts stays usable while git's
  ownership check stays in force (`safe.directory=*` is never passed), disables
  hooks (`core.hooksPath` points at the null
  device), fsmonitor, pager, editor, ssh and gpg programs, credential helpers,
  aliases, submodule recursion and lazy fetch, external diff and textconv
  (`--no-ext-diff --no-textconv --no-color --no-renames`), and neutralizes
  repository, included, and `config.worktree` filter/merge/diff/credential/
  submodule command definitions on the command line. `info/attributes` and
  `.gitattributes` cannot make a repository-defined command run, and a changed
  or untracked file that requires a filter (for example Git LFS) fails with a
  clear error instead of producing a wrong patch.
- Review output exposes lossy `patch` text for display plus `patch_base64` with
  the exact bytes. `patch_digest` is the SHA-256 of the exact bytes; apply and
  `worktree patch` (stdout or `--output`) use those exact bytes, so non-UTF-8
  content and paths survive unchanged. Apply runs with `--whitespace=nowarn` so
  `apply.whitespace` configuration cannot rewrite reviewed content.
- Applying requires explicit human approval bound to the reviewed digest; a
  digest mismatch, a conflicting root workspace, or a missing merge base fails
  without partial application. Patch generation disables rename detection, so
  every new path carries its own mode header and no symlink or submodule can
  slip in as a metadata-only rename. Patches that create a symlink (`120000`)
  or submodule (`160000`) entry are refused, a changed submodule (gitlink)
  pointer is refused before generation rather than silently dropped by
  `--ignore-submodules=all`, and untracked non-file entries
  (embedded repositories, directory symlinks) are skipped and reported in
  `skipped_untracked`. Apply never commits or merges.
- Listing reports each entry with a state (`ready`, `detached`, `stale`, or
  `unreadable`) and never fails because one managed worktree is detached,
  missing, pruned, or unreadable; removal uses safe branch deletion unless
  `force` is passed, and unreadable, dirty, or detached worktrees whose `HEAD`
  is contained in no branch or tag need `force`.

---

## 8. Network

- Provider redirects are disabled; TLS is rustls.
- Built-in providers require HTTPS. Custom providers allow HTTPS or loopback
  HTTP.
- The desktop `add_custom_provider` command and the daemon provider loader reject
  credentials in URLs, private/link-local/metadata literals (other than explicit
  loopback providers), metadata-like hostnames, and DNS answers that resolve to a
  blocked address. Provider config is written with mode `0600` on Unix. Provider
  connect probes guard the endpoint before testing; connect, manage, and
  discover require explicit credentials for a caller-supplied `base_url` change
  and never carry stored keys or `api_key_env` across origins. The provider
  transport pins SSRF-validated DNS answers per endpoint. Vertex connect and
  test require a project id as well as an access token.
- External MCP HTTP clients pin the SSRF-validated DNS addresses, require legacy
  SSE message endpoints to stay on the same origin, cap frames/bodies/tools, and
  fail pending calls promptly when an SSE stream closes. Stdio servers run in
  their own Unix process group with drop-time group teardown. Untrusted stdio MCP
  servers (static `mcp.json` or ephemeral) are rejected before spawn in
  `approval-required` runtime mode.
- Plugin/skill installs reject symlinks in staged repositories, verify pins before
  atomic rename, ignore hidden staging directories during discovery, and execute
  plugin commands with a 30s timeout, process-group kill, and 1 MiB output cap.
- Skill discovery, the prompt catalog, and the `skill` tool only load real
  directories and regular files confined to the canonical skills root. On Unix,
  `SKILL.md` is opened with `O_NOFOLLOW` and the opened handle is rechecked by
  device and inode before reading; on non-Unix platforms the file is opened as
  a regular path and verified as a regular file after open (no symlink-follow
  or device/inode handle recheck). Symlinked roots, skill dirs, or `SKILL.md`
  files are rejected. Loads are capped at 32 KiB and require UTF-8 with closed
  front matter. Workspace policy hard-deny rules apply to skill discovery, the
  catalog, and loads; the standard workspace and global skill roots are exempt
  only from the built-in `.fcode` and `~/.config/fcode` directory deny
  patterns, while repository-configured hard-deny rules still block them. Skill
  prompt entries carry only sanitized, length-capped metadata for enabled
  skills. Loaded content is fenced as untrusted guidance and cannot alter
  policy, permissions, sandboxing, or tool allowlists.
- MCP OAuth resource metadata is HTTPS, same-origin, and private/IMDS addresses
  are blocked by `fcode-mcp/src/ssrf.rs`.
- In loopback mode the daemon HTTP API parses `Host` exactly (`127.0.0.1`,
  `localhost`, `[::1]` plus an optional numeric port) and parses `Origin` with
  `url::Url`; prefix lookalikes such as `127.0.0.1.attacker.example` are
  rejected. Browsers still cannot read responses without a permissive CORS
  header, which the daemon does not send.

Every API request passes through one guard on every bind. Requests carrying any
device authentication header are authenticated as signed paired-device requests
instead of the static bearer token: this requires explicit remote mode
(`FCODE_ALLOW_REMOTE_API=1` and a non-empty `FCODE_API_TOKEN`) and initialized
remote device state, otherwise the guard returns 403 `remote_disabled`, even on
loopback with a `Host: 127.0.0.1` header. Other requests use the static bearer
path: when `FCODE_API_TOKEN` is set and non-empty, the client must send
`Authorization: Bearer <token>` or receives 401. `Sec-Fetch-Site` rejects
cross-site browser requests; `Origin` must be loopback or Tauri. In loopback
mode (no `FCODE_ALLOW_REMOTE_API=1`, or no non-empty `FCODE_API_TOKEN`), `Host`
must be loopback when present; the token is optional on loopback binds. Explicit
remote mode requires both `FCODE_ALLOW_REMOTE_API=1` and a non-empty
`FCODE_API_TOKEN`. In that mode, device-signed requests are an authenticated
alternative to the static bearer token, and the guard accepts well-formed
non-loopback `Host` values such as Tailscale names, LAN IPv4/IPv6 addresses,
and custom hostnames with an optional numeric port while rejecting malformed
Host headers, cross-site requests, and disallowed origins. No permissive CORS
headers are added. Non-loopback binds are refused at startup unless both
variables are configured. The static bearer token remains a compatibility path
for local-owner and non-device clients; ADR 0024 defines serverless, end-to-end
encrypted remote pairing with per-device Ed25519 keys, scoped access, and
instant revocation, without an fcode-hosted relay or stored session content. Run
one daemon per user on a single-user machine and do not expose the loopback port
to a network.

---

## 9. Desktop boundary

- The Tauri webview talks to a fixed loopback daemon URL.
- `daemon_get/post/delete` validate that the path is `/healthz` or starts with
  `/api/v1/`; `..`, `://`, and whitespace are rejected.
- The PTY uses a fixed program and a user-selected workspace; callers cannot
  inject a program path. The environment is rebuilt from a small allowlist so
  provider keys are not inherited. On Linux the PTY runs through the same
  Landlock `sandbox-exec` helper as the daemon shell; Windows and macOS PTY
  sessions use the fixed shell surface (daemon shell tool execution is
  sandboxed on all three targets through Seatbelt and AppContainer).
- `set_workspace` canonicalizes an existing directory.
- `add_custom_provider` validates the name, URL, env var, and model list before
  writing `providers.toml`.
- `list_files` uses a bounded ignore-aware walk and filters `.git`, `target`, and
  `node_modules`.
- Tauri custom commands are privileged even though `capabilities/default.json`
  only grants `core:default`; treat the frontend as trusted code and keep the CSP
  tight. `img-src` is limited to self/asset, `data:`/`blob:` for local image
  attachments, and `http:`/`https:` for markdown inline images; scripts stay
  restricted to `'self'` with no `'unsafe-eval'`.

Residual risk: an XSS in the webview could drive the custom commands (including
the terminal). The frontend escapes all model/repository text before inserting
it into the DOM; do not add unsanitized HTML.

---

## 10. Journal and IPC

- One writer lock per journal (including symlink aliases).
- IPC frames are capped at 4 MiB.
- The Unix socket lives in a `fcode*` runtime directory with mode `0700`; the
  socket itself is mode `0600`. Socket type and dev/ino are checked before
  removal.
- Windows named pipes rely on the default user security descriptor in v1.0; a
  dedicated ACL is listed in the [Roadmap](ROADMAP.md).
- A crash never re-executes an orphaned tool side effect; the claim is closed as
  failed.

---

## 11. Cordis plugin capability sandbox

Plugins are hosted by `crates/fcode-plugin` through the Cordis dependency
injection container:

- Every plugin ships a capability manifest declaring the host capabilities it
  needs; the container injects only manifest-declared, host-granted capabilities.
- Undeclared or ungranted capability use is denied fail-closed, not downgraded to
  a warning.
- Plugin-provided tools and hooks still pass the dispatcher workspace path
  policy, shell allowlist/Landlock boundary, network SSRF guard, session
  permission mode, and approval gate.
- Plugin configuration and state live outside `workspace/.fcode/`; provider keys
  are never injected into plugin context and multi-key redaction applies to
  plugin logs and errors.

---

## 12. Natural-language automation planner

Natural-language automation requests are translated into an explicit plan before
anything is scheduled:

- The planner produces a concrete job and schedule spec; it does not execute the
  task during planning.
- The proposed `cwd` must be an existing, canonically resolvable directory inside
  the approved workspace roots; traversal, symlink escapes, and canonicalization
  failures are denied fail-closed.
- Registering, updating, or enabling an automation requires explicit user
  approval; a plan cannot silently create or widen a scheduled job.
- Scheduled runs still execute under the session permission mode and approval
  gate, and malformed schedules or corrupt automation files fail closed.

---

## 13. Code signing and release integrity

- SignPath Foundation approved `fcode` for free code signing through
  [SignPath.io](https://signpath.io/), certificate by
  [SignPath Foundation](https://signpath.org/).
- `.github/workflows/signpath-test.yml` is a `workflow_dispatch`-only CI
  workflow that signs a test `fcode.exe` with the `test-signing` policy
  (self-signed test certificate) and checks the Authenticode signer certificate.
  Test signatures are not production release signatures.
- `.github/workflows/release.yml` builds tagged releases with pinned actions,
  least-privilege permissions, and published `SHA256SUMS.txt` checksums.
  Production Authenticode signing is gated behind the repository variable
  `SIGNPATH_RELEASE_ENABLED == 'true'` and the `release-signing` policy using the
  SignPath HSM release certificate. It remains disabled until that certificate
  is issued, so current release artifacts ship unsigned and are verified with
  SHA-256 checksums.

---

## 14. Reporting

See [`SECURITY.md`](../SECURITY.md). Do not open a public issue for a
vulnerability. Use GitHub Private Vulnerability Reporting.


---

## v1.0.5 additions

- **Vertex AI ADC:** OAuth2 tokens are cached in memory only, refreshed before
  expiry, never logged, and excluded from error bodies. Service-account PEM
  material stays in the local ADC file referenced by
  `GOOGLE_APPLICATION_CREDENTIALS` or the gcloud config directory.
- **Headless runtime modes:** `auto-accept-edits`, `auto`, and `full-access`
  never wait for interactive approval cards. ACP `approval-required` fails
  closed immediately on privileged tools. Daemon `approval-required` keeps the
  interactive HTTP approval broker.
- **External MCP client:** remote HTTP/SSE URLs must be HTTPS and pass
  `SsrfGuard` plus DNS resolution checks; explicit loopback `127.0.0.1`,
  `localhost`, and `::1` servers are allowed by host/user configuration.
  Metadata hosts and private non-loopback addresses are rejected. stdio servers
  run with a cleared environment plus PATH/HOME/platform basics and configured
  env vars. Per-server timeouts and output bounds apply; clients are torn down
  when the session ends, is deleted, or closes.
- **Plugin install pinning:** plugin/skill/bridge installs verify the pinned Git
  commit SHA and optional `--version` / `--sha256` pins, deleting the staged
  copy on mismatch. No `fmath` or `fsecurity` code is bundled.

## v1.0.6 additions

- Explicit `runtime_mode` is a permission ceiling: `/api/v1/sessions/{id}/permission`
  and vertical mode `permission_profile` activation reject broader modes with
  `permission_escalation_denied` / `permission_profile_denied`.
- Panel MCP tool calls respect the trust policy: untrusted tools are refused in
  approval-required/ask sessions (`mcp_trust_required`) instead of bypassing the
  approval gate.
- Non-loopback `--http` binds are refused unless `FCODE_ALLOW_REMOTE_API=1` and a
  non-empty `FCODE_API_TOKEN` are configured; when `FCODE_API_TOKEN` is set,
  non-device API requests on every bind must send `Authorization: Bearer
  <token>`, while requests carrying device authentication headers use
  paired-device signature authentication when remote mode is enabled. Loopback
  mode keeps the loopback Host and Origin guards. With
  `FCODE_ALLOW_REMOTE_API=1` and a non-empty `FCODE_API_TOKEN`, authenticated
  remote mode also accepts well-formed non-loopback `Host` values while still
  rejecting malformed Host headers, cross-site requests, and disallowed
  origins, with no permissive CORS headers.
- Panel and plugin command working directories reject the fcode config and data
  directories; panel `cwd` must match the bound session workspace.
- Plugin directory deletion canonicalizes and verifies strict containment under
  the plugins root and rejects symlinked roots; plugin prompt file reads use
  `O_NOFOLLOW` on Unix in addition to symlink-walk validation.

- Vertical manifests are strictly validated. `system_prompt_file` rejects
  absolute paths, traversal, symlinks, and oversized files; referenced files are
  re-checked at load and read time. Accent colors are `#RRGGBB` only.
- Declarative UI panels return data-only JSON validated against the shared
  schema_version=1 contract with 256 KiB and 15 second bounds. Host renderers
  escape every value; no plugin HTML, CSS, or JS executes. Panel action commands
  use the existing plugin command runner.
- Workspace mutation locks serialize `write_file`, `edit_file`, `delete_file`,
  and mutating git commands per canonical worktree root with a bounded 30 second
  wait. Lock sidecars are advisory OS file locks released by the kernel on
  process death; unlocked sidecars are cleaned on startup.
- Windows external MCP and plugin children are assigned to a Job Object with
  `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so descendants terminate with the parent,
  matching Unix process-group teardown.
- Session notes strip terminal escapes/control characters, enforce 120/10,000
  character bounds, and are deleted with their owning session. They are local
  only and included in transcript exports only on explicit user export.
- Detached turns keep the same engine cancellation gate, journal write-ahead
  tool claims, and approval policy; dropping an HTTP connection only drops a
  waiter, not authorization or journaling.

---

## 15. Remote pairing and device-key authentication (#125)

- **Off by default, startup restore, and lazy initialization:** remote device
  state is disabled until initialized; while uninitialized, signed device
  requests fail closed with `remote_disabled`. When remote mode is enabled at
  daemon startup (`FCODE_ALLOW_REMOTE_API=1` and a non-empty `FCODE_API_TOKEN`),
  the daemon loads persisted `remote_devices` and the audit log from
  `remote-devices.json` and `remote-audit.jsonl` without initializing the
  in-memory SPAKE2 pairing store, so previously paired devices remain valid
  after a restart without creating a new pairing. Local-owner
  `POST /api/v1/remote/pairings` validates offer inputs (TTL, endpoint, label)
  before initializing lazy remote state and creating a pairing. Remote device
  authentication also requires explicit remote mode plus the host and browser
  guards, including valid non-loopback Host values only in remote mode.
- **Ephemeral SPAKE2 pairing:** pairing keys live only in memory and are never
  persisted. A device public key is enrolled only through a MAC-authenticated
  `DeviceEnrollment` signed with the live pairing key and an explicit host
  confirmation gate (`accept: true`) after SAS verification. Pairing offers are
  bounded by TTL, throttling, and lockout; the pairing code is not embedded in
  the pairing link.
- **Signed device requests:** each paired device signs a canonical,
  length-prefixed, domain-separated v2 transcript
  (`fcode-remote-http-request-v2`) over the uppercased method, path and query,
  lowercase hex SHA-256 digest of the request body, timestamp, and nonce with
  its Ed25519 key. Requests carry `x-fcode-device-id`,
  `x-fcode-device-timestamp`, `x-fcode-device-nonce`, and
  `x-fcode-device-signature`; signed request bodies are bounded to 2 MiB,
  timestamps outside the 60 second window are rejected, and malformed,
  tampered-body, or unauthenticated device requests fail closed. When remote
  mode is enabled, a valid signed device request is an authenticated alternative
  to the static `Authorization: Bearer <token>` header; device headers are
  rejected with `remote_disabled` when remote mode is off even on loopback with
  a `Host: 127.0.0.1` header. Nonces are reserved in per-device replay cache
  maps keyed by `device_id` and `nonce` (never by the raw signature hex, so an
  uppercase spelling of a used signature is still rejected as replay) only
  after valid device, scope, and signature authentication, so unknown devices,
  invalid signatures, and scope-denied requests do not pollute the cache. Each
  device has an independent 4,096-entry capacity so one device cannot exhaust
  replay capacity for other paired devices.
- **Scope ceilings, host-only isolation, and revocation:** paired devices are
  limited to the strict `RemoteScope` ceiling `read` < `prompt` < `approval`
  for the explicit session route allowlist. Prompt-scope devices may cancel only
  active turns they initiated; they cannot cancel the owner's or another
  device's turn. Unknown routes and all `/api/v1/remote/*` pairing and
  device-admin routes are host-only and denied to device authentication.
  Revocation is persisted and enforced on the device's next request, with
  revocation and scope re-checked during authorization; revoking a device also
  immediately terminates its open device-authenticated SSE streams. Pairing,
  authentication, scope-denial, and revocation events are audited. Audit
  appends for authentication, scope denial, and failed pairing attempts are
  best-effort and errors are ignored so they do not alter the auth outcome;
  successful pairing and revocation append their audit event and return HTTP 500
  `remote_audit_failed` if the append fails after the device state change is
  already persisted.
