//! Recording → transcript → speakers → notes, one background job per meeting, with honest
//! stage progress and ETA streamed to the window.
//!
//! [`process`] is the whole pipeline without any window (the app, the headless example and the
//! real-meeting test all run it); [`spawn`] wraps it with events for the UI.
use crate::backend::{self, NotesRequest, NotesStep, Stage, TranscribeOptions};
use crate::settings::Settings;
use crate::{events, storage, AppState};
use recap_core::{save_meeting, Meeting, SourceKind, Status};
use serde::Serialize;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Emitter, Manager};

/// Typical time a local model needs to write notes for a short meeting; long meetings are
/// estimated from the observed time per part.
const NOTES_ESTIMATE_SEC: f64 = 30.0;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEvent {
    pub meeting_id: String,
    /// "transcribing" | "diarizing" | "writing-notes"
    pub stage: &'static str,
    pub stage_fraction: f32,
    /// None until there is enough signal for an honest estimate.
    pub eta_sec: Option<f64>,
    /// Long meetings: [part, total] the notes writer is reading (the final write is total + 1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<[usize; 2]>,
}

/// Per-job overrides (an inbox request can force a language or give a title).
#[derive(Debug, Clone, Default)]
pub struct JobOptions {
    pub language: Option<String>,
    pub title: Option<String>,
}

/// Wall-clock seconds per stage of one [`process`] run.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StageTimes {
    pub transcribe_sec: f64,
    pub diarize_sec: f64,
    pub notes_sec: f64,
}

/// Remaining seconds: current stage by its observed rate, later stages by estimate.
/// Returns None while the current stage has too little progress to extrapolate.
pub fn eta(stage: &str, stage_fraction: f32, stage_elapsed: f64, transcribe_elapsed: f64) -> Option<f64> {
    let f = stage_fraction as f64;
    match stage {
        "transcribing" => {
            if f < 0.04 || stage_elapsed < 2.0 { return None; }
            let total_transcribe = stage_elapsed / f;
            let rest = total_transcribe - stage_elapsed;
            Some(rest + total_transcribe * 0.25 + NOTES_ESTIMATE_SEC)
        }
        "diarizing" => {
            let rest = if f > 0.05 { stage_elapsed * (1.0 - f) / f } else { transcribe_elapsed * 0.25 };
            Some(rest + NOTES_ESTIMATE_SEC)
        }
        _ => Some((NOTES_ESTIMATE_SEC - stage_elapsed).max(3.0)),
    }
}

/// Notes progress for long meetings: `total` parts are read, then one final write that takes
/// about as long as a part. Fraction and ETA from the observed time per step.
pub fn notes_progress(part: usize, total: usize, elapsed: f64, since_step: f64) -> (f32, Option<f64>) {
    let steps = (total + 1) as f64;
    let done = part.saturating_sub(1) as f64;
    let per = if done >= 1.0 { elapsed / (done + (since_step / (elapsed / done)).min(0.95)) } else { 0.0 };
    let within = if per > 0.0 { (since_step / per).min(0.95) } else { 0.0 };
    let f = ((done + within) / steps).min(0.97) as f32;
    let eta = (per > 0.0).then(|| (per * (steps - done) - since_step).max(3.0));
    (f, eta)
}

/// What [`process`] reports while it works.
pub enum Event<'a> {
    /// The meeting changed (status, audio path, transcript, notes): persist / show it.
    Meeting(&'a Meeting),
    Progress { stage: &'static str, fraction: f32, eta_sec: Option<f64>, part: Option<[usize; 2]> },
}

fn stage_name(s: Stage) -> &'static str {
    match s { Stage::Transcribing => "transcribing", Stage::Diarizing => "diarizing" }
}

fn set_status(data_dir: &Path, m: &mut Meeting, status: Status, on: &(dyn Fn(Event) + Sync)) {
    m.status = status;
    m.error = None;
    let _ = save_meeting(data_dir, m);
    on(Event::Meeting(m));
}

/// Transcribe (when there is no transcript yet), recognise speakers and write notes, saving the
/// meeting after every stage. Leaves the final status to the caller.
pub fn process(data_dir: &Path, settings: &Settings, env: &backend::EngineEnv, job: &JobOptions, m: &mut Meeting,
    cancel: &AtomicBool, on: &(dyn Fn(Event) + Sync)) -> Result<StageTimes, String> {
    let mut times = StageTimes::default();
    if m.transcript.is_none() {
        set_status(data_dir, m, Status::Transcribing, on);
        on(Event::Progress { stage: "transcribing", fraction: 0.0, eta_sec: None, part: None });
        // Dropped files are copied into the meeting folder first, so the meeting survives the
        // original being moved or deleted.
        let audio = Path::new(&m.audio_path).to_path_buf();
        if m.source.kind == SourceKind::File && !audio.starts_with(recap_core::meeting_dir(data_dir, &m.id)) {
            let copied = storage::import_audio(data_dir, &m.id, &audio)?;
            m.audio_path = copied.to_string_lossy().into_owned();
            let _ = save_meeting(data_dir, m);
        }
        let language = job.language.clone().unwrap_or_else(|| settings.language.clone());
        let opts = TranscribeOptions {
            model: settings.transcription_model.clone(),
            language: match language.as_str() { "auto" | "mixed" | "" => None, l => Some(l.to_string()) },
            mixed: language == "mixed",
            max_speakers: settings.max_speakers,
        };
        let t0 = Instant::now();
        // (current stage, when it started, seconds transcription took); the engine may report
        // from its own threads, so this is shared state, not cells.
        let track = Mutex::new((Stage::Transcribing, Instant::now(), 0.0f64));
        let snapshot = m.clone();
        let on_progress = |p: backend::Progress| {
            let (stage_start, transcribe_secs) = {
                let mut tr = track.lock().unwrap();
                if p.stage != tr.0 {
                    *tr = (p.stage, Instant::now(), t0.elapsed().as_secs_f64());
                    let mut s = snapshot.clone();
                    s.status = Status::Diarizing;
                    let _ = save_meeting(data_dir, &s);
                    on(Event::Meeting(&s));
                }
                (tr.1, tr.2)
            };
            let name = stage_name(p.stage);
            let te = if p.stage == Stage::Transcribing { t0.elapsed().as_secs_f64() } else { transcribe_secs };
            on(Event::Progress { stage: name, fraction: p.fraction, eta_sec: eta(name, p.fraction, stage_start.elapsed().as_secs_f64(), te), part: None });
        };
        let transcript = backend::transcribe(env, Path::new(&m.audio_path), &opts, &on_progress, cancel)?;
        let (stage, _, tsec) = *track.lock().unwrap();
        let total = t0.elapsed().as_secs_f64();
        (times.transcribe_sec, times.diarize_sec) = if stage == Stage::Diarizing { (tsec, total - tsec) } else { (total, 0.0) };
        m.transcript = Some(transcript);
        let _ = save_meeting(data_dir, m);
    }

    if cancel.load(Ordering::Relaxed) { return Err("cancelled".into()); }
    set_status(data_dir, m, Status::WritingNotes, on);
    let notes_start = Instant::now();
    // (part, total, when the current step started); (0, 0, _) = one request, time-based progress.
    let step = Arc::new(Mutex::new((0usize, 0usize, Instant::now())));
    let ticker_done = AtomicBool::new(false);
    let date = m.created_at.get(..10).unwrap_or_default().to_string();
    let transcript = m.transcript.clone().unwrap_or_default();
    let result = std::thread::scope(|sc| {
        // The model gives no percentage of its own: tick progress from parts and time, capped
        // short of done.
        sc.spawn(|| {
            while !ticker_done.load(Ordering::Relaxed) {
                let el = notes_start.elapsed().as_secs_f64();
                let (part, total, since) = *step.lock().unwrap();
                let ev = if total > 0 {
                    let (f, eta_sec) = notes_progress(part, total, el, since.elapsed().as_secs_f64());
                    Event::Progress { stage: "writing-notes", fraction: f, eta_sec, part: Some([part.min(total + 1), total]) }
                } else {
                    let f = (el / NOTES_ESTIMATE_SEC).min(0.95) as f32;
                    Event::Progress { stage: "writing-notes", fraction: f, eta_sec: eta("writing-notes", f, el, 0.0), part: None }
                };
                on(ev);
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
        });
        let on_step = |s: NotesStep| {
            let mut st = step.lock().unwrap();
            match s {
                NotesStep::Part { index, total } => *st = (index, total, Instant::now()),
                NotesStep::Writing if st.1 > 0 => *st = (st.1 + 1, st.1, Instant::now()),
                NotesStep::Writing => {}
            }
        };
        let r = backend::generate_notes(&transcript, &NotesRequest {
            provider: &settings.provider,
            model: settings.model.as_deref(),
            language: None,
            date: &date,
        }, &on_step, cancel);
        ticker_done.store(true, Ordering::Relaxed);
        r
    });
    let mut notes = result?;
    if let Some(t) = job.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        notes.title = t.to_string();
    }
    times.notes_sec = notes_start.elapsed().as_secs_f64();
    m.notes = Some(notes);
    on(Event::Progress { stage: "writing-notes", fraction: 1.0, eta_sec: Some(0.0), part: None });
    Ok(times)
}

/// Start (or restart) processing a meeting in the background.
pub fn spawn(app: AppHandle, m: Meeting) {
    spawn_with(app, m, JobOptions::default())
}

pub fn spawn_with(app: AppHandle, mut m: Meeting, job: JobOptions) {
    let state = app.state::<AppState>();
    let cancel = Arc::new(AtomicBool::new(false));
    state.jobs.lock().unwrap().insert(m.id.clone(), cancel.clone());
    let data_dir = state.data_dir();
    let settings = state.settings.lock().unwrap().clone();
    let env = state.engine_env();
    std::thread::spawn(move || {
        let id = m.id.clone();
        let on = |e: Event| match e {
            Event::Meeting(x) => { let _ = app.emit(events::MEETING, storage::summarize(x)); }
            Event::Progress { stage, fraction, eta_sec, part } => {
                let _ = app.emit(events::PROGRESS, ProgressEvent { meeting_id: id.clone(), stage, stage_fraction: fraction, eta_sec, part });
            }
        };
        let result = process(&data_dir, &settings, &env, &job, &mut m, &cancel, &on);
        app.state::<AppState>().jobs.lock().unwrap().remove(&m.id);
        let finish = |m: &mut Meeting, status: Status, error: Option<String>| {
            m.status = status;
            m.error = error;
            let _ = save_meeting(&data_dir, m);
            let _ = app.emit(events::MEETING, storage::summarize(m));
        };
        match result {
            Ok(_) => {
                finish(&mut m, Status::Ready, None);
                storage::write_notes_md(&data_dir, &m);
            }
            Err(_) if cancel.load(Ordering::Relaxed) => {
                // A dropped file still exists where it came from: forget the meeting.
                // A live recording exists only here: keep it so it can be processed later.
                if m.source.kind == SourceKind::File && m.transcript.is_none() {
                    let _ = storage::trash_meeting(&data_dir, &m.id);
                    let _ = app.emit(events::MEETING_REMOVED, m.id.clone());
                } else {
                    finish(&mut m, Status::Error, Some("cancelled".into()));
                }
            }
            Err(e) => finish(&mut m, Status::Error, Some(e)),
        }
        crate::tray::refresh(&app);
    });
}

#[cfg(test)]
mod tests {
    use super::eta;

    #[test]
    fn eta_waits_for_signal_then_extrapolates() {
        assert_eq!(eta("transcribing", 0.01, 0.5, 0.5), None);
        let e = eta("transcribing", 0.5, 60.0, 60.0).unwrap();
        // 60 s left of transcription + 30 s speakers + 30 s notes.
        assert!((e - 120.0).abs() < 1e-6);
        assert!(eta("writing-notes", 0.95, 80.0, 0.0).unwrap() >= 3.0);
    }

    #[test]
    fn notes_progress_by_parts() {
        use super::notes_progress;
        // first part: no rate yet
        let (f, e) = notes_progress(1, 4, 5.0, 5.0);
        assert!(f == 0.0 && e.is_none());
        // part 3 of 4 just started after 2 parts of 20 s each: 3 steps of 20 s left
        let (f, e) = notes_progress(3, 4, 40.0, 0.0);
        assert!((f - 0.4).abs() < 1e-6, "{f}");
        assert!((e.unwrap() - 60.0).abs() < 1e-6);
        // final write (part 5 = total + 1) stays short of done
        let (f, _) = notes_progress(5, 4, 100.0, 50.0);
        assert!(f < 1.0);
    }
}
