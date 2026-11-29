//! Live capture: system audio (what the computer plays: Zoom/Teams/Meet) + microphone.
//!
//! Each source streams to its own 16-bit wav on disk at the device's native rate/channels (memory
//! stays flat for any length). Both tracks follow one wall clock that stops while paused: a source
//! that delivers nothing (WASAPI loopback is silent when nothing plays) is padded with silence, so
//! the tracks stay aligned. `stop()` mixes them with ffmpeg into the 16 kHz mono wav at `out_path`
//! plus an archival 48 kHz stereo AAC copy at `out_path.with_extension("m4a")`.
//!
//! Backends: cpal everywhere for the microphone; system audio via cpal WASAPI loopback on Windows,
//! ScreenCaptureKit on macOS (`macos.rs`, unverified: not compiled on Windows).

use crate::bins::{self, Bins};
use crate::audio::WavWriter;
use crate::EngineConfig;
use anyhow::{anyhow, bail, Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod cpal_backend;
#[cfg(target_os = "macos")]
mod macos;

#[derive(Clone, Debug)]
pub struct LiveOptions {
    pub system_audio: bool,
    pub microphone: bool,
    /// cpal input device name (from `list_input_devices`); None = system default mic
    pub mic_device: Option<String>,
}

impl Default for LiveOptions {
    fn default() -> Self {
        Self { system_audio: true, microphone: true, mic_device: None }
    }
}

/// Microphone names for a picker.
pub fn list_input_devices() -> Vec<String> {
    cpal_backend::input_device_names()
}

/// Name of the output device whose audio "system audio" records (Windows; None elsewhere).
pub fn system_audio_device() -> Option<String> {
    if cfg!(windows) { cpal_backend::default_output_name() } else { None }
}

/// Wall clock that excludes paused time.
struct Clock {
    start: Instant,
    paused_total: Duration,
    paused_at: Option<Instant>,
}

impl Clock {
    fn active(&self) -> f64 {
        let now = self.paused_at.unwrap_or_else(Instant::now);
        (now - self.start).saturating_sub(self.paused_total).as_secs_f64()
    }
}

pub(crate) struct Shared {
    paused: AtomicBool,
    clock: Mutex<Clock>,
    /// f32 bits: smoothed meter value 0..1 per source (0 = system, 1 = mic)
    levels: [AtomicU32; 2],
    dropped: AtomicU64,
    errors: Mutex<Vec<String>>,
}

/// What a backend callback pushes into: interleaved f32 at the stream's own rate/channels.
#[derive(Clone)]
pub(crate) struct Sink {
    tx: SyncSender<Vec<f32>>,
    shared: Arc<Shared>,
    idx: usize,
}

impl Sink {
    pub(crate) fn push(&self, data: &[f32]) {
        if data.is_empty() {
            return;
        }
        // meter: RMS in dBFS mapped -60..0 dB -> 0..1, fast attack / slow release
        let rms = (data.iter().map(|s| s * s).sum::<f32>() / data.len() as f32).sqrt();
        let m = ((20.0 * rms.max(1e-6).log10() + 60.0) / 60.0).clamp(0.0, 1.0);
        let cell = &self.shared.levels[self.idx];
        let old = f32::from_bits(cell.load(Ordering::Relaxed));
        let new = if m > old { m } else { old * 0.85 + m * 0.15 };
        cell.store(new.to_bits(), Ordering::Relaxed);
        if self.shared.paused.load(Ordering::Relaxed) {
            return;
        }
        if self.tx.try_send(data.to_vec()).is_err() {
            self.shared.dropped.fetch_add(data.len() as u64, Ordering::Relaxed);
        }
    }

    pub(crate) fn error(&self, e: String) {
        self.shared.errors.lock().unwrap().push(e);
    }
}

/// An open capture stream; dropping it stops capture.
pub(crate) struct Opened {
    pub guard: Box<dyn Send>,
    pub rate: u32,
    pub channels: u16,
}

struct Track {
    path: PathBuf,
    writer: JoinHandle<Result<u64>>,
}

pub struct LiveRecorder {
    shared: Arc<Shared>,
    out_path: PathBuf,
    bins: Bins,
    /// stream guards (dropped on stop -> senders close -> writers finish)
    guards: Mutex<Vec<Box<dyn Send>>>,
    tracks: Vec<(usize, Track)>,
    /// (source index, rate, channels) for reporting
    pub formats: Vec<(usize, u32, u16)>,
}

fn writer_thread(rx: Receiver<Vec<f32>>, mut w: WavWriter, shared: Arc<Shared>) -> JoinHandle<Result<u64>> {
    std::thread::spawn(move || {
        let rate = w.rate as f64;
        let pad = |w: &mut WavWriter, final_pass: bool| -> Result<()> {
            let expected = (shared.clock.lock().unwrap().active() * rate) as u64;
            let have = w.frames();
            // pad only when clearly behind (bursty callbacks are ~10 ms apart); at the end, pad fully
            let slack = if final_pass { 0 } else { (0.25 * rate) as u64 };
            if expected > have + slack {
                let target = if final_pass { expected } else { expected - (0.05 * rate) as u64 };
                w.write_silence(target - have)?;
            }
            Ok(())
        };
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(buf) => w.write_f32(&buf)?,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            pad(&mut w, false)?;
        }
        pad(&mut w, true)?;
        w.finish()?;
        Ok(w.frames())
    })
}

impl LiveRecorder {
    /// Start recording. `out_path` is the final 16 kHz mono wav (written on `stop`); intermediate
    /// per-source tracks are written next to it as `<stem>.system.wav` / `<stem>.mic.wav`.
    pub fn start(cfg: &EngineConfig, out_path: &Path, opts: LiveOptions) -> Result<Self> {
        if !opts.system_audio && !opts.microphone {
            bail!("nothing to record: enable system audio or the microphone");
        }
        if let Some(d) = out_path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let shared = Arc::new(Shared {
            paused: AtomicBool::new(false),
            clock: Mutex::new(Clock { start: Instant::now(), paused_total: Duration::ZERO, paused_at: None }),
            levels: [AtomicU32::new(0), AtomicU32::new(0)],
            dropped: AtomicU64::new(0),
            errors: Mutex::new(Vec::new()),
        });
        let stem = out_path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "recording".into());
        let dir = out_path.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut guards: Vec<Box<dyn Send>> = Vec::new();
        let mut tracks = Vec::new();
        let mut formats = Vec::new();
        let mut errors = Vec::new();
        for (idx, wanted, name) in [(0usize, opts.system_audio, "system"), (1usize, opts.microphone, "mic")] {
            if !wanted {
                continue;
            }
            // 4 s of 10 ms chunks of headroom before the callback starts dropping
            let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(400);
            let sink = Sink { tx, shared: shared.clone(), idx };
            let opened = if idx == 0 { open_system(sink) } else { cpal_backend::open_mic(opts.mic_device.as_deref(), sink) };
            match opened {
                Ok(o) => {
                    let path = dir.join(format!("{stem}.{name}.wav"));
                    let w = WavWriter::create(&path, o.rate, o.channels)?;
                    formats.push((idx, o.rate, o.channels));
                    tracks.push((idx, Track { path, writer: writer_thread(rx, w, shared.clone()) }));
                    guards.push(o.guard);
                }
                Err(e) => errors.push(format!("{name}: {e:#}")),
            }
        }
        if tracks.is_empty() {
            bail!("could not open any audio source: {}", errors.join("; "));
        }
        // Restart the clock now that streams are running, so stream start-up is not padded.
        shared.clock.lock().unwrap().start = Instant::now();
        shared.errors.lock().unwrap().extend(errors);
        Ok(Self { shared, out_path: out_path.to_path_buf(), bins: bins::resolve(cfg), guards: Mutex::new(guards), tracks, formats })
    }

    /// Meter values 0..1 (RMS mapped from -60..0 dBFS) for (system, mic). Updates while paused.
    pub fn levels(&self) -> (f32, f32) {
        let l = |i: usize| f32::from_bits(self.shared.levels[i].load(Ordering::Relaxed));
        (l(0), l(1))
    }

    pub fn pause(&self) {
        let mut c = self.shared.clock.lock().unwrap();
        if c.paused_at.is_none() {
            c.paused_at = Some(Instant::now());
            self.shared.paused.store(true, Ordering::SeqCst);
        }
    }

    pub fn resume(&self) {
        let mut c = self.shared.clock.lock().unwrap();
        if let Some(at) = c.paused_at.take() {
            c.paused_total += at.elapsed();
            self.shared.paused.store(false, Ordering::SeqCst);
        }
    }

    pub fn is_paused(&self) -> bool {
        self.shared.paused.load(Ordering::SeqCst)
    }

    /// Recorded seconds (paused time excluded).
    pub fn elapsed_sec(&self) -> f64 {
        self.shared.clock.lock().unwrap().active()
    }

    /// Which sources are recording: (system, mic).
    pub fn sources(&self) -> (bool, bool) {
        (self.tracks.iter().any(|t| t.0 == 0), self.tracks.iter().any(|t| t.0 == 1))
    }

    /// Non-fatal problems (a source that failed to open, device errors during capture).
    pub fn warnings(&self) -> Vec<String> {
        let mut w = self.shared.errors.lock().unwrap().clone();
        let d = self.shared.dropped.load(Ordering::Relaxed);
        if d > 0 {
            w.push(format!("{d} samples dropped (disk too slow)"));
        }
        w
    }

    pub fn archive_path(&self) -> PathBuf {
        self.out_path.with_extension("m4a")
    }

    /// Stop, mix to `out_path` (16 kHz mono wav) + `<out_path>.m4a`, delete the per-source tracks.
    pub fn stop(self) -> Result<PathBuf> {
        self.pause(); // freeze the clock: both tracks end at the same length
        self.guards.lock().unwrap().clear();
        let mut inputs = Vec::new();
        for (_, t) in self.tracks {
            let frames = t.writer.join().map_err(|_| anyhow!("audio writer panicked"))??;
            if frames > 0 {
                inputs.push(t.path);
            }
        }
        if inputs.is_empty() {
            bail!("nothing was recorded");
        }
        mixdown(&self.bins, &inputs, &self.out_path, &self.out_path.with_extension("m4a"))?;
        for p in &inputs {
            let _ = std::fs::remove_file(p);
        }
        Ok(self.out_path)
    }
}

fn open_system(sink: Sink) -> Result<Opened> {
    #[cfg(target_os = "macos")]
    {
        return macos::open_system_audio(sink);
    }
    #[cfg(not(target_os = "macos"))]
    {
        cpal_backend::open_loopback(sink)
    }
}

/// Mix 1-2 tracks into the 16 kHz mono wav and the archival AAC.
pub(crate) fn mixdown(bins: &Bins, inputs: &[PathBuf], wav: &Path, m4a: &Path) -> Result<()> {
    let mut args: Vec<String> = vec!["-hide_banner".into(), "-nostdin".into(), "-y".into(), "-loglevel".into(), "error".into()];
    for i in inputs {
        args.push("-i".into());
        args.push(i.to_string_lossy().into_owned());
    }
    let mut fc = String::new();
    for i in 0..inputs.len() {
        fc.push_str(&format!("[{i}:a]aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo[a{i}];"));
    }
    if inputs.len() > 1 {
        let ins: String = (0..inputs.len()).map(|i| format!("[a{i}]")).collect();
        fc.push_str(&format!("{ins}amix=inputs={}:duration=longest:normalize=0,alimiter=limit=0.97:level=0,asplit=2[m1][m2]", inputs.len()));
    } else {
        fc.push_str("[a0]asplit=2[m1][m2]");
    }
    args.extend(["-filter_complex".into(), fc]);
    args.extend(["-map".into(), "[m1]".into(), "-ac".into(), "1".into(), "-ar".into(), "16000".into(), "-c:a".into(), "pcm_s16le".into(), wav.to_string_lossy().into_owned()]);
    args.extend(["-map".into(), "[m2]".into(), "-c:a".into(), "aac".into(), "-b:a".into(), "128k".into(), "-movflags".into(), "+faststart".into(), m4a.to_string_lossy().into_owned()]);
    let out = bins::command(&bins.ffmpeg).args(&args).output().with_context(|| format!("could not run ffmpeg ({})", bins.ffmpeg.display()))?;
    if !out.status.success() {
        bail!("mixing the recording failed (tracks kept: {}): {}", inputs.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}
