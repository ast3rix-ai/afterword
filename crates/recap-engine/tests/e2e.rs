//! End-to-end checks against the generated 3-speaker fixture (tests/fixtures/three-speakers.*) and
//! live-capture smoke tests. All #[ignore]: they need the sidecars (scripts/fetch-binaries.ps1),
//! downloaded models, and (for e2e) a GPU or patience.
//!
//!   cargo test --release --test e2e -- --ignored --nocapture e2e_three_speakers
//!   RECAP_TEST_MODEL=base RECAP_TEST_MIXED=1 cargo test --release --test e2e -- --ignored --nocapture e2e_three_speakers
//!   cargo test --release --test e2e -- --ignored --nocapture diarize_only
//!   cargo test --release --test e2e -- --ignored --nocapture live_smoke
//!
//! Data dir: RECAP_TEST_DATA_DIR or crates/recap-engine/.data (models are downloaded there).

use recap_engine::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn cfg() -> EngineConfig {
    let data = std::env::var_os("RECAP_TEST_DATA_DIR").map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(".data"));
    EngineConfig { data_dir: data, bin_dir: None }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures").join(name)
}

struct TruthTurn { speaker: String, start: f64, end: f64, text: String }

fn truth() -> Vec<TruthTurn> {
    let raw = std::fs::read_to_string(fixture("three-speakers.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap();
    v["turns"].as_array().unwrap().iter().map(|t| TruthTurn {
        speaker: t["speaker"].as_str().unwrap().into(),
        start: t["start"].as_f64().unwrap(),
        end: t["end"].as_f64().unwrap(),
        text: t["text"].as_str().unwrap().into(),
    }).collect()
}

fn norm_words(s: &str) -> Vec<String> {
    s.split_whitespace()
        .map(|w| w.chars().filter(|c| c.is_alphanumeric() || *c == '\'').collect::<String>().to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

fn wer(reference: &[String], hyp: &[String]) -> f64 {
    let mut prev: Vec<usize> = (0..=hyp.len()).collect();
    for (i, r) in reference.iter().enumerate() {
        let mut cur = vec![i + 1; hyp.len() + 1];
        for (j, h) in hyp.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(r != h)).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[hyp.len()] as f64 / reference.len().max(1) as f64
}

/// True speaker for a time: the turn containing it, else the nearest turn.
fn true_speaker(turns: &[TruthTurn], t: f64) -> &str {
    turns.iter().min_by(|a, b| {
        let d = |x: &TruthTurn| if t < x.start { x.start - t } else if t > x.end { t - x.end } else { 0.0 };
        d(a).partial_cmp(&d(b)).unwrap()
    }).map(|x| x.speaker.as_str()).unwrap()
}

/// Fraction of words whose speaker is right under the best mapping hypothesis->truth labels.
fn speaker_accuracy(tr: &Transcript, turns: &[TruthTurn]) -> (f64, usize) {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for s in &tr.segments {
        for w in s.words.as_deref().unwrap_or(&[]) {
            pairs.push((s.speaker.clone(), true_speaker(turns, (w.start + w.end) / 2.0).to_string()));
        }
    }
    let mut hyp: Vec<String> = pairs.iter().map(|p| p.0.clone()).collect();
    hyp.sort();
    hyp.dedup();
    let truth: Vec<String> = { let mut t: Vec<String> = turns.iter().map(|t| t.speaker.clone()).collect(); t.sort(); t.dedup(); t };
    // greedy-by-count mapping is optimal enough for <= 4 labels; do it exhaustively via counts
    let mut best = 0usize;
    let perms = permutations(truth.len());
    for p in perms {
        let correct = pairs.iter().filter(|(h, t)| {
            let hi = hyp.iter().position(|x| x == h).unwrap();
            hi < p.len() && truth[p[hi]] == *t
        }).count();
        best = best.max(correct);
    }
    (best as f64 / pairs.len().max(1) as f64, hyp.len())
}

fn permutations(n: usize) -> Vec<Vec<usize>> {
    if n == 0 { return vec![vec![]]; }
    let mut out = Vec::new();
    for p in permutations(n - 1) {
        for i in 0..=p.len() {
            let mut q = p.clone();
            q.insert(i, n - 1);
            out.push(q);
        }
    }
    out
}

#[test]
#[ignore]
fn e2e_three_speakers() {
    let cfg = cfg();
    let model = std::env::var("RECAP_TEST_MODEL").unwrap_or_else(|_| "large-v3-turbo".into());
    let opts = TranscribeOptions {
        model: model.clone(),
        language: None,
        mixed_language: std::env::var_os("RECAP_TEST_MIXED").is_some(),
        diarize: true,
        max_speakers: None,
    };
    let cancel = AtomicBool::new(false);
    let last = std::sync::Mutex::new(String::new());
    let t0 = Instant::now();
    let d = transcribe_file_detailed(&cfg, &fixture("three-speakers.wav"), &opts, |p| {
        let key = format!("{:?}{}", p.stage, (p.fraction * 5.0) as i32);
        let mut l = last.lock().unwrap();
        if *l != key { eprintln!("  {:?} {:.0}% eta={:?} {}", p.stage, p.fraction * 100.0, p.eta_sec.map(|e| e.round()), p.message); }
        *l = key;
    }, &cancel).expect("transcribe");
    let total = t0.elapsed().as_secs_f64();
    let tr = &d.transcript;
    let turns = truth();
    let reference: Vec<String> = turns.iter().flat_map(|t| norm_words(&t.text)).collect();
    let hyp: Vec<String> = tr.segments.iter().flat_map(|s| norm_words(&s.text)).collect();
    let w = wer(&reference, &hyp);
    let (acc, n_spk) = speaker_accuracy(tr, &turns);
    for s in &tr.segments {
        eprintln!("  [{:>6.2}-{:>6.2}] {} ({}): {}", s.start, s.end, s.speaker, d.segment_languages[tr.segments.iter().position(|x| x.id == s.id).unwrap()], s.text);
    }
    eprintln!("model={model} mixed={} lang={} segments={} speakers={n_spk} WER={:.3} speaker-accuracy={:.3}", opts.mixed_language, tr.language, tr.segments.len(), w, acc);
    eprintln!("timings: extract {:.2}s transcribe {:.2}s diarize {:.2}s total {:.2}s (audio {:.1}s)", d.timings.extract_sec, d.timings.transcribe_sec, d.timings.diarize_sec, total, tr.duration_sec);
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join(format!("e2e-{model}.json"));
    std::fs::write(&out, serde_json::to_vec_pretty(tr).unwrap()).unwrap();
    assert_eq!(tr.language, "en");
    assert!(w < 0.2, "WER {w}");
    assert!(acc > 0.85, "speaker accuracy {acc}");
    assert_eq!(n_spk, 3);
}

#[test]
#[ignore]
fn diarize_only() {
    let cfg = cfg();
    let b = bins::resolve(&cfg);
    let cli = diarize::ensure_cli(&cfg, &b, &|_| {}, None).unwrap();
    let (seg, emb) = models::ensure_diarization(&cfg, &|p| eprintln!("{}", p.message), None).unwrap();
    let turns = truth();
    let t0 = Instant::now();
    let got = diarize::diarize(&cli, &seg, &emb, &fixture("three-speakers.wav"), None, &|_| {}, &AtomicBool::new(false)).unwrap();
    eprintln!("diarized in {:.2}s", t0.elapsed().as_secs_f64());
    // frame-level accuracy at 50 ms over truth speech, best label mapping
    let mut frames = Vec::new();
    let mut t = 0.0;
    while t < 66.0 {
        if turns.iter().any(|x| t >= x.start && t < x.end) {
            let h = got.iter().find(|g| t >= g.start && t < g.end).map(|g| g.speaker as i64).unwrap_or(-1);
            frames.push((h, true_speaker(&turns, t).to_string()));
        }
        t += 0.05;
    }
    let mut hyp: Vec<i64> = got.iter().map(|g| g.speaker as i64).collect();
    hyp.sort();
    hyp.dedup();
    let truth_l = ["A", "B", "C"];
    let best = permutations(3).into_iter().map(|p| frames.iter().filter(|(h, tr)| {
        hyp.iter().position(|x| x == h).map(|i| i < 3 && truth_l[p[i]] == tr).unwrap_or(false)
    }).count()).max().unwrap();
    for g in &got { eprintln!("  {:.2}-{:.2} speaker_{}", g.start, g.end, g.speaker); }
    eprintln!("speakers found={} frame accuracy={:.3}", hyp.len(), best as f64 / frames.len() as f64);
}

#[test]
#[ignore]
fn live_smoke() {
    // Records ~20 s of system audio (loopback) + mic WITHOUT playing anything, pauses 3 s in the
    // middle, then checks the mixdown length. Files go to the OS temp dir and are deleted.
    let cfg = cfg();
    eprintln!("system audio device: {:?}", system_audio_device());
    eprintln!("input devices: {:?}", list_input_devices());
    let dir = std::env::temp_dir().join(format!("recap-live-{}", std::process::id()));
    let out = dir.join("rec.wav");
    let rec = LiveRecorder::start(&cfg, &out, LiveOptions::default()).expect("start");
    eprintln!("sources (system, mic) = {:?}, formats = {:?}", rec.sources(), rec.formats);
    let mut max = (0f32, 0f32);
    for i in 0..20 {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if i == 8 { rec.pause(); }
        if i == 11 { rec.resume(); }
        let l = rec.levels();
        max = (max.0.max(l.0), max.1.max(l.1));
        eprintln!("  t={:>2}s rec={:.1}s paused={} levels system={:.2} mic={:.2}", i + 1, rec.elapsed_sec(), rec.is_paused(), l.0, l.1);
    }
    let warnings = rec.warnings();
    let (sys, mic) = rec.sources();
    let path = rec.stop().expect("stop");
    let dur: f64 = {
        let o = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(&path).output().unwrap();
        String::from_utf8_lossy(&o.stdout).trim().parse().unwrap()
    };
    let m4a = path.with_extension("m4a");
    eprintln!("wav {:.2}s, m4a exists={} ({} bytes), max levels {:?}, warnings {:?}", dur, m4a.is_file(), m4a.metadata().map(|m| m.len()).unwrap_or(0), max, warnings);
    assert!(sys && mic, "both sources should open");
    assert!((dur - 17.0).abs() < 0.6, "expected ~17 s (20 s minus 3 s paused), got {dur}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore]
fn diarizer_runtime_install_and_cancel() {
    // Downloads the pinned sherpa-onnx release into a scratch data dir (as an app without a bundled
    // sherpa-onnx/ would), then checks that cancelling a CPU transcription stops it promptly.
    let scratch = std::env::temp_dir().join(format!("recap-rt-{}", std::process::id()));
    let cfg2 = EngineConfig { data_dir: scratch.clone(), bin_dir: None };
    let mut b = bins::resolve(&cfg2);
    b.diarizer = None;
    let cli = diarize::ensure_cli(&cfg2, &b, &|_| {}, None).expect("install sherpa-onnx");
    eprintln!("installed {}", cli.display());
    let out = std::process::Command::new(&cli).arg("--help").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("speaker diarization") || String::from_utf8_lossy(&out.stdout).contains("speaker diarization"));
    let _ = std::fs::remove_dir_all(&scratch);

    let cfg = cfg();
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(1500)); c2.store(true, std::sync::atomic::Ordering::SeqCst); });
    let opts = TranscribeOptions { model: "base".into(), diarize: false, ..Default::default() };
    let t0 = Instant::now();
    let r = transcribe_file(&cfg, &fixture("three-speakers.wav"), &opts, |_| {}, &cancel);
    let el = t0.elapsed().as_secs_f64();
    eprintln!("cancel result after {el:.2}s: {:?}", r.as_ref().err().map(|e| e.to_string()));
    assert_eq!(r.unwrap_err().to_string(), CANCELLED);
    assert!(el < 3.0);
}
