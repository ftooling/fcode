# ADR 0020: Sandboxed managed worktree git commands

Status: accepted (v1.1.0)

## Context

The daemon runs managed worktree operations with its own privileges: worktree
creation and removal, inspection and status, reviewable patch generation, and
patch application. Repository-controlled `.git/config`, included configuration,
`config.worktree`, `.gitattributes`, and `info/attributes` can define clean,
smudge, and process filters, hooks, merge drivers, textconv or external diff
commands, fsmonitor hooks, pagers/editors, and credential/ssh/gpg helpers. A
sandboxed session can write those shared repository files, so treating them as
operator-owned is not a valid boundary. Running such commands with daemon
privileges crosses the session sandbox.

## Decision

1. **OS sandbox for managed git.** Every managed git invocation runs through
   `fcode-daemon sandbox-exec` with network restricted: fully denied by
   Seatbelt on macOS and by the absent `internetClient` capability under the
   Windows AppContainer; on Linux Landlock network rules deny every TCP
   connect and bind, and because Landlock's network access class (ABI 4)
   contains only TCP rights, UDP, ICMP and raw sockets are not covered there.
   A kernel that cannot enforce the sandbox fails the call instead of running
   it unsandboxed.
   `SandboxPolicy` supports additional scoped writable roots so the repository
   root and the managed `.fcode-worktrees` directory are writable while writes
   elsewhere (including marker files outside the workspace) are denied by
   Landlock, Seatbelt, or AppContainer. When the helper is unavailable,
   git-native hardening is still applied; because nothing then contains a
   repository-configured program outside the sandbox, the `-c` neutralisation
   overrides are derived from the configuration of the very path the managed
   command runs in - not from a probe of the repository root shared with the
   other worktrees, since a session may replace its own worktree's `.git`
   pointer with a repository of its own whose drivers such a probe never
   reads. Derivation is one git call immediately before the exec, so a
   driver introduced into that configuration between the probe and the exec
   falls into a small residual window the helper-less path shrinks but cannot
   close; a kernel-enforced sandbox has no such window because the driver
   then runs confined.
2. **Git-native command suppression.** Managed invocations start from a cleared
   environment (so an inherited `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`,
   or `GIT_CONFIG_PARAMETERS` cannot redirect a managed call) and re-add only
   safe platform variables, ignore system/global configuration and attributes,
   disable hooks, fsmonitor, pager, editor, ssh/gpg programs, credential
   helpers, aliases, submodule recursion and lazy fetch, and pass
   `--no-ext-diff --no-textconv --no-color --no-renames`. Patch generation
   pins `--src-prefix=a/ --dst-prefix=b/` so a repository `diff.noprefix`
   cannot retarget the reviewed patch, and a changed submodule (gitlink)
   pointer is refused rather than silently dropped by `--ignore-submodules=all`.
   Filter, merge, diff, credential, alias, gpg, and submodule command
   definitions discovered in repository, included, and worktree configuration
   are overridden on the same command line, closing the check/use gap for those
   overrides. Because the operator's own configuration is ignored, each managed
   call re-adds exactly the operator's `safe.directory` values (read from their
   global/system configuration, never from the repository) plus the repository
   root and its linked-worktree git directories, each path only after the
   operator's own git accepts it. The wildcard `*` is never passed, so git's
   ownership check stays in force while trusted folders keep working.
3. **Filtered files fail closed.** Patch generation inspects changed and
   untracked paths with `git check-attr`; a path that requires a filter (such as
   Git LFS) is refused with a clear error instead of producing an unfiltered or
   wrong patch. Negative regression tests assert that clean, smudge, and process
   filter marker files never appear during diff, create, apply, or remove.

## Consequences

- Repository-defined commands cannot execute with daemon rights during managed
  worktree calls.
- Git LFS repositories are not patched automatically; users must convert
  filtered files outside managed worktree review before applying.
- The sandbox helper gains optional `--no-network` and `--rw <path>` arguments
  while preserving the existing `sandbox-exec <workspace> -- <program>` form.
- On Windows, an explicit write ACE for an out-of-workspace `--rw` root lives
  exactly as long as the sandbox launches that requested it: the last one to
  exit revokes it, and a later launch must request the root again. A helper
  killed before revoking leaves its entry behind; the next launch requesting
  that root detects (via the usage lock) that no launch is using the root and
  strips the stale entry before re-granting, so the shared profile SID never
  durably carries a write grant that no running command asked for. A root no
  command ever requests again keeps the entry until the workspace profile is
  removed.
