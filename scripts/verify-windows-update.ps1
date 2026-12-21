# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Live Windows upgrade proof for v1.0.4:
# 1. Install the published v1.0.3 installer and verify fcode 1.0.3. The
#    v1.0.3 baseline predates commit baking, so only its version is asserted.
# 2. Detect live v1.0.4 through the v1.0.3 CLI updater and daemon status API.
# 3. Download and SHA-256 verify the v1.0.4 installer through the real updater.
# 4. Launch the verified installer silently and confirm fcode 1.0.4 plus a real
#    baked commit SHA from both the CLI and daemon system info.
# 5. Verify the installed fcode 1.0.4 binary and daemon metadata end-to-end.

$ErrorActionPreference = "Stop"
$runtime = "C:\fcode-runtime"
$logs = Join-Path $runtime "logs"
$temp = Join-Path $env:LOCALAPPDATA "Temp\fcode-win-update"
$downloads = Join-Path $temp "downloads"
New-Item -ItemType Directory -Force -Path $logs, $temp, $downloads | Out-Null

$origFcodeHome = $env:FCODE_HOME
$origFcodeData = $env:FCODE_DATA_DIR
$origFcodeConfig = $env:FCODE_CONFIG_DIR
$origUpdateApi = $env:FCODE_UPDATE_API_URL
$null = $env:FCODE_HOME
$null = $env:FCODE_DATA_DIR
$null = $env:FCODE_CONFIG_DIR
$null = $env:FCODE_UPDATE_API_URL

function Fail([string]$Message) {
  Write-Error "UPDATE_VERIFY_FAIL: $Message"
  exit 1
}

function Stop-AllFcodeProcesses {
  $prev = $ErrorActionPreference
  $ErrorActionPreference = "SilentlyContinue"
  try {
    Get-Process fcode,fcode-daemon,fcode-tui,fcode-desktop,fcode_1.0.3_x64-setup,fcode_1.0.4_x64-setup,msedgewebview2 -ErrorAction SilentlyContinue |
      Stop-Process -Force -ErrorAction SilentlyContinue
  } finally {
    $ErrorActionPreference = $prev
  }
}

function Invoke-Bounded {
  param(
    [Parameter(Mandatory = $true)][string]$FilePath,
    [string[]]$ArgumentList = @(),
    [int]$TimeoutSec = 60,
    [Parameter(Mandatory = $true)][string]$Name,
    [string]$WorkingDirectory = ""
  )
  $out = Join-Path $logs "$Name.out.log"
  $err = Join-Path $logs "$Name.err.log"
  Remove-Item -Path $out, $err -Force -ErrorAction SilentlyContinue
  $params = @{
    FilePath = $FilePath
    RedirectStandardOutput = $out
    RedirectStandardError = $err
    WindowStyle = "Hidden"
    PassThru = $true
  }
  if ($ArgumentList -and $ArgumentList.Count -gt 0) { $params.ArgumentList = $ArgumentList }
  if (-not [string]::IsNullOrWhiteSpace($WorkingDirectory)) { $params.WorkingDirectory = $WorkingDirectory }
  $proc = Start-Process @params
  $null = $proc.Handle
  $finished = $proc.WaitForExit($TimeoutSec * 1000)
  if (-not $finished) {
    & taskkill.exe /F /T /PID $proc.Id *> $null
    $outText = Get-Content $out -Raw -ErrorAction SilentlyContinue
    $errText = Get-Content $err -Raw -ErrorAction SilentlyContinue
    Fail "command timed out after ${TimeoutSec}s: $FilePath $($ArgumentList -join ' ')`n$outText`n$errText"
  }
  $proc.WaitForExit()
  $proc.Refresh()
  return [pscustomobject]@{
    ExitCode = if ($null -eq $proc.ExitCode) { 0 } else { [int]$proc.ExitCode }
    Stdout = (Get-Content $out -Raw -ErrorAction SilentlyContinue)
    Stderr = (Get-Content $err -Raw -ErrorAction SilentlyContinue)
  }
}

function Download-Url([string]$Url, [string]$Destination) {
  Remove-Item -Path $Destination -Force -ErrorAction SilentlyContinue
  Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $Destination -TimeoutSec 60
  if (-not (Test-Path $Destination)) { Fail "download failed: $Url" }
}

function Sha256-Of([string]$Path) {
  return (Get-FileHash -Algorithm SHA256 -Path $Path).Hash.ToLowerInvariant()
}

function Verify-ReleaseAsset([string]$Version, [string]$FileName, [string]$DestinationPath) {
  $sumsUrl = "https://github.com/ftooling/fcode/releases/download/v$Version/SHA256SUMS.txt"
  $sumsPath = Join-Path $downloads "SHA256SUMS-v$Version.txt"
  Download-Url $sumsUrl $sumsPath
  $expected = $null
  foreach ($line in Get-Content $sumsPath) {
    $parts = $line.Trim() -split '\s+', 2
    if ($parts.Count -eq 2) {
      $entryName = ($parts[1].Trim().TrimStart('*')) -replace '^\./', ''
      if ($entryName -eq $FileName) {
        $expected = $parts[0].ToLowerInvariant()
      }
    }
  }
  if (-not $expected) { Fail "$FileName missing from v$Version SHA256SUMS.txt" }
  $actual = Sha256-Of $DestinationPath
  if ($actual -ne $expected) { Fail "$FileName sha256 mismatch: expected $expected got $actual" }
  Write-Output "SHA256_OK $FileName $actual"
}

function Get-InstalledVersionText {
  $exe = Join-Path $env:LOCALAPPDATA "fcode\fcode.exe"
  if (-not (Test-Path $exe)) { Fail "installed fcode.exe missing at $exe" }
  $res = Invoke-Bounded -FilePath $exe -ArgumentList @("--version") -TimeoutSec 20 -Name "update-version"
  $text = "$($res.Stdout)`n$($res.Stderr)"
  if ($res.ExitCode -ne 0) { Fail "fcode --version exited $($res.ExitCode): $text" }
  return $text.Trim()
}

function Assert-Version([string]$Version, [string]$VersionText) {
  if ($VersionText -notmatch [regex]::Escape($Version)) {
    Fail "expected fcode $Version, got: $VersionText"
  }
}

function Assert-RealCommit([string]$Version, [string]$VersionText) {
  if ($VersionText -notmatch [regex]::Escape($Version)) {
    Fail "expected fcode $Version, got: $VersionText"
  }
  if ($VersionText -match "commit\s+(dev|unknown)\b") {
    Fail "release binary reports placeholder commit: $VersionText"
  }
  if ($VersionText -notmatch "commit\s+[0-9a-f]{7,40}") {
    Fail "release binary lacks a baked commit SHA: $VersionText"
  }
}

$daemon = $null

try {
  Stop-AllFcodeProcesses
  Start-Sleep -Seconds 1
  foreach ($dir in @($temp, $downloads)) {
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue }
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
  }

  Write-Output "== download and install published v1.0.3 =="
  $baselineInstaller = Join-Path $downloads "fcode_1.0.3_x64-setup.exe"
  Download-Url "https://github.com/ftooling/fcode/releases/download/v1.0.3/fcode_1.0.3_x64-setup.exe" $baselineInstaller
  Verify-ReleaseAsset "1.0.3" "fcode_1.0.3_x64-setup.exe" $baselineInstaller
  $install103 = Invoke-Bounded -FilePath $baselineInstaller -ArgumentList @("/S") -TimeoutSec 90 -Name "update-install-103"
  if ($install103.ExitCode -ne 0) { Fail "v1.0.3 silent install failed: $($install103.Stderr)" }
  Start-Sleep -Seconds 2
  $version103 = Get-InstalledVersionText
  Assert-Version "1.0.3" $version103
  Write-Output "V103_INSTALLED $version103"

  Write-Output "== v1.0.3 CLI update check detects live v1.0.4 =="
  $fcodeExe = Join-Path $env:LOCALAPPDATA "fcode\fcode.exe"
  $check103 = Invoke-Bounded -FilePath $fcodeExe -ArgumentList @("update", "--check", "--json") -TimeoutSec 45 -Name "update-check-103"
  if ($check103.ExitCode -ne 0) { Fail "v1.0.3 fcode update --check failed: $($check103.Stderr)" }
  $checkJson = $check103.Stdout | ConvertFrom-Json
  if ($checkJson.status -ne "update_available" -or $checkJson.latest_version -ne "v1.0.4") {
    Fail "v1.0.3 update check did not detect live v1.0.4: $($check103.Stdout)"
  }
  if ($checkJson.asset_name -ne "fcode_1.0.4_x64-setup.exe") {
    Fail "v1.0.3 update check selected unexpected asset: $($checkJson.asset_name)"
  }
  Write-Output "V103_UPDATE_DETECTED $($checkJson.current_version) -> $($checkJson.latest_version) asset=$($checkJson.asset_name)"

  Write-Output "== v1.0.3 daemon update status detects live v1.0.4 =="
  $daemonData = Join-Path $temp "daemon-data"
  $daemonConfig = Join-Path $temp "daemon-config"
  New-Item -ItemType Directory -Force -Path $daemonData, $daemonConfig | Out-Null
  $env:FCODE_DATA_DIR = $daemonData
  $env:FCODE_CONFIG_DIR = $daemonConfig
  $daemonOut = Join-Path $logs "update-daemon-103.out.log"
  $daemonErr = Join-Path $logs "update-daemon-103.err.log"
  Remove-Item -Path $daemonOut, $daemonErr -Force -ErrorAction SilentlyContinue
  $daemon = Start-Process -FilePath (Join-Path $env:LOCALAPPDATA "fcode\fcode-daemon.exe") `
    -ArgumentList @("--db", (Join-Path $daemonData "update.sqlite3"), "--http", "127.0.0.1:8897") `
    -RedirectStandardOutput $daemonOut -RedirectStandardError $daemonErr -PassThru -WindowStyle Hidden
  $ready = $false
  for ($i = 0; $i -lt 60 -and -not $ready; $i += 1) {
    try { Invoke-WebRequest -UseBasicParsing "http://127.0.0.1:8897/healthz" -TimeoutSec 1 | Out-Null; $ready = $true } catch { Start-Sleep -Milliseconds 250 }
  }
  if (-not $ready) { Fail "v1.0.3 daemon did not become healthy" }
  $info103 = Invoke-RestMethod -Uri "http://127.0.0.1:8897/api/v1/system/info" -TimeoutSec 10
  if ($info103.version -ne "1.0.3") { Fail "v1.0.3 daemon info reported version $($info103.version)" }
  $status103 = Invoke-RestMethod -Uri "http://127.0.0.1:8897/api/v1/update/status?refresh=1" -TimeoutSec 30
  if ($status103.update.status -ne "update_available" -or $status103.update.latest_version -ne "v1.0.4") {
    Fail "v1.0.3 daemon update status did not detect live v1.0.4: $($status103 | ConvertTo-Json -Depth 5 -Compress)"
  }
  Write-Output "V103_DAEMON_UPDATE_DETECTED $($status103.update.status) latest=$($status103.update.latest_version) baseline_commit=$($info103.commit)"
  Stop-Process -Id $daemon.Id -Force -ErrorAction SilentlyContinue
  $daemon = $null
  $env:FCODE_DATA_DIR = $null
  $env:FCODE_CONFIG_DIR = $null

  Write-Output "== v1.0.3 updater downloads and SHA-256 verifies live v1.0.4 installer =="
  $apply103 = Invoke-Bounded -FilePath $fcodeExe -ArgumentList @("update", "--yes") -TimeoutSec 90 -Name "update-apply-103"
  if ($apply103.ExitCode -ne 0) { Fail "v1.0.3 fcode update --yes failed: $($apply103.Stderr)`n$($apply103.Stdout)" }
  $staged = Join-Path $env:USERPROFILE ".local\share\fcode\updates\fcode_1.0.4_x64-setup.exe"
  if (-not (Test-Path $staged)) { Fail "v1.0.3 updater did not stage the verified installer at $staged" }
  Verify-ReleaseAsset "1.0.4" "fcode_1.0.4_x64-setup.exe" $staged
  Write-Output "V103_UPDATER_STAGED $staged"

  Write-Output "== install the verified v1.0.4 installer =="
  $install104 = Invoke-Bounded -FilePath $staged -ArgumentList @("/S") -TimeoutSec 90 -Name "update-install-104"
  if ($install104.ExitCode -ne 0) { Fail "v1.0.4 silent install failed: $($install104.Stderr)" }
  Start-Sleep -Seconds 2
  $version104 = Get-InstalledVersionText
  Assert-RealCommit "1.0.4" $version104
  Write-Output "V104_UPGRADED $version104"

  Write-Output "== upgraded v1.0.4 daemon reports real version and commit =="
  $daemonData2 = Join-Path $temp "daemon-data-104"
  $daemonConfig2 = Join-Path $temp "daemon-config-104"
  New-Item -ItemType Directory -Force -Path $daemonData2, $daemonConfig2 | Out-Null
  $env:FCODE_DATA_DIR = $daemonData2
  $env:FCODE_CONFIG_DIR = $daemonConfig2
  $daemon = Start-Process -FilePath (Join-Path $env:LOCALAPPDATA "fcode\fcode-daemon.exe") `
    -ArgumentList @("--db", (Join-Path $daemonData2 "update.sqlite3"), "--http", "127.0.0.1:8898") `
    -RedirectStandardOutput (Join-Path $logs "update-daemon-104.out.log") `
    -RedirectStandardError (Join-Path $logs "update-daemon-104.err.log") -PassThru -WindowStyle Hidden
  $ready = $false
  for ($i = 0; $i -lt 60 -and -not $ready; $i += 1) {
    try { Invoke-WebRequest -UseBasicParsing "http://127.0.0.1:8898/healthz" -TimeoutSec 1 | Out-Null; $ready = $true } catch { Start-Sleep -Milliseconds 250 }
  }
  if (-not $ready) { Fail "v1.0.4 daemon did not become healthy" }
  $info104 = Invoke-RestMethod -Uri "http://127.0.0.1:8898/api/v1/system/info" -TimeoutSec 10
  if ($info104.version -ne "1.0.4") { Fail "v1.0.4 daemon info reported version $($info104.version)" }
  if ($info104.commit -match '^(dev|unknown)$' -or $info104.commit -notmatch '^[0-9a-f]{7,40}$') {
    Fail "v1.0.4 daemon info reported placeholder commit: $($info104.commit)"
  }
  Write-Output "V104_DAEMON_INFO version=$($info104.version) commit=$($info104.commit) target=$($info104.target)"
  Stop-Process -Id $daemon.Id -Force -ErrorAction SilentlyContinue
  $daemon = $null

  Write-Output "UPDATE_E2E_OK v1.0.3 -> v1.0.4"
} finally {
  $env:FCODE_HOME = $origFcodeHome
  $env:FCODE_DATA_DIR = $origFcodeData
  $env:FCODE_CONFIG_DIR = $origFcodeConfig
  $env:FCODE_UPDATE_API_URL = $origUpdateApi
  if ($daemon) {
    Stop-Process -Id $daemon.Id -Force -ErrorAction SilentlyContinue
  }
  Stop-AllFcodeProcesses
}
