# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Live Windows end-to-end verification for the v1.0.0 installer.
# Bounded timeouts, full stdout/stderr redirection, and process-tree cleanup.

$ErrorActionPreference = "Stop"
$installer = "C:\fcode-runtime\bin\fcode_1.0.0_x64-setup.exe"
$runtime = "C:\fcode-runtime"
$visual = Join-Path $runtime "visual"
$shot = Join-Path $runtime "screenshots"
$logs = Join-Path $runtime "logs"
$temp = Join-Path $env:LOCALAPPDATA "Temp\fcode-win-test"
New-Item -ItemType Directory -Force -Path $visual, $shot, $logs, $temp | Out-Null

$trackedPids = New-Object System.Collections.Generic.List[int]

function Fail([string]$Message) {
  Write-Error "VERIFY_FAIL: $Message"
  exit 1
}

function Stop-ProcessTree([int]$ProcessId) {
  if ($ProcessId -le 0) { return }
  $prevPref = $ErrorActionPreference
  $ErrorActionPreference = "SilentlyContinue"
  try {
    & taskkill.exe /F /T /PID $ProcessId *> $null
    Stop-Process -Id $ProcessId -Force -ErrorAction SilentlyContinue
  } finally {
    $ErrorActionPreference = $prevPref
  }
}

function Stop-AllFcodeProcesses {
  $prevPref = $ErrorActionPreference
  $ErrorActionPreference = "SilentlyContinue"
  try {
    foreach ($pidValue in $trackedPids) {
      Stop-ProcessTree $pidValue
    }
    $trackedPids.Clear()
    Get-Process fcode,fcode-daemon,fcode-tui,fcode-desktop,fcode_1.0.0_x64-setup -ErrorAction SilentlyContinue |
      Stop-Process -Force -ErrorAction SilentlyContinue
  } finally {
    $ErrorActionPreference = $prevPref
  }
}

function Invoke-BoundedProcess {
  param(
    [Parameter(Mandatory = $true)][string]$FilePath,
    [string[]]$ArgumentList = @(),
    [int]$TimeoutSec = 30,
    [Parameter(Mandatory = $true)][string]$OutFile,
    [Parameter(Mandatory = $true)][string]$ErrFile,
    [string]$WorkingDirectory = ""
  )

  Remove-Item -Path $OutFile, $ErrFile -Force -ErrorAction SilentlyContinue
  $params = @{
    FilePath               = $FilePath
    RedirectStandardOutput = $OutFile
    RedirectStandardError  = $ErrFile
    WindowStyle            = "Hidden"
    PassThru               = $true
  }
  if ($ArgumentList -and $ArgumentList.Count -gt 0) {
    $params.ArgumentList = $ArgumentList
  }
  if (-not [string]::IsNullOrWhiteSpace($WorkingDirectory)) {
    $params.WorkingDirectory = $WorkingDirectory
  }

  $proc = Start-Process @params
  # Force .NET Process handle retention so ExitCode is populated in PowerShell 5.1.
  $null = $proc.Handle
  [void]$trackedPids.Add($proc.Id)
  $finished = $proc.WaitForExit($TimeoutSec * 1000)
  if (-not $finished) {
    Stop-ProcessTree $proc.Id
    $outTail = Get-Content $OutFile -Raw -ErrorAction SilentlyContinue
    $errTail = Get-Content $ErrFile -Raw -ErrorAction SilentlyContinue
    Fail "Command timed out after ${TimeoutSec}s: $FilePath $($ArgumentList -join ' ')`nSTDOUT: $outTail`nSTDERR: $errTail"
  }
  $proc.WaitForExit()
  $proc.Refresh()

  return [pscustomobject]@{
    ExitCode = if ($null -eq $proc.ExitCode) { 0 } else { [int]$proc.ExitCode }
    Stdout   = (Get-Content $OutFile -Raw -ErrorAction SilentlyContinue)
    Stderr   = (Get-Content $ErrFile -Raw -ErrorAction SilentlyContinue)
  }
}

if (-not (Test-Path $installer)) { Fail "installer missing: $installer" }

$daemon = $null
$tui = $null
$desktop = $null

try {
  Stop-AllFcodeProcesses
  Start-Sleep -Seconds 1

  Write-Output "== silent install =="
  $installRes = Invoke-BoundedProcess `
    -FilePath $installer `
    -ArgumentList @("/S") `
    -TimeoutSec 60 `
    -OutFile (Join-Path $logs "verify-install.out.log") `
    -ErrFile (Join-Path $logs "verify-install.err.log")
  if ($installRes.ExitCode -ne 0) {
    Fail "silent install exited with $($installRes.ExitCode): $($installRes.Stderr)"
  }
  Start-Sleep -Seconds 2

  $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
  $machinePath = [Environment]::GetEnvironmentVariable("Path", "Machine")
  $freshPath = "$userPath;$machinePath"
  if (-not ($userPath -split ";" | Where-Object { $_ -like "*fcode*" })) {
    Fail "installer did not add fcode to the User PATH: $userPath"
  }

  Write-Output "== fresh PATH: fcode --version =="
  $env:FCODE_TEST_PATH = $freshPath
  try {
    $verRes = Invoke-BoundedProcess `
      -FilePath "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" `
      -ArgumentList @("-NoProfile", "-NonInteractive", "-InputFormat", "None", "-Command", '$env:Path = $env:FCODE_TEST_PATH; (Get-Command fcode).Source; fcode --version') `
      -TimeoutSec 20 `
      -OutFile (Join-Path $logs "verify-version.out.log") `
      -ErrFile (Join-Path $logs "verify-version.err.log")
    if ($verRes.ExitCode -ne 0) {
      Fail "fcode --version exited $($verRes.ExitCode): $($verRes.Stderr)"
    }
    $versionText = "$($verRes.Stdout)`n$($verRes.Stderr)"
    if ($versionText -notmatch "1\.0\.0") {
      Fail "fcode --version did not report 1.0.0: $versionText"
    }
    Write-Output $verRes.Stdout.Trim()

    Write-Output "== native MCP presets =="
    $presetRes = Invoke-BoundedProcess `
      -FilePath "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" `
      -ArgumentList @("-NoProfile", "-NonInteractive", "-InputFormat", "None", "-Command", '$env:Path = $env:FCODE_TEST_PATH; fcode-mcp --list-presets') `
      -TimeoutSec 20 `
      -OutFile (Join-Path $logs "verify-presets.out.log") `
      -ErrFile (Join-Path $logs "verify-presets.err.log")
    if ($presetRes.ExitCode -ne 0) {
      Fail "fcode-mcp --list-presets exited $($presetRes.ExitCode): $($presetRes.Stderr)"
    }
    $presetText = "$($presetRes.Stdout)`n$($presetRes.Stderr)"
    foreach ($preset in @("fcode-filesystem","fcode-git","fcode-memory","fcode-web","fcode-diagnostics","fcode-docs")) {
      if ($presetText -notmatch [regex]::Escape($preset)) { Fail "missing native preset $preset" }
    }
  } finally {
    $env:FCODE_TEST_PATH = $null
  }

  Write-Output "== fcode doctor =="
  $doctorOut = Join-Path $logs "verify-doctor.out.log"
  $doctorErr = Join-Path $logs "verify-doctor.err.log"
  $doctorRes = Invoke-BoundedProcess `
    -FilePath "$env:LOCALAPPDATA\fcode\fcode.exe" `
    -ArgumentList @("doctor") `
    -TimeoutSec 30 `
    -OutFile $doctorOut `
    -ErrFile $doctorErr
  $doctorText = "$($doctorRes.Stdout)`n$($doctorRes.Stderr)"
  if ($doctorRes.ExitCode -ne 0 -or $doctorText -notmatch "doctor: OK") {
    Fail "fcode doctor failed ($($doctorRes.ExitCode)): $doctorText"
  }
  Write-Output $doctorRes.Stdout.Trim()

  Write-Output "== fcode TUI launch =="
  $tuiDir = Join-Path $temp "workspace"
  New-Item -ItemType Directory -Force -Path $tuiDir | Out-Null
  Set-Content -Path (Join-Path $tuiDir "hello.txt") -Value "hello new`nsecond line"
  Get-Process fcode-daemon -ErrorAction SilentlyContinue | Stop-Process -Force
  $daemonOut = Join-Path $logs "verify-tui-daemon.out.log"
  $daemonErr = Join-Path $logs "verify-tui-daemon.err.log"
  Remove-Item -Path $daemonOut, $daemonErr -Force -ErrorAction SilentlyContinue
  $daemon = Start-Process `
    -FilePath "$env:LOCALAPPDATA\fcode\fcode-daemon.exe" `
    -ArgumentList @("--db", (Join-Path $logs "verify-tui.sqlite3"), "--http", "127.0.0.1:8899") `
    -RedirectStandardOutput $daemonOut `
    -RedirectStandardError $daemonErr `
    -PassThru `
    -WindowStyle Hidden
  [void]$trackedPids.Add($daemon.Id)

  $ready = $false
  for ($i = 0; $i -lt 60 -and -not $ready; $i += 1) {
    try { Invoke-WebRequest -UseBasicParsing "http://127.0.0.1:8899/healthz" -TimeoutSec 1 | Out-Null; $ready = $true } catch { Start-Sleep -Milliseconds 250 }
  }
  if (-not $ready) {
    $dErr = Get-Content $daemonErr -Raw -ErrorAction SilentlyContinue
    Fail "daemon did not become healthy for the TUI check within 15s: $dErr"
  }

  $tuiOut = Join-Path $logs "tui-verify.out.log"
  $tuiErr = Join-Path $logs "tui-verify.err.log"
  Remove-Item -Path $tuiOut, $tuiErr -Force -ErrorAction SilentlyContinue
  $tui = Start-Process `
    -FilePath "$env:LOCALAPPDATA\fcode\fcode-tui.exe" `
    -ArgumentList @("--daemon", "http://127.0.0.1:8899", "--cwd", $tuiDir) `
    -RedirectStandardOutput $tuiOut `
    -RedirectStandardError $tuiErr `
    -PassThru `
    -WindowStyle Hidden
  [void]$trackedPids.Add($tui.Id)
  Start-Sleep -Seconds 4
  if ($tui.HasExited) {
    $errorText = Get-Content $tuiErr -Raw -ErrorAction SilentlyContinue
    Fail "fcode-tui exited early ($($tui.ExitCode)): $errorText"
  }
  $frame = Get-Content $tuiOut -Raw -ErrorAction SilentlyContinue
  if (($frame -notmatch "Conversation|Sohbet") -or ($frame -notmatch "draft|taslak")) {
    Fail "fcode-tui did not render the full viewport/draft frame"
  }
  # Terminate TUI and daemon before launching Desktop so Desktop owns :8899 cleanly.
  Stop-ProcessTree $tui.Id
  $tui = $null
  Stop-ProcessTree $daemon.Id
  $daemon = $null

  Write-Output "== desktop launch =="
  $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = "--remote-debugging-port=9222"
  $desktopExe = Join-Path $env:LOCALAPPDATA "fcode\fcode-desktop.exe"
  if (-not (Test-Path $desktopExe)) { $desktopExe = "C:\ProgramData\fcode\fcode-desktop.exe" }
  if (-not (Test-Path $desktopExe)) { Fail "fcode-desktop.exe missing from the install" }

  $deskOut = Join-Path $logs "verify-desktop.out.log"
  $deskErr = Join-Path $logs "verify-desktop.err.log"
  Remove-Item -Path $deskOut, $deskErr -Force -ErrorAction SilentlyContinue
  $desktop = Start-Process `
    -FilePath $desktopExe `
    -RedirectStandardOutput $deskOut `
    -RedirectStandardError $deskErr `
    -PassThru
  [void]$trackedPids.Add($desktop.Id)

  $cdp = $false
  for ($i = 0; $i -lt 100 -and -not $cdp; $i += 1) {
    try { Invoke-WebRequest -UseBasicParsing "http://127.0.0.1:9222/json/version" -TimeoutSec 1 | Out-Null; $cdp = $true } catch { Start-Sleep -Milliseconds 250 }
  }
  if (-not $cdp) {
    $desktopErrText = Get-Content $deskErr -Raw -ErrorAction SilentlyContinue
    Fail "WebView2 CDP did not start within 25s: $desktopErrText"
  }

  $nodeCmd = (Get-Command node.exe -ErrorAction SilentlyContinue | Select-Object -First 1).Source
  if ([string]::IsNullOrWhiteSpace($nodeCmd)) { $nodeCmd = "node.exe" }
  $smokeRes = Invoke-BoundedProcess `
    -FilePath $nodeCmd `
    -ArgumentList @("desktop-smoke.cjs", "C:/fcode-runtime/screenshots/desktop-v1.0.0.png") `
    -TimeoutSec 35 `
    -OutFile (Join-Path $logs "verify-smoke.out.log") `
    -ErrFile (Join-Path $logs "verify-smoke.err.log") `
    -WorkingDirectory $visual
  if (-not [string]::IsNullOrWhiteSpace($smokeRes.Stdout)) {
    Write-Output $smokeRes.Stdout.Trim()
  }
  if ($smokeRes.ExitCode -ne 0) {
    Fail "desktop smoke failed ($($smokeRes.ExitCode)): $($smokeRes.Stderr)`n$($smokeRes.Stdout)"
  }

  Write-Output "== native folder picker capability =="
  $capability = Get-Content -Raw (Join-Path $env:LOCALAPPDATA "fcode\capabilities\default.json") -ErrorAction SilentlyContinue
  if ($capability -and $capability -notmatch "dialog") {
    Write-Warning "installed capability file does not list dialog; packaged build uses compiled ACL"
  }

  Write-Output "WINDOWS_E2E_OK"
} finally {
  $env:FCODE_TEST_PATH = $null
  $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = $null
  Stop-AllFcodeProcesses
}
