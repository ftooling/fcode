# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Neutral Windows same-runner benchmark. Uses .NET Stopwatch so it runs on a
# stock GitHub-hosted windows-latest runner. Measures fcode and every installed
# CLI competitor in an isolated temp USERPROFILE/APPDATA; tools that could not
# be installed or found are recorded honestly as install_failed / not_installed.

param(
  [string]$BinDir = "",
  [string]$OutPath = ""
)

$ErrorActionPreference = "Stop"
$root = (Resolve-Path "$PSScriptRoot\..").Path
if ([string]::IsNullOrWhiteSpace($BinDir)) {
  $BinDir = Join-Path $root "target\release"
}
$out = if ([string]::IsNullOrWhiteSpace($OutPath)) {
  Join-Path $root "benchmarks\results-windows.json"
} elseif ([System.IO.Path]::IsPathRooted($OutPath)) {
  $OutPath
} else {
  Join-Path $root $OutPath
}
if (-not (Test-Path "$BinDir\fcode.exe")) { throw "missing $BinDir\fcode.exe; run cargo build --release or just stage-win" }
$bin = (Resolve-Path $BinDir).Path
$version = (Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value

function Get-NeutralToolName([string]$PathValue) {
  if ([string]::IsNullOrWhiteSpace($PathValue)) { return $PathValue }
  return [System.IO.Path]::GetFileName($PathValue)
}

function Get-TreeBytes([string]$PathValue) {
  if ([string]::IsNullOrWhiteSpace($PathValue) -or -not (Test-Path $PathValue)) { return 0 }
  return [int64]((Get-ChildItem -LiteralPath $PathValue -Recurse -Force -File -ErrorAction SilentlyContinue |
    Measure-Object -Property Length -Sum).Sum)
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

  function Measure-CommandStats([string]$File, [string[]]$Arguments, [int]$Runs = 10, [int]$Warmups = 3, [bool]$TreeRss = $false) {
    $times = @()
    $rss = @()
    $failedRuns = 0
    for ($i = 0; $i -lt ($Warmups + $Runs); $i += 1) {
      $psi = New-Object System.Diagnostics.ProcessStartInfo
      $psi.FileName = $File
      $psi.Arguments = ($Arguments -join " ")
      $psi.UseShellExecute = $false
      $psi.CreateNoWindow = $true
      $watch = [System.Diagnostics.Stopwatch]::StartNew()
      $process = [System.Diagnostics.Process]::Start($psi)
      $null = $process.Handle
      $peak = 0
      $treePeaks = @{}
      while (-not $process.HasExited) {
        try {
          $process.Refresh()
          if ($TreeRss) {
            $queue = New-Object 'System.Collections.Generic.Queue[int]'
            $queue.Enqueue($process.Id)
            $seen = @{}
            while ($queue.Count -gt 0) {
              $currentId = $queue.Dequeue()
              if ($seen.ContainsKey($currentId)) { continue }
              $seen[$currentId] = $true
              $children = Get-CimInstance Win32_Process -Filter "ParentProcessId = $currentId" -ErrorAction SilentlyContinue
              foreach ($child in $children) { $queue.Enqueue([int]$child.ProcessId) }
            }
            foreach ($targetId in $seen.Keys) {
              try {
                if ($targetId -eq $process.Id) {
                  $sample = $process.PeakWorkingSet64
                } else {
                  $childProcess = [System.Diagnostics.Process]::GetProcessById([int]$targetId)
                  $childProcess.Refresh()
                  $sample = $childProcess.PeakWorkingSet64
                  $childProcess.Dispose()
                }
                if (-not $treePeaks.ContainsKey($targetId) -or $sample -gt $treePeaks[$targetId]) {
                  $treePeaks[$targetId] = $sample
                }
              } catch {
                # Child exited between enumeration and sampling; keep its last peak.
              }
            }
            $total = [int64]0
            foreach ($value in $treePeaks.Values) { $total += [int64]$value }
            if ($total -gt $peak) { $peak = $total }
            Start-Sleep -Milliseconds 10
          } else {
            $sample = $process.PeakWorkingSet64
            if ($sample -gt $peak) { $peak = $sample }
            Start-Sleep -Milliseconds 1
          }
        } catch {
          # Process exited between HasExited and Refresh; the last sample stands.
        }
      }
      $process.WaitForExit()
      $watch.Stop()
      if ($process.ExitCode -ne 0) { $failedRuns += 1 }
      $measured = $i -ge $Warmups
      if ($measured) {
        $times += $watch.Elapsed.TotalMilliseconds
        if ($peak -gt 0) { $rss += $peak }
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
    [pscustomobject]@{
      median_ms = $median
      mean_ms = $mean
      p95_ms = $p95
      max_ms = ($sorted | Select-Object -Last 1)
      stddev_ms = $stddev
      peak_rss_bytes = $peakRss
      exit_ok = ($failedRuns -eq 0)
    }
  }

  $nodeExe = (Get-Command node -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
  function Resolve-RuntimeTarget([string]$Source) {
    if ($Source.ToLowerInvariant().EndsWith(".exe")) {
      $length = (Get-Item $Source).Length
      return @{ file = $Source; prefix = @(); binary_bytes = $length; tree_rss = ($length -lt 262144) }
    }
    $text = Get-Content -LiteralPath $Source -Raw -ErrorAction SilentlyContinue
    if ($text) {
      $dir = Split-Path -Parent $Source
      if ($nodeExe) {
        foreach ($match in [regex]::Matches($text, '(?:(?:%dp0%|\$basedir)[\\/])([^"''\r\n]+?\.(?:m?js|cjs))')) {
          $relative = ($match.Groups[1].Value -replace '/', '\')
          $candidate = Join-Path $dir $relative
          if (Test-Path -LiteralPath $candidate) {
            return @{ file = $nodeExe; prefix = @($candidate); binary_bytes = (Get-Item $candidate).Length; tree_rss = $false }
          }
        }
      }
      foreach ($match in [regex]::Matches($text, '(?:(?:%dp0%|\$basedir)[\\/])([^"''\r\n]+?\.exe)')) {
        $relative = ($match.Groups[1].Value -replace '/', '\')
        $candidate = Join-Path $dir $relative
        if (Test-Path -LiteralPath $candidate) {
          $length = (Get-Item $candidate).Length
          return @{ file = $candidate; prefix = @(); binary_bytes = $length; tree_rss = ($length -lt 262144) }
        }
      }
    }
    $length = (Get-Item $Source).Length
    return @{ file = $Source; prefix = @(); binary_bytes = $length; tree_rss = $true }
  }

  $installFailedTools = @(([string]$env:FCODE_BENCH_INSTALL_FAILED) -split '\s+' | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
  $competitorTools = @("opencode", "claude", "codex", "gemini", "aider", "jcode", "dsh", "goose", "crush", "pi")
  $competitors = @{}
  $toolTargets = @{}
  foreach ($tool in $competitorTools) {
    $found = Get-Command $tool -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    $versionText = $null
    if ($found -and $found.Source) {
      try { $versionText = (& $found.Source --version 2>$null | Select-Object -First 1) } catch { $versionText = $null }
    }
    if ($found -and $found.Source -and -not [string]::IsNullOrWhiteSpace([string]$versionText)) {
      $runtime = Resolve-RuntimeTarget $found.Source
      $toolTargets[$tool] = $runtime
      $treeVar = "FCODE_BENCH_TREE_$($tool.ToUpperInvariant())"
      $treeRoot = [Environment]::GetEnvironmentVariable($treeVar)
      if ([string]::IsNullOrWhiteSpace($treeRoot)) { $treeRoot = Split-Path -Parent $found.Source }
      $competitors[$tool] = @{
        installed = $true
        status = "measured"
        path = (Get-NeutralToolName $found.Source)
        version = ([string]$versionText).Trim()
        binary_bytes = $runtime.binary_bytes
        installed_tree_bytes = (Get-TreeBytes $treeRoot)
      }
    } else {
      $status = if ($installFailedTools -contains $tool) { "install_failed" } else { "not_installed" }
      $competitors[$tool] = @{ installed = $false; status = $status }
    }
  }

  $controlPlaneTools = @(@{ name = "t3code"; command = "t3"; category = "control_plane" })
  $controlPlane = @{}
  $controlPlaneTargets = @{}
  foreach ($entry in $controlPlaneTools) {
    $tool = $entry.name
    $command = $entry.command
    $found = Get-Command $command -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    $versionText = $null
    if ($found -and $found.Source) {
      try { $versionText = (& $found.Source --version 2>$null | Select-Object -First 1) } catch { $versionText = $null }
    }
    if ($found -and $found.Source -and -not [string]::IsNullOrWhiteSpace([string]$versionText)) {
      $runtime = Resolve-RuntimeTarget $found.Source
      $controlPlaneTargets[$tool] = $runtime
      $treeVar = "FCODE_BENCH_TREE_$($tool.ToUpperInvariant())"
      $treeRoot = [Environment]::GetEnvironmentVariable($treeVar)
      if ([string]::IsNullOrWhiteSpace($treeRoot)) { $treeRoot = Split-Path -Parent $found.Source }
      $controlPlane[$tool] = @{
        category = $entry.category
        installed = $true
        status = "measured"
        command = $command
        path = (Get-NeutralToolName $found.Source)
        version = ([string]$versionText).Trim()
        upstream_repo = "https://github.com/pingdotgg/t3code"
        license = "MIT"
        trademark_notice = "Not affiliated with T3 Tools, Inc."
        binary_bytes = $runtime.binary_bytes
        installed_tree_bytes = (Get-TreeBytes $treeRoot)
      }
    } else {
      $status = if ($installFailedTools -contains $tool) { "install_failed" } else { "not_installed" }
      $controlPlane[$tool] = @{
        category = $entry.category
        installed = $false
        status = $status
        upstream_repo = "https://github.com/pingdotgg/t3code"
        license = "MIT"
        trademark_notice = "Not affiliated with T3 Tools, Inc."
      }
    }
  }

  $startupTargets = @(
    @{ label = "fcode"; file = (Join-Path $bin "fcode.exe"); prefix = @(); tree_rss = $false }
  )
  foreach ($tool in $competitorTools) {
    if ($toolTargets.ContainsKey($tool)) {
      $runtime = $toolTargets[$tool]
      $startupTargets += @{ label = $tool; file = $runtime.file; prefix = $runtime.prefix; tree_rss = $runtime.tree_rss }
    }
  }

  $warmStartup = @()
  $coldStartup = @()
  foreach ($target in $startupTargets) {
    foreach ($probe in @(
      @{ label = "--version"; args = @("--version") },
      @{ label = "--help"; args = @("--help") }
    )) {
      $command = "$($target.label) $($probe.label)"
      $probeArgs = @($target.prefix) + @($probe.args)
      $warm = Measure-CommandStats $target.file $probeArgs 10 3 $target.tree_rss
      $cold = Measure-CommandStats $target.file $probeArgs 5 0 $target.tree_rss
      $warmStartup += [pscustomobject]@{
        command = $command
        median_ms = $warm.median_ms
        mean_ms = $warm.mean_ms
        p95_ms = $warm.p95_ms
        max_ms = $warm.max_ms
        stddev_ms = $warm.stddev_ms
        peak_rss_bytes = $warm.peak_rss_bytes
        exit_ok = $warm.exit_ok
      }
      $coldStartup += [pscustomobject]@{
        command = $command
        median_ms = $cold.median_ms
        mean_ms = $cold.mean_ms
        p95_ms = $cold.p95_ms
        max_ms = $cold.max_ms
        stddev_ms = $cold.stddev_ms
        peak_rss_bytes = $cold.peak_rss_bytes
        exit_ok = $cold.exit_ok
      }
    }
  }

  $cpWarmStartup = @()
  $cpColdStartup = @()
  foreach ($entry in $controlPlaneTools) {
    if (-not $controlPlaneTargets.ContainsKey($entry.name)) { continue }
    $runtime = $controlPlaneTargets[$entry.name]
    foreach ($probe in @(
      @{ label = "--version"; args = @("--version") },
      @{ label = "--help"; args = @("--help") }
    )) {
      $commandName = "$($entry.name) $($probe.label)"
      $probeArgs = @($runtime.prefix) + @($probe.args)
      $warm = Measure-CommandStats $runtime.file $probeArgs 10 3 $runtime.tree_rss
      $cold = Measure-CommandStats $runtime.file $probeArgs 5 0 $runtime.tree_rss
      $cpWarmStartup += [pscustomobject]@{
        command = $commandName
        median_ms = $warm.median_ms
        mean_ms = $warm.mean_ms
        p95_ms = $warm.p95_ms
        max_ms = $warm.max_ms
        stddev_ms = $warm.stddev_ms
        peak_rss_bytes = $warm.peak_rss_bytes
        exit_ok = $warm.exit_ok
      }
      $cpColdStartup += [pscustomobject]@{
        command = $commandName
        median_ms = $cold.median_ms
        mean_ms = $cold.mean_ms
        p95_ms = $cold.p95_ms
        max_ms = $cold.max_ms
        stddev_ms = $cold.stddev_ms
        peak_rss_bytes = $cold.peak_rss_bytes
        exit_ok = $cold.exit_ok
      }
    }
  }

  $benchWs = Join-Path $isolatedRoot "workspace"
  New-Item -ItemType Directory -Force -Path $benchWs | Out-Null
  for ($k = 1; $k -le 25; $k += 1) {
    Set-Content -Path (Join-Path $benchWs "file_$k.rs") -Value "pub fn sample_$k() -> usize { $k }"
  }
  Push-Location $benchWs
  try {
    $micro = & (Join-Path $bin "fcode.exe") bench --json | ConvertFrom-Json
  } finally {
    Pop-Location
  }
  if ($micro -and $micro.PSObject.Properties["workspace"]) {
    $micro.workspace = "<isolated-ntfs-workspace>"
  }

  $interactiveTools = @{}
  $memoryTools = @{}
  foreach ($tool in (@("fcode") + $competitorTools)) {
    $interactiveTools[$tool] = @{
      status = "not_measured"
      reason = "Linux PTY and PSS probe only; not measured on Windows"
    }
    $memoryTools[$tool] = @{
      status = "not_measured"
      reason = "Linux /proc smaps_rollup PSS only; Windows working set overcounts shared pages"
    }
  }

  $runner = if ([string]::IsNullOrWhiteSpace($env:BENCH_RUNNER)) { "GitHub-hosted windows-latest" } else { $env:BENCH_RUNNER }
  $commit = (git -C $root rev-parse HEAD)
  $branch = (git -C $root rev-parse --abbrev-ref HEAD)

  $result = [ordered]@{
    schema_version = 2
    release = $version
    generated_at = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
    commit = $commit
    branch = $branch
    environment = @{ runner = $runner; platform = "Windows x64"; powershell = $PSVersionTable.PSVersion.ToString() }
    competitors = $competitors
    warm_startup = $warmStartup
    cold_startup = $coldStartup
    interactive = @{
      method = "Linux 80x24 PTY probe for time to first input and process-tree PSS; not measured on Windows"
      tools = $interactiveTools
    }
    memory_per_session = @{
      method = "Linux /proc smaps_rollup PSS per additional session; not measured on Windows"
      trials = 5
      tools = $memoryTools
    }
    control_plane = @{
      category = "control_plane"
      note = "pingdotgg/t3code is an Electron and Node.js/TypeScript orchestration UI that drives external agent CLIs and ACP providers. It is not a standalone native agent loop and is excluded from the single-binary agent CLI composite."
      upstream_repo = "https://github.com/pingdotgg/t3code"
      license = "MIT"
      trademark_notice = "Not affiliated with T3 Tools, Inc."
      tools = $controlPlane
      warm_startup = $cpWarmStartup
      cold_startup = $cpColdStartup
    }
    fcode_binary_bytes = @{
      fcode = (Get-Item "$bin\fcode.exe").Length
      daemon = (Get-Item "$bin\fcode-daemon.exe").Length
      tui = (Get-Item "$bin\fcode-tui.exe").Length
      mcp = (Get-Item "$bin\fcode-mcp.exe").Length
      desktop = if (Test-Path "$bin\fcode-desktop.exe") { (Get-Item "$bin\fcode-desktop.exe").Length } else { $null }
    }
    internal = $micro
    reproduction = "powershell -NoProfile -ExecutionPolicy Bypass -File scripts\bench-compare-windows.ps1 -BinDir target\release -OutPath benchmarks\results-windows.json"
    notes = @(
      "fcode and every installed CLI competitor run in the same job in an isolated temporary USERPROFILE/APPDATA.",
      "Absent competitors are recorded honestly as installed:false with status install_failed or not_installed.",
      "warm_startup uses 3 warmups and 10 runs; cold_startup uses no warmup and 5 runs.",
      "Windows process peak working set is reported per version/help probe; npm shims resolve to the real runtime entry point and thin launcher stubs are sampled across their child process tree. It is not a daemon idle RSS.",
      "interactive time to first input and memory per additional session are Linux-only PSS/PTY measurements; Windows values are recorded as not_measured with a reason instead of a working-set substitute.",
      "control_plane records pingdotgg/t3code separately; it is a control-plane orchestration UI over external agent CLIs and ACP providers and is excluded from the single-binary agent CLI composite.",
      "Run on GitHub-hosted standard runners; no local hardware identifiers are recorded."
    )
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
