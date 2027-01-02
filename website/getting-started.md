---
description: "Install fcode, start the local service, connect a model provider and run your first checked coding task from the terminal or desktop app."
tagline: "Install fcode and run your first verified coding task from the command line."
---

# Getting Started

fcode is a native Rust coding-agent harness. One daemon owns the journal and the
agent loop; the terminal, the desktop app, and editor integrations are clients of
that daemon. This page covers v1.2.0 and gets you from install to a verified
change.

<figure class="shot">
  <picture class="dark-only">
    <source media="(max-width: 640px)" srcset="/diagrams/architecture-dark-phone.svg" width="360" height="562" />
    <img src="/diagrams/architecture-dark.svg" alt="Diagram titled One daemon, five ways to use it: CLI, TUI, and Desktop connect to fcode-daemon over loopback HTTP and SSE; the daemon is the sole writer of the fcode.sqlite3 SQLite WAL journal. MCP and ACP run as separate stdio processes: MCP shares the fcode-tools policy engine and schema lock, and ACP has its own SessionEngine and fcode-acp.sqlite3 journal." width="1120" height="780" loading="eager" decoding="async" />
  </picture>
  <picture class="light-only">
    <source media="(max-width: 640px)" srcset="/diagrams/architecture-light-phone.svg" width="360" height="562" />
    <img src="/diagrams/architecture-light.svg" alt="Light-theme diagram titled One daemon, five ways to use it: CLI, TUI, and Desktop connect to fcode-daemon over loopback HTTP and SSE; the daemon is the sole writer of the fcode.sqlite3 SQLite WAL journal. MCP and ACP run as separate stdio processes: MCP shares the fcode-tools policy engine and schema lock, and ACP has its own SessionEngine and fcode-acp.sqlite3 journal." width="1120" height="780" loading="eager" decoding="async" />
  </picture>
  <figcaption>One daemon and journal for CLI, TUI, and Desktop; MCP and ACP run as separate processes.</figcaption>
</figure>

## Install

**Recommended:** the one-line install script. On Linux and macOS, `install.sh` needs `curl`, `tar`, `awk`, and `sha256sum` or `shasum`, and checks the SHA-256 sums before installing. On Windows, `install.ps1` uses the built-in `Get-FileHash` and `Expand-Archive` and needs no extra tools.

**Linux and macOS**

```bash
curl -fsSL https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.sh | bash
```

**Windows (PowerShell)**

```powershell
irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
```

<details>
<summary>Other ways to install</summary>

**npm**

```bash
npm install -g @ftooling/fcode
```

Works on Linux x64/arm64 (glibc), macOS x64/arm64, and Windows x64.

**Homebrew (macOS, Linux)**

```bash
brew install ftooling/tap/fcode
```

**Scoop (Windows)**

```powershell
scoop bucket add fcode https://github.com/ftooling/scoop-bucket
scoop install fcode
```

**Try it once with npx**

```bash
npx @ftooling/fcode
```

**Desktop app for Windows**

Download the installer from the [latest release](https://github.com/ftooling/fcode/releases/latest). It is not signed yet; verify the download with `SHA256SUMS.txt` from the same release.

**From source**

See [Install from source](#install-from-source) below.

</details>

## Install from source

| Component | Version |
|---|---|
| Rust | 1.90+ (edition 2024) |
| Node | 22+ with `pnpm` (desktop webview only) |
| Windows desktop | WebView2 runtime |
| Linux desktop build | WebKitGTK 4.1 and GTK 3 development packages |
| Optional tools | `cargo-nextest`, `cargo-deny`, `cargo-xwin`, `just`, `lefthook` |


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

To install the CLI and the daemon onto your `PATH` instead:

```bash
cargo install --path crates/fcode-daemon --locked
```

That installs the `fcode-cli` package's binaries: both `fcode` and `fcode-daemon`.
`fcode` launches its siblings from the same directory, so keep `fcode-tui` and
`fcode-mcp` next to it (the release build above does exactly that).

::: tip Release-channel installs
Prebuilt archives, the Windows installer, and `SHA256SUMS.txt` are published on the [latest release](https://github.com/ftooling/fcode/releases/latest).

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

SignPath Foundation has approved fcode; test-signing CI is active, and production Authenticode signing turns on once the HSM release certificate is issued. Until then releases are unsigned and verified with `SHA256SUMS.txt` (see [SECURITY.md](./security)).
:::

## Zero-config launch

First launch needs no configuration file. fcode registers a preset when its
credential variable already exists in your environment, and probes the loopback
ports for local OpenAI-compatible servers (`ollama`, `lmstudio`, `llamacpp`,
`vllm`). If nothing is ready yet, add a provider from the `/connect` catalog of
330 providers with `fcode providers search <query>` and `fcode providers connect <id>`.

The daemon never invents a route. With no ready provider, a request fails with a
visible error instead of a silent fallback.

## Credentials

fcode reads provider keys from the environment:

```bash
# presets use their own variables, for example:
OPENAI_API_KEY=...
ANTHROPIC_API_KEY=...
GEMINI_API_KEY=...
```

Keep them in a local, non-committed file at `~/.config/fcode/secrets.env` with
mode `600`. The daemon automatically resolves configured env-var names from that
file as well as from the process environment; workspace files are never used for
credential lookup.

Preset providers use their own variables (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`,
`GEMINI_API_KEY`, and so on: see [Providers & Models](./providers.md)). Custom
providers name their own variable in `providers.toml`.

The daemon starts even when a key is missing. Requests for that provider then fail
closed with a visible `missing credential` error. There is no silent fallback.

## Two-step provider setup

CLI, TUI, and Desktop share the same two-step flow: pick a provider on step 1
(detected local servers on top, popular and searchable 330-provider catalog
below), then paste an API key or use one-click connect for local servers and
Vertex AI ADC on step 2, and press **Connect & Test**.

From the CLI:

```bash
fcode providers local                    # detected loopback servers
fcode providers search <query>           # search the 330-provider catalog
fcode providers connect <id> --key <KEY>
fcode providers connect google-vertex    # uses ADC, no API key
fcode providers                          # credential readiness for registered providers
```

Full manual controls stay available in the collapsible **Advanced / Manual
Edit** section in Desktop, and through `fcode providers connect <id>
--base-url <URL> --wire <wire> --models a,b --key-env ENV` on the CLI. The
provider is saved to `~/.config/fcode/providers.toml` through the daemon; keys
can live inline or in `~/.config/fcode/secrets.env` (mode `600`). The same
catalog is searchable from the TUI with `/connect` and from the Desktop provider
wizard (`/providers` or **Connect Provider**).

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
| `FCODE_MAX_TOKENS` | optional output-token cap; when unset, uses the model catalog output limit clamped to `512..=65536` (catalog-independent fallback `8192`) |
| `FCODE_DISABLE_PRESETS` | set to `1` to skip preset provider registration |
| `FCODE_SHELL_ALLOWLIST` | comma-separated extra allowlisted shell programs |
| `FCODE_DENY_SHELL` | any value other than `0`/`false`/`no`/`off`/`allow` disables shell |
| `FCODE_OTEL_PROMPT_CAPTURE` | opt-in prompt capture on `gen_ai.chat` spans |

Security-related variables are listed on the [Security Model](./security.md) page.

## Verify the install

```bash
fcode providers   # provider and credential readiness
fcode models      # the explicit model lists and readiness dots
fcode doctor      # data dir, daemon, credentials, sibling binaries
```

Readiness means a credential is present: not that a live request succeeded. For an
opt-in live check against a local server:

```bash
fcode run --model ollama/qwen2.5-coder:7b \
  "Read README.md and summarize the architecture in three bullets."
```

## Next steps

- [CLI & TUI](./cli-tui.md): every command, flag, and key binding.
- [Desktop App](./desktop.md): the Tauri v2 workspace.
- [Swarm Orchestration](./swarm.md): plan, critic, workers, conflict bus.
- [Providers & Models](./providers.md): the catalog, presets, and custom routes.
- [Harness Bridges](./harness-bridges.md): bounded delegation to other harnesses.
- [Extensions](./extensions.md): MCP, skills, plugins, connectors.
