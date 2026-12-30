# Frequently asked questions

## What is fcode?

fcode is a native Rust coding agent harness. It provides a command line interface, a Ratatui terminal interface and a Tauri v2 desktop app, with operating system sandboxes and MCP and ACP support.

## Which interface should I use?

Use the interface that fits your workflow. The command line and terminal interfaces suit terminal based work, while the desktop app suits users who prefer a graphical window. The README describes the current installation and usage options for each interface.

## Why does fcode use sandboxes?

Daemon shell commands run through the platform sandbox: Landlock on Linux, Seatbelt on macOS and AppContainer on Windows. Sandboxes limit filesystem reach while an agent works, which helps reduce the effect of mistakes or untrusted instructions when commands run on your machine. Network access is not universally blocked: Up to v1.0.10 the Linux sandbox restricts files only. Denying TCP is merged and ships with the next release; on Linux, TCP bind/connect is denied only when a command runs without network permission (`allow_network` is false), while UDP stays open; on macOS network access is denied only when `allow_network` is false; and on Windows the AppContainer profile grants the `internetClient` capability. Allowlisted build tools can still run project defined build scripts, and WSL and SSH remote commands run outside that local sandbox, so treat untrusted repositories as untrusted input and use a VM or container for adversarial code. See [SECURITY_MODEL.md](SECURITY_MODEL.md) for the full boundary, and review the sandbox settings for your platform before granting broader access.

## What are MCP and ACP used for?

They are integration protocols that let fcode connect with external tools and agent clients. Check the project documentation for the servers, clients and configuration formats supported by your version.

## Where should I report a problem?

Search the existing GitHub issues first. If the problem is new, open an issue with your fcode version, operating system, interface, steps to reproduce the problem and the relevant error output. Remove tokens and other secrets from anything you share. For a security vulnerability, do not open a public issue. Report it privately through GitHub Private Vulnerability Reporting or by email to security@ftooling.dev, as described in [SECURITY.md](../SECURITY.md).

## How can I contribute?

Read `CONTRIBUTING.md` before opening a pull request. Keep changes focused, explain the user visible effect and include tests or documentation updates where they are relevant.
