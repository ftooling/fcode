# Architecture and Safety

v1.0.1 added two capabilities that reach into the security-relevant parts of
fcode: running the agent's execution tools inside a different environment, and
placing user images into model context. Both stay inside the invariants the
project already keeps: one daemon owns the journal, no hidden routing, and no
silent failure. This page documents the mechanisms and where the boundaries
sit.

## Environments and what they route

A session runs in one environment at a time. Environments have plain IDs:

| ID | Meaning |
|---|---|
| `local` | the machine the daemon runs on (default) |
| `wsl:<distro>` | a WSL distribution, discovered from `wsl.exe -l -q` |
| `ssh:<alias>` | a host from `~/.ssh/config` (or `%USERPROFILE%\.ssh\config`), keyed by its alias |

Switching is an explicit user action, in the desktop environment picker or via
`/env` in the TUI, and it is visible everywhere afterward: topbar badge,
session info, tool output. There is no automatic failover between environments;
an unsupported environment ID is rejected with `InvalidRequest` rather than
quietly falling back to the local host.

Remote-aware tool families respect the active environment:

- `run_command` and `project_diagnostics`
- `git_status`, `git_diff`, `git_log` (fixed read-only argv, no shell)
- `read_file`, `search`, `list_dir`, `glob_files` (bounded remote shell reads
  clamped to the session workspace root)

Everything else about the session (journal, policy, model routing) is unchanged
by an environment switch.

## The remote invocation shape

When the environment is not `local`, the dispatcher builds a `tokio::process`
command instead of spawning the program directly. The argv is exact and
inspectable in `crates/fcode-daemon/src/dispatcher.rs`:

```text
wsl.exe -d <distro> -- sh -lc "cd '<posix cwd>' && exec <program> '<arg>' ..."

ssh -o BatchMode=yes -o ConnectTimeout=8 -- <alias> "sh -lc 'cd '\''<posix cwd>'\'' && exec ...'"
```

Details that matter:

- Arguments are shell-quoted before the script is assembled; there is no string
  interpolation of user or model input into the command line.
- Git invocations pin `GIT_PAGER=cat` and `PAGER=cat` so a remote pager can
  never hold the pipe open.
- The working directory is mapped into the environment first: Windows drive
  paths become `/mnt/<drive>/...` for WSL, and UNC WSL paths are translated to
  their in-distro POSIX form.
- SSH runs with `BatchMode=yes`, so authentication is key-based only and the
  process can never sit waiting on an interactive password prompt; connection
  attempts time out at 8 seconds. The host alias is resolved by the system
  `ssh` binary against your ssh config, so ProxyJump, IdentityFile, and port
  settings apply as usual.
- Stdout and stderr drain through the same bounded readers and timeout as
  local shell execution, so a hung remote command cannot hold a session open
  indefinitely.

## Path handling and display

Windows reaches WSL files through UNC paths, and the raw canonical form
(`\\?\UNC\wsl.localhost\<distro>\...`) is ugly and confusing in a transcript.
The daemon parses both `\\?\UNC\wsl.localhost\...` and `\\wsl.localhost\...`
into a distro plus in-distro path, and display paths go through
`clean_display_path`:

| Raw | Shown |
|---|---|
| `\\?\UNC\wsl.localhost\Ubuntu\home\dev\proj` | `wsl://Ubuntu/home/dev/proj` (desktop, TUI, session info) |
| `\\?\C:\work\acme-api` | `C:/work/acme-api` (display only) |

This is presentation only. Execution and the journal keep the canonical path,
and the repo invariant stands: Windows paths are canonicalized, and a denied
canonicalization does not fall back to an unnormalized lexical path.

## Browsing remote folders

Both clients can browse directories inside a remote environment instead of
guessing paths. The daemon serves one endpoint:

```text
GET /api/v1/environments/browse?env=<id>&path=<path>
```

It lists one directory level using the same transport as execution (`wsl.exe`
for a distro, `ssh -o BatchMode=yes` for a host). A missing environment or a
nonexistent path is a clean error, never an empty success. The desktop folder
browser is a modal built on this endpoint; the TUI's `/cd <path>` validates a
remote path through it before switching the workspace.

## Image attachments

Images attach to a prompt turn, and validation happens in the engine, in
`fcode-core`, before the turn is reserved. A bad attachment is a synchronous
`InvalidRequest`; the journal never sees a half-started turn:

| Limit | Value |
|---|---|
| Images per turn | 4 |
| Decoded bytes per image | 8 MiB |
| MIME types | `image/png`, `image/jpeg`, `image/webp`, `image/gif` |
| Encoding | base64 without a data-URL prefix |

The size check uses an upper bound derived from the base64 length, so an
oversized payload is rejected before it is decoded. The HTTP API mirrors the
same rules in its prompt body. The provider layer then serializes attachments
per wire format, for example an OpenAI-style content-part array with one
`image_url` data-URL part per image. An image-only prompt (no text) gets a
fixed inspection instruction rather than an empty user message.

Nothing about attachments changes routing: an image never moves a prompt to a
different provider or model. It reaches the route you selected, and image
capability is a property of that route (see
[Providers and Models](Providers-and-Models)).

## Presentation never hides the journal

The v1.0.1 UI layer is a rendering concern on both clients:

- Grouped tool summaries collapse consecutive same-category calls at render
  time. Each call keeps its own event in the journal, and expanding a group
  (a click on desktop, `Ctrl+G` in the TUI) shows every card. Desktop disclosure
  state lives in a persistent keyed `Set`, keyed incremental updates preserve
  unchanged message DOM, and the transcript only auto-follows when the reader is
  at the bottom (scrolled-up readers keep their anchor position).
- The follow-up queue is client state plus daemon turn scheduling; a queued,
  edited, or cancelled prompt never reaches the journal until it actually
  runs.
- Session info and the Markdown transcript copy are derived views over session
  events and usage totals that already exist.

Clipboard behavior degrades without leaking content: desktop copy uses the
browser clipboard API with an `execCommand` fallback, and the TUI's `/copy`
uses OSC 52 so content crosses the SSH/WSL boundary only if the terminal
supports it, falling back to an in-app buffer.

## See also

- [Home](Home) — the rules the product does not bend.
- [Desktop and TUI Guide](Desktop-and-TUI-Guide) — the same mechanisms as
  user-facing behavior.
- [Providers and Models](Providers-and-Models) — allowlists, routing, and the
  request path.
