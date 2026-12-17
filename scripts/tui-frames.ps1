# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
$ErrorActionPreference = "Stop"
$bin = "$env:LOCALAPPDATA\fcode"
$shots = "C:\fcode-runtime\frames-tui-v12"
$logs = "C:\fcode-runtime\logs"
New-Item -ItemType Directory -Force -Path $shots, $logs | Out-Null
Get-Process fcode-desktop,fcode-tui,fcode-daemon,WindowsTerminal -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
Remove-Item "$shots\*" -Force -ErrorAction SilentlyContinue
Remove-Item "$logs\tui-frames.sqlite3*" -Force -ErrorAction SilentlyContinue
$daemon = Start-Process -FilePath "$bin\fcode-daemon.exe" -ArgumentList @("--db", "$logs\tui-frames.sqlite3", "--http", "127.0.0.1:8899") -RedirectStandardError "$logs\tui-frames-daemon.err.log" -PassThru -WindowStyle Hidden
for ($i=0; $i -lt 100; $i++) { try { $null=Invoke-WebRequest -UseBasicParsing http://127.0.0.1:8899/healthz -TimeoutSec 1; break } catch { Start-Sleep -Milliseconds 250 } }
$cmd = "`"$bin\fcode-tui.exe`" --daemon http://127.0.0.1:8899 --cwd C:\fcode-runtime\demo-repo & echo FCODE_EXIT=%ERRORLEVEL% & pause >nul"
Start-Process -FilePath "wt.exe" -ArgumentList "new-tab","--title","fcode-tui-frames","cmd","/c",$cmd
Start-Sleep -Seconds 6
$tui = Get-Process WindowsTerminal -ErrorAction Stop | Select-Object -First 1
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class WinSize2 {
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
}
"@
[WinSize2]::SetWindowPos($tui.MainWindowHandle, [IntPtr]::Zero, 30, 30, 1560, 940, 0x0040) | Out-Null
$shell = New-Object -ComObject WScript.Shell
$shell.AppActivate("fcode-tui-frames") | Out-Null
Start-Sleep -Seconds 2
$index = 0
function Capture {
  $script:index += 1
  $name = "frame-{0:D4}.png" -f $script:index
  & powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot "printwindow.ps1") -ProcessId $tui.Id -OutputPath (Join-Path $shots $name) | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "TUI frame capture failed: $name" }
}
for ($i=0; $i -lt 8; $i++) { Capture; Start-Sleep -Milliseconds 300 }
Add-Type -AssemblyName System.Windows.Forms
[System.Windows.Forms.SendKeys]::SendWait("/help{ENTER}")
Start-Sleep -Seconds 1
for ($i=0; $i -lt 3; $i++) { Capture; Start-Sleep -Milliseconds 250 }
[System.Windows.Forms.SendKeys]::SendWait("{ESC}")
Start-Sleep -Milliseconds 500
[System.Windows.Forms.SendKeys]::SendWait("/mcp{ENTER}")
Start-Sleep -Seconds 1
for ($i=0; $i -lt 3; $i++) { Capture; Start-Sleep -Milliseconds 250 }
[System.Windows.Forms.SendKeys]::SendWait("{ESC}")
Start-Sleep -Milliseconds 500
[System.Windows.Forms.SendKeys]::SendWait("+{TAB}")
Start-Sleep -Milliseconds 500
Capture
[System.Windows.Forms.SendKeys]::SendWait("Create a tiny file named tui-demo.txt with hello")
[System.Windows.Forms.SendKeys]::SendWait("{ENTER}")
for ($i=0; $i -lt 16; $i++) { Capture; Start-Sleep -Milliseconds 800 }
[System.Windows.Forms.SendKeys]::SendWait("a")
Start-Sleep -Seconds 4
for ($i=0; $i -lt 8; $i++) { Capture; Start-Sleep -Milliseconds 600 }
[System.Windows.Forms.SendKeys]::SendWait("^c")
Start-Sleep -Seconds 2
Stop-Process -Id $tui.Id -Force -ErrorAction SilentlyContinue
Stop-Process -Id $daemon.Id -Force -ErrorAction SilentlyContinue
Write-Output "TUI_FRAMES_OK: $shots"
