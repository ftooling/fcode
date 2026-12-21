# Licensing

`fcode` is free software licensed under the **GNU Affero General Public License v3.0 or later** (`AGPL-3.0-or-later`). The full license text lives in [`LICENSE`](LICENSE). This page explains how that license applies to plugins, integrations, and the plugin-facing surfaces. It is a practical summary, not legal advice.

## Core and binaries

All code in this repository, including the CLI, TUI, daemon, Desktop app, MCP server, ACP adapter, protocol crates, plugin runtime, and bundled assets, is covered by `AGPL-3.0-or-later` unless a file states otherwise.

## Separate-process integrations

MCP servers, ACP clients, CLI wrappers, and other tools that communicate with `fcode` over a documented protocol boundary (HTTP, IPC, stdio MCP, or stdio ACP) are separate programs. They do not need to be licensed under `AGPL-3.0-or-later` solely because they talk to `fcode` over those boundaries.

Plugins loaded in-process through `crates/fcode-plugin` are linked into the `fcode` process and must follow the `AGPL-3.0-or-later` terms when distributed as part of a covered work.

## Marketplace and third-party plugins

A plugin distributed with `fcode`, or linked into the `fcode` process, is part of a covered work under AGPL. A standalone plugin that ships as its own executable and talks to `fcode` over MCP, ACP, HTTP, or IPC is a separate work. The plugin manifest, capability names, and protocol schemas are published to make both kinds of extensions straightforward.

## Commercial or proprietary use

If you need to embed `fcode` in a proprietary product or distribute a modified in-process plugin under non-AGPL terms, contact the maintainer at `hello@ftooling.dev` before shipping. Any separate commercial agreement is outside the scope of the public repository.

## Questions

- **Can I build an MCP server for `fcode`?** Yes. It is a separate process and can use any license you choose.
- **Can I build a standalone plugin binary?** Yes. Use the MCP, ACP, or HTTP/IPC boundary and keep your own license.
- **Can I build an in-process plugin?** Yes, but distributing it with `fcode` or linking it into the process means the combined work follows `AGPL-3.0-or-later`.
- **Can I redistribute modified `fcode` binaries?** Yes, under `AGPL-3.0-or-later`, including providing corresponding source as required by the license.
- **Is the protocol schema permissively licensed?** Not separately at this time; it is part of this repository under `AGPL-3.0-or-later`. A narrow SDK reuse request can be discussed with the maintainer.
