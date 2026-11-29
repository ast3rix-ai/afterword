//! Speaker diarization with the sherpa-onnx offline diarization CLI (pyannote segmentation-3.0 +
//! NeMo TitaNet-small embeddings + agglomerative clustering), fully local, no Python.
//! The CLI is found in a bundled `sherpa-onnx/` folder or downloaded once (pinned, SHA-256 checked)
//! into `<data_dir>/bin/sherpa-onnx`.

use crate::bins::{command, exe, Bins};
use crate::download::{self, Asset};
use crate::segments::Turn;
use crate::{proc, EngineConfig, Progress, Stage};
use anyhow::{anyhow, bail, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

/// Cosine-distance threshold for clustering when the speaker count is unknown (sherpa default 0.5).
/// Larger -> fewer speakers. `RECAP_DIAR_THRESHOLD` overrides it for tuning on real recordings.
pub const CLUSTER_THRESHOLD: f32 = 0.5;

fn threshold() -> f32 {
    std::env::var("RECAP_DIAR_THRESHOLD").ok().and_then(|v| v.parse().ok()).unwrap_or(CLUSTER_THRESHOLD)
}

pub const SHERPA_VERSION: &str = "v2.0.3";

fn runtime_asset() -> Option<Asset> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some(Asset {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-win-x64-shared-MT-Release-no-tts.tar.bz2",
            size: 30_850_705,
            sha256: "e1536db1fcd1dde829f3cf26dfdbf60909aee6984983f6cd16b03b1352ac43fc",
        })
    } else if cfg!(target_os = "macos") {
        Some(Asset {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/sherpa-onnx-v2.0.3-osx-universal2-shared-no-tts.tar.bz2",
            size: 43_399_439,
            sha256: "9fa9f41b28b961a32ff538ae640dd54f7e92c3c2942d1a41728f36153e747ce5",
        })
    } else {
        None
    }
}

pub fn runtime_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("bin").join("sherpa-onnx")
}

/// The diarization CLI: bundled, else downloaded on first use.
pub fn ensure_cli(cfg: &EngineConfig, bins: &Bins, on: &dyn Fn(Progress), cancel: Option<&AtomicBool>) -> Result<PathBuf> {
    if let Some(p) = &bins.diarizer {
        return Ok(p.clone());
    }
    let name = exe("sherpa-onnx-offline-speaker-diarization");
    let dir = runtime_dir(&cfg.data_dir);
    if let Some(p) = download::find_file(&dir, &name) {
        return Ok(p);
    }
    let asset = runtime_asset().ok_or_else(|| anyhow!("speaker labels are not available on this platform"))?;
    let parent = dir.parent().unwrap().to_path_buf();
    let archive = parent.join("sherpa-onnx.tar.bz2");
    download::fetch(&asset, &archive, &|d, t| on(Progress {
        stage: Stage::DownloadingModel,
        fraction: d as f32 / t.max(1) as f32,
        eta_sec: None,
        message: format!("Downloading speaker-label engine - {} / {} MB", d / 1_000_000, t / 1_000_000),
    }), cancel)?;
    let staging = parent.join("sherpa-onnx.tmp");
    download::unpack(&archive, &staging)?;
    let _ = std::fs::remove_file(&archive);
    let found = download::find_file(&staging, &name).ok_or_else(|| anyhow!("{name} missing in sherpa-onnx archive"))?;
    // keep the release's own bin/ + lib/ layout (macOS dylibs resolve via @rpath ../lib)
    let top = found.parent().and_then(Path::parent).unwrap().to_path_buf();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&top, &dir)?;
    let _ = std::fs::remove_dir_all(&staging);
    if cfg!(windows) {
        // keep only the diarization exe and its DLLs (the release ships ~40 other tools)
        for e in std::fs::read_dir(dir.join("bin")).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if n != name.to_lowercase() && !n.ends_with(".dll") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        for sub in ["lib", "include", "share"] {
            let _ = std::fs::remove_dir_all(dir.join(sub));
        }
    }
    download::find_file(&dir, &name).ok_or_else(|| anyhow!("{name} missing after install"))
}

/// Parse "0.318 -- 6.865 speaker_00" lines.
pub fn parse_output(stdout: &str) -> Vec<Turn> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let mut it = line.split_whitespace();
        let (Some(a), Some("--"), Some(b), Some(s)) = (it.next(), it.next(), it.next(), it.next()) else { continue };
        let (Ok(start), Ok(end)) = (a.parse::<f64>(), b.parse::<f64>()) else { continue };
        let Some(id) = s.strip_prefix("speaker_").and_then(|x| x.parse::<usize>().ok()) else { continue };
        out.push(Turn { start, end, speaker: id });
    }
    out
}

fn distinct(turns: &[Turn]) -> usize {
    let mut v: Vec<usize> = turns.iter().map(|t| t.speaker).collect();
    v.sort();
    v.dedup();
    v.len()
}

fn run_once(cli: &Path, seg: &Path, emb: &Path, wav: &Path, clusters: Option<usize>, on: &(dyn Fn(Progress) + Sync), cancel: &AtomicBool) -> Result<Vec<Turn>> {
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
    let mut cmd = command(cli);
    if let Some(d) = cli.parent() {
        cmd.current_dir(d);
    }
    cmd.arg(format!("--segmentation.pyannote-model={}", seg.display()))
        .arg(format!("--embedding.model={}", emb.display()))
        .arg(format!("--segmentation.num-threads={threads}"))
        .arg(format!("--embedding.num-threads={threads}"));
    match clusters {
        Some(n) => cmd.arg(format!("--clustering.num-clusters={n}")),
        None => cmd.arg(format!("--clustering.cluster-threshold={}", threshold())),
    };
    cmd.arg(wav);
    let stdout = std::sync::Mutex::new(String::new());
    let t0 = Instant::now();
    let out = proc::run(
        cmd,
        &|l| {
            let mut s = stdout.lock().unwrap();
            s.push_str(l);
            s.push('\n');
        },
        &|l| {
            if let Some(p) = l.strip_prefix("progress ").and_then(|x| x.trim_end_matches('%').trim().parse::<f32>().ok()) {
                let f = (p / 100.0).min(0.99);
                let el = t0.elapsed().as_secs_f32();
                on(Progress { stage: Stage::Diarizing, fraction: f, eta_sec: (f > 0.05 && el > 2.0).then(|| el * (1.0 - f) / f), message: "Finding speakers".into() });
            }
        },
        cancel,
    )?;
    if !out.success {
        bail!("speaker diarization failed ({:?}):\n{}", out.code, out.stderr_tail);
    }
    Ok(parse_output(&stdout.into_inner().unwrap()))
}

/// Diarize a 16 kHz mono wav. With `max_speakers`, clustering runs by threshold first and is
/// re-run with exactly `max_speakers` clusters only when the threshold found more.
pub fn diarize(cli: &Path, seg: &Path, emb: &Path, wav: &Path, max_speakers: Option<usize>, on: &(dyn Fn(Progress) + Sync), cancel: &AtomicBool) -> Result<Vec<Turn>> {
    let mut turns = run_once(cli, seg, emb, wav, None, on, cancel)?;
    if let Some(m) = max_speakers.filter(|m| *m >= 1) {
        if distinct(&turns) > m {
            on(Progress { stage: Stage::Diarizing, fraction: 0.5, eta_sec: None, message: format!("Limiting to {m} speakers") });
            turns = run_once(cli, seg, emb, wav, Some(m), on, cancel)?;
        }
    }
    turns.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
    Ok(turns)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_output() {
        let s = "OfflineSpeakerDiarizationConfig(...)\nStarted\n1.583 -- 3.406 speaker_00\n9.346 -- 11.472 speaker_01\ngarbage\n";
        let t = parse_output(s);
        assert_eq!(t, vec![Turn { start: 1.583, end: 3.406, speaker: 0 }, Turn { start: 9.346, end: 11.472, speaker: 1 }]);
        assert_eq!(distinct(&t), 2);
    }
}
