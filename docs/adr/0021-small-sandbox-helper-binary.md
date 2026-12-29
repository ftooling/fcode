# ADR 0021: Small sandbox helper binary

- Status: Accepted
- Date: 2026-12-29
- Supersedes (in part): ADR 0020 (the helper binary through which managed git
  calls are launched; the containment policy itself is unchanged)

## Context

Every sandboxed git call and every sandboxed shell command starts a helper
process. Until now that helper was always the daemon executable answering
`sandbox-exec` (`fcode-daemon sandbox-exec`, ADR 0020), a debug image of
34 MB. The cost of starting a process is dominated by work Windows performs
before the program's first instruction - image load and any antivirus
scan of it - so the helper's size is paid per call, not per session.

Measurements on a development Windows host (median of repeated launches of
an unmodified executable that exits immediately):

| executable | image size | ms per launch |
| --- | --- | --- |
| `fcode-daemon.exe` (debug) | 34.5 MB | 229 ms |
| a 0.1 MB Rust binary | 0.1 MB | 28 ms |

The same flow on a hosted runner pays the same load plus a real-time
antivirus scan of a freshly written, unknown-hash binary on every launch.
A `worktree diff` request runs roughly a dozen sandboxed git calls; with
the daemon as helper the pre-main cost alone dominated the request budget,
and the Windows CI runner timed such a request out at its 30 s client
deadline while the identical flow measured seconds locally. The in-launch
phases (profile, ACL grants, `CreateProcess`) measured under 100 ms in
total and were not the cause.

## Decision

Add a dedicated helper binary, `fcode-sandbox`, built from
`crates/fcode-winjob` (linking only the AppContainer launcher, 0.5 MB
debug) and speaking the same command line as `fcode-daemon sandbox-exec`,
including an optional leading `sandbox-exec` token so existing callers work
unchanged.

- Policy sharing: the per-workspace temporary directory name, the read-only
  root defaults, and the helper-binary lookup live in
  `fcode-winjob::sandbox_spec`, which the daemon's subcommand and the helper
  both use, so the two entry points cannot drift.
- Resolution order (shared, `sandbox_spec::find_helper_binary`): an explicit
  `FCODE_SANDBOX_HELPER` override is used verbatim (pointing it at a
  non-existent file remains the way to disable the helper); otherwise the
  small helper is preferred next to the calling executable, then the daemon
  as fallback. Unix has no helper-based git path and keeps resolving the
  daemon only.
- The daemon keeps its `sandbox-exec` subcommand unchanged for installs and
  callers that predate this binary; a missing `fcode-sandbox.exe` degrades
  to today's behavior, never to an unguarded call.
- Releases ship `fcode-sandbox.exe` next to the other Windows binaries
  (SignPath-staged, fidelity-gated, NSIS sidecar, zip, install script - the
  install script tolerates archives that predate it).
- Non-UTF-8 argv: both entry points parse `OsString` end to end. The daemon
  subcommand previously collected `std::env::args()`, which panics on the
  Linux `args()` iterator for non-UTF-8 bytes; a managed diff over a
  Latin-1 file name reached the helper as an argument and the helper died
  before git ran. That latent crash was masked only because unit-test runs
  historically lacked a built helper binary.

## Consequences

- Per-launch helper cost scales with a 0.5 MB image instead of 34 MB; the
  remaining git-process cost is unchanged.
- The helper's argument grammar is a second entry point for the same
  policy; unit tests lock the grammar (including a non-UTF-8 operand
  round-trip) and `sandbox_spec` locks the lookup shape. A grammar change
  must be mirrored in the daemon subcommand or, better, extracted next to
  the spec module.
- Any future change to grants or read-only roots is made once, in
  `sandbox_spec` / `appcontainer`, and is automatically shared.
- The size-vs-launch table above should be re-measured if the platform
  behaviour changes; it is the quantitative basis for keeping this binary
  small. Do not add dependencies to `fcode-winjob` casually: its image is
  the per-sandbox-call tax.
