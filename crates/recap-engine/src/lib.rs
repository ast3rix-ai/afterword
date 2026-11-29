//! Recap audio engine: file -> speaker-labelled transcript (whisper.cpp + sherpa-onnx sidecars),
//! and live capture of system audio + microphone to a 16 kHz mono wav.
//!
//! Blocking API: call it from a worker thread (e.g. `tauri::async_runtime::spawn_blocking`).
//! All downloads (models, optional diarization CLI) land in `EngineConfig::data_dir` with progress.

use anyhow::{bail, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

mod audio;
pub mod bins;
pub mod diarize;
mod download;
pub mod gpu;
pub mod live;
mod media;
pub mod models;
mod proc;
pub mod segments;
mod sha256;
mod whisper;

pub use live::{list_input_devices, system_audio_device, LiveOptions, LiveRecorder};
pub use recap_core::Transcript;

/// Error text when a run is cancelled (`err.to_string() == CANCELLED`).
pub const CANCELLED: &str = "Cancelled.";

#[derive(Clone, Debug)]
pub struct EngineConfig {
    /// App data dir: models/, gpu/, bin/ (downloaded tools), work/ (temporary files).
    pub data_dir: PathBuf,
    /// Folder holding whisper/, whisper-cpu/, sherpa-onnx/ (and optionally ffmpeg). None = search
    /// next to the exe, RECAP_BIN_DIR, and the dev tree (see `bins`).
    pub bin_dir: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct TranscribeOptions {
    /// "large-v3-turbo" (default), "small", "base"
    pub model: String,
    /// None = auto-detect; else a whisper code ("sk", "en", ...)
    pub language: Option<String>,
    /// Detect the language per ~30 s window and keep it per segment (ignores `language`).
    pub mixed_language: bool,
    pub diarize: bool,
    /// Upper bound on speakers; None = decided by clustering threshold.
    pub max_speakers: Option<usize>,
}

impl Default for TranscribeOptions {
    fn default() -> Self {
        Self { model: "large-v3-turbo".into(), language: None, mixed_language: false, diarize: true, max_speakers: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    DownloadingModel,
    Extracting,
    Transcribing,
    Diarizing,
    Done,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub stage: Stage,
    /// 0..1 within the current stage
    pub fraction: f32,
    /// seconds left in the current stage, once it can be estimated
    pub eta_sec: Option<f32>,
    pub message: String,
}

/// Transcript plus engine-side detail the shared contract has no field for yet.
#[derive(Clone, Debug)]
pub struct DetailedTranscript {
    pub transcript: Transcript,
    /// language code per segment (same order as `transcript.segments`)
    pub segment_languages: Vec<String>,
    /// wall-clock seconds per stage, for diagnostics
    pub timings: Timings,
}

#[derive(Clone, Debug, Default)]
pub struct Timings {
    pub extract_sec: f64,
    pub transcribe_sec: f64,
    pub diarize_sec: f64,
}

/// Download whatever `opts` needs (whisper model; diarization models + CLI when `opts.diarize`).
pub fn ensure_models(cfg: &EngineConfig, opts: &TranscribeOptions, on: impl Fn(Progress)) -> Result<()> {
    models::ensure_whisper(cfg, &opts.model, &on, None)?;
    if opts.diarize {
        let b = bins::resolve(cfg);
        diarize::ensure_cli(cfg, &b, &on, None)?;
        models::ensure_diarization(cfg, &on, None)?;
    }
    Ok(())
}

/// Transcribe (and diarize) any audio/video file ffmpeg can read.
pub fn transcribe_file(
    cfg: &EngineConfig,
    audio: &Path,
    opts: &TranscribeOptions,
    on: impl Fn(Progress) + Send + Sync,
    cancel: &AtomicBool,
) -> Result<Transcript> {
    transcribe_file_detailed(cfg, audio, opts, on, cancel).map(|d| d.transcript)
}

pub fn transcribe_file_detailed(
    cfg: &EngineConfig,
    audio: &Path,
    opts: &TranscribeOptions,
    on: impl Fn(Progress) + Send + Sync,
    cancel: &AtomicBool,
) -> Result<DetailedTranscript> {
    let on: &(dyn Fn(Progress) + Sync) = &on;
    let check = || if cancel.load(Ordering::SeqCst) { bail!(CANCELLED) } else { Ok(()) };
    let b = bins::resolve(cfg);
    let model = models::whisper_model(&opts.model)?;

    // 1. models (no-op when present)
    let model_path = models::ensure_whisper(cfg, &opts.model, on, Some(cancel))?;
    let diar = if opts.diarize {
        let cli = diarize::ensure_cli(cfg, &b, on, Some(cancel))?;
        let (seg, emb) = models::ensure_diarization(cfg, on, Some(cancel))?;
        Some((cli, seg, emb))
    } else {
        None
    };
    check()?;

    // 2. 16 kHz mono wav in a private work dir
    // Absolute: the sidecars run with their own folder as working directory.
    let work = std::path::absolute(cfg.data_dir.join("work"))?.join(format!("t{}-{}", std::process::id(), unique()));
    std::fs::create_dir_all(&work)?;
    let _cleanup = RemoveOnDrop(work.clone());
    let mut timings = Timings::default();
    let t = Instant::now();
    on(Progress { stage: Stage::Extracting, fraction: 0.0, eta_sec: None, message: "Reading audio".into() });
    let duration = media::probe_duration(&b, audio)?;
    let wav = work.join("audio.wav");
    media::extract_wav(&b, audio, &wav, duration, &|f| on(Progress { stage: Stage::Extracting, fraction: f as f32, eta_sec: None, message: "Reading audio".into() }), cancel)?;
    timings.extract_sec = t.elapsed().as_secs_f64();
    check()?;

    // 3. transcription
    let t = Instant::now();
    on(Progress { stage: Stage::Transcribing, fraction: 0.0, eta_sec: None, message: "Loading speech model".into() });
    let lang = if opts.mixed_language { "auto".to_string() } else { opts.language.clone().unwrap_or_else(|| "auto".into()) };
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
    let run = whisper::WhisperRun { exes: &b.whisper, model: &model_path, dtw: Some(model.dtw), language: &lang, threads };
    let (language, words) = whisper::transcribe(&run, &wav, &work, opts.mixed_language, on, cancel)?;
    timings.transcribe_sec = t.elapsed().as_secs_f64();
    check()?;

    // 4. diarization
    let turns = match &diar {
        Some((cli, seg, emb)) if !words.is_empty() => {
            let t = Instant::now();
            on(Progress { stage: Stage::Diarizing, fraction: 0.0, eta_sec: None, message: "Finding speakers".into() });
            let turns = diarize::diarize(cli, seg, emb, &wav, opts.max_speakers, on, cancel)?;
            timings.diarize_sec = t.elapsed().as_secs_f64();
            turns
        }
        _ => Vec::new(),
    };

    // 5. assemble
    let dur = if duration > 0.0 { duration } else { audio::wav_info(&wav).map(|i| i.duration()).unwrap_or(0.0) };
    let (transcript, segment_languages) = segments::build_transcript(&language, dur, &words, &turns);
    on(Progress { stage: Stage::Done, fraction: 1.0, eta_sec: Some(0.0), message: "Transcript ready".into() });
    Ok(DetailedTranscript { transcript, segment_languages, timings })
}

fn unique() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

struct RemoveOnDrop(PathBuf);
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if std::env::var_os("RECAP_KEEP_WORK").is_none() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
