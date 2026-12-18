# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Native Windows same-machine benchmark. Uses .NET Stopwatch instead of
# hyperfine so it runs on a stock Windows host. Missing competitors are marked
# installed:false, never replaced with guessed values.

param(
  [string]$BinDir = "C:\fcode-runtime\bin",
  [string]$OutPath = ""
)

$ErrorActionPreference = "Stop"
$root = (Resolve-Path "$PSScriptRoot\..").Path
$out = if ([string]::IsNullOrWhiteSpace($OutPath)) {
  Join-Path $root "benchmarks\results-windows.json"
} elseif ([System.IO.Path]::IsPathRooted($OutPath)) {
  $OutPath
} else {
  Join-Path $root $OutPath
}
if (-not (Test-Path "$BinDir\fcode.exe")) { throw "missing $BinDir\fcode.exe; run cargo build --release or just stage-win" }
$bin = (Resolve-Path $BinDir).Path

function Get-NeutralToolName([string]$PathValue) {
  if ([string]::IsNullOrWhiteSpace($PathValue)) { return $PathValue }
  return [System.IO.Path]::GetFileName($PathValue)
}

$isolatedRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("fcode-bench-" + [System.Guid]::NewGuid().ToString("N"))
$origHome = $env:USERPROFILE
New-Item -ItemType Directory -Force -Path $isolatedRoot | Out-Null
$origAppData = $env:APPDATA
$origLocalAppData = $env:LOCALAPPDATA
$origNoUpdate = $env:FCODE_NO_UPDATE_CHECK
$origDnt = $env:DO_NOT_TRACK
$origTele = $env:FCODE_TELEMETRY

try {
  $env:USERPROFILE = $isolatedRoot
  $env:APPDATA = Join-Path $isolatedRoot "AppData\Roaming"
  $env:LOCALAPPDATA = Join-Path $isolatedRoot "AppData\Local"
  New-Item -ItemType Directory -Force -Path $env:APPDATA, $env:LOCALAPPDATA | Out-Null
  $env:FCODE_NO_UPDATE_CHECK = "1"
  $env:DO_NOT_TRACK = "1"
  $env:FCODE_TELEMETRY = "0"

  function Measure-CommandMedian([string]$File, [string[]]$Arguments, [int]$Runs = 10) {
    $times = @()
    $rss = @()
    for ($i = 0; $i -lt $Runs; $i += 1) {
      $psi = New-Object System.Diagnostics.ProcessStartInfo
      $psi.FileName = $File
      $psi.Arguments = ($Arguments -join " ")
      $psi.UseShellExecute = $false
      $psi.CreateNoWindow = $true
      $watch = [System.Diagnostics.Stopwatch]::StartNew()
      $process = [System.Diagnostics.Process]::Start($psi)
      $null = $process.Handle
      $process.WaitForExit()
      $watch.Stop()
      $exitCode = $process.ExitCode
      if ($null -eq $exitCode) { $exitCode = -1 }
      if ($exitCode -ne 0 -and $Arguments -notcontains "doctor") {
        throw "$File $Arguments exited $exitCode"
      }
      $times += $watch.Elapsed.TotalMilliseconds
      $peak = 0
      try { $peak = $process.PeakWorkingSet64 } catch { $peak = 0 }
      if ($null -ne $peak -and $peak -gt 0) {
        $rss += $peak
      }
      $process.Dispose()
    }
    $sorted = @($times | Sort-Object)
    $median = $sorted[[Math]::Floor($sorted.Count / 2)]
    $mean = ($times | Measure-Object -Average).Average
    $stddev = if ($times.Count -gt 1) {
      [Math]::Sqrt((($times | ForEach-Object { ($_ - $mean) * ($_ - $mean) } | Measure-Object -Sum).Sum) / ($times.Count - 1))
    } else { 0 }
    $p95 = $sorted[[Math]::Ceiling($sorted.Count * 0.95) - 1]
    $rssSorted = @($rss | Sort-Object)
    $peakRss = if ($rssSorted.Count -gt 0) { $rssSorted[[Math]::Floor($rssSorted.Count / 2)] } else { 0 }
    [pscustomobject]@{ median_ms = $median; mean_ms = $mean; p95_ms = $p95; max_ms = ($sorted | Select-Object -Last 1); stddev_ms = $stddev; peak_rss_bytes = $peakRss }
  }

  $competitors = @{}
  $opencodeBin = $null
  foreach ($tool in @("opencode", "claude", "codex", "cline", "continue", "zed", "aider")) {
    $found = Get-Command $tool -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($found -and $found.Source) {
      $ver = $null
      try { $ver = (& $found.Source --version 2>$null | Select-Object -First 1) } catch { $ver = $null }
      if ($ver) {
        $entry = @{ installed = $true; path = (Get-NeutralToolName $found.Source); version = [string]$ver }
        if ($tool -eq "opencode" -and (Test-Path $found.Source)) {
          $opencodeBin = $found.Source
          $entry.binary_bytes = (Get-Item $found.Source).Length
        }
        $competitors[$tool] = $entry
      } else {
        $competitors[$tool] = @{ installed = $false }
      }
    } else {
      $competitors[$tool] = @{ installed = $false }
    }
  }

  $fcode = Measure-CommandMedian "$bin\fcode.exe" @("--version")
  $help = Measure-CommandMedian "$bin\fcode.exe" @("--help")
  $doctor = Measure-CommandMedian "$bin\fcode.exe" @("doctor")
  $startupMap = [ordered]@{
    "fcode --version" = $fcode
    "fcode --help" = $help
    "fcode doctor" = $doctor
  }
  if ($opencodeBin) {
    $startupMap["opencode --version"] = Measure-CommandMedian $opencodeBin @("--version")
    $startupMap["opencode --help"] = Measure-CommandMedian $opencodeBin @("--help")
  }
  New-Item -ItemType Directory -Force -Path $isolatedRoot | Out-Null
  $benchWs = Join-Path $isolatedRoot "workspace"
  New-Item -ItemType Directory -Force -Path $benchWs | Out-Null
  for ($k = 1; $k -le 25; $k += 1) {
    Set-Content -Path (Join-Path $benchWs "file_$k.rs") -Value "pub fn sample_$k() -> usize { $k }"
  }
  Push-Location $benchWs
  try {
    $micro = & "$bin\fcode.exe" bench --json | ConvertFrom-Json
  } finally {
    Pop-Location
  }
  if ($micro -and $micro.PSObject.Properties["workspace"]) {
    $micro.workspace = "<isolated-ntfs-workspace>"
  }
  $runner = if ([string]::IsNullOrWhiteSpace($env:BENCH_RUNNER)) { "GitHub-hosted windows-latest" } else { $env:BENCH_RUNNER }
  $commit = (git -C $root rev-parse HEAD)

  $result = [ordered]@{
    schema_version = 1
    release = "1.0.1"
    generated_at = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
    commit = $commit
    environment = @{ runner = $runner; platform = "Windows x64"; powershell = $PSVersionTable.PSVersion.ToString() }
    competitors = $competitors
    startup = $startupMap
    fcode_binary_bytes = @{
      fcode = (Get-Item "$bin\fcode.exe").Length
      daemon = (Get-Item "$bin\fcode-daemon.exe").Length
      tui = (Get-Item "$bin\fcode-tui.exe").Length
      mcp = (Get-Item "$bin\fcode-mcp.exe").Length
      desktop = if (Test-Path "$bin\fcode-desktop.exe") { (Get-Item "$bin\fcode-desktop.exe").Length } else { $null }
    }
    internal = $micro
    reproduction = "powershell -NoProfile -ExecutionPolicy Bypass -File scripts\bench-compare-windows.ps1 -BinDir target\release -OutPath benchmarks\results-windows.json"
    notes = @("Windows process peak working set is reported per version/help probe in an isolated temp USERPROFILE.", "Competitors are measured live; absent tools are marked installed:false.", "Run on GitHub-hosted standard runners; no local hardware identifiers are recorded.")
  }
  $json = ($result | ConvertTo-Json -Depth 8) + "`n"
  [System.IO.File]::WriteAllText($out, $json, [System.Text.UTF8Encoding]::new($false))
  Write-Output "wrote $out"
} finally {
  $env:USERPROFILE = $origHome
  $env:APPDATA = $origAppData
  $env:LOCALAPPDATA = $origLocalAppData
  $env:FCODE_NO_UPDATE_CHECK = $origNoUpdate
  $env:DO_NOT_TRACK = $origDnt
  $env:FCODE_TELEMETRY = $origTele
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $isolatedRoot
}
