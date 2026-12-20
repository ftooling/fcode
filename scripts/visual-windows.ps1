# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
$ErrorActionPreference = "Stop"
$bin = "C:\fcode-runtime\bin"
$shots = "C:\fcode-runtime\screenshots"
$logs = "C:\fcode-runtime\logs"
$visualProfile = Join-Path $logs "visual-profile"
$stamp = (Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ")
New-Item -ItemType Directory -Force -Path $shots,$logs,$visualProfile | Out-Null

$origFcodeHome = $env:FCODE_HOME
$origFcodeData = $env:FCODE_DATA_DIR
$origFcodeConfig = $env:FCODE_CONFIG_DIR
$origWebViewProfile = $env:WEBVIEW2_USER_DATA_FOLDER
$env:FCODE_HOME = Join-Path $visualProfile "home"
$env:FCODE_DATA_DIR = Join-Path $visualProfile "data"
$env:FCODE_CONFIG_DIR = Join-Path $visualProfile "config"
$env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $visualProfile "webview2"
New-Item -ItemType Directory -Force -Path $env:FCODE_HOME,$env:FCODE_DATA_DIR,$env:FCODE_CONFIG_DIR,$env:WEBVIEW2_USER_DATA_FOLDER | Out-Null
Get-Process fcode-desktop,fcode-tui -ErrorAction SilentlyContinue | Stop-Process -Force
Get-Process WindowsTerminal -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1

$ready = $false
try { $null = Invoke-WebRequest -UseBasicParsing http://127.0.0.1:8899/healthz -TimeoutSec 1; $ready = $true } catch { }
if (-not $ready) {
  $daemon = Start-Process -FilePath "$bin\fcode-daemon.exe" -ArgumentList @("--db", "$logs\demo.sqlite3", "--http", "127.0.0.1:8899") -RedirectStandardError "$logs\visual-daemon.err.log" -PassThru -WindowStyle Hidden
  for ($i = 0; $i -lt 80 -and -not $ready; $i++) {
    try { $null = Invoke-WebRequest -UseBasicParsing http://127.0.0.1:8899/healthz -TimeoutSec 1; $ready = $true } catch { Start-Sleep -Milliseconds 250 }
  }
  if (-not $ready) { throw "daemon did not become healthy" }
}

$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9222"
$env:FCODE_E2E_CDP_PORT = "9222"
$desktop = Start-Process -FilePath "$bin\fcode-desktop.exe" -WorkingDirectory "C:\fcode-runtime\demo-repo" -PassThru
$cdp = $false
for ($i = 0; $i -lt 100 -and -not $cdp; $i++) {
  try { $null = Invoke-WebRequest -UseBasicParsing http://127.0.0.1:9222/json/version -TimeoutSec 1; $cdp = $true } catch { Start-Sleep -Milliseconds 250 }
}
if (-not $cdp) { throw "WebView2 CDP did not start" }

Push-Location C:\fcode-runtime\visual
try {
  node cdp-demo.cjs
  if ($LASTEXITCODE -ne 0) { throw "CDP screenshot failed" }
  & powershell -NoProfile -ExecutionPolicy Bypass -File C:\fcode-runtime\visual\printwindow.ps1 -ProcessId $desktop.Id -OutputPath "$shots\desktop-printwindow-$stamp.png"

  Start-Process -FilePath wt.exe -ArgumentList "new-tab","--title","fcode-tui","cmd","/k","$bin\fcode-tui.exe --daemon http://127.0.0.1:8899"
  Start-Sleep -Seconds 6
  $tui = Get-Process WindowsTerminal -ErrorAction Stop | Select-Object -First 1
  Add-Type @"
using System;
using System.Runtime.InteropServices;
public class WinSize {
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
}
"@
  [WinSize]::SetWindowPos($tui.MainWindowHandle, [IntPtr]::Zero, 40, 40, 1560, 940, 0x0040) | Out-Null
  Start-Sleep -Seconds 4
  & powershell -NoProfile -ExecutionPolicy Bypass -File C:\fcode-runtime\visual\printwindow.ps1 -ProcessId $tui.Id -OutputPath "$shots\tui-swarm-$stamp.png"
  Start-Sleep -Seconds 1
  Stop-Process -Id $tui.Id -Force -ErrorAction SilentlyContinue
} finally {
  Pop-Location
  $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $null
  $env:FCODE_E2E_CDP_PORT = $null
  $env:FCODE_HOME = $origFcodeHome
  $env:FCODE_DATA_DIR = $origFcodeData
  $env:FCODE_CONFIG_DIR = $origFcodeConfig
  $env:WEBVIEW2_USER_DATA_FOLDER = $origWebViewProfile
  Stop-Process -Id $desktop.Id -Force -ErrorAction SilentlyContinue
  if ($daemon) { Stop-Process -Id $daemon.Id -Force -ErrorAction SilentlyContinue }
}
Write-Output "VISUAL_OK: $shots"
