# ADR 0012: Session title lifecycle and `SessionRenamed` journal event

- Status: Accepted
- Date: 2026-12-19
- Owners: fcode maintainers

## Context

New sessions previously inherited the workspace folder name (`fcode`) as their
title. The Desktop sidebar, topbar, window title, and TUI session tree therefore
showed duplicate mechanical titles and offered no rename path. OpenCode,
Codex, and Claude Code derive a short title from the first user prompt, keep a
deterministic fallback when the model is unavailable, and allow explicit
renames without letting a late background response overwrite the user.

fcode's session journal is append-only and the session projection stores the
title. Title changes therefore need to be event-sourced so replay and snapshots
remain consistent across CLI, TUI, Desktop, ACP, and MCP surfaces.

## Decision

1. Add `SessionEventKind::SessionRenamed { title: String, origin: TitleOrigin }`
   to the protocol schema, where `origin` is `provisional`, `generated`, or
   `manual`. The event fits the existing IPC frame limits and is serialized with
   the same schema version as other journal events. Manual origin locks the
   title against provisional or generated overrides even if the user chose a
   title equal to the placeholder or workspace name.
2. Default a new session without an explicit title to the neutral placeholder
   `New session` instead of the workspace folder name.
3. On the first user message of an untitled session, the engine appends a
   deterministic provisional `SessionRenamed` event derived from a normalized,
   bounded summary of the prompt.
4. The engine then spawns a bounded (15 s) background title request using the
   session's active model route via `ModelBackend::generate_title`. The
   provider backend uses a minimal no-tool chat request and asks for a 3-6 word
   title. Backends that do not implement title generation, or provider
   failures/timeouts, leave the provisional title untouched (no hidden fallback).
5. A generated title is applied only when the latest `SessionRenamed` origin is
   not `manual` and the current stored title still equals the provisional title,
   so a manual rename always wins over a late model response. Manual renames go
   through `SessionEngine::rename_session`
   (`POST /api/v1/sessions/{id}/rename`) and are validated to 1..=100
   characters without control characters or surrounding/duplicate whitespace.
6. Clients subscribe to `session_renamed` journal events (and snapshots) to
   update the sidebar, topbar, window title, and TUI session tree in real time.
   The TUI adds `/rename <title>`; Desktop adds a rename modal from the topbar
   title, session-row edit affordance, and `/rename`.

## Consequences

- Journal schema changes are additive; old journals without `SessionRenamed`
  remain readable. Existing snapshots keep their stored title until a rename
  event is appended.
- Session titles are no longer used as workspace identity. Clients continue to
  show the workspace separately in project headers and breadcrumbs.
- The background title request never blocks the main assistant turn and cannot
  consume tool calls or emit tool events.
- Tests cover the provisional title, background refinement, manual-rename
  precedence, model-failure fallback, HTTP validation/persistence, and TUI
  reducer handling of `session_renamed`.
