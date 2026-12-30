# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
# VHS demo 1: fcode CLI + Ratatui TUI quick tour
# Run from scripts/visuals: vhs fcode-install-tui.tape

Output "../../website/public/demo/fcode-install-tui.gif"
Set Shell "bash"
Set FontSize 14
Set Width 1120
Set Height 640
Set Theme "Catppuccin Mocha"
Set Padding 16
Set TypingSpeed 40ms

Type "fcode --version"
Enter
Sleep 800ms

Type "fcode-tui --version"
Enter
Sleep 800ms

Type "fcode --help | head -n 22"
Enter
Sleep 2s

Type "fcode attach --help"
Enter
Sleep 2s
