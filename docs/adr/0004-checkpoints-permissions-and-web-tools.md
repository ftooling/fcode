# ADR 0004: Durable checkpoints, permission modes, and native web tools

Status: accepted (v1.1.0); permission semantics updated by the v1.2.0 approval gate (ADR-0005 and `fcode-core::ApprovalGate`)

## Context

The Desktop diff view, TUI `/undo`, and the permission pill need real behavior.
v1.0.0 could display a diff but could not revert an edit, and a permission label
without an enforcement point would be misleading. The release also adds
credential-free web and documentation tools, which must not become an SSRF
bypass.

## Decision

1. **Checkpoints.** Before every `edit_file`/`write_file` mutation, the dispatcher
   writes the pre-image under
   `<data>/checkpoints/<session>/<turn>/<call>/{meta.json,old.bin}`, with
   workspace-relative paths, 0700/0600 permissions on Unix, and a 16 MiB cap.
   `/undo` restores the newest turn; a specific turn or call can be restored
   through the HTTP API. A path that leaves the workspace is rejected.
2. **Permissions.** `PermissionRegistry` stores a mode per session. In v1.2.0
   `Plan` is read-only, `Ask` requires the engine approval gate for mutations and
   shell, `Auto-Edit` grants file mutations, and `Swarm-Auto` adds the
   policy-gated shell. The dispatcher still enforces the mode before path
   resolution; the approval gate is an additional journaled round trip.
3. **Web tools.** `web_fetch` and `docs_lookup` require HTTPS, reject userinfo and
   metadata names, resolve DNS, reject blocked addresses, pin the validated
   address into the HTTP client, disable redirects, and cap the body at 1 MiB.
   HTML is converted to Markdown locally; no external service or key is used.
4. **Project diagnostics.** `project_diagnostics` runs a fixed, allowlisted
   command per ecosystem through the existing sandbox/policy path and returns
   structured evidence. It is denied in read-only permission modes.

## Consequences

- The desktop and TUI can reject an edit truthfully; the checkpoint root must be
  cleaned with the session (or data dir).
- Permission modes are visible in the API and enforced even if a client ignores
  the UI.
- Web tools add no runtime dependency beyond `reqwest`/`url` and reuse the existing
  SSRF address classifier.
- Windows/macOS shell execution remains fail-closed; diagnostics that need a
  shell are unavailable there until the OS sandbox is wired.
