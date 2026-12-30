# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
# VHS demo 3: fcode MCP + vertical packs + sandbox status
# Run from scripts/visuals: vhs fcode-swarm-mcp.tape

Output "../../website/public/demo/fcode-swarm-mcp.gif"
Set Shell "bash"
Set FontSize 14
Set Width 1120
Set Height 640
Set Theme "Catppuccin Mocha"
Set Padding 16
Set TypingSpeed 40ms

Type "fcode-mcp --version"
Enter
Sleep 800ms

Type "fcode mcp --help || true"
Enter
Sleep 1500ms

Type "fcode plugin --help || true"
Enter
Sleep 1500ms

Type "fcode swarm --help || true"
Enter
Sleep 2s
