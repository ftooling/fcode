# ADR 0022: One data folder and one config folder for every surface

Status: accepted (v1.1.0)

## Context

Issue #114: all surfaces are supposed to share one daemon and one journal, but
the folder that holds the journal depended on which program started the
daemon. Five private resolvers disagreed: the Desktop shell used
`%LOCALAPPDATA%\fcode` on Windows and honored `XDG_DATA_HOME`, the daemon,
CLI, and TUI always used `~/.local/share/<app>`, and `extensions::config_dir()`
ignored the profile suffix and `XDG_CONFIG_HOME` while `fcode-provider`
honored both. On Windows one user therefore got two journals behind the same
port, and the Desktop "open mcp.json" button opened a file the daemon did not
read.

## Decision

1. **One resolver per folder in `fcode-protocol`.** `paths::data_dir()` and
   `paths::config_dir()` are the only folder resolvers in the workspace. The
   daemon (`schedule::data_dir`), the CLI wrapper, the TUI, the Desktop
   shell, and the extensions config resolver delete their private copies and
   delegate. `fcode-provider::config_store::config_dir` keeps its public
   signature and delegates too; its rule is the kept rule for config.
2. **Data folder rule.** `FCODE_DATA_DIR` when non-empty; else the platform
   rule: `%LOCALAPPDATA%\<app>` on Windows, absolute `$XDG_DATA_HOME/<app>`
   elsewhere, else `~/.local/share/<app>`; `<app>` carries the active profile
   suffix. Then one compatibility step: when the platform rule and the old
   default `~/.local/share/<app>` differ, only the old folder holds a
   `fcode.sqlite3` journal, the old folder stays in use. The journal probe is
   a function argument of the pure resolver core, so every row of the table
   is testable without a filesystem. An empty journal is a journal.
3. **Config folder rule.** The kept `fcode-provider` rule:
   `FCODE_CONFIG_DIR`; else `%APPDATA%\<app>` on Windows,
   `$XDG_CONFIG_HOME/<app>` elsewhere, else `~/.config/<app>`, relative
   fallback `.config/<app>`.
4. **Nothing moves; the doctor explains the rest.** When both folders hold a
   journal the platform folder is used. A daemon started without
   `FCODE_DATA_DIR` prints one line to its stderr when it opens that folder's
   journal (the wrapper redirects that to `daemon.log`); a daemon started by
   the Desktop app receives `FCODE_DATA_DIR` and does not print it, so there
   only `fcode doctor` reports. `fcode doctor` names both folders and states
   how to open the other one: end fcode and its daemon, set `FCODE_DATA_DIR`
   to the other folder, start fcode again. No shell command is printed: it
   breaks with paths containing spaces or `$`, and a running daemon keeps the
   other folder open. When plugins, skills, or a `plugins.json` file sit in
   an old profile-less config folder (the `~/.config/fcode` fallback, or
   `%APPDATA%\fcode` on Windows dev and rc runs), `fcode doctor` names that
   folder too. No copy, no merge, no delete.

## Why not a move

An automatic relocation was the first design and was dropped. Moving user
data is the only part of this change that can fail: it can break halfway
between the WAL and the main database, it cannot be safe against a running
daemon that does not answer `/healthz`, and a user who goes back to v1.0.10
loses sight of their sessions because the data no longer sits where that
release looks for it. The journal-existence fallback above answers the same
problem with a handful of lines in one pure function that only ever reads two
paths, keeps old and new releases pointed at the same folder, and rolls back
for free.

## Consequences

* One journal per machine and profile: the Desktop app, the CLI, and the TUI
  read and write the same sessions, and the Desktop "open mcp.json" button
  opens the file the daemon actually reads.
* Upgrading costs nothing and reverting is safe: data never moves, so an
  older release still finds the sessions in the folder it expects.
* A machine that deliberately holds two journals keeps both; nothing merges
  or vanishes, and `fcode doctor` names both folders plus the manual steps
  that open the other.
* Windows `%LOCALAPPDATA%\fcode` is also the per-user install root; the Tauri
  NSIS uninstaller deletes only the files it installed and never the journal.

## Verification

The resolver table in `crates/fcode-protocol/src/paths.rs` covers Windows,
Linux with and without `XDG_DATA_HOME`, both journals, neither journal,
legacy-only, `FCODE_DATA_DIR`, and the profile suffix against an injected
journal probe, and names the old profile-less config folders (the
`~/.config/fcode` fallback and Windows `%APPDATA%\fcode` for dev and rc
profiles) against an injected probe that counts plugins, skills, or a
`plugins.json` file.
`crates/fcode-daemon/tests/one_data_folder.rs` repeats the
rows against real files in temporary folders only (never the folders of the
host, no daemon started) and asserts every surface returns the same folder.
The TUI, Desktop, provider, and daemon tests assert each surface delegates
to the shared resolver.
