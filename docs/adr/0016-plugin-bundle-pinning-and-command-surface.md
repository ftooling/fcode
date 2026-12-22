# ADR 0016: Plugin bundle commands, declarations, and install pinning

Status: accepted (v1.0.5)

## Context

v1.0.5 prepares the extension substrate for future bundles such as `fmath` and
`fsecurity` without bundling either project. Plugins need reliable `pre_tool`
and `post_tool` execution, slash command registration across surfaces, and
version/SHA-256 pin verification on install.

## Decision

1. `CordisRuntime` evaluates both `pre_tool` and `post_tool` middleware hooks in
   the workspace dispatcher. A pre or post deny becomes a visible tool error; an
   annotate note is attached to the tool output.
2. Template manifests validate optional leading-slash command names, tools, and
   MCP bridge declarations. The daemon exposes `GET /api/v1/commands` and
   `POST /api/v1/commands/run`, executing plugin commands with the existing
   sandboxed command runner.
3. CLI (`fcode commands`), TUI (unknown slash fallback), and Desktop (slash
   palette and `handleSlash` fallback) all route plugin commands through the
   shared daemon API.
4. `install_plugin_verified` and `install_skill_verified` verify optional
   `--version` and `--sha256` pins (manifest SHA-256 for plugins, `SKILL.md`
   SHA-256 for skills), and bridge manifest installs verify the manifest file
   SHA-256 and declared version. Mismatches delete the staged copy and fail.
5. No `fmath` or `fsecurity` code is bundled in fcode.

## Consequences

- Future bundles only need a manifest plus executables; the same substrate is
  exercised by tests using generic `/math`, `/prove`, `/hack`, and `/bounty`
  command fixtures.
