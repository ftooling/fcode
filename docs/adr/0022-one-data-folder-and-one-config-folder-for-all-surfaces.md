# ADR 0022: One data folder and one config folder for every surface

Status: accepted (v1.1.0)

## Context

Issue #114: all surfaces are supposed to share one daemon and one journal, but
the folder that holds the journal depended on which program started the
daemon. Five private resolvers disagreed:

| Surface | Windows | Linux and macOS |
|---|---|---|
| Desktop `data_dir()` | `%LOCALAPPDATA%\fcode` | `$XDG_DATA_HOME/fcode`, else `~/.local/share/fcode` |
| Daemon/CLI `schedule::data_dir()` | `%USERPROFILE%\.local\share\fcode` | always `~/.local/share/fcode` |
| TUI `data_dir()` | same as daemon | same as daemon |
| Desktop `daemon_data_dir()` (the "open mcp.json" button) | `%USERPROFILE%\.local\share\fcode`, no profile suffix | `~/.local/share/fcode`, no profile suffix |
| `extensions::config_dir()` | `%APPDATA%\fcode`, no profile suffix | `~/.config/fcode`, ignoring `XDG_CONFIG_HOME` and the profile |

On Windows a user therefore got two journals behind the same port, and which
history an app showed depended on which process started the daemon first. On
Linux the same split appeared whenever `XDG_DATA_HOME` was set, so the
documented promise of `$XDG_DATA_HOME/fcode` was kept only by the Desktop app.
Plugins and skills of one profile could live in a different folder from
providers and settings, because the extensions resolver ignored the profile
suffix and `XDG_CONFIG_HOME` while `fcode-provider` honored both.

## Decision

1. **One resolver per folder in `fcode-protocol`.** `paths::data_dir()` and
   `paths::config_dir()` are the only resolvers in the workspace. The crate is
   the lowest dependency all five surfaces already share, and the rules need
   nothing beyond the standard library. Every private copy is deleted: the
   daemon (`schedule::data_dir`), the CLI wrapper, the TUI, the Desktop shell
   (`data_dir()` and `daemon_data_dir()`), and the extensions config resolver.
   `fcode-provider::config_store::config_dir` keeps its public signature and
   delegates to the shared resolver; its rule is the kept rule for config.

2. **Data folder rule** (environment injectable, so every branch is testable
   on every host): `FCODE_DATA_DIR` when non-empty; on Windows
   `%LOCALAPPDATA%\<app>`; elsewhere `$XDG_DATA_HOME/<app>` when set and
   absolute; else `~/.local/share/<app>` from `HOME`, then `USERPROFILE`.
   `<app>` always carries the active profile suffix (`fcode`, `fcode-dev`,
   `fcode-rc`).

3. **Config folder rule** — the kept `fcode-provider` rule:
   `FCODE_CONFIG_DIR` when non-empty; on Windows `%APPDATA%\<app>`; elsewhere
   `$XDG_CONFIG_HOME/<app>`; else `~/.config/<app>`; relative fallback
   `.config/<app>`.

4. **One-time crash-safe relocation, owned by the daemon.** Before opening the
   journal — and only when the effective journal path is exactly the default
   `fcode.sqlite3` inside the unified data folder and `FCODE_DATA_DIR` is
   unset — `fcode-daemon` moves the old default folder's content
   (`HOME`/`USERPROFILE/.local/share/<app>`) into the new one. The rules:
   * Only the old folder has a journal: the whole folder moves (journal with
     `-wal`/`-shm`, `schedules.json`, `mcp.json`, logs, `updates/`,
     `checkpoints/`, `ipc/`, ...). Nothing is ever overwritten: an existing
     destination file always wins and its source stays in place.
   * The journal trio moves write-ahead — WAL, then SHM, then the main
     database — and a JSON marker in the destination records the pass. A crash
     in the middle never leaves a main database without its WAL, and the next
     default start finishes the job from the marker.
   * Both folders have a journal with sessions: the new folder is used,
     nothing is touched, one line goes to `daemon.log`, and `fcode doctor`
     names both folders. Journals are never merged or deleted automatically.
   * An empty journal without sessions does not count as data; the probe in
     `fcode-memory::journal_contains_sessions` opens the database strictly
     read-only and any probe failure counts as "has data".
   * A daemon that answers `GET /healthz` on the profile port may hold the old
     journal open: nothing moves while it runs.

5. **Plugins and skills in the old config folder are copied, not moved.** The
   legacy folder (`~/.config/fcode`, written without profile suffix and
   without `XDG_CONFIG_HOME`) can simultaneously be another profile's live
   folder — moving from it would silently rob the stable profile when a dev
   profile starts first. `plugins/`, `skills/`, `plugins.json`, and
   `plugins-enabled.json` are therefore copied (atomically staged, never
   overwriting) into the unified config folder. Credentials
   (`providers.toml`, `settings.toml`, `workspaces.toml`) are not copied: they
   always belonged to exactly one profile.

6. **Windows install folder overlap is safe.** `%LOCALAPPDATA%\fcode` is now
   also the per-user install root (binaries live in `bin\` and the Tauri NSIS
   `INSTDIR` is `%LOCALAPPDATA%\fcode`). The Tauri NSIS uninstaller deletes
   only the files it installed plus a non-recursive `RMDir "$INSTDIR"`, and
   its optional "delete app data" removes `$LOCALAPPDATA\dev.fcode.desktop`
   (the bundle id), never `$LOCALAPPDATA\fcode`; the update flow runs the
   installer in place, which overwrites only installed files. The journal
   therefore survives uninstall and update. This was verified against the
   Tauri v2 NSIS template and recorded here; installer sources need no change.

## Consequences

* One journal per machine and profile: opening the Desktop app and the TUI
  shows the same sessions, and the Desktop "open mcp.json" button opens the
  file the daemon actually reads.
* The first default daemon start after the upgrade does a small filesystem
  move; the log records it, `fcode doctor` reports leftovers, and a crash
  cannot lose or overwrite session data.
* Environments that deliberately point `FCODE_DATA_DIR`/`--db` elsewhere (CI,
  the eval harness, multi-profile scripts) never trigger the move.
* `fcode doctor` gained a legacy-journal line that names both folders.

## Verification

`crates/fcode-daemon/src/migration.rs` covers: move of a full old folder,
both-journals conflict, empty-journal gate, crash injection after every step
count (a second start must always finish without loss), no-clobber conflicts,
running-daemon refusal, journal-gate overrides, doctor notes, and the
plugins/skills copy. `crates/fcode-daemon/tests/one_data_folder.rs`, the
`fcode-protocol` matrix, the TUI and Desktop unit tests, and the provider
test each restate the rule independently and assert every surface returns the
same folder for the same environment.
