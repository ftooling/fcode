<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

# custom-statusline-plugin

Reference Cordis plugin for fcode v1.0.0. It is fully declarative: a JSON Schema
describing statusline settings, plus a trigger that emits one summary badge when
a session ends.

## Manifest summary

| Field | Value |
| --- | --- |
| `name` | `custom-statusline-plugin` |
| `version` | `1.0.0` |
| `capabilities` | `ui.settings`, `automation.trigger` |
| `inject` | `ui_schemas`, `triggers` |
| `provide` | `custom-statusline` |

## Settings schema

`[ui_schema]` is a closed object (`additionalProperties = false`) with three
boolean toggles:

| Property | Type | Default | Meaning |
| --- | --- | --- | --- |
| `showModel` | `boolean` | `true` | Show the active model name |
| `showTokens` | `boolean` | `true` | Show prompt and completion token counts |
| `compactSprite` | `boolean` | `false` | Render a single-cell sprite instead of a text label |

Because the schema is registered through `ui_schemas`, both the desktop app and
the TUI settings panes render the same controls without plugin-side UI code.
Unknown keys are rejected, so a stale config file fails loudly instead of being
silently ignored.

## Trigger

```toml
[[triggers]]
name = "turn-summary-badge"
event_kind = "session_ended"
prompt_template = "Summarize session outcomes in one statusline badge"
```

The trigger subscribes to `session_ended`. When the session closes, the prompt
template is dispatched once and its answer becomes the statusline badge text.
Nothing fires mid-session, so the badge always reflects a completed unit of
work.

## Install

```toml
[plugins]
paths = ["examples/plugins/custom-statusline-plugin"]
enabled = ["custom-statusline-plugin"]

[plugins.settings.custom-statusline]
showModel = true
showTokens = false
compactSprite = true
```

## Verification

1. Open the settings pane; the three toggles must appear with the defaults from
   the schema.
2. Set `compactSprite = true` and restart; the statusline must render the sprite
   variant.
3. Add `"showCost": true` to the settings block; loading must fail validation
   because the schema is closed.
4. End a session and confirm exactly one badge is emitted with the summarized
   outcome.

## Security notes

- The plugin registers no tool and executes no process.
- Settings are typed and validated at load time, not at render time.
- The trigger reuses the session's normal model route; it introduces no hidden
  provider fallback.
