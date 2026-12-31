# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Fixture-driven tests for scripts/install.ps1 checksum parsing: legacy
# ./asset, bare asset, binary-mode *./asset and *asset, missing entries, and
# tampered or malformed digests. Also covers preview channel selection parity
# for rc/beta/preview prereleases and alpha exclusion.

$ErrorActionPreference = "Stop"
$env:FCODE_INSTALL_PS1_LIBRARY_ONLY = "1"
$installer = Join-Path $PSScriptRoot "install.ps1"
. $installer
$env:FCODE_INSTALL_PS1_LIBRARY_ONLY = ""

$failures = 0
function Fail-Test([string]$Message) {
  Write-Host "TEST_FAIL: $Message" -ForegroundColor Red
  $script:failures += 1
}

$work = Join-Path ([System.IO.Path]::GetTempPath()) ("fcode-install-ps1-test-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $work | Out-Null
try {
  $asset = "fcode-v9.9.9-x86_64-pc-windows-msvc.zip"
  $archive = Join-Path $work $asset
  [System.IO.File]::WriteAllText($archive, "fixture-archive")
  $hash = (Get-FileHash -Algorithm SHA256 -Path $archive).Hash.ToLowerInvariant()
  $decoyHash = "0" * 64
  $decoyName = "other-$asset"

  $cases = @(
    @{ Name = "dot-slash"; Lines = @("$hash  ./$asset", "$decoyHash  $decoyName") },
    @{ Name = "bare"; Lines = @("$decoyHash  $decoyName", "$hash  $asset") },
    @{ Name = "star-dot-slash"; Lines = @("$hash  *./$asset") },
    @{ Name = "star-bare"; Lines = @("$hash  *$asset") }
  )
  foreach ($case in $cases) {
    $sums = Join-Path $work ("sums-" + $case.Name + ".txt")
    Set-Content -Path $sums -Value $case.Lines -Encoding ascii
    try {
      Assert-Checksum -SumsPath $sums -Asset $asset -ArchivePath $archive
      Write-Host "PASS: $($case.Name)"
    } catch {
      Fail-Test "PASS_FAIL: $($case.Name): $($_.Exception.Message)"
    }
  }

  $missing = Join-Path $work "sums-missing.txt"
  Set-Content -Path $missing -Value @("$decoyHash  $decoyName") -Encoding ascii
  try {
    Assert-Checksum -SumsPath $missing -Asset $asset -ArchivePath $archive
    Fail-Test "PASS_FAIL: missing entry was accepted"
  } catch {
    $message = $_.Exception.Message
    if ($message -match "checksum for .* is missing" -and $message -match "checked filename, \./filename, \*filename, and \*\./filename") {
      Write-Host "PASS: missing-entry"
    } else {
      Fail-Test "PASS_FAIL: missing diagnostics incomplete: $message"
    }
  }

  $tampered = Join-Path $work "sums-tampered.txt"
  Set-Content -Path $tampered -Value @("$decoyHash  $asset") -Encoding ascii
  try {
    Assert-Checksum -SumsPath $tampered -Asset $asset -ArchivePath $archive
    Fail-Test "PASS_FAIL: tampered checksum was accepted"
  } catch {
    $message = $_.Exception.Message
    if ($message -match "checksum mismatch for" -and $message -match "expected $decoyHash") {
      Write-Host "PASS: tampered-checksum"
    } else {
      Fail-Test "PASS_FAIL: tampered diagnostics incomplete: $message"
    }
  }

  $malformed = Join-Path $work "sums-malformed.txt"
  Set-Content -Path $malformed -Value @("not-a-sha256  $asset") -Encoding ascii
  try {
    Assert-Checksum -SumsPath $malformed -Asset $asset -ArchivePath $archive
    Fail-Test "PASS_FAIL: malformed checksum was accepted"
  } catch {
    $message = $_.Exception.Message
    if ($message -match "checksum entry for .* is malformed") {
      Write-Host "PASS: malformed-checksum"
    } else {
      Fail-Test "PASS_FAIL: malformed diagnostics incomplete: $message"
    }
  }

  $malformedDuplicate = Join-Path $work "sums-malformed-duplicate.txt"
  Set-Content -Path $malformedDuplicate -Value @("not-a-sha256  $asset", "$hash  $asset") -Encoding ascii
  try {
    Assert-Checksum -SumsPath $malformedDuplicate -Asset $asset -ArchivePath $archive
    Fail-Test "PASS_FAIL: malformed duplicate checksum was accepted"
  } catch {
    $message = $_.Exception.Message
    if ($message -match "checksum entry for .* is malformed") {
      Write-Host "PASS: malformed-duplicate-checksum"
    } else {
      Fail-Test "PASS_FAIL: malformed duplicate diagnostics incomplete: $message"
    }
  }

  $conflict = Join-Path $work "sums-conflict.txt"
  Set-Content -Path $conflict -Value @("$hash  $asset", "$decoyHash  $asset") -Encoding ascii
  try {
    Assert-Checksum -SumsPath $conflict -Asset $asset -ArchivePath $archive
    Fail-Test "PASS_FAIL: conflicting checksum entries were accepted"
  } catch {
    $message = $_.Exception.Message
    if ($message -match "conflicting checksum entries for") {
      Write-Host "PASS: conflicting-checksum"
    } else {
      Fail-Test "PASS_FAIL: conflicting checksum diagnostics incomplete: $message"
    }
  }

  $alphaReleases = @(
    [pscustomobject]@{ tag_name = "v1.3.0-alpha.1"; draft = $false },
    [pscustomobject]@{ tag_name = "v1.2.0"; draft = $false }
  )
  $selected = Select-PreviewVersion $alphaReleases
  if ($selected -eq "1.2.0") {
    Write-Host "PASS: alpha-prerelease-excluded"
  } else {
    Fail-Test "alpha prerelease should not win over stable: selected '$selected'"
  }

  $previewReleases = @(
    [pscustomobject]@{ tag_name = "v1.2.0"; draft = $false },
    [pscustomobject]@{ tag_name = "v1.3.0-preview.1"; draft = $false }
  )
  $selected = Select-PreviewVersion $previewReleases
  if ($selected -eq "1.3.0-preview.1") {
    Write-Host "PASS: preview-prerelease-accepted"
  } else {
    Fail-Test "preview prerelease should be selected: selected '$selected'"
  }

  $largePreviewReleases = @(
    [pscustomobject]@{ tag_name = "v1.3.0-preview.9223372036854775807"; draft = $false },
    [pscustomobject]@{ tag_name = "v1.3.0-preview.9223372036854775808"; draft = $false }
  )
  $selected = Select-PreviewVersion $largePreviewReleases
  if ($selected -eq "1.3.0-preview.9223372036854775808") {
    Write-Host "PASS: large-numeric-preview-identifier"
  } else {
    Fail-Test "large numeric preview identifier should sort losslessly: selected '$selected'"
  }
} finally {
  Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}

if ($failures -ne 0) {
  Write-Error "INSTALLER_PS1_TESTS_FAILED: $failures failure(s)"
  exit 1
}
Write-Host "INSTALLER_PS1_TESTS_OK"
