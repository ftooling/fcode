# Session Notes

Per-session notes are user-authored annotations stored beside the append-only
SQLite journal. The schema migration v5 adds a `session_notes` table with a
foreign key to `sessions` and cascade delete, so session deletion removes its
notes atomically with journal events.

## Limits and normalization

- Titles are single-line and capped at 120 Unicode characters. An overlong
  title is shortened with `...` and the full title is preserved at the top of
  the body.
- An empty title borrows the first body line. Empty title and body are rejected.
- Bodies are capped at 10,000 characters.
- Terminal escape sequences and disallowed control characters are stripped;
  tabs and newlines are preserved.

## Surfaces

- CLI: `fcode notes list [--session <id>] [--json]`,
  `fcode notes add <session> <title> [--body <text>]`,
  `fcode notes delete <session> <note-id>`,
  `fcode notes export <session> [--output <path>] [--json]`.
- HTTP: `GET|POST /api/v1/sessions/{id}/notes`,
  `DELETE /api/v1/sessions/{id}/notes/{note_id}`,
  `GET /api/v1/notes`, and `GET /api/v1/sessions/{id}/notes/export` (Markdown
  with notes and transcript).
- TUI: `/note <title> [:: body]` adds a note; `/notes` opens the notes overlay.
- Desktop: Inspector Notes tab with add, delete, and transcript export. Export
  transcript downloads include the notes section.

This is a native clean-room implementation of the per-session notes workflow
evaluated from the public `muminkoykiran/session-notes` project. CoALA memory
layers remain the global knowledge substrate; session notes are scoped to one
session.
