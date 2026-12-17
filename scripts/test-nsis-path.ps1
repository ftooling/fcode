# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Mirror of apps/desktop/src-tauri/windows/installer-hooks.nsh token filtering.
# Validates beginning/middle/end removal and preservation of unrelated entries.
# The real compiled NSIS hook is also exercised by scripts/verify-windows.ps1.

$ErrorActionPreference = "Stop"
$InstallDir = "C:\Users\demo\AppData\Local\fcode"

function Remove-FcodePath([string]$Path) {
  if ([string]::IsNullOrEmpty($Path)) { return "" }
  $entries = $Path.Split(";") | ForEach-Object { $_.Trim() } | Where-Object { $_ -ne "" -and $_ -ne $InstallDir -and $_ -ne "$InstallDir\" }
  return ($entries -join ";")
}

function Add-FcodePath([string]$Path) {
  $clean = Remove-FcodePath $Path
  if ([string]::IsNullOrEmpty($clean)) { return $InstallDir }
  return "$InstallDir;$clean"
}

$other = @("C:\Windows\system32", "C:\Tools\bin", "%USERPROFILE%\AppData\Local\Microsoft\WindowsApps")
$cases = @(
  @{ Name = "beginning"; Path = (@($InstallDir) + $other) -join ";" },
  @{ Name = "middle"; Path = (@($other[0], $InstallDir) + $other[1..2]) -join ";" },
  @{ Name = "end"; Path = (@($other) + @($InstallDir)) -join ";" },
  @{ Name = "duplicate"; Path = (@($InstallDir, $other[0], $InstallDir, $other[1], $InstallDir, $other[2]) ) -join ";" },
  @{ Name = "case-insensitive"; Path = (@($other[0], $InstallDir.ToUpperInvariant(), $other[1], $other[2])) -join ";" }
)

$failed = 0
foreach ($case in $cases) {
  $removed = Remove-FcodePath $case.Path
  if ($removed -match [regex]::Escape($InstallDir)) {
    Write-Error "$($case.Name): uninstall left the fcode entry: $removed"
    $failed += 1
    continue
  }
  foreach ($entry in $other) {
    if (-not ($removed.Split(";") -contains $entry)) {
      Write-Error "$($case.Name): unrelated entry lost: $entry"
      $failed += 1
    }
  }
  $readded = Add-FcodePath $removed
  if (-not $readded.StartsWith("$InstallDir;") -and $readded -ne $InstallDir) {
    Write-Error "$($case.Name): install did not prepend exactly once: $readded"
    $failed += 1
  }
  $count = ([regex]::Matches($readded, [regex]::Escape($InstallDir))).Count
  if ($count -ne 1) {
    Write-Error "$($case.Name): install created $count fcode entries"
    $failed += 1
  }
}

if ($failed -ne 0) { throw "NSIS PATH semantics failed: $failed case(s)" }
Write-Output "NSIS_PATH_OK: beginning, middle, end, duplicate, and case-insensitive removal"
