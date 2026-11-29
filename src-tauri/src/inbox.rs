//! <data_dir>/inbox/: recap-mcp drops transcribe requests here; the running app picks them up.
//! Full contract: crates/recap-mcp/README.md ("Inbox contract").
//!
//! Request `<request-id>.json` = {"path", "meetingId", "language"?, "title"?, "requestedAt", "source"}
//! (written as `.json.tmp` then renamed; `.tmp` files are never read). Each request is answered
//! once and replaced by `<request-id>.accepted.json` {"path", "meetingId"} or
//! `<request-id>.rejected.json` {"path", "error"}. Answers older than a day are removed.
use crate::pipeline::{self, JobOptions};
use crate::{storage, AppState};
use recap_core::{meeting_dir, save_meeting, SourceKind, Status};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub path: String,
    #[serde(default)]
    pub meeting_id: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

/// A request file: `*.json` that is not an answer (`*.tmp` never matches).
pub fn is_request(name: &str) -> bool {
    name.ends_with(".json") && !name.ends_with(".accepted.json") && !name.ends_with(".rejected.json")
}

fn is_answer(name: &str) -> bool {
    name.ends_with(".accepted.json") || name.ends_with(".rejected.json")
}

/// recap-mcp's ids follow `storage::new_id` (YYYY-MM-DD-HHMM-xxxx); anything else is ignored and
/// the app assigns its own. Same rule as recap-mcp: no traversal, no leading dot.
pub fn valid_meeting_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && !id.starts_with('.') && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Whisper language code ("sk", "en", "auto", "mixed"); anything odd is ignored.
fn valid_language(l: &str) -> bool {
    (2..=8).contains(&l.len()) && l.chars().all(|c| c.is_ascii_alphabetic() || c == '-')
}

pub enum Outcome {
    Accepted { meeting_id: String, job: JobOptions, meeting: Box<recap_core::Meeting> },
    Rejected(String),
}

/// Validate a request and create its meeting (status transcribing). Pure apart from the data dir.
pub fn accept(data_dir: &Path, bytes: &[u8]) -> (String, Outcome) {
    let req: Request = match serde_json::from_slice(bytes) {
        Ok(r) => r,
        Err(e) => return (String::new(), Outcome::Rejected(format!("invalid request: {e}"))),
    };
    let src = Path::new(&req.path);
    if !src.is_absolute() || !src.is_file() {
        return (req.path, Outcome::Rejected("file not found (the path must be absolute)".into()));
    }
    if !storage::is_supported(src) {
        return (req.path, Outcome::Rejected(format!("not a supported audio/video format (use one of: {})", storage::AUDIO_EXTENSIONS.join(", "))));
    }
    let mut m = storage::new_meeting(SourceKind::File, Some(req.path.clone()), req.path.clone(), Status::Transcribing);
    // Honour the id recap-mcp already returned when it is well-formed and still free.
    if let Some(id) = req.meeting_id.as_deref().filter(|id| valid_meeting_id(id)) {
        if !meeting_dir(data_dir, id).exists() {
            m.id = id.to_string();
        }
    }
    if let Err(e) = save_meeting(data_dir, &m) {
        return (req.path, Outcome::Rejected(format!("could not create the meeting: {e}")));
    }
    let job = JobOptions {
        language: req.language.map(|l| l.trim().to_ascii_lowercase()).filter(|l| valid_language(l)),
        title: req.title.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()),
    };
    (req.path, Outcome::Accepted { meeting_id: m.id.clone(), job, meeting: Box::new(m) })
}

/// Write the answer next to the request (atomically) and remove the request.
pub fn answer(dir: &Path, req: &Path, body: &Value, suffix: &str) {
    let name = req.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = name.strip_suffix(".json").unwrap_or(&name);
    let out: PathBuf = dir.join(format!("{stem}.{suffix}.json"));
    let tmp = dir.join(format!("{stem}.{suffix}.json.tmp"));
    if std::fs::write(&tmp, serde_json::to_vec_pretty(body).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&tmp, &out);
    }
    let _ = std::fs::remove_file(req);
}

/// Handle one request file; returns the accepted meeting and its options for the pipeline.
pub fn handle_file(data_dir: &Path, dir: &Path, req_path: &Path) -> Option<(recap_core::Meeting, JobOptions)> {
    let bytes = std::fs::read(req_path).ok()?;
    match accept(data_dir, &bytes) {
        (path, Outcome::Rejected(error)) => {
            answer(dir, req_path, &json!({ "path": path, "error": error }), "rejected");
            None
        }
        (path, Outcome::Accepted { meeting_id, job, meeting }) => {
            answer(dir, req_path, &json!({ "path": path, "meetingId": meeting_id }), "accepted");
            Some((*meeting, job))
        }
    }
}

fn sweep_old_answers(dir: &Path) {
    let day = Duration::from_secs(24 * 3600);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let old = e.metadata().and_then(|m| m.modified()).ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|age| age > day);
        if is_answer(&name) && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub fn spawn_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut ticks = 0u32;
        loop {
            let data_dir = app.state::<AppState>().data_dir();
            let dir = data_dir.join("inbox");
            let mut names: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten()
                .map(|e| e.path())
                .filter(|p| p.file_name().is_some_and(|n| is_request(&n.to_string_lossy())))
                .collect();
            names.sort();
            for p in names {
                if let Some((m, job)) = handle_file(&data_dir, &dir, &p) {
                    let _ = app.emit(crate::events::MEETING, storage::summarize(&m));
                    pipeline::spawn_with(app.clone(), m, job);
                    crate::tray::refresh(&app);
                }
            }
            if ticks % 1800 == 0 { sweep_old_answers(&dir); } // hourly
            ticks = ticks.wrapping_add(1);
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("recap-inbox-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("inbox")).unwrap();
        d
    }

    #[test]
    fn request_names() {
        assert!(is_request("mcp-1-ab12.json"));
        assert!(!is_request("mcp-1-ab12.json.tmp"));
        assert!(!is_request("mcp-1-ab12.accepted.json"));
        assert!(!is_request("mcp-1-ab12.rejected.json"));
        assert!(valid_meeting_id("2026-11-29-2224-2624"));
        assert!(!valid_meeting_id("../x") && !valid_meeting_id(".hidden") && !valid_meeting_id("a/b"));
    }

    #[test]
    fn accepts_with_meeting_id_language_and_title() {
        let data = tmp("ok");
        let audio = data.join("call.m4a");
        std::fs::write(&audio, b"x").unwrap();
        let req = data.join("inbox").join("mcp-1-ab12.json");
        let body = json!({"path": audio.to_string_lossy(), "meetingId": "2026-11-29-2224-2624", "language": "SK", "title": " Client call ", "requestedAt": "2026-11-29T22:24:38Z", "source": "recap-mcp"});
        std::fs::write(&req, body.to_string()).unwrap();
        let (m, job) = handle_file(&data, &data.join("inbox"), &req).expect("accepted");
        assert_eq!(m.id, "2026-11-29-2224-2624");
        assert_eq!(job.language.as_deref(), Some("sk"));
        assert_eq!(job.title.as_deref(), Some("Client call"));
        assert!(!req.exists());
        let ans: Value = serde_json::from_slice(&std::fs::read(data.join("inbox").join("mcp-1-ab12.accepted.json")).unwrap()).unwrap();
        assert_eq!(ans["meetingId"], "2026-11-29-2224-2624");
        assert_eq!(ans["path"], audio.to_string_lossy().as_ref());
        assert!(recap_core::load_meeting(&data, "2026-11-29-2224-2624").is_ok());
        // the same id again is taken: the app assigns its own
        std::fs::write(&req, body.to_string()).unwrap();
        let (m2, _) = handle_file(&data, &data.join("inbox"), &req).unwrap();
        assert_ne!(m2.id, "2026-11-29-2224-2624");
        let _ = std::fs::remove_dir_all(data);
    }

    #[test]
    fn rejects_missing_and_unsupported_files() {
        let data = tmp("bad");
        let inbox = data.join("inbox");
        let req = inbox.join("mcp-2-cd34.json");
        std::fs::write(&req, json!({"path": data.join("nope.m4a").to_string_lossy()}).to_string()).unwrap();
        assert!(handle_file(&data, &inbox, &req).is_none());
        let ans: Value = serde_json::from_slice(&std::fs::read(inbox.join("mcp-2-cd34.rejected.json")).unwrap()).unwrap();
        assert!(ans["error"].as_str().unwrap().contains("not found"));
        let txt = data.join("notes.txt");
        std::fs::write(&txt, b"x").unwrap();
        std::fs::write(&req, json!({"path": txt.to_string_lossy()}).to_string()).unwrap();
        assert!(handle_file(&data, &inbox, &req).is_none());
        std::fs::write(&req, b"{not json").unwrap();
        assert!(handle_file(&data, &inbox, &req).is_none());
        assert!(!req.exists());
        let _ = std::fs::remove_dir_all(data);
    }
}
