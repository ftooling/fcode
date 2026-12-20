# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Live Windows upgrade proof:
# 1. Install the published v1.0.2 installer and verify fcode 1.0.2.
# 2. Detect v1.0.3 through the v1.0.2 CLI updater and daemon status endpoint.
# 3. Download and SHA-256 verify the v1.0.3 installer through the real updater.
# 4. Launch the verified installer silently and confirm fcode 1.0.3.
# 5. Launch upgraded v1.0.3 Desktop against a loopback mock v1.0.4 release and
#    verify UI fixes, update pill detection, SHA-256 apply, and zero console errors.

$ErrorActionPreference = "Stop"
$runtime = "C:\fcode-runtime"
$visual = Join-Path $runtime "visual"
$logs = Join-Path $runtime "logs"
$temp = Join-Path $env:LOCALAPPDATA "Temp\fcode-win-update"
$downloads = Join-Path $temp "downloads"
New-Item -ItemType Directory -Force -Path $visual, $logs, $temp, $downloads | Out-Null
foreach ($helper in @("windows-update-mock-server.cjs", "windows-update-pill-e2e.cjs")) {
  $src = Join-Path $PSScriptRoot $helper
  $dest = Join-Path $visual $helper
  if ((Test-Path $src) -and ($src -ne $dest)) {
    Copy-Item $src $dest -Force
  }
}

$origFcodeHome = $env:FCODE_HOME
$origFcodeData = $env:FCODE_DATA_DIR
$origFcodeConfig = $env:FCODE_CONFIG_DIR
$origUpdateApi = $env:FCODE_UPDATE_API_URL
$origCdpPort = $env:FCODE_E2E_CDP_PORT
$origWebViewArgs = $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS

$null = $env:FCODE_HOME
$null = $env:FCODE_DATA_DIR
$null = $env:FCODE_CONFIG_DIR
$env:FCODE_UPDATE_API_URL = $null
$env:FCODE_E2E_CDP_PORT = $null
$env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $null

function Fail([string]$Message) {
  Write-Error "UPDATE_VERIFY_FAIL: $Message"
  exit 1
}

function Stop-AllFcodeProcesses {
  $prev = $ErrorActionPreference
  $ErrorActionPreference = "SilentlyContinue"
  try {
    Get-Process fcode,fcode-daemon,fcode-tui,fcode-desktop,fcode_1.0.2_x64-setup,fcode_1.0.3_x64-setup,msedgewebview2 -ErrorAction SilentlyContinue |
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

$desktop = $null
$daemon = $null
$stub = $null
$mock = $null
$nodeCmd = (Get-Command node.exe -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if ([string]::IsNullOrWhiteSpace($nodeCmd)) { $nodeCmd = "node.exe" }

try {
  Stop-AllFcodeProcesses
  Start-Sleep -Seconds 1
  foreach ($dir in @($temp, $downloads)) {
    if (Test-Path $dir) { Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue }
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
  }

  Write-Output "== download and install published v1.0.2 =="
  $baselineInstaller = Join-Path $downloads "fcode_1.0.2_x64-setup.exe"
  Download-Url "https://github.com/ftooling/fcode/releases/download/v1.0.2/fcode_1.0.2_x64-setup.exe" $baselineInstaller
  Verify-ReleaseAsset "1.0.2" "fcode_1.0.2_x64-setup.exe" $baselineInstaller
  $install102 = Invoke-Bounded -FilePath $baselineInstaller -ArgumentList @("/S") -TimeoutSec 90 -Name "update-install-102"
  if ($install102.ExitCode -ne 0) { Fail "v1.0.2 silent install failed: $($install102.Stderr)" }
  Start-Sleep -Seconds 2
  $version102 = Get-InstalledVersionText
  if ($version102 -notmatch "1\.0\.2") { Fail "expected fcode 1.0.2 after install, got: $version102" }
  Write-Output "V102_INSTALLED $version102"

  Write-Output "== v1.0.2 CLI update check detects v1.0.3 =="
  $fcodeExe = Join-Path $env:LOCALAPPDATA "fcode\fcode.exe"
  $check102 = Invoke-Bounded -FilePath $fcodeExe -ArgumentList @("update", "--check", "--json") -TimeoutSec 45 -Name "update-check-102"
  if ($check102.ExitCode -ne 0) { Fail "v1.0.2 fcode update --check failed: $($check102.Stderr)" }
  $checkJson = $check102.Stdout | ConvertFrom-Json
  if ($checkJson.status -ne "update_available" -or $checkJson.latest_version -ne "v1.0.3") {
    Fail "v1.0.2 update check did not detect v1.0.3: $($check102.Stdout)"
  }
  if ($checkJson.asset_name -ne "fcode_1.0.3_x64-setup.exe") {
    Fail "v1.0.2 update check selected unexpected asset: $($checkJson.asset_name)"
  }
  Write-Output "V102_UPDATE_DETECTED $($checkJson.current_version) -> $($checkJson.latest_version) asset=$($checkJson.asset_name)"

  Write-Output "== v1.0.2 desktop/daemon update status detects v1.0.3 =="
  $daemonData = Join-Path $temp "daemon-data"
  $daemonConfig = Join-Path $temp "daemon-config"
  New-Item -ItemType Directory -Force -Path $daemonData, $daemonConfig | Out-Null
  $env:FCODE_DATA_DIR = $daemonData
  $env:FCODE_CONFIG_DIR = $daemonConfig
  $daemonOut = Join-Path $logs "update-daemon-102.out.log"
  $daemonErr = Join-Path $logs "update-daemon-102.err.log"
  Remove-Item -Path $daemonOut, $daemonErr -Force -ErrorAction SilentlyContinue
  $daemon = Start-Process -FilePath (Join-Path $env:LOCALAPPDATA "fcode\fcode-daemon.exe") `
    -ArgumentList @("--db", (Join-Path $daemonData "update.sqlite3"), "--http", "127.0.0.1:8897") `
    -RedirectStandardOutput $daemonOut -RedirectStandardError $daemonErr -PassThru -WindowStyle Hidden
  $ready = $false
  for ($i = 0; $i -lt 60 -and -not $ready; $i += 1) {
    try { Invoke-WebRequest -UseBasicParsing "http://127.0.0.1:8897/healthz" -TimeoutSec 1 | Out-Null; $ready = $true } catch { Start-Sleep -Milliseconds 250 }
  }
  if (-not $ready) { Fail "v1.0.2 daemon did not become healthy" }
  $status102 = Invoke-RestMethod -Uri "http://127.0.0.1:8897/api/v1/update/status?refresh=1" -TimeoutSec 30
  if ($status102.update.status -ne "update_available" -or $status102.update.latest_version -ne "v1.0.3") {
    Fail "v1.0.2 daemon update status did not detect v1.0.3: $($status102 | ConvertTo-Json -Depth 5 -Compress)"
  }
  Write-Output "V102_DAEMON_UPDATE_DETECTED $($status102.update.status) latest=$($status102.update.latest_version)"
  Stop-Process -Id $daemon.Id -Force -ErrorAction SilentlyContinue
  $daemon = $null
  $env:FCODE_DATA_DIR = $null
  $env:FCODE_CONFIG_DIR = $null

  Write-Output "== v1.0.2 updater downloads and SHA-256 verifies v1.0.3 installer =="
  $apply102 = Invoke-Bounded -FilePath $fcodeExe -ArgumentList @("update", "--yes") -TimeoutSec 90 -Name "update-apply-102"
  if ($apply102.ExitCode -ne 0) { Fail "v1.0.2 fcode update --yes failed: $($apply102.Stderr)`n$($apply102.Stdout)" }
  $staged = Join-Path $env:USERPROFILE ".local\share\fcode\updates\fcode_1.0.3_x64-setup.exe"
  if (-not (Test-Path $staged)) { Fail "v1.0.2 updater did not stage the verified installer at $staged" }
  Verify-ReleaseAsset "1.0.3" "fcode_1.0.3_x64-setup.exe" $staged
  Write-Output "V102_UPDATER_STAGED $staged"

  Write-Output "== install the verified v1.0.3 installer =="
  $install103 = Invoke-Bounded -FilePath $staged -ArgumentList @("/S") -TimeoutSec 90 -Name "update-install-103"
  if ($install103.ExitCode -ne 0) { Fail "v1.0.3 silent install failed: $($install103.Stderr)" }
  Start-Sleep -Seconds 2
  $version103 = Get-InstalledVersionText
  if ($version103 -notmatch "1\.0\.3") { Fail "expected fcode 1.0.3 after upgrade, got: $version103" }
  Write-Output "V103_UPGRADED $version103"

  Write-Output "== upgraded v1.0.3 Desktop: UI fixes + mock v1.0.4 update pill =="
  $fixture = Join-Path $temp "update-fixture"
  New-Item -ItemType Directory -Force -Path $fixture | Out-Null
  for ($n = 1; $n -le 24; $n += 1) {
    $name = "file-{0:D2}.txt" -f $n
    Set-Content -Path (Join-Path $fixture $name) -Value "fixture file $n" -Encoding ASCII
  }
  & git -C $fixture init -q -b main 2>$null
  & git -C $fixture config user.name "Fixture"
  & git -C $fixture config user.email "fixture@example.invalid"
  & git -C $fixture add -A
  & git -C $fixture commit -q -m "fixture: update smoke" 2>$null

  $appData = Join-Path $temp "app-data"
  $appConfig = Join-Path $temp "app-config"
  $appHome = Join-Path $temp "app-home"
  New-Item -ItemType Directory -Force -Path $appData, $appConfig, $appHome | Out-Null
  $env:FCODE_HOME = $appHome
  $env:FCODE_DATA_DIR = $appData
  $env:FCODE_CONFIG_DIR = $appConfig

  $portFile = Join-Path $temp "update-mock.port"
  $hitsFile = Join-Path $temp "update-mock.hits.log"
  Remove-Item -Path $portFile, $hitsFile -Force -ErrorAction SilentlyContinue
  $mock = Start-Process -FilePath $nodeCmd `
    -ArgumentList @((Join-Path $visual "windows-update-mock-server.cjs"), $portFile, $hitsFile) `
    -RedirectStandardOutput (Join-Path $logs "update-mock.out.log") `
    -RedirectStandardError (Join-Path $logs "update-mock.err.log") `
    -PassThru -WindowStyle Hidden
  $mockPort = $null
  for ($i = 0; $i -lt 50 -and -not $mockPort; $i += 1) {
    if (Test-Path $portFile) { $mockPort = (Get-Content $portFile -Raw -ErrorAction SilentlyContinue).Trim() }
    if (-not $mockPort) { Start-Sleep -Milliseconds 200 }
  }
  if (-not $mockPort) { Fail "mock update server did not start" }
  $env:FCODE_UPDATE_API_URL = "http://127.0.0.1:$mockPort"

  Write-Output "== v1.0.3 CLI update check detects mock v1.0.4 =="
  $mockCheck = Invoke-Bounded -FilePath $fcodeExe -ArgumentList @("update", "--check", "--json") -TimeoutSec 45 -Name "update-check-103-mock"
  if ($mockCheck.ExitCode -ne 0) { Fail "v1.0.3 mock update check failed: $($mockCheck.Stderr)" }
  $mockJson = $mockCheck.Stdout | ConvertFrom-Json
  if ($mockJson.status -ne "update_available" -or $mockJson.latest_version -ne "v1.0.4") {
    Fail "v1.0.3 CLI did not detect mock v1.0.4: $($mockCheck.Stdout)"
  }
  Write-Output "V103_MOCK_UPDATE_DETECTED $($mockJson.current_version) -> $($mockJson.latest_version)"

  $providersToml = @"
[providers.win-stub]
base_url = "http://127.0.0.1:9/v1"
wire = "openai_chat"
chat_models = ["win-model"]
"@
  $settingsToml = @"
locale = "en"
theme = "dark"
onboarding_completed = true
default_model = "win-stub/win-model"
"@
  Set-Content -Path (Join-Path $appConfig "providers.toml") -Value $providersToml -Encoding ASCII
  Set-Content -Path (Join-Path $appConfig "settings.toml") -Value $settingsToml -Encoding ASCII

  $probe = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
  $probe.Start()
  $cdpPort = [int]$probe.LocalEndpoint.Port
  $probe.Stop()
  $cdpBase = "http://127.0.0.1:$cdpPort"
  $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=$cdpPort"
  $env:FCODE_E2E_CDP_PORT = "$cdpPort"
  $env:FCODE_E2E_CDP_URL = $cdpBase
  $desktopExe = Join-Path $env:LOCALAPPDATA "fcode\fcode-desktop.exe"
  $deskOut = Join-Path $logs "update-desktop.out.log"
  $deskErr = Join-Path $logs "update-desktop.err.log"
  Remove-Item -Path $deskOut, $deskErr -Force -ErrorAction SilentlyContinue
  $desktop = Start-Process -FilePath $desktopExe -WorkingDirectory $fixture `
    -RedirectStandardOutput $deskOut -RedirectStandardError $deskErr -PassThru
  $cdp = $false
  for ($i = 0; $i -lt 100 -and -not $cdp; $i += 1) {
    try { Invoke-WebRequest -UseBasicParsing "$cdpBase/json/version" -TimeoutSec 1 | Out-Null; $cdp = $true } catch { Start-Sleep -Milliseconds 250 }
  }
  if (-not $cdp) { Fail "upgraded v1.0.3 WebView2 CDP did not start on $cdpBase" }

  $env:FCODE_E2E_UPDATE_EXPECT = "v1.0.4"
  $env:FCODE_E2E_SHOT = "C:/fcode-runtime/screenshots/desktop-v1.0.3-update.png"
  $pill = Invoke-Bounded -FilePath $nodeCmd `
    -ArgumentList @("windows-update-pill-e2e.cjs") -TimeoutSec 120 -Name "update-pill-e2e" -WorkingDirectory $visual
  if (-not [string]::IsNullOrWhiteSpace($pill.Stdout)) { Write-Output $pill.Stdout.Trim() }
  if ($pill.ExitCode -ne 0) { Fail "update pill E2E failed: $($pill.Stderr)`n$($pill.Stdout)" }

  $hits = if (Test-Path $hitsFile) { Get-Content $hitsFile -Raw } else { "" }
  foreach ($needle in @("/repos/ftooling/fcode/releases/latest", "/SHA256SUMS", "/fcode_1.0.4_x64-setup.exe")) {
    if ($hits -notmatch [regex]::Escape($needle)) { Fail "mock update server missing request $needle; hits=$hits" }
  }
  $stagedMock = Join-Path $appData "updates\fcode_1.0.4_x64-setup.exe"
  if (-not (Test-Path $stagedMock)) { Fail "mock v1.0.4 update was not staged in daemon data dir" }
  Write-Output "MOCK_V104_STAGED $stagedMock"

  Write-Output "UPDATE_E2E_OK"
} finally {
  $env:FCODE_HOME = $origFcodeHome
  $env:FCODE_DATA_DIR = $origFcodeData
  $env:FCODE_CONFIG_DIR = $origFcodeConfig
  $env:FCODE_UPDATE_API_URL = $origUpdateApi
  $env:FCODE_E2E_CDP_PORT = $origCdpPort
  $env:FCODE_E2E_CDP_URL = $null
  $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $origWebViewArgs
  $env:FCODE_E2E_UPDATE_EXPECT = $null
  $env:FCODE_E2E_SHOT = $null
  Stop-AllFcodeProcesses
}
