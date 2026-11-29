<#
.SYNOPSIS
  Downloads the sidecar binaries the Afterword audio engine needs (Windows x64), pinned and SHA-256 checked.

.DESCRIPTION
  Layout written to -Dest (default: crates/recap-engine/binaries, which the engine finds in dev builds):
    whisper-cpu\   whisper.cpp b5907 CPU build   (whisper-bin-x64.zip, ~9 MB)              always
    whisper\       whisper.cpp b5907 CUDA 12.4   (whisper-bin-win-cuda-12.4.0-x64.zip, ~735 MB)  unless -CpuOnly
    sherpa-onnx\   sherpa-onnx v2.0.3 speaker-diarization CLI + onnxruntime DLLs (~31 MB, static CRT)
  Each folder carries a `.release` marker; an up-to-date folder is skipped.
  whisper-cli needs its DLLs beside it, so each tool ships as a folder (Tauri: bundle as resources).
  Models are NOT downloaded here: the engine downloads them on first use into its data dir
  (whisper ggml models from Hugging Face, pyannote segmentation-3.0 + WeSpeaker ResNet34-LM ONNX).
  The CUDA build can also be installed at runtime by the engine (gpu::install), like Cutword does.

.PARAMETER Dest
  Output folder (e.g. src-tauri\binaries for the app bundle).

.PARAMETER CpuOnly
  Skip the large CUDA build.

.PARAMETER WhisperFrom
  Copy whisper\ and whisper-cpu\ from an existing folder with the same pinned build (e.g. Cutword's
  src-tauri\binaries) instead of downloading. Their .release markers must match.

.PARAMETER Force
  Re-download even when markers match.

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts/fetch-binaries.ps1
  powershell -ExecutionPolicy Bypass -File scripts/fetch-binaries.ps1 -Dest src-tauri\binaries -CpuOnly
#>
param(
  [string]$Dest,
  [switch]$CpuOnly,
  [string]$WhisperFrom,
  [switch]$Force
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$Root = Split-Path -Parent $PSScriptRoot
if (-not $Dest) { $Dest = Join-Path $Root 'crates\recap-engine\binaries' }
$Tmp = Join-Path ([IO.Path]::GetTempPath()) ("recap-fetch-" + [Guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory -Force $Dest, $Tmp | Out-Null

# Pinned assets: same values as crates/recap-engine/src/{gpu,diarize}.rs.
$WhisperRelease = 'b5907'
$Assets = @{
  'whisper-cpu' = @{ Url = "https://github.com/ggml-org/whisper.cpp/releases/download/$WhisperRelease/whisper-bin-x64.zip";
                     Sha = 'ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b'; Marker = "$WhisperRelease/whisper-bin-x64.zip" }
  'whisper'     = @{ Url = "https://github.com/ggml-org/whisper.cpp/releases/download/$WhisperRelease/whisper-bin-win-cuda-12.4.0-x64.zip";
                     Sha = '34f872ce724ca1ff0a4afca481853e5ee74250f8cb22153e499f953562846039'; Marker = "$WhisperRelease/whisper-bin-win-cuda-12.4.0-x64.zip" }
  'sherpa-onnx' = @{ Url = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-win-x64-shared-MT-Release-no-tts.tar.bz2';
                     Sha = 'e1536db1fcd1dde829f3cf26dfdbf60909aee6984983f6cd16b03b1352ac43fc'; Marker = 'v2.0.3/sherpa-onnx-v2.0.3-win-x64-shared-MT-Release-no-tts.tar.bz2' }
}

function Test-Marker($Dir, $Marker) {
  $m = Join-Path $Dir '.release'
  return (Test-Path $m) -and ((Get-Content $m -Raw).Trim() -eq $Marker)
}

function Get-Verified($Url, $Sha, $Out) {
  Write-Host "  downloading $Url"
  & curl.exe -L --fail --retry 3 -s -o $Out $Url
  if ($LASTEXITCODE -ne 0) { throw "download failed: $Url" }
  $got = (Get-FileHash -Algorithm SHA256 $Out).Hash.ToLower()
  if ($got -ne $Sha) { throw "checksum mismatch for $Url (got $got)" }
}

# Windows' bsdtar reads zip and tar.bz2 (Git's GNU tar earlier on PATH cannot read zip).
$Tar = Join-Path $env:SystemRoot 'System32\tar.exe'

function Install-Folder($Name, [string[]]$Keep) {
  $a = $Assets[$Name]
  $dir = Join-Path $Dest $Name
  if (-not $Force -and (Test-Marker $dir $a.Marker)) { Write-Host "[$Name] up to date"; return }
  if ($WhisperFrom -and $Name -like 'whisper*') {
    $src = Join-Path $WhisperFrom $Name
    if (Test-Marker $src $a.Marker) {
      Write-Host "[$Name] copying from $src"
      if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
      Copy-Item -Recurse $src $dir
      return
    }
    Write-Warning "[$Name] $src has a different build; downloading instead"
  }
  Write-Host "[$Name]"
  $file = Join-Path $Tmp ([IO.Path]::GetFileName($a.Url))
  Get-Verified $a.Url $a.Sha $file
  $x = Join-Path $Tmp ($Name + '-x')
  New-Item -ItemType Directory -Force $x | Out-Null
  & $Tar -xf $file -C $x
  if ($LASTEXITCODE -ne 0) { throw "unpack failed: $file" }
  $exe = Get-ChildItem -Recurse -Path $x -Filter $Keep[0] | Select-Object -First 1
  if (-not $exe) { throw "$($Keep[0]) not found in $file" }
  if (Test-Path $dir) { Remove-Item -Recurse -Force $dir }
  New-Item -ItemType Directory -Force $dir | Out-Null
  foreach ($k in $Keep) { Get-ChildItem -Path $exe.DirectoryName -Filter $k | Copy-Item -Destination $dir }
  Set-Content -Path (Join-Path $dir '.release') -Value $a.Marker -Encoding ascii
  Write-Host "  installed -> $dir"
}

Install-Folder 'whisper-cpu' @('whisper-cli.exe', '*.dll')
if (-not $CpuOnly) { Install-Folder 'whisper' @('whisper-cli.exe', '*.dll') } else { Write-Host '[whisper] -CpuOnly: skipping CUDA build' }
Install-Folder 'sherpa-onnx' @('sherpa-onnx-offline-speaker-diarization.exe', 'onnxruntime*.dll')

Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
Write-Host ''
Get-ChildItem $Dest | ForEach-Object { "{0,-14} {1,8:N1} MB" -f $_.Name, ((Get-ChildItem -Recurse $_.FullName | Measure-Object Length -Sum).Sum / 1MB) }
