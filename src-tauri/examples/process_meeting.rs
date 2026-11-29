//! Headless run of the app's own pipeline (`pipeline::process`): file -> transcript -> speakers
//! -> notes, saved as a meeting in a data dir, exactly as the app does it, without a window.
//!
//! ```text
//! cargo run --release --example process_meeting -- <audio> --data <dir> [--language sk|auto|mixed]
//!     [--max-speakers N] [--model large-v3-turbo] [--provider ollama] [--llm qwen3.5:9b-q8_0]
//!     [--id <meeting id>] [--renotes] [--bin-dir <dir>]
//! ```
//! `--id` reuses an existing meeting (its transcript is kept); `--renotes` drops its notes so
//! only the notes stage runs again. Prints stage timings as JSON on stdout, progress on stderr.
use recap_core::{load_meeting, save_meeting, SourceKind, Status};
use recap_lib::backend::EngineEnv;
use recap_lib::pipeline::{self, Event, JobOptions};
use recap_lib::{settings::Settings, storage};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let has = |name: &str| args.iter().any(|a| a == name);
    let audio = args.first().filter(|a| !a.starts_with("--")).cloned();
    let data = std::path::absolute(flag("--data").expect("--data <dir> is required")).expect("data dir");
    let mut settings = Settings::default();
    if let Some(l) = flag("--language") { settings.language = l; }
    if let Some(m) = flag("--model") { settings.transcription_model = m; }
    if let Some(p) = flag("--provider") { settings.provider = p; }
    settings.model = flag("--llm");
    settings.max_speakers = flag("--max-speakers").and_then(|s| s.parse().ok());
    let env = EngineEnv { data_dir: data.clone(), bin_dir: flag("--bin-dir").map(PathBuf::from) };
    storage::ensure_dirs(&data);

    let mut m = match flag("--id") {
        Some(id) => load_meeting(&data, &id).expect("meeting not found"),
        None => {
            let a = audio.clone().expect("usage: process_meeting <audio> --data <dir> ...");
            let a = std::fs::canonicalize(&a).expect("audio not found").to_string_lossy().trim_start_matches(r"\\?\").to_string();
            storage::new_meeting(SourceKind::File, Some(a.clone()), a, Status::Transcribing)
        }
    };
    if has("--renotes") { m.notes = None; }
    save_meeting(&data, &m).expect("save meeting");
    eprintln!("meeting {} in {}", m.id, data.display());

    let t0 = Instant::now();
    let last = Mutex::new((String::new(), -1i32));
    let on = |e: Event| match e {
        Event::Meeting(x) => eprintln!("[{:>7.1}s] status {:?}", t0.elapsed().as_secs_f64(), x.status),
        Event::Progress { stage, fraction, eta_sec, part } => {
            let pct = (fraction * 20.0) as i32; // print every 5 %
            let mut l = last.lock().unwrap();
            if l.0 != stage || l.1 != pct {
                *l = (stage.to_string(), pct);
                eprintln!("[{:>7.1}s] {stage} {:>3.0}% eta {:?} part {:?}", t0.elapsed().as_secs_f64(), fraction * 100.0, eta_sec.map(|e| e.round()), part);
            }
        }
    };
    let cancel = AtomicBool::new(false);
    let r = pipeline::process(&data, &settings, &env, &JobOptions::default(), &mut m, &cancel, &on);
    match r {
        Ok(times) => {
            m.status = Status::Ready;
            m.error = None;
            save_meeting(&data, &m).expect("save");
            storage::write_notes_md(&data, &m);
            let t = m.transcript.as_ref().unwrap();
            println!("{}", serde_json::json!({
                "meetingId": m.id, "times": times, "totalSec": t0.elapsed().as_secs_f64(),
                "durationSec": t.duration_sec, "segments": t.segments.len(), "speakers": t.speakers.len(),
            }));
        }
        Err(e) => {
            m.status = Status::Error;
            m.error = Some(e.clone());
            let _ = save_meeting(&data, &m);
            eprintln!("failed: {e}");
            std::process::exit(1);
        }
    }
}
