# Frequently asked questions

## What is fcode?

fcode is a native Rust coding agent harness. It provides a command line interface, a Ratatui terminal interface and a Tauri v2 desktop app, with operating system sandboxes and MCP and ACP support.

## Which interface should I use?

Use the interface that fits your workflow. The command line and terminal interfaces suit terminal based work, while the desktop app suits users who prefer a graphical window. The README describes the current installation and usage options for each interface.

## Why does fcode use sandboxes?

Sandboxes limit what an agent process can access while it works. This helps reduce the effect of mistakes or untrusted instructions when commands run on your machine. Review the sandbox settings for your platform before granting broader access.

## What are MCP and ACP used for?

They are integration protocols that let fcode connect with external tools and agent clients. Check the project documentation for the servers, clients and configuration formats supported by your version.

## Where should I report a problem?

Search the existing GitHub issues first. If the problem is new, open an issue with your fcode version, operating system, interface, steps to reproduce the problem and the relevant error output. Remove tokens and other secrets from anything you share.

## How can I contribute?

Read `CONTRIBUTING.md` before opening a pull request. Keep changes focused, explain the user visible effect and include tests or documentation updates where they are relevant.
