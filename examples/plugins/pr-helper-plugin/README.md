<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

# pr-helper-plugin

Reference Cordis plugin for fcode v1.0.0. It turns `git diff --stat` into both
an operator slash command and a model-callable tool, so the agent can draft a
pull request body without shelling out on its own.

## Manifest summary

| Field | Value |
| --- | --- |
| `name` | `pr-helper-plugin` |
| `version` | `1.0.0` |
| `capabilities` | `commands.register`, `tools.register`, `process` |
| `inject` | `tools`, `commands`, `git-guard` |
| `provide` | `pr-helper` |

## Command

```toml
[[commands]]
name = "pr-diff"
description = "Summarize diff stat against main"
executable = "git"
args = ["diff", "--stat"]
```

`/pr-diff` runs the read-only `git diff --stat` and returns the summary for a
quick review of what changed.

## Tool

```toml
[[tools]]
name = "pr_summary_stat"
description = "Collect git diff --stat for PR drafting"
executable = "git"
args = ["diff", "--stat"]
parameters = { type = "object", properties = {}, additionalProperties = false }
```

`pr_summary_stat` takes no arguments. The schema is a closed object
(`additionalProperties = false`) with an empty `properties` map, so the model
cannot smuggle extra flags into the invocation — the argument list is fixed at
manifest load time.

## Dependency on git-guard

`inject = [..., "git-guard"]` consumes the service provided by
`../git-guard-plugin`. Loading this plugin without the guard is a hard load
error, which keeps the pair honest: the diff helper never appears in a session
where forced pushes and `.env` writes are still reachable.

## Install

Enable both plugins together:

```toml
[plugins]
paths = [
  "examples/plugins/git-guard-plugin",
  "examples/plugins/pr-helper-plugin",
]
enabled = ["git-guard-plugin", "pr-helper-plugin"]
```

## Verification

1. Run `/pr-diff`; output must match `git diff --stat` from the repo root.
2. Ask the agent to call `pr_summary_stat`; it must succeed with an empty
   argument object.
3. Pass an unexpected key such as `{"ref": "main"}`; the call must fail schema
   validation because `additionalProperties = false`.
4. Remove `git-guard-plugin` from `enabled`; loading must fail on the unresolved
   `git-guard` injection.

## Security notes

- Only `git` is executed, and only with a fixed argument vector.
- The tool is read-only: `diff --stat` touches neither the index nor history.
- No provider routing is changed and no allowlist entry is added.
