# example-vertical

Generic example vertical pack for `fcode`. It demonstrates the v2
`fcode-plugin.toml` contract:

- `[vertical]` metadata and a relative `system_prompt_file`
- `[[modes]]` slash commands (`/example`, `/example-run`) with permission
  profiles and prompt fragments
- `[[ui_panels]]` across `inspector`, `sidebar`, `workbench_tab`, and
  `topbar_badge` slots using the bounded schema_version=1 panel JSON contract
- the `[[commands]]` path to host-rendered data via `fcode plugins panel-demo`

Install it by copying this directory under `~/.config/fcode/plugins/` or a
workspace `.fcode/plugins/` directory.
