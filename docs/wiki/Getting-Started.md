# Getting Started

fcode is a native Rust coding-agent harness. One daemon owns the journal and the
agent loop; the terminal, the desktop app, and editor integrations are clients
of that daemon.

## Requirements

| Component | Version |
|---|---|
| Rust | 1.90+ (edition 2024) |
| Node | 22+ with `pnpm` (desktop webview only) |
| Windows desktop | WebView2 runtime |
| Linux desktop build | WebKitGTK 4.1 and GTK 3 development packages |
| Optional tools | `cargo-nextest`, `cargo-deny`, `cargo-xwin`, `just`, `lefthook` |

## Install

**Linux and macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

**Or use a package manager**

```bash
npm install -g @ftooling/fcode      # Linux x64/arm64 (glibc), macOS x64/arm64, Windows x64
brew install ftooling/tap/fcode     # macOS, Linux
scoop bucket add fcode https://github.com/ftooling/scoop-bucket; scoop install fcode   # Windows
```

Try it without installing: `npx @ftooling/fcode`.

## Install from source

```bash
git clone https://github.com/ftooling/fcode.git
cd fcode

cargo build --release -p fcode-cli -p fcode-tui -p fcode-mcp

pnpm --dir apps/desktop install
pnpm --dir apps/desktop build
pnpm --dir apps/desktop tauri build
```

Binary outputs:

| Binary | Purpose |
|---|---|
| `target/release/fcode` | unified CLI |
| `target/release/fcode-daemon` | journal + HTTP/IPC + swarm runtime |
| `target/release/fcode-tui` | Ratatui client |
| `target/release/fcode-mcp` | MCP server over stdio |
| `apps/desktop/src-tauri/target/release/fcode-desktop` | desktop app |

To put the CLI and daemon on your `PATH` instead:

```bash
cargo install --path crates/fcode-daemon --locked
```

That installs the `fcode-cli` package's two binaries: `fcode` and
`fcode-daemon`. `fcode` launches its siblings from the same directory, so keep
`fcode-tui` and `fcode-mcp` next to it: the release build above does exactly
that.

::: tip Release-channel installs
Prebuilt binaries, `SHA256SUMS.txt`, and the Windows installer ship on the
[latest release](https://github.com/ftooling/fcode/releases/latest). The one-line
installers verify checksums automatically during `install.sh` / `install.ps1`.

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

SignPath Foundation has approved fcode; test-signing CI is active, and production Authenticode signing turns on once the HSM release certificate is issued. Until then releases are unsigned and verified with `SHA256SUMS.txt` (see [SECURITY.md](https://github.com/ftooling/fcode/blob/main/SECURITY.md)).
:::

## Connecting a provider

Run `/connect` in the TUI or open the provider wizard on first launch. It
searches the embedded catalog of 330 providers, sorted with popular ones first,
and tells you how to connect the one you pick:

```bash
fcode providers connect <id> --key <KEY>   # connect and test one catalog provider
fcode providers              # credential readiness for everything registered
```

The two-step flow connects and tests the provider through the daemon, then saves
the preset or custom provider in `~/.config/fcode/providers.toml`. Credentials can live inline, in the
process environment, or in the operator-owned `~/.config/fcode/secrets.env` file
(mode `600`), which the daemon reads on reload. If you already have a running
Ollama, LM Studio, llama.cpp, or vLLM server, there is nothing to configure: the
zero-credential loopback presets register automatically and the model list is
discovered from the server itself.

`/import` brings in an existing config or workspace instead. Language is `en`
or `tr` for every string, error message, and the mascot animation; the TUI
switches with `/language`, the desktop with the Settings language picker, and
the environment overrides both with `FCODE_LANG=en` or `FCODE_LANG=tr`.

## Credentials

fcode reads provider keys from the environment:

```bash
OPENAI_API_KEY=...
ANTHROPIC_API_KEY=...
GEMINI_API_KEY=...
```

Keep them in a local, non-committed file at `~/.config/fcode/secrets.env` with
mode `600`. The daemon resolves configured env-var names from that operator-owned
file as well as from the process environment; workspace files are never used for
credential lookup.

Presets use their own variables (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`,
`GEMINI_API_KEY`, …): see [Providers and Models](Providers-and-Models). Custom
providers name their own variable in `providers.toml`.

The daemon starts even when a key is missing. Requests for that provider then
fail closed with a visible `missing credential` error, and no other provider
takes the request.

## First run

```bash
# Diagnose credentials, data dir, daemon, and sibling binaries
fcode doctor

# Headless one-turn agent with live tool cards
fcode run "Read the architecture, run the relevant tests, and report evidence."

# Interactive TUI (starts the daemon if needed)
fcode

# Start the TUI directly in a workspace
fcode ~/work/my-repo

# Native swarm in an isolated worktree
fcode swarm "Add a small health-check endpoint and verify it with the test suite."

# MCP server for editors
fcode mcp serve
```

`fcode` with no arguments opens the TUI in the current directory. The daemon is
spawned on demand and writes its log next to the journal.

## Where things live

| Path | Contents |
|---|---|
| Data folder: Windows `%LOCALAPPDATA%\fcode`; otherwise `$XDG_DATA_HOME/fcode` when absolute, else `~/.local/share/fcode` | journal (`fcode.sqlite3`), schedules, `mcp.json`, `daemon.log` |
| Config folder: Windows `%APPDATA%\fcode`; otherwise `$XDG_CONFIG_HOME/fcode`, else `~/.config/fcode` | `providers.toml`, skills, plugins, `workspaces.json` |
| `http://127.0.0.1:8899` | daemon HTTP + SSE API |

Both folders carry the profile suffix (`fcode-dev`, `fcode-rc`) whenever
`FCODE_PROFILE` or `--profile` selects a non-stable profile, and one resolver
in `fcode-protocol` answers for every surface: daemon, CLI, TUI, Desktop, and
MCP server. fcode never moves your data: if the previous default folder
`~/.local/share/fcode` still holds the journal and the rule above points
elsewhere, fcode keeps using the old folder. When both folders hold a
journal, the platform folder is used, nothing is merged or deleted, and
`fcode doctor` names both folders and explains how to open the other one:
end fcode and its daemon, set `FCODE_DATA_DIR` to the other folder, and
start fcode again.

Environment overrides:

| Variable | Effect |
|---|---|
| `FCODE_DATA_DIR` | journal and runtime data directory |
| `FCODE_CONFIG_DIR` | config directory (`providers.toml`, skills, plugins) |
| `FCODE_DAEMON_URL` | daemon base URL used by TUI and CLI clients |
| `FCODE_MODEL` | default `provider/model` route |
| `FCODE_PROVIDERS_FILE` | alternative path to `providers.toml` |
| `FCODE_MAX_TOKENS` | per-request output cap (default `8192`) |
| `FCODE_DISABLE_PRESETS` | set to `1` to skip preset provider registration |
| `FCODE_SHELL_ALLOWLIST` | comma-separated extra allowlisted shell programs |
| `FCODE_DENY_SHELL` | any value other than `0`/`false`/`no`/`off`/`allow` disables shell |
| `FCODE_LSP` | `1`/`true`/`yes`/`on`/`enabled` enables post-edit LSP diagnostics; off by default. A server starts only when the session may run shell commands without an approval question and the server program is on the shell allowlist, and it always runs inside the command sandbox with restricted network (TCP connections and listeners refused on Linux; denied by the macOS Seatbelt and Windows AppContainer profiles) |
| `FCODE_OTEL_PROMPT_CAPTURE` | opt-in prompt capture on `gen_ai.chat` spans |

## Verify the install

```bash
fcode providers   # provider and credential readiness
fcode models      # the strict allowlist and readiness dots
fcode doctor      # data dir, daemon, credentials, sibling binaries
```

Readiness means a credential is present: not that a live request succeeded.
For an opt-in live turn on a local server, no key needed:

```bash
fcode run --model ollama/llama3.2:3b \
  "Read README.md and summarize the architecture in three bullets."
```

## Next steps

- [CLI and TUI](CLI-and-TUI): every command, flag, and key binding.
- [Desktop App](Desktop-App): the Tauri v2 workspace.
- [Swarm Orchestration](Swarm-Orchestration): plan, critic, workers, conflict bus.
- [Providers and Models](Providers-and-Models): catalog, presets, custom routes.
- [Troubleshooting](Troubleshooting): when something does not work.
