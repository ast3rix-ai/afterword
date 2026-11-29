//! ffprobe / ffmpeg helpers (adapted from Cutword's media.rs): duration probe, 16 kHz mono wav
//! extraction with progress, and the live-capture mixdown.

use crate::bins::{command, Bins};
use crate::proc;
use anyhow::{bail, Context, Result};
use std::path::Path;
use std::sync::atomic::AtomicBool;

/// Duration in seconds (0 when unknown).
pub fn probe_duration(bins: &Bins, path: &Path) -> Result<f64> {
    if !path.is_file() {
        bail!("File not found: {}", path.display());
    }
    let out = command(&bins.ffprobe)
        .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(path)
        .output()
        .with_context(|| format!("could not run ffprobe ({})", bins.ffprobe.display()))?;
    if !out.status.success() {
        bail!("ffprobe could not read {}: {}", path.display(), String::from_utf8_lossy(&out.stderr).trim());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let has_audio = v["streams"].as_array().map(|s| s.iter().any(|x| x["codec_type"] == "audio")).unwrap_or(false);
    if !has_audio {
        bail!("{} has no audio track", path.display());
    }
    Ok(v["format"]["duration"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0.0))
}

/// Runs ffmpeg with `-progress pipe:1`, reporting 0..1 against `total_secs`.
pub fn run_ffmpeg(bins: &Bins, args: &[String], total_secs: f64, on: &(dyn Fn(f64) + Sync), cancel: &AtomicBool) -> Result<()> {
    let mut cmd = command(&bins.ffmpeg);
    cmd.args(["-hide_banner", "-nostdin", "-y", "-progress", "pipe:1", "-nostats", "-loglevel", "error"]);
    cmd.args(args);
    let out = proc::run(
        cmd,
        &|line| {
            if let Some(v) = line.strip_prefix("out_time_us=").or_else(|| line.strip_prefix("out_time_ms=")) {
                if let Ok(us) = v.trim().parse::<f64>() {
                    if total_secs > 0.0 {
                        on((us / 1e6 / total_secs).clamp(0.0, 1.0));
                    }
                }
            }
        },
        &|_| {},
        cancel,
    )
    .with_context(|| format!("could not run ffmpeg ({})", bins.ffmpeg.display()))?;
    if !out.success {
        bail!("ffmpeg failed: {}", out.stderr_tail);
    }
    Ok(())
}

/// 16 kHz mono 16-bit PCM wav, the format whisper.cpp and sherpa-onnx expect.
pub fn extract_wav(bins: &Bins, input: &Path, out_wav: &Path, duration: f64, on: &(dyn Fn(f64) + Sync), cancel: &AtomicBool) -> Result<()> {
    let args: Vec<String> = vec![
        "-i".into(), input.to_string_lossy().into_owned(), "-vn".into(), "-map".into(), "0:a:0".into(),
        "-ac".into(), "1".into(), "-ar".into(), "16000".into(), "-c:a".into(), "pcm_s16le".into(),
        out_wav.to_string_lossy().into_owned(),
    ];
    run_ffmpeg(bins, &args, duration, on, cancel)
}
