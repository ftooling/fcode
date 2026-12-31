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
#   -Channel stable|preview
#   -Preview              resolve the newest rc/beta/preview pre-release
#   -Stable               resolve the latest stable release (default)
#   -NoPath               skip the User PATH update
#
# Environment:
#   FCODE_VERSION         release tag without the leading v (default: latest)
#   FCODE_CHANNEL         stable (default) or preview for pre-release builds
#   FCODE_RELEASE_BASE    asset base URL override
#   FCODE_API_BASE        GitHub API base URL override

[CmdletBinding()]
param(
  [string]$Version = "latest",
  [string]$InstallDir = "",
  [string]$Channel = "",
  [switch]$Preview,
  [switch]$Stable,
  [switch]$NoPath
)

$ErrorActionPreference = "Stop"
$repo = "ftooling/fcode"
$base = if ($env:FCODE_RELEASE_BASE) { $env:FCODE_RELEASE_BASE } else { "https://github.com/$repo/releases/download" }
if ($base -notmatch "^https://") { Write-Error "fcode: FCODE_RELEASE_BASE must be https"; exit 1 }
$apiBase = if ($env:FCODE_API_BASE) { $env:FCODE_API_BASE } else { "https://api.github.com" }
if ($apiBase -notmatch "^https://") { Write-Error "fcode: FCODE_API_BASE must be https"; exit 1 }
$apiBase = $apiBase.TrimEnd("/")

function Fail([string]$Message) {
  Write-Error -Message "fcode: $Message" -ErrorAction Stop
}

function Resolve-Channel([string]$Value) {
  $trimmed = if ($Value) { $Value.Trim().ToLowerInvariant() } else { "" }
  switch ($trimmed) {
    "" { return "stable" }
    "stable" { return "stable" }
    "preview" { return "preview" }
    "rc" { return "preview" }
    default { Fail "FCODE_CHANNEL must be stable or preview (got: $Value)" }
  }
}

function ConvertTo-SemVerParts([string]$Tag) {
  $value = $Tag.Trim()
  if ($value.StartsWith("v") -or $value.StartsWith("V")) { $value = $value.Substring(1) }
  if ($value -notmatch '^([0-9]+)\.([0-9]+)\.([0-9]+)(?:-([0-9A-Za-z.-]+))?$') {
    return $null
  }
  $prerelease = if ($Matches[4]) { @($Matches[4].Split(".")) } else { @() }
  return [pscustomobject]@{
    Core = @([int64]$Matches[1], [int64]$Matches[2], [int64]$Matches[3])
    Prerelease = $prerelease
  }
}

function Compare-SemVer([string]$Left, [string]$Right) {
  $leftParts = ConvertTo-SemVerParts $Left
  $rightParts = ConvertTo-SemVerParts $Right
  if (-not $leftParts -or -not $rightParts) { return 0 }
  for ($i = 0; $i -lt 3; $i++) {
    if ($leftParts.Core[$i] -ne $rightParts.Core[$i]) {
      return [Math]::Sign($leftParts.Core[$i] - $rightParts.Core[$i])
    }
  }
  $leftPre = @($leftParts.Prerelease)
  $rightPre = @($rightParts.Prerelease)
  if ($leftPre.Count -eq 0 -and $rightPre.Count -eq 0) { return 0 }
  if ($leftPre.Count -eq 0) { return 1 }
  if ($rightPre.Count -eq 0) { return -1 }
  $count = [Math]::Max($leftPre.Count, $rightPre.Count)
  for ($i = 0; $i -lt $count; $i++) {
    if ($i -ge $leftPre.Count) { return -1 }
    if ($i -ge $rightPre.Count) { return 1 }
    $x = [string]$leftPre[$i]
    $y = [string]$rightPre[$i]
    $xNumeric = $x -match '^[0-9]+$'
    $yNumeric = $y -match '^[0-9]+$'
    if ($xNumeric -and $yNumeric) {
      $xNormalized = $x -replace '^0+(?=\d)', ''
      $yNormalized = $y -replace '^0+(?=\d)', ''
      if ($xNormalized.Length -ne $yNormalized.Length) {
        return $(if ($xNormalized.Length -lt $yNormalized.Length) { -1 } else { 1 })
      }
      if ($xNormalized -cne $yNormalized) {
        return [string]::CompareOrdinal($xNormalized, $yNormalized)
      }
    } elseif ($xNumeric) {
      return -1
    } elseif ($yNumeric) {
      return 1
    } elseif ($x -cne $y) {
      return [string]::CompareOrdinal($x, $y)
    }
  }
  return 0
}

function Select-PreviewVersion($Releases) {
  $best = ""
  foreach ($release in @($Releases)) {
    if (-not $release) { continue }
    if ($release.draft -eq $true) { continue }
    $tag = [string]$release.tag_name
    if (-not $tag) { continue }
    $trimmed = if ($tag.StartsWith("v") -or $tag.StartsWith("V")) { $tag.Substring(1) } else { $tag }
    if ($trimmed -notmatch '^[0-9]+\.[0-9]+\.[0-9]+(-(rc|beta|preview)(\.[0-9A-Za-z-]+)*)?$') { continue }
    if (-not $best -or (Compare-SemVer $trimmed $best) -gt 0) { $best = $trimmed }
  }
  return $best
}

function Get-ChecksumAssetName([string]$Value) {
  $name = $Value.Trim()
  if ($name.StartsWith("*")) { $name = $name.Substring(1) }
  if ($name.StartsWith("./")) { $name = $name.Substring(2) }
  return $name
}

function Assert-Checksum([string]$SumsPath, [string]$Asset, [string]$ArchivePath) {
  $digests = @()
  foreach ($line in (Get-Content -Path $SumsPath)) {
    $trimmed = $line.Trim()
    if (-not $trimmed) { continue }
    $parts = $trimmed -split "\s+"
    if ($parts.Count -lt 2) { continue }
    $name = Get-ChecksumAssetName $parts[1]
    if ($name -ceq $Asset) {
      $digests += $parts[0].ToLowerInvariant()
    }
  }
  if ($digests.Count -eq 0) {
    Fail "checksum for $Asset is missing from SHA256SUMS.txt (checked filename, ./filename, *filename, and *./filename formats)"
  }
  foreach ($candidate in $digests) {
    if ($candidate -notmatch "^[0-9a-f]{64}$") {
      Fail "checksum entry for $Asset is malformed in SHA256SUMS.txt (expected 64 hex digits)"
    }
  }
  $unique = @($digests | Select-Object -Unique)
  if ($unique.Count -gt 1) {
    Fail "conflicting checksum entries for $Asset in SHA256SUMS.txt (multiple digests found); refusing an ambiguous install"
  }
  $expected = $unique[0]
  $actual = (Get-FileHash -Algorithm SHA256 -Path $ArchivePath).Hash.ToLowerInvariant()
  if ($expected -ne $actual) {
    Fail "checksum mismatch for ${Asset}: expected $expected, got $actual (the download may be truncated, corrupted, or tampered with; retry or verify the release)"
  }
  Write-Host "fcode: checksum verified"
}

if ($env:FCODE_INSTALL_PS1_LIBRARY_ONLY -eq "1") { return }

if ($Preview -and $Stable) { Fail "choose either -Preview or -Stable" }
$channelValue = if ($Channel) { $Channel } else { $env:FCODE_CHANNEL }
$effectiveChannel = if ($Preview) { "preview" } elseif ($Stable) { "stable" } else { Resolve-Channel $channelValue }

if (-not $InstallDir) {
  $localRoot = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { [Environment]::GetFolderPath("LocalApplicationData") }
  if (-not $localRoot -and $env:USERPROFILE) { $localRoot = Join-Path $env:USERPROFILE "AppData\Local" }
  if (-not $localRoot) { Fail "cannot resolve LocalApplicationData directory; pass -InstallDir" }
  $InstallDir = Join-Path $localRoot "fcode\bin"
}

$apiHeaders = @{}
if ($env:GITHUB_TOKEN -and ($apiBase -match "^https://api\.github\.com(/|$)")) {
  $apiHeaders["Authorization"] = "Bearer $($env:GITHUB_TOKEN)"
}
$headers = @{}
if ($env:GITHUB_TOKEN -and ($base -match "^https://(api\.)?github\.com(/|$)")) {
  $headers["Authorization"] = "Bearer $($env:GITHUB_TOKEN)"
}

if ($Version -eq "latest" -and $env:FCODE_VERSION) { $Version = $env:FCODE_VERSION }
if ($Version -eq "latest") {
  if ($effectiveChannel -eq "preview") {
    $releases = Invoke-RestMethod -Uri "$apiBase/repos/$repo/releases?per_page=30" -Headers $apiHeaders
    $Version = Select-PreviewVersion $releases
    if (-not $Version) { Fail "cannot resolve the latest preview release; pass -Version or FCODE_VERSION" }
    Write-Host "fcode: resolved preview $Version"
  } else {
    $release = Invoke-RestMethod -Uri "$apiBase/repos/$repo/releases/latest" -Headers $apiHeaders
    $Version = $release.tag_name -replace '^[vV]', ''
    if (-not $Version) { Fail "cannot resolve the latest release; pass -Version" }
  }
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
    Assert-Checksum -SumsPath $sums -Asset $asset -ArchivePath $archive
  }

  $out = Join-Path $tmp "out"
  Expand-Archive -Path $archive -DestinationPath $out -Force
  New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
  foreach ($binary in @("fcode.exe", "fcode-daemon.exe", "fcode-tui.exe", "fcode-mcp.exe")) {
    $found = Get-ChildItem -Path $out -Filter $binary -Recurse -File | Select-Object -First 1
    if (-not $found) { Fail "archive does not contain $binary" }
    Copy-Item -Path $found.FullName -Destination (Join-Path $InstallDir $binary) -Force
  }
  # The small sandbox helper ships with releases that contain it; older
  # archives fall back to `fcode-daemon.exe sandbox-exec` at runtime.
  $helper = Get-ChildItem -Path $out -Filter "fcode-sandbox.exe" -Recurse -File | Select-Object -First 1
  if ($helper) {
    Copy-Item -Path $helper.FullName -Destination (Join-Path $InstallDir "fcode-sandbox.exe") -Force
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
