# Desktop and TUI Guide

This page covers the surface you touch every day: what happens when you type
while a turn is running, what a pasted screenshot becomes, how the transcript
stays short when one request fans out into dozens of tool calls, and where to
look when you want the whole picture of the current session. v1.0.1 shipped
these as parity features, so the desktop app and the TUI do the same thing in
each case. One shows HTML, the other shows cells, both from the same daemon
events.

## Follow-up queue

You can keep typing while the agent works. A prompt submitted mid-turn does not
interrupt anything; it waits in a queue that renders as stacked single-line
strips above the composer (one compact row per item, scrolling vertically when
many prompts pile up) without blocking the conversation. Each strip carries a
mode tag (`Steer next` or `Follow-up`), a one-line preview of the text, and
three actions:

| Action | Effect |
|---|---|
| **Send now** | steer the agent with this prompt immediately, cutting the current turn short of the queue |
| **Edit** | pull the queued text back into the composer so you can rewrite it before it fires |
| **Cancel** | drop the item |

Clicking a chip's text opens a popover with the full prompt, so truncation
never hides what you queued. The TUI runs the same queue: `/queue` lists the
pending items (`/queue clear` empties the list) and `/steer` promotes the next
follow-up so it lands immediately instead of waiting for the turn to finish.

## Image prompts and clipboard paste

Images go into a prompt the same way text does. Pasting (`Ctrl+V`) or dragging
a file onto the desktop composer attaches it as a thumbnail chip showing the
name, pixel dimensions, and size; each chip has a remove button and duplicate
pastes are skipped. When web paste does not hand the page the bitmap (a raw
screenshot copied from a system tool, for example), the Tauri build falls back
to a native clipboard bridge that reads the image from the OS clipboard
directly. The bridge is best-effort and never blocks normal text pasting.

On submit, attached images travel to the daemon as base64 entries in the prompt
body and remain visible in the user's chat bubble as clickable thumbnails that
open an accessible lightbox (Escape/backdrop closes and focus returns to the
trigger); markdown images use the same preview. The engine validates every
attachment before the turn is reserved: at most four images per turn, at most
8 MiB decoded each, 8192px max dimension, and only PNG, JPEG, WebP, or GIF.
Rejected or duplicate images surface a clear toast instead of failing silently.
Text is optional once images are attached; an image-only prompt gets the fixed
inspection instruction. See [Providers and Models](Providers-and-Models) for
how attachments reach multimodal routes.

## Tool call grouping

A single turn can stack up thirty tool calls. Neither client shows thirty
cards. Runs of consecutive same-category calls collapse into one compact group
with an icon, a human summary, and a call count; failures inside the group show
as an error badge on the summary line instead of getting buried:

| Group | Tools | Summary reads like |
|---|---|---|
| Explore | `read_file`, `glob_files`, `search`, `list_dir`, `git_status`, `git_diff`, `git_log` | "Explored 6 files, 2 searches" |
| Web | `web_fetch`, `docs_lookup` | "Fetched 3 pages" |
| Command | `run_command`, `project_diagnostics` | "Ran 4 commands" |
| Edit | `edit_file`, `write_file`, `delete_file` | "Edited 2 files" |

On the desktop each group is a `<details>` element, so expanding is one click
and groups stay collapsed otherwise. Unknown tools (MCP names, for instance)
never merge across names; they only group with themselves. In the TUI a group
of two or more renders as a single line, and `Ctrl+G` toggles between collapsed
and expanded for the whole transcript. Grouping is presentation only: every
individual call still exists in the journal and in the underlying events.

## Session info and message actions

The desktop topbar has a **Session info** button; the TUI has `/session`. Both
open a summary of the live session:

- session ID
- active environment (`Local`, `WSL · <distro>`, or `SSH · <host>`)
- workspace path and git branch
- model (the TUI names provider and model separately)
- token totals

The desktop popover goes further: token in / out / cached with the estimated
cost, the model's reasoning effort, and elapsed time. It adds one-click
clipboard buttons: **Copy ID**, **Copy resume command** (`fcode --resume <id>`),
**Copy details** (metadata summary), and **Copy transcript**, which puts a clean
Markdown transcript of the session on the clipboard. In the TUI the overlay prints the exact resume command, and
`/copy` puts the latest assistant reply, or the full transcript, on the system
clipboard through OSC 52, with a buffered fallback for terminals that ignore
it.

Every message in the desktop transcript also has hover actions: **Copy** on
all messages, plus **Edit & resend** on your own prompts, which loads the text
back into the composer for a corrected rerun.

## Working across environments

The environment selector chooses where the agent's shell actually runs: the
local machine, a WSL distribution (`wsl:<distro>`, discovered from
`wsl.exe -l -q`), or an SSH host (`ssh:<alias>` from your ssh config). Picking
one is visible everywhere: a badge in the topbar and session info, a status
line in the TUI, and tool output that says which host produced it.

- Desktop: the environment picker lists what was discovered, and each remote
  entry opens a folder browser that walks real directories inside the remote
  environment, so you can point the workspace at `/srv/app` on a server or
  `~/code/repo` inside a distro without typing paths by hand.
- TUI: `/env` opens the same picker, `/env <id>` switches directly, and
  `/cd <path>` accepts a remote path, validating it through the daemon's
  browse endpoint before switching the workspace.

Paths stay readable on both surfaces. A WSL workspace displays as
`wsl://<distro>/...`, not as the raw `\\?\UNC\wsl.localhost\...` form, and the
Projects list badges every entry as `Local`, `WSL · <distro>`, or `SSH · <host>`.
Opening a workspace syncs the active environment automatically, and selecting a
remote environment routes `run_command`, `read_file`, `search`, `list_dir`,
`glob_files`, and git tools to that target with clean `/home/...` style paths.
How the daemon executes commands inside these environments, and what guards
apply, is covered in [Architecture and Safety](Architecture-and-Safety).

## See also

- [CLI and TUI](CLI-and-TUI) — every subcommand, key, and slash command.
- [Desktop App](Desktop-App) — the AppShell, panels, and settings.
- [Providers and Models](Providers-and-Models) — image-capable routes and
  attachment limits.
