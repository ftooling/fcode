# ADR 0018: Detached Turns and Workspace Mutation Locks

- Status: accepted (v1.0.6)
- Date: 2026-12-23
- Context: v1.0.6

## Context

Two reliability gaps appeared with multiple clients sharing one daemon:

1. A prompt submitted over HTTP could be lost from the caller's perspective
   when the Desktop window closed or a network connection dropped, even though
   the host daemon is a long-lived shared process. Turns must be owned by the
   daemon, not by an HTTP request future, and reconnecting clients must be able
   to replay durable journal events.
2. Desktop and TUI sessions can mutate the same repository concurrently. Git's
   `.git/index.lock` is advisory locking that fails rather than queues, and
   overlapping file tools can interleave. A daemon-wide lock keyed by canonical
   repository root is required, with crash behavior that never leaves stale
   locks held and never re-executes orphaned tool calls.

## Decision

### Detached turns

- `POST /api/v1/sessions/{id}/prompt` validates attachments and reserves the
  active turn slot synchronously with `SessionEngine::begin_prompt_with_images`,
  then spawns a daemon-owned Tokio task (`TurnRuntime::spawn_turn`). The task
  runs the engine turn, records anonymous telemetry, stores the completion, and
  releases the active slot through the engine's existing RAII guard.
- The runtime stores the active turn id and an abort handle in daemon session
  state. HTTP callers wait on a `watch` channel; dropping the HTTP future drops
  only the waiter, never the task. Callers can opt into `async: true` to receive
  an accepted `turnId` immediately, inspect progress at
  `GET /api/v1/sessions/{id}/turn`, and replay events through the existing
  subscribe-first SSE stream (`/api/v1/sessions/{id}/stream`) or the events API.
- The Desktop shell launches `fcode-daemon` detached (own process group on Unix;
  `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW` on Windows),
  reuses an existing healthy daemon on reopen, and re-attaches by loading the
  session journal and status.

### Workspace mutation locks

- `WorkspaceLockRegistry` in `crates/fcode-daemon/src/workspace_lock.rs` keys
  locks by the canonical git worktree root discovered with `gix` (falling back
  to canonical cwd for non-git workspaces). Each root has an in-process async
  FIFO mutex plus an OS advisory file lock under the daemon data directory.
- Mutation tools (`write_file`, `edit_file`, `delete_file`, and mutating `git`
  subcommands in `run_command`) acquire the root guard for the whole tool call.
  Contention queues with a bounded 30 second wait and surfaces a structured
  `workspace_lock_busy` tool error; queue/holder status is exposed at
  `GET /api/v1/workspace-locks`.
- The guard releases both the file lock and queue slot in `Drop`. The kernel
  releases the advisory lock on `SIGKILL`, so a restart can re-acquire the root
  immediately. Sidecar files are named `.guard` and stale unlocked sidecars are
  cleaned on registry startup. Engine startup recovery continues to reconcile
  orphaned write-ahead tool claims as `indeterminate` without re-executing side
  effects.

## Consequences

- Closing the Desktop window does not interrupt active turns; a reopened client
  reads the completed journal and assistant message.
- Concurrent sessions cannot corrupt `.git/index.lock` or interleave mutating
  operations in one repository, and multi-process daemons sharing a root still
  serialize through the advisory file lock.
- Long-running shell commands that are not mutating git commands are not
  globally serialized, avoiding false coupling between read-only builds and
  unrelated sessions.
