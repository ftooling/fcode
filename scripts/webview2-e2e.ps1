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
$stamp = (Get-Date).ToUniversalTime().ToString("yyyyMMddTHHmmssZ")
$profile = Join-Path $logs "webview2-profile-$stamp"
New-Item -ItemType Directory -Force -Path $profile | Out-Null
$env:WEBVIEW2_USER_DATA_FOLDER = $profile
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9222"
$env:FCODE_E2E_CDP_PORT = "9222"

# Deterministic local fixture for the Phase 4 Windows E2E triggers.
$demo = "C:\fcode-runtime\demo-repo"
New-Item -ItemType Directory -Force -Path "$demo\src" | Out-Null
if (-not (Test-Path "$demo\Cargo.toml")) {
  $cargo = "[package]`nname = `"demo-repo`"`nversion = `"0.1.0`"`nedition = `"2024`"`n"
  [System.IO.File]::WriteAllText("$demo\Cargo.toml", $cargo)
  [System.IO.File]::WriteAllText("$demo\src\lib.rs", "pub fn ok() -> bool { true }`n")
}
if (-not (Test-Path "$demo\target.txt")) {
  [System.IO.File]::WriteAllText("$demo\target.txt", "baseline line`n")
}
if (-not (Test-Path "$demo\.git")) {
  git -C $demo init -q
}
git -C $demo config user.name "E2E Fixture"
git -C $demo config user.email "fixture@example.invalid"
git -C $demo add -A
git -C $demo commit -q -m "demo fixture" 2>$null

$env:FCODE_WORKSPACE = $demo
$desktop = Start-Process -FilePath "$bin\fcode-desktop.exe" -WorkingDirectory "$demo" -PassThru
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
