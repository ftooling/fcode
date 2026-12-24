; SPDX-License-Identifier: AGPL-3.0-or-later
; Copyright (C) 2026 Furkan Köykıran
;
; Maintain the Windows User PATH entry for the fcode bin directory.
;
; Removing a substring with StrCpy alone corrupts PATH when the entry is not at
; the beginning. This hook tokenizes PATH on `;`, compares each token
; case-insensitively (`StrCmp` is case-insensitive in NSIS; verified by the real Windows uninstaller test), drops every exact $INSTDIR token at the
; beginning, middle, or end, and rebuilds the remaining entries without
; touching unrelated paths or variables.

!macro FCODE_REBUILD_PATH_WITHOUT_INSTDIR
  ReadRegStr $0 HKCU "Environment" "Path"
  StrCmp $0 "" fcode_path_done
  StrCpy $R0 "$0;"
  StrCpy $R1 ""
fcode_path_token:
  StrCmp $R0 "" fcode_path_rebuild
  StrCpy $R3 0
fcode_path_scan:
  StrCpy $R4 $R0 1 $R3
  StrCmp $R4 "" fcode_path_tail
  StrCmp $R4 ";" fcode_path_found
  IntOp $R3 $R3 + 1
  Goto fcode_path_scan
fcode_path_tail:
  StrCpy $R4 $R0
  StrCpy $R0 ""
  Goto fcode_path_compare
fcode_path_found:
  StrCpy $R4 $R0 $R3
  IntOp $R5 $R3 + 1
  StrCpy $R7 $R0 "" $R5
  StrCpy $R0 $R7
fcode_path_compare:
  ; Trim surrounding ASCII spaces so a hand-edited PATH entry is still removed.
fcode_path_trim_leading:
  StrCpy $R8 $R4 1
  StrCmp $R8 " " 0 fcode_path_trim_trailing
  StrCpy $R4 $R4 "" 1
  Goto fcode_path_trim_leading
fcode_path_trim_trailing:
  StrLen $R9 $R4
  StrCmp $R9 0 fcode_path_token
  IntOp $R9 $R9 - 1
  StrCpy $R8 $R4 1 $R9
  StrCmp $R8 " " 0 fcode_path_trim_done
  StrCpy $R4 $R4 $R9
  Goto fcode_path_trim_trailing
fcode_path_trim_done:
  StrCmp $R4 "$INSTDIR" fcode_path_token
  StrCpy $R6 "$INSTDIR\"
  StrCmp $R4 "$R6" fcode_path_token
  StrCmp $R4 "" fcode_path_token
  StrCmp $R1 "" fcode_path_first
  StrCpy $R1 "$R1;$R4"
  Goto fcode_path_token
fcode_path_first:
  StrCpy $R1 "$R4"
  Goto fcode_path_token
fcode_path_rebuild:
  StrCpy $0 "$R1"
fcode_path_done:
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro FCODE_REBUILD_PATH_WITHOUT_INSTDIR
  StrCmp $0 "" 0 fcode_path_prepend
  StrCpy $0 "$INSTDIR"
  Goto fcode_path_write
fcode_path_prepend:
  StrCpy $0 "$INSTDIR;$0"
fcode_path_write:
  WriteRegExpandStr HKCU "Environment" "Path" "$0"
  System::Call 'user32::SendMessageTimeoutW(i 0xffff, i 0x001A, i 0, w "Environment", i 0, i 5000, *i .r0)'
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro FCODE_REBUILD_PATH_WITHOUT_INSTDIR
  WriteRegExpandStr HKCU "Environment" "Path" "$0"
  System::Call 'user32::SendMessageTimeoutW(i 0xffff, i 0x001A, i 0, w "Environment", i 0, i 5000, *i .r0)'
!macroend


; Stop a lingering fcode-daemon.exe installed in this directory before files
; are replaced during a silent update. Daemons from other profiles or dev
; checkouts keep running. The install dir is passed as a PowerShell argument
; (never interpolated into script text) so apostrophes or spaces are safe.
!macro NSIS_HOOK_PREINSTALL
  FileOpen $0 "$TEMP\fcode-stop-daemon.ps1" w
  FileWrite $0 'param([string]$$InstallDir); Get-CimInstance Win32_Process | Where-Object { $$_.Name -eq "fcode-daemon.exe" -and $$_.ExecutablePath -and $$_.ExecutablePath.StartsWith($$InstallDir, [System.StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }'
  FileClose $0
  nsExec::ExecToLog '"powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$TEMP\fcode-stop-daemon.ps1" -InstallDir "$INSTDIR"'
  Pop $0
  Delete "$TEMP\fcode-stop-daemon.ps1"
  Sleep 300
!macroend
