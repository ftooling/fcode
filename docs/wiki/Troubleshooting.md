# Troubleshooting

Symptom → cause → fix. Every error string quoted here is one the code actually
produces.

## Start with `fcode doctor`

```bash
fcode doctor
```

Expected output on a healthy install:

```text
fcode doctor
  ✓ data dir /home/user/.local/share/fcode
  ✓ daemon http://127.0.0.1:8899
  ✓ credentials: openai, anthropic, ollama
  ✓ fcode-daemon /home/user/.local/bin/fcode-daemon
  ✓ fcode-tui /home/user/.local/bin/fcode-tui
doctor: OK
```

A non-zero exit prints `doctor: N check(s) failed`. The three failing checks are
the data directory, the daemon, and credentials; a missing sibling binary is
reported with `! … not found next to fcode` but does not fail the run.

## Install and upgrade

| Symptom | Cause | Fix |
|---|---|---|
| `install.sh` / `install.ps1` checksum mismatch or download error | interrupted download or pinned `FCODE_VERSION` missing | retry against [ftooling/fcode Releases](https://github.com/ftooling/fcode/releases) or set `FCODE_VERSION=1.0.6` |
| `fcode update --check` reports checks disabled | package-manager install or `FCODE_NO_UPDATE_CHECK=1` set | update through your package manager, unset the env var, or run `fcode update` |
| `pnpm --dir website install --frozen-lockfile` fails in CI | `package.json` changed without the lockfile | commit the regenerated `website/pnpm-lock.yaml` |

## Credentials and models

| Symptom | Cause | Fix |
|---|---|---|
| `missing credential: environment variable OPENAI_API_KEY` | the key is not in the environment or `~/.config/fcode/secrets.env` | add it to `~/.config/fcode/secrets.env` or export it in your shell profile, then reload providers |
| `missing credential for provider \`openai\`` | the preset's variable is unset | `export OPENAI_API_KEY=...`, or remove the preset you do not use |
| `ModelNotAllowed` | the route is not on the allowlist | `fcode models` to list valid routes; a custom provider needs its own `chat_models` entry |
| `fcode doctor` shows `! credentials: none` | no key found at all | set at least one of `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`; local Ollama, LM Studio, llama.cpp, and vLLM need none |
| a preset you expected is missing | its credential variable is absent, or `FCODE_DISABLE_PRESETS=1` | export the variable or unset the flag; an explicit `providers.toml` entry with the same name always wins |
| no ready route when starting a run | nothing registered yet | `/connect` to search and connect, or `fcode providers connect <id>` |

::: tip Readiness is not a live request
`fcode providers` and `fcode models` show whether a credential **exists**. They
do not prove the upstream accepts it. For an opt-in live turn on a local
server:

```bash
fcode run --model ollama/llama3.2:3b \
  "Read README.md and summarize the architecture in three bullets."
```
:::

## Tools denied mid-turn

| Error text | Cause | Fix |
|---|---|---|
| ``tool `edit_file` is denied in ask mode; switch to auto-edit to allow mutations`` | the session permission mode is `ask` or `plan` | desktop: `/permissions` or the permission pill · API: `POST /api/v1/sessions/{id}/permission` with `{"mode":"auto-edit"}` |
| ``tool `run_command` is denied in plan mode; switch to swarm-auto to allow shell execution`` | `plan` is a strict read-only mode | switch to `ask` (approval) or `swarm-auto` (autonomous shell) |
| ``tool `edit_file` is denied: this swarm role is read-only`` | planner, critic, architect, scout, reviewer, or researcher session | use a coder/tester worker; the role check runs before the mode check |
| ``unknown permission mode `foo`; use ask, plan, auto-edit, or swarm-auto`` | bad value on the API | use one of the four canonical names (aliases: `auto`, `auto_edit`, `swarm`, `swarm_auto`) |

## Shell

| Symptom | Cause | Fix |
|---|---|---|
| every `run_command` fails on Windows or macOS with exit 126 | the OS sandbox helper could not start or a native ACL/Seatbelt profile setup failed | check that `fcode-daemon` sits next to the CLI/desktop binary and that the workspace is writable; file edits, TUI, desktop, MCP, and ACP still work |
| `command \`python\` is not on the shell allowlist` | `python` is not on the default shell allowlist | use an allowlisted tool, or run it outside fcode; interpreters are denied by default even after extending the allowlist (`command \`python\` is denied`) |
| shell is entirely disabled | `FCODE_DENY_SHELL` is set to anything other than `0`, `false`, `no`, `off`, `allow` | unset it or set `FCODE_DENY_SHELL=0` |
| a command times out | hard 180-second limit with `kill_on_drop` | split the work; cancellation after the fact is best-effort |

::: warning Residual risk
Allowlisted build tools (`cargo`, `pnpm`, `git`) can execute project-defined
build scripts. Landlock limits filesystem writes but does not review code.
Treat untrusted repositories as untrusted input.
:::

## Web tools

| Error text | Cause | Fix |
|---|---|---|
| `web access requires https://` | the scheme is not HTTPS | use an `https://` URL; plain HTTP is never allowed |
| `URL must not contain credentials` | `user:pass@` in the URL | move the credential to a header-producing service, or drop it |
| ``host `169.254.169.254` is not publicly routable`` | metadata, loopback, link-local, private, `*.local`, or `*.internal` host | this is the SSRF guard working; fetch from a public HTTPS host |
| `docs_lookup` rejects a package name | only crates.io, docs.rs, registry.npmjs.org, pypi.org, api.github.com are reachable | pass a valid package name (`owner/repo` for GitHub) |

Bodies are capped at 1 MiB with a 20-second overall timeout and redirects off,
so a slow or redirecting host fails rather than hanging the turn.

## Swarm

| Symptom | Cause | Fix |
|---|---|---|
| run stops with `InvalidPlan` | the planner did not return a JSON array of tasks with valid roles | retry; check the planner route with `fcode models` |
| run stops with `Rejected` | the critic did not return `{"verdict":"approve"}` | retry, or pin a different `--critic-model` |
| `!! conflict on <path>` and a worker fails | two workers declared the same logical path | give tasks disjoint `write_paths`, or lower `--parallel` |
| workers are always serial | `--no-worktrees` was passed | drop the flag; a shared workspace forces serial execution |
| nothing starts | the workspace was not confirmed | check the TUI status line, then `/cd` into the repository first |

A critic fallback only happens when you configured one, and then as an explicit
`RouteChanged { from, to, reason }` event: never a silent swap.

## TUI

| Symptom | Cause | Fix |
|---|---|---|
| <kbd>a</kbd>/<kbd>s</kbd>/<kbd>d</kbd> do nothing | there is no pending approval card | switch to `ask` mode and run a mutating tool; the card appears when the engine journals `ApprovalRequested` |
| the transcript scrolls away while output streams | scroll turns follow mode off | press <kbd>End</kbd> to resume following |
| the view feels cramped | the inline viewport is 34 lines | <kbd>Ctrl</kbd>+<kbd>G</kbd> toggles full-screen; the default launch is already full-screen |
| a slash command is rejected | it is not in the registry | `/help` is searchable and lists every command; unknown input lands as ``unknown command `/foo` `` |
| output tears mid-frame | the terminal is not honoring DECSET 2026 | fcode emits synchronized-output escapes in both viewports; update a terminal that ignores them |

## Desktop

| Symptom | Cause | Fix |
|---|---|---|
| the app does not start on Windows | WebView2 runtime missing | install the WebView2 runtime |
| the app does not start on Linux | WebKitGTK 4.1 / GTK 3 development packages missing | install them from your distribution |
| `fcode-desktop` cannot reach the daemon | the daemon is not on `http://127.0.0.1:8899` | run `fcode doctor`; set `FCODE_DAEMON_URL` if you relocated it |
| attachments do nothing in the browser | they require the Tauri runtime | build with `pnpm --dir apps/desktop tauri build` |
| a custom provider does not appear | `providers.toml` was changed on disk | restart the daemon; the desktop's Settings form validates before writing |
| a raw config save is rejected | the JSON shape or TOML does not parse | fix the document; the save is validated before it touches disk, so the file on disk is still the last valid one |
| the terminal tab runs the wrong shell | the program is fixed: `powershell.exe` on Windows, `bash` elsewhere | callers cannot inject a program path by design |

## Extensions

| Symptom | Cause | Fix |
|---|---|---|
| `no skills found · add .agents/skills/<name>/SKILL.md` | no installed skill in either scope | create the file, or install one (the built-in `swarm` skill is always listed) |
| `skills install` rejects the pin | `--pin` must be exactly 40 hex characters | pass a commit SHA; branch and tag names are refused |
| skill install rolls back | no `SKILL.md` at the repository root | fix the upstream repository layout |
| plugin shows as `off` | discovered but not enabled | `fcode plugins enable <name>` |
| plugin manifest rejected | capability or executable outside the allowed shapes | capabilities ∈ `process`, `files`, `network`; executables must be bare names with no path separator |
| connector added but no MCP server starts | the command needs `npx` on `PATH` | install Node 22+, or point the connector at a local binary |
| a remote MCP server is rejected at add time | the URL resolves to loopback, private, link-local, or metadata space | point it at the server's public HTTPS endpoint; the SSRF guard has no exceptions |

## Memory

| Symptom | Cause | Fix |
|---|---|---|
| `refusing to delete '<layer>' memory without --yes` | prune is destructive and fail-closed | add `--yes` deliberately; the TUI will not do it for you |
| search returns nothing | FTS5 and sqlite-vec index different things than you expect | `memory search` hits the journal; `memory list <layer>` reads the CoALA layers |

## Website and wiki

| Symptom | Cause | Fix |
|---|---|---|
| `vitepress build` reports a dead link | a page was renamed or an anchor changed | links are checked with `ignoreDeadLinks: false`, so the build fails. Fix the link |
| the site is served under the wrong path | `base` must match the Pages project path | it is `/fcode/` in `.vitepress/config.mts` |
| wiki edits disappeared | `scripts/sync-wiki.sh` overwrites the GitHub wiki from `docs/wiki/` | edit the files in the repository, then rerun the script |
| sync script refuses to run | `git config user.email` is not the maintainer identity | the script exits rather than pushing under the wrong identity |

## Still stuck

1. `fcode doctor` and capture the output.
2. `fcode sessions` to confirm a session exists and what state it is in.
3. The daemon log: `tail -f ~/.local/share/fcode/daemon.log`.
4. Check the [FAQ](FAQ), then `fcode bug-report` for a PII-scrubbed draft, or
   open an issue with the doctor output attached.

Security issues go to GitHub Private Vulnerability Reporting or
security@ftooling.dev: see
[SECURITY.md](https://github.com/ftooling/fcode/blob/main/SECURITY.md): never
to a public issue.
