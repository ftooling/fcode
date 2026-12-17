<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

# git-guard-plugin

Reference Cordis plugin for fcode v1.0.0. It guards the repository boundary in two
ways: it denies dangerous tool calls *before* they run, and it exposes a small
read-only `git status` command for operators.

## Manifest summary

| Field | Value |
| --- | --- |
| `name` | `git-guard-plugin` |
| `version` | `1.0.0` |
| `capabilities` | `middleware.tool`, `commands.register`, `process` |
| `inject` | `tools`, `middlewares`, `events` |
| `provide` | `git-guard` |

## Middleware rules

Both rules are `pre_tool` hooks with `action = "deny"`, so the tool call is
rejected and the model receives the `message` instead of a side effect.

| # | `tool_pattern` | `arg_contains` | Effect |
| --- | --- | --- | --- |
| 1 | `run_command` | `--force` | Blocks `git push --force`, `git reset --hard --force` and any other forced command. |
| 2 | `write_file` | `.env` | Blocks writes to `.env` style secret files. |

The `arg_contains` matcher is a literal substring test over the serialized tool
arguments. It is intentionally coarse: a false positive is a denied command the
operator can re-issue deliberately, a false negative would be a rewritten
history or a leaked secret.

## Command

```toml
[[commands]]
name = "git-guard"
description = "Show repository branch and clean status"
executable = "git"
args = ["status", "--short"]
```

Invoking `/git-guard` runs `git status --short` through the `process`
capability and streams the output back into the session. The command is
read-only; it never mutates the index or the working tree.

## Provided service

`provide = ["git-guard"]` publishes the service name so other plugins can
declare `inject = [..., "git-guard"]` and reuse the same guard configuration.
See `../pr-helper-plugin` for a consumer.

## Install

Copy this directory into your plugin root and enable it in the fcode config:

```toml
[plugins]
paths = ["examples/plugins/git-guard-plugin"]
enabled = ["git-guard-plugin"]
```

## Verification

1. Ask the agent to run `git push --force origin main`; the call must be denied
   with `Blocked destructive --force git push/reset by git-guard-plugin`.
2. Ask the agent to write `.env`; the write must be denied with
   `Blocked writing .env secret file by git-guard-plugin`.
3. Run `/git-guard`; the output must be the short status listing only.
4. Confirm `provide` resolves by loading `pr-helper-plugin`, which injects
   `git-guard`.

## Security notes

- The plugin never widens the shell allowlist; it only removes capability.
- No network access is required, and the only executable it runs is `git`.
- Secrets are never read: the guard matches the *path argument*, not file
  contents.
