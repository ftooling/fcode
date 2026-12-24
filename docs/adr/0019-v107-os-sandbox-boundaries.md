# ADR 0019: Native OS shell sandbox boundaries for macOS and Windows

Status: accepted (v1.0.7)

## Context

v1.0.6 confined allowlisted shell commands with Linux Landlock through the
`fcode-daemon sandbox-exec` helper, while Windows and macOS failed shell
execution closed. The v1.0.7 release needs equivalent workspace write
confinement on macOS Seatbelt and Windows AppContainer without loosening the
existing shell allowlist, environment sanitization, path policy, or SSRF guard.

## Decision

1. **macOS Seatbelt.** `fcode-tools::sandbox::seatbelt_profile` builds an SBPL
   profile with a permissive read base, explicit denies for `~/.ssh`, `~/.aws`,
   `~/.gnupg`, and fcode config stores, a global `file-write*` deny, and
   write allows only for the canonical workspace, `workspace/.fcode-tmp`, and
   `/dev/null`, `/dev/zero`, `/dev/tty`, `/dev/urandom`, `/dev/random`.
   `seatbelt_command` runs the child through `/usr/bin/sandbox-exec -p`. With
   `allow_network = false`, the profile emits `(deny network*)`.
2. **Windows AppContainer.** `fcode-winjob::appcontainer::run` creates or
   derives a deterministic per-workspace AppContainer profile
   (`fcode-ws-<workspace hash>`), grants the security principal full access to
   the workspace and scoped temp directory plus read/execute access to the
   program and toolchain roots, and launches the child with
   `PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES` inside a kill-on-close Job
   Object. The `internetClient` capability SID is granted only when
   `allow_network` is true. The Win32 FFI remains isolated in `fcode-winjob`.
   Residual AppContainer defaults remain: the container can write its own
   profile storage and locations whose DACL grants `ALL APPLICATION PACKAGES`;
   the escape test checks ordinary user temp paths outside the granted
   workspace.
3. **Unified helper path.** `WorkspaceDispatcher::run_command` always routes
   local shell commands through `fcode-daemon sandbox-exec <workspace> --
   <program> <args>`. The helper applies Landlock on Linux, wraps Seatbelt on
   macOS, and launches AppContainer on Windows; missing helpers or sandbox
   setup failures exit 126 (fail closed).
4. **Real escape tests.** `crates/fcode-tools/tests/sandbox.rs` keeps the
   Linux Landlock probe and adds a real macOS Seatbelt probe and a real
   Windows AppContainer probe. CI runs them on `macos-15`, `windows-latest`,
   and `ubuntu-24.04` respectively: workspaces writes succeed and outside
   writes are denied.
5. **Desktop PTY boundary.** The desktop PTY keeps the existing Linux
   Landlock helper path; Windows/macOS PTY sessions still use the fixed shell
   command surface documented in the Security Model. Daemon-managed shell tool
   execution is sandboxed on all three OS targets.

## Consequences

- macOS and Windows shell tools now run real allowlisted programs under OS
  confinement instead of always failing closed.
- Network access in a shell command follows `SandboxPolicy.allow_network`;
  macOS emits a Seatbelt network deny and Windows omits the AppContainer
  internet capability when disabled.
- Known residual risk is unchanged: allowlisted build tools can execute
  project-defined build scripts inside the workspace boundary. Landlock,
  Seatbelt, and AppContainer limit filesystem/network reach but do not review
  code.

## Alternatives

- Keeping shell fail-closed on Windows/macOS was rejected because it breaks
  core cross-platform workflows and leaves the v1.0.7 platform contract
  incomplete.
- Calling `sandbox-init` directly in `fcode-tools` was rejected because that
  crate forbids unsafe code; wrapping `/usr/bin/sandbox-exec` keeps profile
  generation pure and testable.
- Using a single shared AppContainer profile for every workspace was rejected
  because ACL grants would accumulate across workspaces and let a sandboxed
  child read a previously authorized workspace.
