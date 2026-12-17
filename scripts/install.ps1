# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# fcode installer for Windows.
#
# irm https://raw.githubusercontent.com/ftooling/fcode/main/scripts/install.ps1 | iex
#
# Parameters:
#   -Version 0.0.0        release tag without the leading v (default: latest)
#   -InstallDir <path>    default: %LOCALAPPDATA%\fcode\bin
#   -NoPath               skip the User PATH update

[CmdletBinding()]
param(
  [string]$Version = "latest",
  [string]$InstallDir = "",
  [switch]$NoPath
)

$ErrorActionPreference = "Stop"
$repo = "ftooling/fcode"
$base = if ($env:FCODE_RELEASE_BASE) { $env:FCODE_RELEASE_BASE } else { "https://github.com/$repo/releases/download" }
if ($base -notmatch "^https://") { Write-Error "fcode: FCODE_RELEASE_BASE must be https"; exit 1 }

function Fail([string]$Message) {
  Write-Error "fcode: $Message"
  exit 1
}

if (-not $InstallDir) {
  $localRoot = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { [Environment]::GetFolderPath("LocalApplicationData") }
  if (-not $localRoot -and $env:USERPROFILE) { $localRoot = Join-Path $env:USERPROFILE "AppData\Local" }
  if (-not $localRoot) { Fail "cannot resolve LocalApplicationData directory; pass -InstallDir" }
  $InstallDir = Join-Path $localRoot "fcode\bin"
}

$headers = @{}
if ($env:GITHUB_TOKEN -and ($base -match "^https://(api\.)?github\.com/")) {
  $headers["Authorization"] = "Bearer $($env:GITHUB_TOKEN)"
}

if ($Version -eq "latest") {
  $release = Invoke-RestMethod -Uri "https://api.github.com/repos/$repo/releases/latest" -Headers $headers
  $Version = $release.tag_name.TrimStart("v")
  if (-not $Version) { Fail "cannot resolve the latest release; pass -Version" }
}

$asset = "fcode-v$Version-x86_64-pc-windows-msvc.zip"
$url = "$base/v$Version/$asset"
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("fcode-install-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $tmp | Out-Null

try {
  Write-Host "fcode: downloading $asset"
  $archive = Join-Path $tmp $asset
  Invoke-WebRequest -Uri $url -Headers $headers -OutFile $archive -UseBasicParsing

  $sums = Join-Path $tmp "SHA256SUMS.txt"
  $haveSums = $false
  try {
    Invoke-WebRequest -Uri "$base/v$Version/SHA256SUMS.txt" -Headers $headers -OutFile $sums -UseBasicParsing
    $haveSums = $true
  } catch {
    if ($env:FCODE_ALLOW_UNVERIFIED -eq "1") {
      Write-Warning "fcode: SHA256SUMS.txt is unavailable; FCODE_ALLOW_UNVERIFIED=1 accepted"
    } else {
      Fail "SHA256SUMS.txt is unavailable; refusing an unverified install"
    }
  }
  if ($haveSums) {
    $line = Get-Content $sums | Where-Object { $_ -match [regex]::Escape($asset) } | Select-Object -First 1
    if (-not $line) { Fail "checksum for $asset is missing" }
    $expected = ($line -split "\s+")[0].ToLowerInvariant()
    $actual = (Get-FileHash -Algorithm SHA256 -Path $archive).Hash.ToLowerInvariant()
    if ($expected -ne $actual) { Fail "checksum mismatch for $asset" }
    Write-Host "fcode: checksum verified"
  }

  $out = Join-Path $tmp "out"
  Expand-Archive -Path $archive -DestinationPath $out -Force
  New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
  foreach ($binary in @("fcode.exe", "fcode-daemon.exe", "fcode-tui.exe", "fcode-mcp.exe")) {
    $found = Get-ChildItem -Path $out -Filter $binary -Recurse -File | Select-Object -First 1
    if (-not $found) { Fail "archive does not contain $binary" }
    Copy-Item -Path $found.FullName -Destination (Join-Path $InstallDir $binary) -Force
  }

  if (-not $NoPath) {
    $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
    $parts = @()
    if ($userPath) { $parts = $userPath.Split(";") | Where-Object { $_ -and $_.Trim() } }
    if ($parts -notcontains $InstallDir) {
      $parts += $InstallDir
      [Environment]::SetEnvironmentVariable("Path", ($parts -join ";"), "User")
      $env:Path = "$InstallDir;$env:Path"
      Write-Host "fcode: added $InstallDir to the Windows User PATH"
    }
  }

  Write-Host "fcode: installed to $InstallDir"
  & (Join-Path $InstallDir "fcode.exe") --version
  Write-Host "fcode: open a new terminal, then run 'fcode doctor' and 'fcode'."
} finally {
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
