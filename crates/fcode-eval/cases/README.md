<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- Copyright (C) 2026 Furkan Köykıran -->

# Behavioral eval cases

This directory contains reproducible, offline behavioral eval cases for model-visible prompts,
MCP/tool descriptions and schemas, and approval-flow behavior.

## Layout

Each case is a directory containing `case.json`:

- `kind`: `bad`, `guard`, or `control`
- `regression_id`: stable ID linked to the regression/behavior contract
- `samples` and `pass_threshold`: multi-sample gating
- `system_prompt` / `user_prompt`: prompt text (or `*_file` fields)
- `tools`: MCP/OpenAI-style tool definitions (or `tools_file`)
- `expected`: deterministic grading rules used by `regrade`

## Offline-first

Default CI and local tests use `--mock-responses` and never require paid API keys.
Live provider runs are opt-in and should only be used with explicit environment configuration.
