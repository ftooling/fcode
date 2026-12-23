# ADR 0017: Vertical Packs and Declarative UI Panels

- Status: accepted (v1.0.6)
- Date: 2026-12-23

## Context

fcode hosts vertical workbenches such as future `fmath`, `fsecurity`, and
`freverse` packs while remaining a single native Rust application. v1.0.5
introduced the Cordis-inspired plugin runtime, `/commands`, plugin tools,
middleware, triggers, and MCP bridges. Verticals still need to contribute
layout surfaces, modes, slash commands, theme accents, and read-only panel data
without shipping arbitrary untrusted JavaScript, HTML, or CSS into the Desktop
webview or the Ratatui terminal.

Rival hosts take two broad approaches. VS Code allows declarative contribution
points plus arbitrary webviews, which demands a full extension sandbox. Zed and
other stricter hosts keep chrome owned by the host and let extensions add data
and commands only. fcode follows the stricter host-owned model: plugins declare
intent and return bounded JSON; the host owns every pixel and control.

## Decision

1. Extend `fcode-plugin.toml` backwards-compatibly with optional v2 sections:
   - `[vertical]`: `id`, `display_name`, `playful_name`, `tagline`,
     `accent_hex`, `accent_ink_dark`, `accent_ink_light`, `default_mode`, and
     `system_prompt_file` (relative to the plugin directory; traversal and
     symlinks are rejected both at validation and read time).
   - `[[modes]]`: `id`, `slash_command`, `label`, `description`,
     `permission_profile`, `system_prompt_append`, `default_tools`, and
     `required_capabilities`.
   - `[[ui_panels]]`: `id`, `title`, `slot` (`sidebar`, `inspector`,
     `topbar_badge`, `workbench_tab`), `kind` (`status_ledger`, `key_value`,
     `table`, `log_stream`, `action_bar`), `source_command`,
     `source_mcp_tool`, `refresh_on`, and declarative `actions`.
   Existing v1 manifests continue to parse unchanged. New capabilities
   `ui.panels` and `vertical.mode` gate panel declarations and modes
   respectively; panel command sources require `process`, panel action
   commands must reference a declared plugin command or mode slash command, and
   panel MCP sources require `mcp.bridge`.
2. Panel data uses one shared `schema_version: 1` JSON wire contract validated
   by `fcode-plugin::validate_panel_payload` before any renderer sees it:
   - Every fetch is bounded to 256 KiB, has a 15 second timeout, and rejects
     wrong `kind`, unknown tones/levels, overlong strings, or excessive rows.
   - The host escapes every value. No plugin-supplied HTML, script, style, or
     raw CSS is evaluated. Accent colors are validated as `#RRGGBB` and applied
     only through host CSS custom properties.
3. The daemon exposes `GET /api/v1/verticals`, bounded panel data at
   `GET /api/v1/verticals/{id}/panels/{panel_id}`, and per-session activation at
   `POST /api/v1/sessions/{id}/vertical` (also accepted as `vertical`/`mode`
   fields on `POST /api/v1/sessions`). Activation injects validated vertical
   and mode prompt fragments into the existing session system prompt append,
   attaches declared MCP bridges through the existing per-session MCP registry
   with the canonical session workspace `cwd` (rejecting fcode config and data
   directories), and applies the mode permission profile. Sandbox, path, SSRF,
   and tool allowlist boundaries are unchanged. A mode permission profile may
   not exceed the session's explicit `runtime_mode` ceiling, and untrusted MCP
   panel sources stay blocked in approval-required sessions.
4. Desktop renders active vertical slots in the top bar, inspector, sidebar and
   chat workbench strip from escaped templates; TUI renders an active vertical
   badge in the header, exposes vertical modes as slash commands, and renders
   panel data in the `/panels` overlay. Desktop panel actions and mode slash
   commands share the same daemon APIs as the TUI.

## Consequences

- Verticals are data-driven and portable across Desktop, TUI, and future
  clients with strict rendering parity and no embedded browser sandbox.
- Plugin authors can ship focused workflows without bundling UI frameworks or
  executing code in the client.
- `examples/plugins/example-vertical` is the generic reference pack; domain
  packs such as `fmath` or `fsecurity` ship separately.
