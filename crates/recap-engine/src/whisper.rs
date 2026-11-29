//! whisper.cpp `whisper-cli` driver, adapted from Cutword's whisper.rs: full JSON output with DTW
//! token timestamps, words built from tokens, word edges snapped to audio energy onsets.
//! Mixed-language mode cuts the audio into ~30 s windows at quiet points and runs all windows in
//! ONE whisper-cli process (one model load, `-l auto` per file), keeping each window's language.

use crate::audio::{self, WavInfo};
use crate::bins::command;
use crate::segments::TWord;
use crate::{proc, Progress, Stage};
use anyhow::{anyhow, bail, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

pub struct WhisperRun<'a> {
    pub exes: &'a [PathBuf],
    pub model: &'a Path,
    /// `--dtw` alignment-head preset
    pub dtw: Option<&'a str>,
    /// "auto" or a whisper language code
    pub language: &'a str,
    pub threads: usize,
}

#[derive(Debug)]
pub struct RawWord {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

pub struct Window {
    pub start: f64,
    pub end: f64,
}

/// Bracketed / parenthesised tags whisper writes for sounds: "[BLANK_AUDIO]", "(laughs)".
pub fn is_non_speech(text: &str) -> bool {
    let t = text.trim().trim_end_matches(['.', ',', '!', '?']);
    (t.starts_with('[') && t.ends_with(']')) || (t.starts_with('(') && t.ends_with(')')) || (t.starts_with('*') && t.ends_with('*') && t.len() > 1)
}

/// A long segment with almost no words ("Ďakujem za pozornosť." stretched over a whole 30 s
/// window) is whisper filling silence or noise with a stock phrase: real speech runs at 2–3 words
/// per second, so ≥ 15 s at under 0.2 words/s is never a transcript of speech.
pub fn is_sparse_hallucination(dur_sec: f64, text: &str) -> bool {
    dur_sec >= 15.0 && (text.split_whitespace().count() as f64) < 0.2 * dur_sec
}

/// Parse `-ojf` JSON into (language, words). Token text can hold partial UTF-8; read lossily.
pub fn parse_json(path: &Path) -> Result<(String, Vec<RawWord>)> {
    let bytes = std::fs::read(path).map_err(|e| anyhow!("read whisper json: {e}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| anyhow!("parse whisper json: {e}"))?;
    let language = v["result"]["language"].as_str().unwrap_or("en").to_string();

    // A token with a leading space starts a new word; others glue on (punctuation, sub-words).
    // Anchor = DTW time of the word's first token (centiseconds) when available, else token offset.
    struct Acc { text: String, anchor: f64, seg_end: f64 }
    let mut acc: Vec<Acc> = Vec::new();
    let mut depth = 0i32;
    let balance = |s: &str| s.chars().filter(|c| matches!(c, '[' | '(')).count() as i32 - s.chars().filter(|c| matches!(c, ']' | ')')).count() as i32;
    for seg in v["transcription"].as_array().cloned().unwrap_or_default() {
        let seg_end = seg["offsets"]["to"].as_f64().unwrap_or(0.0) / 1000.0;
        let seg_start = seg["offsets"]["from"].as_f64().unwrap_or(0.0) / 1000.0;
        if is_sparse_hallucination(seg_end - seg_start, seg["text"].as_str().unwrap_or("")) {
            continue;
        }
        let mut first_in_seg = true;
        for tk in seg["tokens"].as_array().cloned().unwrap_or_default() {
            let t = tk["text"].as_str().unwrap_or("");
            if t.starts_with("[_") || t.starts_with("<|") || t.is_empty() {
                continue;
            }
            let dtw = tk["t_dtw"].as_f64().unwrap_or(-1.0);
            let anchor = if dtw >= 0.0 { dtw / 100.0 } else { tk["offsets"]["from"].as_f64().unwrap_or(0.0) / 1000.0 };
            if depth > 0 {
                if let Some(last) = acc.last_mut() {
                    last.text.push_str(t);
                    last.seg_end = seg_end;
                }
                depth = (depth + balance(t)).max(0);
                first_in_seg = false;
                continue;
            }
            if t.trim_start().starts_with(['[', '(']) {
                acc.push(Acc { text: t.trim().to_string(), anchor, seg_end });
                depth = balance(t).max(0);
                first_in_seg = false;
                continue;
            }
            let starts_word = t.starts_with(' ') || first_in_seg || acc.is_empty();
            let is_punct = t.trim().chars().all(|c| !c.is_alphanumeric());
            first_in_seg = false;
            if starts_word && (!is_punct || acc.is_empty()) {
                acc.push(Acc { text: t.trim().to_string(), anchor, seg_end });
            } else if let Some(last) = acc.last_mut() {
                last.text.push_str(t.trim_start());
                last.seg_end = seg_end;
            }
        }
    }
    let mut words = Vec::new();
    for (i, a) in acc.iter().enumerate() {
        let t = a.text.trim();
        if t.is_empty() || is_non_speech(t) {
            continue; // sound tags are noise for meeting notes
        }
        let next = acc.get(i + 1).map(|n| n.anchor).unwrap_or(f64::INFINITY);
        let end = next.min(a.seg_end.max(a.anchor + 0.1)).min(a.anchor + 1.5);
        words.push(RawWord { text: t.to_string(), start: a.anchor, end });
    }
    Ok((language, words))
}

/// Merge punctuation-only tokens into the previous word; repair overlaps and zero lengths.
pub fn clean_words(raw: Vec<RawWord>) -> Vec<RawWord> {
    let mut out: Vec<RawWord> = Vec::new();
    for w in raw {
        let punct_only = w.text.chars().all(|c| !c.is_alphanumeric());
        if punct_only || (w.text.starts_with('\'') && !out.is_empty()) {
            if let Some(prev) = out.last_mut() {
                prev.text.push_str(&w.text);
                prev.end = prev.end.max(w.end.min(prev.end + 0.2));
            }
            continue;
        }
        out.push(w);
    }
    for i in 0..out.len() {
        if i > 0 && out[i].start < out[i - 1].end {
            let mid = (out[i].start + out[i - 1].end) / 2.0;
            out[i - 1].end = mid.max(out[i - 1].start);
            out[i].start = mid;
        }
        if out[i].end <= out[i].start {
            out[i].end = out[i].start + 0.08;
        }
    }
    out
}

/// Longest phrase (in words) checked for back-to-back repetition.
const LOOP_MAX_PHRASE: usize = 16;

fn loop_key(w: &str) -> String {
    w.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Remove whisper repetition loops: a phrase of 1–16 words repeated back to back (3+ times, 4+
/// for a single word) is decoder output, not speech. The first copy is kept (it is usually the
/// real utterance the decoder got stuck on), except for short loops (≤ 3 words) repeated 6+
/// times, which whisper produces over silence or noise ("Ďakujem." ×7, "Čo, ľudová?" ×157):
/// those go entirely. Language-independent; comparison ignores case and punctuation.
pub fn drop_repetition_loops(words: Vec<RawWord>) -> Vec<RawWord> {
    let keys: Vec<String> = words.iter().map(|w| loop_key(&w.text)).collect();
    let n = words.len();
    let mut keep = vec![true; n];
    let mut i = 0;
    while i < n {
        let mut best: Option<(usize, usize)> = None; // (phrase length, repetitions)
        for len in 1..=LOOP_MAX_PHRASE {
            if i + 2 * len > n { break; }
            if keys[i..i + len].iter().any(|k| k.is_empty()) { continue; }
            let mut r = 1;
            while i + (r + 1) * len <= n && keys[i + r * len..i + (r + 1) * len] == keys[i..i + len] {
                r += 1;
            }
            let need = if len == 1 { 4 } else { 3 };
            if r >= need && best.is_none_or(|(bl, br)| r * len > bl * br) {
                best = Some((len, r));
            }
        }
        match best {
            Some((len, r)) => {
                let from = if len <= 3 && r >= 6 { i } else { i + len };
                keep[from..i + r * len].iter_mut().for_each(|k| *k = false);
                i += r * len;
            }
            None => i += 1,
        }
    }
    words.into_iter().zip(keep).filter_map(|(w, k)| k.then_some(w)).collect()
}

/// Cutword's onset snapping: DTW anchors land ~0.1-0.2 s late; pull starts back to the voiced
/// onset when a silence is close behind, and trim edges that sit in silence.
pub fn refine_with_energy(words: &mut [RawWord], db: &[f32], thr: f32) {
    let n = db.len();
    if n == 0 {
        return;
    }
    let frame = |t: f64| -> usize { ((t / audio::HOP).max(0.0) as usize).min(n - 1) };
    let voiced = |t: f64| -> bool {
        let i = (t / audio::HOP) as usize;
        i < n && db[i] >= thr
    };
    const MIN_LEN: f64 = 0.06;
    const LAG: f64 = 0.06;
    const SNAP: f64 = 0.35;
    for i in 0..words.len() {
        let floor = if i > 0 { words[i - 1].start + MIN_LEN } else { 0.0 };
        let mut s = (words[i].start - LAG).max(floor);
        if voiced(s) {
            let mut j = frame(s);
            let lim = frame((s - SNAP).max(floor));
            while j > lim && db[j - 1] >= thr {
                j -= 1;
            }
            if j > lim || j == 0 {
                s = (j as f64 * audio::HOP).max(floor);
            }
        } else {
            let mut t = s;
            while t < words[i].end - MIN_LEN && !voiced(t) {
                t += audio::HOP;
            }
            if voiced(t) {
                s = t;
            }
        }
        words[i].start = s;
        if words[i].end < s + MIN_LEN {
            words[i].end = s + MIN_LEN;
        }
        if i > 0 && words[i - 1].end > s {
            words[i - 1].end = s.max(words[i - 1].start + 0.02);
        }
    }
    for w in words.iter_mut() {
        while w.end - w.start > MIN_LEN && !voiced(w.end - audio::HOP) {
            w.end -= audio::HOP;
        }
    }
}

/// Choose window boundaries of at most `max_len` s, cutting at the quietest 300 ms in the last
/// third of each window so words are rarely split. Pure function of the 10 ms dB frames.
pub fn plan_windows(db: &[f32], max_len: f64) -> Vec<Window> {
    let total = db.len() as f64 * audio::HOP;
    let mut out = Vec::new();
    let mut start = 0.0;
    let span = 30usize; // 300 ms smoothing
    while total - start > max_len {
        let lo = ((start + max_len * 0.66) / audio::HOP) as usize;
        let hi = (((start + max_len - 0.3) / audio::HOP) as usize).min(db.len().saturating_sub(span));
        let mut best = (f32::INFINITY, hi);
        for i in lo..hi.max(lo + 1) {
            if i + span > db.len() {
                break;
            }
            let avg = db[i..i + span].iter().sum::<f32>() / span as f32;
            if avg < best.0 {
                best = (avg, i);
            }
        }
        let cut = (best.1 + span / 2) as f64 * audio::HOP;
        let cut = if cut <= start + 1.0 { start + max_len } else { cut };
        out.push(Window { start, end: cut });
        start = cut;
    }
    if total - start > 0.05 || out.is_empty() {
        out.push(Window { start, end: total });
    }
    out
}

fn run_cli(run: &WhisperRun, exe: &Path, inputs: &[(PathBuf, PathBuf)], total_sec: f64, on: &(dyn Fn(Progress) + Sync), cancel: &AtomicBool) -> Result<()> {
    let mut cmd = command(exe);
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir); // ggml-*.dll are resolved next to the exe
    }
    cmd.arg("-m").arg(run.model)
        .args(["-l", run.language, "-t", &run.threads.to_string(), "-ojf", "-pp", "-sns"])
        // No text context between 30 s windows: a carried-over context is what lets whisper fall
        // into repetition loops on long recordings ("Ďakujem." x150 over silence or music).
        // RECAP_WHISPER_MAX_CONTEXT overrides for experiments.
        .args(["-mc", &std::env::var("RECAP_WHISPER_MAX_CONTEXT").unwrap_or_else(|_| "0".into())]);
    if let Some(d) = run.dtw {
        // DTW token timestamps need flash attention off.
        cmd.args(["-dtw", d, "-nfa"]);
    }
    for (wav, out_base) in inputs {
        cmd.arg("-f").arg(wav).arg("-of").arg(out_base);
    }
    let n = inputs.len().max(1) as f64;
    let names: Vec<String> = inputs.iter().map(|(w, _)| w.file_name().unwrap().to_string_lossy().into_owned()).collect();
    let file_idx = std::sync::atomic::AtomicUsize::new(0);
    let t0 = Instant::now();
    let gpu = std::sync::atomic::AtomicBool::new(false);
    let out = proc::run(
        cmd,
        &|_| {},
        &|line| {
            if line.contains("processing '") {
                if let Some(i) = names.iter().position(|nm| line.contains(nm.as_str())) {
                    file_idx.store(i, std::sync::atomic::Ordering::SeqCst);
                }
            } else if line.contains("using CUDA") || line.contains("CUDA0") || line.contains("Metal") {
                gpu.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            if let Some(idx) = line.find("progress =") {
                let pct: String = line[idx + 10..].chars().filter(|c| c.is_ascii_digit()).collect();
                if let Ok(p) = pct.parse::<f64>() {
                    let f = ((file_idx.load(std::sync::atomic::Ordering::SeqCst) as f64 + p / 100.0) / n).min(0.99);
                    let el = t0.elapsed().as_secs_f64();
                    let eta = (f > 0.03 && el > 2.0).then(|| (el * (1.0 - f) / f) as f32);
                    let dev = if gpu.load(std::sync::atomic::Ordering::SeqCst) { "GPU" } else { "CPU" };
                    on(Progress { stage: Stage::Transcribing, fraction: f as f32, eta_sec: eta,
                        message: format!("Transcribing on {dev} ({:.0} of {:.0} min)", f * total_sec / 60.0, total_sec / 60.0) });
                }
            }
        },
        cancel,
    )?;
    if !out.success {
        bail!("whisper-cli exited with {:?}:\n{}", out.code, out.stderr_tail);
    }
    Ok(())
}

/// Run whisper over `inputs` (wav, out_base) trying each exe (GPU first, CPU fallback). Returns
/// the JSON paths in input order.
fn run_with_fallback(run: &WhisperRun, inputs: &[(PathBuf, PathBuf)], total_sec: f64, on: &(dyn Fn(Progress) + Sync), cancel: &AtomicBool) -> Result<Vec<PathBuf>> {
    let jsons: Vec<PathBuf> = inputs.iter().map(|(_, b)| PathBuf::from(format!("{}.json", b.display()))).collect();
    let mut errors = Vec::new();
    for exe in run.exes {
        for j in &jsons {
            let _ = std::fs::remove_file(j);
        }
        match run_cli(run, exe, inputs, total_sec, on, cancel) {
            Ok(()) if jsons.iter().all(|j| j.is_file()) => return Ok(jsons),
            Ok(()) => errors.push(format!("{}: no JSON written", exe.display())),
            Err(e) if e.to_string() == crate::CANCELLED => return Err(e),
            Err(e) => errors.push(format!("{}: {e}", exe.display())),
        }
    }
    bail!("Transcription failed.\n{}", errors.join("\n---\n"))
}

/// Transcribe a 16 kHz mono wav. `mixed`: per-window language detection (see module doc).
/// Returns words with absolute times and language, plus the detected/forced main language.
pub fn transcribe(run: &WhisperRun, wav: &Path, work: &Path, mixed: bool, on: &(dyn Fn(Progress) + Sync), cancel: &AtomicBool) -> Result<(String, Vec<TWord>)> {
    let info: WavInfo = audio::wav_info(wav)?;
    let total = info.duration();
    let db = audio::frame_db_file(wav)?;
    let thr = audio::speech_threshold(&db);
    let mut out: Vec<TWord> = Vec::new();
    let mut lang_dur: std::collections::BTreeMap<String, f64> = Default::default();

    if !mixed {
        let base = work.join("whisper");
        let jsons = run_with_fallback(run, &[(wav.to_path_buf(), base)], total, on, cancel)?;
        let (lang, raw) = parse_json(&jsons[0])?;
        let mut raw = drop_repetition_loops(clean_words(raw));
        refine_with_energy(&mut raw, &db, thr);
        let lang = if run.language == "auto" { lang } else { run.language.to_string() };
        out.extend(raw.into_iter().map(|w| TWord { text: w.text, start: w.start, end: w.end, lang: lang.clone() }));
        return Ok((lang, out));
    }

    // Mixed: windows that hold (almost) no speech are skipped; whisper hallucinates on silence.
    let windows = plan_windows(&db, 30.0);
    let mut inputs = Vec::new();
    let mut kept = Vec::new();
    for (i, w) in windows.iter().enumerate() {
        let (a, b) = ((w.start / audio::HOP) as usize, ((w.end / audio::HOP) as usize).min(db.len()));
        let voiced = db[a..b].iter().filter(|d| **d >= thr).count() as f64 * audio::HOP;
        if voiced < 0.3 {
            continue;
        }
        let path = work.join(format!("win_{i:04}.wav"));
        let from = (w.start * info.rate as f64) as u64;
        let count = ((w.end - w.start) * info.rate as f64) as u64;
        let samples = audio::read_range(wav, &info, from, count)?;
        let mut wr = audio::WavWriter::create(&path, info.rate, 1)?;
        wr.write_f32(&samples)?;
        wr.finish()?;
        inputs.push((path, work.join(format!("win_{i:04}"))));
        kept.push(i);
    }
    if inputs.is_empty() {
        return Ok((if run.language == "auto" { "en".into() } else { run.language.into() }, out));
    }
    let auto_run = WhisperRun { language: "auto", ..*run };
    let jsons = run_with_fallback(&auto_run, &inputs, total, on, cancel)?;
    for (k, j) in kept.iter().zip(&jsons) {
        let w = &windows[*k];
        let (lang, raw) = parse_json(j)?;
        let mut raw: Vec<RawWord> = raw.into_iter().map(|mut r| {
            r.start = (r.start + w.start).min(w.end);
            r.end = (r.end + w.start).min(w.end);
            r
        }).collect();
        raw = drop_repetition_loops(clean_words(raw));
        refine_with_energy(&mut raw, &db, thr);
        let spoken: f64 = raw.iter().map(|r| r.end - r.start).sum();
        *lang_dur.entry(lang.clone()).or_default() += spoken;
        out.extend(raw.into_iter().map(|r| TWord { text: r.text, start: r.start, end: r.end, lang: lang.clone() }));
    }
    let main = lang_dur.into_iter().max_by(|a, b| a.1.partial_cmp(&b.1).unwrap()).map(|x| x.0).unwrap_or_else(|| "en".into());
    Ok((main, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bracket_tags_and_punctuation() {
        let json = r#"{"result":{"language":"sk"},"transcription":[
          {"offsets":{"from":15160,"to":17500},"tokens":[{"text":" Dobr","t_dtw":1702},{"text":"ý","t_dtw":1720},{"text":" deň","t_dtw":1730},{"text":".","t_dtw":1766}]},
          {"offsets":{"from":17500,"to":18560},"tokens":[{"text":" [","t_dtw":1768},{"text":"BLANK","t_dtw":1768},{"text":"_AUDIO","t_dtw":1808},{"text":"]","t_dtw":1808},{"text":"[_TT_928]","t_dtw":-1}]},
          {"offsets":{"from":18560,"to":20000},"tokens":[{"text":" Áno","t_dtw":1880},{"text":" (smiech)","t_dtw":1900}]}
        ]}"#;
        let p = std::env::temp_dir().join(format!("recap-wjson-{}.json", std::process::id()));
        std::fs::write(&p, json).unwrap();
        let (lang, words) = parse_json(&p).unwrap();
        let words = clean_words(words);
        assert_eq!(lang, "sk");
        let t: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(t, vec!["Dobrý", "deň.", "Áno"]);
        assert!((words[0].start - 17.02).abs() < 1e-9);
        let _ = std::fs::remove_file(&p);
    }

    fn ws(text: &str) -> Vec<RawWord> {
        text.split_whitespace().enumerate().map(|(i, t)| RawWord { text: t.into(), start: i as f64, end: i as f64 + 0.5 }).collect()
    }
    fn txt(w: &[RawWord]) -> String {
        w.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn sparse_long_segments_are_hallucinations() {
        assert!(is_sparse_hallucination(30.0, " Ďakujem za pozornosť."));
        assert!(is_sparse_hallucination(30.0, " Thank you."));
        assert!(!is_sparse_hallucination(30.0, " a pomaly, s pauzami, sme si prešli celý rozpočet na budúci rok"));
        assert!(!is_sparse_hallucination(4.0, " Ďakujem."));
    }

    #[test]
    fn repetition_loops_are_removed() {
        // a long phrase loop keeps its first (real) copy
        let w = ws("ok tak a to je to, že mám ostatnú vec, a to je to, že mám ostatnú vec, A to je to že mám ostatnú vec. a to je to, že mám ostatnú vec, koniec");
        assert_eq!(txt(&drop_repetition_loops(w)), "ok tak a to je to, že mám ostatnú vec, koniec");
        // a short loop over silence goes entirely
        let mut s = String::from("dobre, ďakujem. ");
        for _ in 0..40 { s.push_str("Čo, ľudová? "); }
        s.push_str("Ďakujeme. Ďakujeme. Ďakujeme. Ďakujeme. Ďakujeme. Ďakujeme. Ďakujeme.");
        assert_eq!(txt(&drop_repetition_loops(ws(&s))), "dobre, ďakujem.");
        // normal speech, including short natural repeats, is untouched
        for keep in ["áno áno, presne tak", "nie, nie, nie, to nie", "to je to je dobré", "one two three one two three four"] {
            assert_eq!(txt(&drop_repetition_loops(ws(keep))), keep, "{keep}");
        }
        // a word said four times or more collapses to one
        assert_eq!(txt(&drop_repetition_loops(ws("áno áno áno áno áno tak"))), "áno tak");
    }

    #[test]
    fn windows_cut_in_quiet_spots() {
        // 70 s of "speech" at -20 dB with a quiet dip at 25.0-25.5 s and 52-52.4 s
        let mut db = vec![-20.0f32; 7000];
        db[2500..2550].fill(-70.0);
        db[5200..5240].fill(-70.0);
        let w = plan_windows(&db, 30.0);
        assert_eq!(w.len(), 3);
        assert!((w[0].end - 25.25).abs() < 0.2, "{}", w[0].end);
        assert!((w[1].end - 52.2).abs() < 0.2, "{}", w[1].end);
        assert!((w[2].end - 70.0).abs() < 1e-6);
        assert!(w.iter().all(|x| x.end - x.start <= 30.0));
        assert_eq!(plan_windows(&vec![-20.0; 1000], 30.0).len(), 1);
    }
}
