# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Reproducible Windows benchmark harness. Run from the repository root.
# Output: .fcode-campaign/bench-results-windows.json

$ErrorActionPreference = "Stop"
$root = (Get-Location).Path
$out = if ($env:FCODE_BENCH_OUT) { $env:FCODE_BENCH_OUT } else { ".fcode-campaign/bench-results-windows.json" }
New-Item -ItemType Directory -Force -Path (Split-Path $out) | Out-Null

Write-Host "== build =="
cargo build --release -p fcode-cli -p fcode-tui -p fcode-mcp --quiet

$commit = (git rev-parse HEAD)
$os = [System.Environment]::OSVersion.VersionString
$cpu = (Get-CimInstance Win32_Processor | Select-Object -First 1).Name
$cores = [Environment]::ProcessorCount
$memory = [math]::Round((Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory / 1GB, 1)

Write-Host "== startup latency =="
function Measure-Startup([string]$label, [string]$file, [string[]]$arguments) {
  $samples = @()
  for ($i = 0; $i -lt 10; $i += 1) {
    $watch = [System.Diagnostics.Stopwatch]::StartNew()
    Start-Process -FilePath $file -ArgumentList $arguments -Wait -NoNewWindow -ErrorAction SilentlyContinue | Out-Null
    $watch.Stop()
    $samples += $watch.Elapsed.TotalMilliseconds
  }
  $sorted = $samples | Sort-Object
  [pscustomobject]@{
    command = $label
    median = $sorted[[int]($sorted.Count / 2)]
    min = $sorted[0]
    max = $sorted[$sorted.Count - 1]
    mean = ($samples | Measure-Object -Average).Average
  }
}
$startup = @(
  (Measure-Startup "fcode --version" "target/release/fcode.exe" @("--version")),
  (Measure-Startup "fcode --help" "target/release/fcode.exe" @("--help")),
  (Measure-Startup "fcode doctor" "target/release/fcode.exe" @("doctor"))
)

Write-Host "== daemon RSS =="
$data = Join-Path ([System.IO.Path]::GetTempPath()) ("fcode-bench-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $data | Out-Null
$daemon = Start-Process -FilePath "target/release/fcode-daemon.exe" `
  -ArgumentList @("--db", (Join-Path $data "bench.sqlite3"), "--http", "127.0.0.1:8907") `
  -PassThru -WindowStyle Hidden
try {
  for ($i = 0; $i -lt 100; $i += 1) {
    try { Invoke-RestMethod -Uri "http://127.0.0.1:8907/healthz" | Out-Null; break } catch { Start-Sleep -Milliseconds 100 }
  }
  $rssIdle = (Get-Process -Id $daemon.Id).WorkingSet64 / 1KB
  function New-Sessions([int]$count) {
    for ($i = 0; $i -lt $count; $i += 1) {
      $body = @{ cwd = $root; model = "vultr/deepseek-v4.1-flash-1214:free"; title = "bench-$i"; prompt = $null } | ConvertTo-Json
      Invoke-RestMethod -Method Post -Uri "http://127.0.0.1:8907/api/v1/sessions" -ContentType "application/json" -Body $body | Out-Null
    }
  }
  New-Sessions 1
  $rssOne = (Get-Process -Id $daemon.Id).WorkingSet64 / 1KB
  New-Sessions 4
  $rssFive = (Get-Process -Id $daemon.Id).WorkingSet64 / 1KB
  New-Sessions 5
  $rssTen = (Get-Process -Id $daemon.Id).WorkingSet64 / 1KB
} finally {
  Stop-Process -Id $daemon.Id -ErrorAction SilentlyContinue
  Remove-Item -Recurse -Force $data -ErrorAction SilentlyContinue
}

Write-Host "== micro-benchmarks =="
$micro = (& target/release/fcode.exe bench --json | ConvertFrom-Json)
$mcp = (& cargo run --release --quiet -p fcode-mcp --example latency -- 500 | ConvertFrom-Json)
$hybrid = (& cargo run --release --quiet -p fcode-memory --example hybrid-latency -- 1000 100 | ConvertFrom-Json)

$sizes = @{
  "fcode" = (Get-Item "target/release/fcode.exe").Length
  "fcode-daemon" = (Get-Item "target/release/fcode-daemon.exe").Length
  "fcode-tui" = (Get-Item "target/release/fcode-tui.exe").Length
  "fcode-mcp" = (Get-Item "target/release/fcode-mcp.exe").Length
}
$result = [pscustomobject]@{
  commit = $commit
  os = $os
  cpu = $cpu
  cores = $cores
  memory_gib = $memory
  sizes = $sizes
  startup = $startup
  rss_kib = @{ idle = $rssIdle; one = $rssOne; five = $rssFive; ten = $rssTen }
  micro = $micro
  mcp_dispatch = $mcp
  hybrid_memory = $hybrid
}
$result | ConvertTo-Json -Depth 8 | Set-Content -Path $out -Encoding utf8
Write-Host "wrote $out"
