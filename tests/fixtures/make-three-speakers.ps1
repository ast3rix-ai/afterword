<#
  Generates tests/fixtures/three-speakers.wav (16 kHz mono, ~60 s) + three-speakers.json (ground truth)
  for the recap-engine end-to-end test. Silent: renders to files only, never plays audio.

  Voices: Windows OneCore voices through WinRT (David, Zira, Mark: three distinct en-US voices).
  If fewer than 3 OneCore voices exist, the third speaker is David pitch-shifted with ffmpeg.
  No Slovak/Czech voice is installed on the build PC, so the conversation is English.
#>
$ErrorActionPreference = 'Stop'
$Here = $PSScriptRoot
$Work = Join-Path $Here 'three-speakers.work'
New-Item -ItemType Directory -Force $Work | Out-Null

$turns = @(
  @{ s = 'A'; t = 'Good morning everyone. Let us start with the budget for the new office in Bratislava.' },
  @{ s = 'B'; t = 'Thanks. The quote from the contractor came in at forty two thousand euros, which is higher than we planned.' },
  @{ s = 'C'; t = 'How much higher?' },
  @{ s = 'B'; t = 'About fifteen percent. Most of it is the electrical work.' },
  @{ s = 'A'; t = 'Can we ask for a second quote before Friday?' },
  @{ s = 'C'; t = 'Yes, I know two other companies. I will call them today and send you the numbers tomorrow.' },
  @{ s = 'B'; t = 'Great.' },
  @{ s = 'A'; t = 'Next topic is the hiring plan. We still need one designer and one developer for the spring launch.' },
  @{ s = 'C'; t = 'I would start with the developer. The design work can wait until March.' },
  @{ s = 'B'; t = 'I disagree a little. Without the designs the developer has nothing to build.' },
  @{ s = 'A'; t = 'Fair point. Let us post both roles this week and decide after the first interviews.' },
  @{ s = 'C'; t = 'Okay, agreed.' },
  @{ s = 'B'; t = 'One more thing. The client asked whether we can move the demo to the twelfth of December.' },
  @{ s = 'A'; t = 'That works for me. Please confirm it with them and update the calendar invite.' },
  @{ s = 'C'; t = 'I will prepare the slides for the demo.' },
  @{ s = 'A'; t = 'Perfect. Thank you all, see you next week.' }
)

Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Media.SpeechSynthesis.SpeechSynthesizer, Windows.Media.SpeechSynthesis, ContentType = WindowsRuntime]
$null = [Windows.Storage.Streams.DataReader, Windows.Storage.Streams, ContentType = WindowsRuntime]
$asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0]
function Await($op, [Type]$t) { $task = $asTask.MakeGenericMethod($t).Invoke($null, @($op)); $task.Wait(-1) | Out-Null; $task.Result }

$all = [Windows.Media.SpeechSynthesis.SpeechSynthesizer]::AllVoices | Where-Object { $_.Language -like 'en-*' }
Write-Host ("OneCore voices: " + (($all | ForEach-Object { $_.DisplayName }) -join ', '))
$pick = @{ A = ($all | Where-Object DisplayName -like '*David*' | Select-Object -First 1);
           B = ($all | Where-Object DisplayName -like '*Zira*'  | Select-Object -First 1);
           C = ($all | Where-Object DisplayName -like '*Mark*'  | Select-Object -First 1) }
$shiftC = $false
if (-not $pick.C) { $pick.C = $pick.A; $shiftC = $true; Write-Host 'Mark missing: speaker C = David pitch-shifted' }

$synth = New-Object Windows.Media.SpeechSynthesis.SpeechSynthesizer
$gaps = @(0.0, 0.45, 0.25, 0.35, 0.6, 0.3, 0.2, 0.8, 0.4, 0.3, 0.5, 0.25, 0.7, 0.4, 0.35, 0.5)
$parts = @(); $truth = @(); $t = 0.0; $i = 0
foreach ($turn in $turns) {
  $synth.Voice = $pick[$turn.s]
  $stream = Await ($synth.SynthesizeTextToStreamAsync($turn.t)) ([Windows.Media.SpeechSynthesis.SpeechSynthesisStream])
  $size = [uint32]$stream.Size
  $reader = New-Object Windows.Storage.Streams.DataReader($stream.GetInputStreamAt(0))
  $null = Await ($reader.LoadAsync($size)) ([uint32])
  $bytes = New-Object byte[] $size
  $reader.ReadBytes($bytes)
  $raw = Join-Path $Work ("raw_{0:D2}.wav" -f $i)
  [IO.File]::WriteAllBytes($raw, $bytes)
  $out = Join-Path $Work ("turn_{0:D2}.wav" -f $i)
  # 16 kHz mono, trimmed of the synthesizer's leading/trailing silence
  $af = 'silenceremove=start_periods=1:start_threshold=-50dB,areverse,silenceremove=start_periods=1:start_threshold=-50dB,areverse'
  if ($turn.s -eq 'C' -and $shiftC) { $af = "asetrate=22050*0.82,aresample=22050,atempo=1.12,$af" }
  & ffmpeg -hide_banner -loglevel error -y -i $raw -af $af -ac 1 -ar 16000 -c:a pcm_s16le $out
  if ($LASTEXITCODE -ne 0) { throw "ffmpeg failed on turn $i" }
  $dur = [double](& ffprobe -v error -show_entries format=duration -of csv=p=0 $out)
  $t += $gaps[$i]
  $sil = Join-Path $Work ("gap_{0:D2}.wav" -f $i)
  & ffmpeg -hide_banner -loglevel error -y -f lavfi -i "anullsrc=r=16000:cl=mono" -t $gaps[$i] -c:a pcm_s16le $sil
  if ($gaps[$i] -gt 0) { $parts += $sil }
  $parts += $out
  $truth += [ordered]@{ speaker = $turn.s; start = [math]::Round($t, 3); end = [math]::Round($t + $dur, 3); text = $turn.t }
  $t += $dur; $i++
}
$list = Join-Path $Work 'list.txt'
($parts | ForEach-Object { "file '" + ($_ -replace '\\', '/') + "'" }) | Set-Content -Encoding ascii $list
$wav = Join-Path $Here 'three-speakers.wav'
& ffmpeg -hide_banner -loglevel error -y -f concat -safe 0 -i $list -c:a pcm_s16le -ar 16000 -ac 1 $wav
$voices = [ordered]@{ A = $pick.A.DisplayName; B = $pick.B.DisplayName; C = ($pick.C.DisplayName + $(if ($shiftC) { ' (pitch-shifted)' } else { '' })) }
[ordered]@{ language = 'en'; durationSec = [math]::Round($t, 3); voices = $voices; turns = $truth } | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 (Join-Path $Here 'three-speakers.json')
Remove-Item -Recurse -Force $Work
Write-Host ("wrote {0} ({1:N1} s, {2} turns)" -f $wav, $t, $truth.Count)
