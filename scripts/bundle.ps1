<#
.SYNOPSIS
  Builds the Afterword installer (Windows x64) with its sidecars.

  1. scripts/fetch-binaries.ps1 -Dest src-tauri\binaries -CpuOnly  (whisper-cpu\, sherpa-onnx\; the
     CUDA pack is downloaded by the app on first use)
  2. cargo build --release -p recap-mcp, copied to src-tauri\binaries\afterword-mcp-<triple>.exe
     (Tauri externalBin naming; installed next to Afterword.exe as afterword-mcp.exe)
  3. tauri build with src-tauri\tauri.bundle.conf.json merged in (resources + externalBin), so plain
     `cargo build` / `tauri dev` never need the binaries.
#>
$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
$Bin = Join-Path $Root 'src-tauri\binaries'
& powershell -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot 'fetch-binaries.ps1') -Dest $Bin -CpuOnly
if ($LASTEXITCODE) { throw 'fetch-binaries failed' }
Push-Location $Root
try {
  cargo build --release -p recap-mcp
  if ($LASTEXITCODE) { throw 'recap-mcp build failed' }
  $triple = ((rustc -vV) | Select-String '^host: (.+)$').Matches[0].Groups[1].Value
  Copy-Item (Join-Path $Root 'target\release\afterword-mcp.exe') (Join-Path $Bin "afterword-mcp-$triple.exe") -Force
  npx tauri build --config src-tauri/tauri.bundle.conf.json
  if ($LASTEXITCODE) { throw 'tauri build failed' }
} finally { Pop-Location }
