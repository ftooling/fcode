# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
$ErrorActionPreference = "Stop"
$bin = "C:\fcode-runtime\bin"
$shots = "C:\fcode-runtime\screenshots"
$logs = "C:\fcode-runtime\logs"
$visual = "C:\fcode-runtime\visual"
New-Item -ItemType Directory -Force -Path $shots, $logs, $visual | Out-Null
Get-Process fcode-desktop,fcode-tui,fcode-daemon -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 1
Remove-Item "$logs\webview2-v12.sqlite3*" -Force -ErrorAction SilentlyContinue
Remove-Item "C:\fcode-runtime\demo-repo\e2e-approval.txt" -Force -ErrorAction SilentlyContinue

$ready = $false
try { $null = Invoke-WebRequest -UseBasicParsing http://127.0.0.1:8899/healthz -TimeoutSec 1; $ready = $true } catch { }
if (-not $ready) {
  $daemon = Start-Process -FilePath "$bin\fcode-daemon.exe" -ArgumentList @("--db", "$logs\webview2-v12.sqlite3", "--http", "127.0.0.1:8899") -RedirectStandardError "$logs\webview2-daemon.err.log" -PassThru -WindowStyle Hidden
  for ($i = 0; $i -lt 100 -and -not $ready; $i++) {
    try { $null = Invoke-WebRequest -UseBasicParsing http://127.0.0.1:8899/healthz -TimeoutSec 1; $ready = $true } catch { Start-Sleep -Milliseconds 250 }
  }
  if (-not $ready) { throw "daemon did not become healthy" }
}
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9222"
$env:FCODE_E2E_CDP_PORT = "9222"
$desktop = Start-Process -FilePath "$bin\fcode-desktop.exe" -WorkingDirectory "C:\fcode-runtime\demo-repo" -PassThru
$cdp = $false
for ($i = 0; $i -lt 120 -and -not $cdp; $i++) {
  try { $null = Invoke-WebRequest -UseBasicParsing http://127.0.0.1:9222/json/version -TimeoutSec 1; $cdp = $true } catch { Start-Sleep -Milliseconds 250 }
}
if (-not $cdp) { throw "WebView2 CDP did not start" }
Copy-Item "$PSScriptRoot\webview2-e2e.cjs" "$visual\webview2-e2e.cjs" -Force
Push-Location $visual
try {
  node webview2-e2e.cjs
  if ($LASTEXITCODE -ne 0) { throw "WebView2 E2E failed" }
  if (-not (Test-Path "C:\fcode-runtime\demo-repo\e2e-approval.txt")) {
    throw "approved write_file did not reach disk"
  }
} finally {
  Pop-Location
  Stop-Process -Id $desktop.Id -Force -ErrorAction SilentlyContinue
  if ($daemon) { Stop-Process -Id $daemon.Id -Force -ErrorAction SilentlyContinue }
}
Write-Output "WEBVIEW2_E2E_OK"
