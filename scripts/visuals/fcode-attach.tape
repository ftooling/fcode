# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
# VHS demo 2: fcode daemon <-> TUI attach continuity
# Run from scripts/visuals: vhs fcode-attach.tape

Output "../../website/public/demo/fcode-attach.gif"
Set Shell "bash"
Set FontSize 14
Set Width 1120
Set Height 640
Set Theme "Catppuccin Mocha"
Set Padding 16
Set TypingSpeed 40ms

Type "fcode daemon status || fcode --help | head -n 10"
Enter
Sleep 1500ms

Type "fcode session list --limit 5 || true"
Enter
Sleep 1500ms

Type "fcode attach --help"
Enter
Sleep 2s

Type "fcode-tui --help | head -n 18"
Enter
Sleep 2s
