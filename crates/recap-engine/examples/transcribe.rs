//! Headless run over the engine: `cargo run --release --example transcribe -- <audio> [model] [lang|mixed] [max_speakers]`
//! Prints the transcript JSON (shared contract) to stdout, progress to stderr.
use recap_engine::*;
use std::sync::atomic::AtomicBool;

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let audio = a.first().expect("usage: transcribe <audio> [model] [lang|mixed|auto] [max_speakers]");
    let data = std::env::var_os("RECAP_DATA_DIR").map(Into::into).unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".data"));
    let cfg = EngineConfig { data_dir: data, bin_dir: None };
    let mode = a.get(2).cloned().unwrap_or_else(|| "auto".into());
    let opts = TranscribeOptions {
        model: a.get(1).cloned().unwrap_or_else(|| "large-v3-turbo".into()),
        language: (mode != "auto" && mode != "mixed").then(|| mode.clone()),
        mixed_language: mode == "mixed",
        diarize: true,
        max_speakers: a.get(3).and_then(|s| s.parse().ok()),
    };
    let t = transcribe_file(&cfg, audio.as_ref(), &opts, |p| eprintln!("{:?} {:>3.0}% {}", p.stage, p.fraction * 100.0, p.message), &AtomicBool::new(false))?;
    println!("{}", serde_json::to_string_pretty(&t)?);
    Ok(())
}
