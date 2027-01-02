# @ftooling/fcode

Native coding-agent harness for the terminal and desktop, packaged for npm.

`@ftooling/fcode` installs the matching native platform package with `fcode`,
`fcode-daemon`, `fcode-tui`, and `fcode-mcp` next to each other.

## Install

```sh
npm install -g @ftooling/fcode
npx @ftooling/fcode --version
```

## What you get

- CLI and Ratatui TUI for local coding sessions
- Local daemon that owns the journal and agent loop
- MCP server and ACP-compatible harness integrations
- OS sandboxing for shell commands (Landlock on Linux, Seatbelt on macOS, AppContainer on Windows)

Supported targets: Linux x64 and arm64 (glibc), macOS x64 and arm64, Windows x64.
No install scripts run; npm downloads only the package for your system.

- Website: https://ftooling.dev/fcode/
- Source: https://github.com/ftooling/fcode
- License: AGPL-3.0-or-later
