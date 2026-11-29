//! Read-only access to the Afterword data dir plus the transcribe inbox (see README.md).
use recap_ai::notes::{fmt_time, render_line, transcript_lines};
use recap_core::{list_meetings, load_meeting, meeting_dir, Meeting};
use serde::Serialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const APP_ID: &str = "app.afterword.desktop";
/// Must match the app's `storage::AUDIO_EXTENSIONS`.
pub const AUDIO_EXTENSIONS: &[&str] = &["m4a", "mp3", "wav", "mp4", "mov", "webm", "ogg", "opus"];

/// Platform app dir (data and config are the same folder on Windows and macOS).
fn app_dirs() -> (Option<PathBuf>, Option<PathBuf>) {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        let d = env("APPDATA").map(|p| p.join(APP_ID));
        (d.clone(), d)
    } else if cfg!(target_os = "macos") {
        let d = env("HOME").map(|h| h.join("Library/Application Support").join(APP_ID));
        (d.clone(), d)
    } else {
        let data = env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share"))).map(|p| p.join(APP_ID));
        let cfg = env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config"))).map(|p| p.join(APP_ID));
        (data, cfg)
    }
}

/// Data dir: `AFTERWORD_DATA_DIR` (or the older `RECAP_DATA_DIR`), else the app's `storageDir` setting (settings.json in the app
/// config dir), else the app data dir.
pub fn data_dir() -> PathBuf {
    for k in ["AFTERWORD_DATA_DIR", "RECAP_DATA_DIR"] {
        if let Some(d) = std::env::var_os(k).filter(|v| !v.is_empty()) { return PathBuf::from(d); }
    }
    let (data, cfg) = app_dirs();
    if let Some(cfg) = cfg {
        if let Ok(b) = std::fs::read(cfg.join("settings.json")) {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&b) {
                if let Some(s) = v["storageDir"].as_str().filter(|s| !s.trim().is_empty()) { return PathBuf::from(s); }
            }
        }
    }
    data.unwrap_or_else(|| PathBuf::from(APP_ID))
}

pub fn valid_id(id: &str) -> Result<&str, String> {
    let id = id.trim();
    if id.is_empty() || id.len() > 128 || id.starts_with('.') || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err(format!("invalid meeting id: {id:?}"));
    }
    Ok(id)
}

fn load(dir: &Path, id: &str) -> Result<Meeting, String> {
    let id = valid_id(id)?;
    load_meeting(dir, id).map_err(|_| format!("no meeting with id {id:?} (use list_meetings)"))
}

fn status_str(m: &Meeting) -> String {
    serde_json::to_value(&m.status).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn title_of(m: &Meeting) -> String {
    if let Some(t) = m.notes.as_ref().map(|n| n.title.trim()).filter(|t| !t.is_empty()) { return t.to_string(); }
    m.source.path.as_deref().or(Some(m.audio_path.as_str())).and_then(|p| Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()))
        .filter(|s| !s.is_empty()).unwrap_or_else(|| "Untitled meeting".into())
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MeetingRow {
    pub id: String,
    pub title: String,
    pub date: String,
    pub duration_sec: Option<f64>,
    pub duration: Option<String>,
    pub status: String,
    pub language: Option<String>,
    pub has_notes: bool,
    pub open_action_items: usize,
}

pub fn list(dir: &Path, limit: Option<usize>) -> Vec<MeetingRow> {
    list_meetings(dir).into_iter().take(limit.unwrap_or(usize::MAX)).map(|m| MeetingRow {
        title: title_of(&m),
        date: m.created_at.clone(),
        duration_sec: m.transcript.as_ref().map(|t| t.duration_sec),
        duration: m.transcript.as_ref().map(|t| fmt_time(t.duration_sec)),
        status: status_str(&m),
        language: m.transcript.as_ref().map(|t| t.language.clone()),
        has_notes: m.notes.is_some(),
        open_action_items: m.notes.as_ref().map(|n| n.action_items.iter().filter(|a| !a.done).count()).unwrap_or(0),
        id: m.id,
    }).collect()
}

/// Notes as Markdown (from meeting.json; falls back to notes.md written by the app).
pub fn notes_markdown(dir: &Path, id: &str) -> Result<String, String> {
    let m = load(dir, id)?;
    if let Some(n) = &m.notes {
        return Ok(format!("<!-- meeting {} · status {} -->\n{}", m.id, status_str(&m), recap_ai::notes_to_markdown(n)));
    }
    if let Ok(md) = std::fs::read_to_string(meeting_dir(dir, &m.id).join("notes.md")) { return Ok(md); }
    Err(format!("meeting {:?} has no notes yet (status: {})", m.id, status_str(&m)))
}

/// Transcript as "[mm:ss] Speaker: text" lines with a header, or the raw Transcript JSON.
pub fn transcript(dir: &Path, id: &str, as_json: bool) -> Result<String, String> {
    let m = load(dir, id)?;
    let t = m.transcript.as_ref().ok_or_else(|| format!("meeting {:?} has no transcript yet (status: {})", m.id, status_str(&m)))?;
    if as_json { return serde_json::to_string_pretty(t).map_err(|e| e.to_string()); }
    let mut names: Vec<String> = vec![];
    for s in &t.segments {
        let n = recap_ai::notes::speaker_name(t, &s.speaker);
        if !names.contains(&n) { names.push(n); }
    }
    let body: Vec<String> = transcript_lines(t).iter().map(render_line).collect();
    Ok(format!("# {}\nMeeting {} · {} · language {} · duration {} · speakers: {}\n\n{}\n",
        title_of(&m), m.id, m.created_at, t.language, fmt_time(t.duration_sec), names.join(", "), body.join("\n")))
}

/// Lowercase and strip diacritics (Central/Western European letters) for matching.
pub fn fold(s: &str) -> String {
    s.chars().flat_map(|c| c.to_lowercase()).map(|c| match c {
        'á' | 'ä' | 'à' | 'â' | 'ã' | 'å' | 'ą' => 'a', 'č' | 'ć' | 'ç' => 'c', 'ď' => 'd',
        'é' | 'ě' | 'ë' | 'è' | 'ê' | 'ę' => 'e', 'í' | 'ï' | 'ì' | 'î' => 'i', 'ĺ' | 'ľ' | 'ł' => 'l',
        'ň' | 'ń' | 'ñ' => 'n', 'ó' | 'ô' | 'ö' | 'ò' | 'õ' | 'ő' | 'ø' => 'o', 'ŕ' | 'ř' => 'r',
        'š' | 'ś' | 'ß' => 's', 'ť' => 't', 'ú' | 'ů' | 'ü' | 'ù' | 'û' | 'ű' => 'u', 'ý' | 'ÿ' => 'y',
        'ž' | 'ź' | 'ż' => 'z', other => other,
    }).collect()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit { pub id: String, pub title: String, pub date: String, pub score: usize, pub matches: Vec<String> }

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}

/// Crude stem so inflected forms match (Slovak "zálohová faktúra" ~ "zálohovú faktúru"):
/// words longer than 5 letters lose up to 2 trailing letters (never below 4).
fn stem(t: &str) -> String {
    let n = t.chars().count();
    if n > 5 { t.chars().take((n - 2).max(4)).collect() } else { t.to_string() }
}

/// Simple full-text search over notes and transcripts (case-, accent- and ending-insensitive).
/// Meetings containing every term rank first; if none do, meetings containing any term.
pub fn search(dir: &Path, query: &str, limit: usize) -> Vec<Hit> {
    let terms: Vec<String> = fold(query).split(|c: char| !c.is_alphanumeric()).filter(|t| t.chars().count() >= 2).map(stem).collect();
    if terms.is_empty() { return vec![]; }
    let mut hits: Vec<(bool, Hit)> = vec![];
    for m in list_meetings(dir) {
        let mut docs: Vec<(String, String, usize)> = vec![]; // (label, text, weight)
        if let Some(n) = &m.notes {
            docs.push(("Title".into(), n.title.clone(), 3));
            docs.push(("Summary".into(), n.summary.clone(), 2));
            for (label, v) in [("Key point", &n.key_points), ("Decision", &n.decisions), ("Open question", &n.open_questions)] {
                for x in v { docs.push((label.into(), x.clone(), 2)); }
            }
            for a in &n.action_items {
                let owner = a.owner.as_deref().map(|o| format!(" ({o})")).unwrap_or_default();
                docs.push(("Action item".into(), format!("{}{owner}", a.text), 2));
            }
        }
        if let Some(t) = &m.transcript {
            for l in transcript_lines(t) { docs.push((format!("[{}]", fmt_time(l.start)), format!("{}: {}", l.speaker, l.text), 1)); }
        }
        let mut found = vec![false; terms.len()];
        let mut scored: Vec<(usize, String)> = vec![];
        for (label, text, w) in &docs {
            let f = fold(text);
            let k = terms.iter().enumerate().filter(|(i, t)| { let hit = f.contains(t.as_str()); if hit { found[*i] = true; } hit }).count();
            if k > 0 { scored.push((k * w, format!("{label} {}", clip(text, 220)))); }
        }
        if scored.is_empty() { continue; }
        let score: usize = scored.iter().map(|s| s.0).sum();
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        hits.push((found.iter().all(|x| *x), Hit { title: title_of(&m), date: m.created_at.clone(), id: m.id.clone(), score,
            matches: scored.into_iter().take(4).map(|s| s.1).collect() }));
    }
    let any_all = hits.iter().any(|h| h.0);
    let mut out: Vec<Hit> = hits.into_iter().filter(|h| !any_all || h.0).map(|h| h.1).collect();
    out.sort_by(|a, b| b.score.cmp(&a.score).then(b.date.cmp(&a.date)));
    out.truncate(limit);
    out
}

// ---------------------------------------------------------------- inbox

fn civil(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, (rem / 3600) as u32, ((rem % 3600) / 60) as u32, (rem % 60) as u32)
}

/// (request id, expected meeting id in the app's format YYYY-MM-DD-HHMM-xxxx, RFC 3339 now)
fn new_ids() -> (String, String, String) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let (y, mo, d, h, mi, s) = civil(now.as_secs() as i64);
    let rnd = (now.subsec_nanos() >> 8) & 0xffff;
    (format!("mcp-{}-{rnd:04x}", now.as_millis()),
     format!("{y:04}-{mo:02}-{d:02}-{h:02}{mi:02}-{rnd:04x}"),
     format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z"))
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Queued { pub request_id: String, pub request_file: String, pub expected_meeting_id: String }

/// Write `<data_dir>/inbox/<request-id>.json` atomically (tmp file + rename).
pub fn enqueue(dir: &Path, path: &str, language: Option<&str>, title: Option<&str>) -> Result<Queued, String> {
    let p = Path::new(path.trim());
    if !p.is_absolute() { return Err(format!("path must be absolute: {path:?}")); }
    if !p.is_file() { return Err(format!("file not found: {}", p.display())); }
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if !AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("unsupported format .{ext}; supported: {}", AUDIO_EXTENSIONS.join(", ")));
    }
    let abs = std::fs::canonicalize(p).map(|c| {
        let s = c.to_string_lossy().into_owned();
        s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s) // Windows verbatim prefix
    }).unwrap_or_else(|_| p.to_string_lossy().into_owned());
    let inbox = dir.join("inbox");
    std::fs::create_dir_all(&inbox).map_err(|e| format!("cannot create {}: {e}", inbox.display()))?;
    let (rid, mid, at) = new_ids();
    let mut body = json!({"path": abs, "meetingId": mid, "requestedAt": at, "source": "afterword-mcp"});
    if let Some(l) = language.filter(|l| !l.trim().is_empty()) { body["language"] = json!(l.trim()); }
    if let Some(t) = title.filter(|t| !t.trim().is_empty()) { body["title"] = json!(t.trim()); }
    let file = inbox.join(format!("{rid}.json"));
    let tmp = inbox.join(format!("{rid}.json.tmp"));
    std::fs::write(&tmp, serde_json::to_vec_pretty(&body).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
    Ok(Queued { request_id: rid, request_file: file.to_string_lossy().into_owned(), expected_meeting_id: mid })
}

/// The app's answer to a request, if it has answered: `Ok(meeting id)` or `Err(reason)`.
pub fn answer(dir: &Path, request_id: &str) -> Option<Result<String, String>> {
    let inbox = dir.join("inbox");
    let read = |suffix: &str| std::fs::read(inbox.join(format!("{request_id}.{suffix}.json"))).ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    if let Some(v) = read("accepted") { return Some(v["meetingId"].as_str().map(str::to_string).ok_or_else(|| "accepted without meetingId".to_string())); }
    if let Some(v) = read("rejected") { return Some(Err(v["error"].as_str().unwrap_or("rejected by the app").to_string())); }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use recap_core::*;

    fn fixture_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("recap-mcp-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut t = Transcript { language: "sk".into(), duration_sec: 125.0, segments: vec![], speakers: Default::default() };
        t.speakers.insert("S1".into(), "Marek".into());
        t.segments.push(Segment { id: "1".into(), speaker: "S1".into(), start: 61.0, end: 65.0, text: "Cena bude 7 900 eur, platba zálohou.".into(), words: None, language: None });
        t.segments.push(Segment { id: "2".into(), speaker: "S2".into(), start: 70.0, end: 75.0, text: "Dobre, súhlasím.".into(), words: None, language: None });
        let notes = Notes { title: "Rezervačný systém".into(), date: "2026-11-26".into(), participants: vec!["Marek".into(), "S2".into()],
            summary: "Dohodli sa na cene.".into(), decisions: vec!["Cena je 7 900 €.".into()],
            action_items: vec![ActionItem { id: "a1".into(), text: "Poslať zmluvu".into(), owner: Some("Marek".into()), due: Some("do pondelka".into()), done: false }],
            language: "sk".into(), model: "qwen3.5:9b".into(), ..Default::default() };
        save_meeting(&dir, &Meeting { id: "2026-11-26-1000-ab12".into(), created_at: "2026-11-26T10:00:00Z".into(),
            source: Source { kind: SourceKind::File, path: Some("C:/rec/klient.m4a".into()) }, audio_path: "audio.m4a".into(),
            transcript: Some(t), notes: Some(notes), chat: vec![], status: Status::Ready, error: None }).unwrap();
        save_meeting(&dir, &Meeting { id: "2026-11-27-0900-cd34".into(), created_at: "2026-11-27T09:00:00Z".into(),
            source: Source { kind: SourceKind::Live, path: None }, audio_path: "audio.wav".into(),
            transcript: None, notes: None, chat: vec![], status: Status::Transcribing, error: None }).unwrap();
        dir
    }

    #[test]
    fn lists_newest_first() {
        let d = fixture_dir("list");
        let l = list(&d, None);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].id, "2026-11-27-0900-cd34");
        assert_eq!(l[0].status, "transcribing");
        assert_eq!(l[0].title, "audio");
        assert_eq!(l[1].title, "Rezervačný systém");
        assert_eq!(l[1].duration.as_deref(), Some("02:05"));
        assert_eq!(l[1].open_action_items, 1);
        assert_eq!(list(&d, Some(1)).len(), 1);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn notes_and_transcript() {
        let d = fixture_dir("read");
        let md = notes_markdown(&d, "2026-11-26-1000-ab12").unwrap();
        assert!(md.contains("# Rezervačný systém") && md.contains("- [ ] Poslať zmluvu — Zodpovedá: Marek, Termín: do pondelka"));
        assert!(notes_markdown(&d, "2026-11-27-0900-cd34").unwrap_err().contains("no notes yet"));
        assert!(notes_markdown(&d, "../etc").unwrap_err().contains("invalid"));
        assert!(notes_markdown(&d, "nope").unwrap_err().contains("no meeting"));
        let t = transcript(&d, "2026-11-26-1000-ab12", false).unwrap();
        assert!(t.contains("[01:01] Marek: Cena bude 7 900 eur") && t.contains("[01:10] S2: Dobre"));
        assert!(transcript(&d, "2026-11-26-1000-ab12", true).unwrap().contains("\"durationSec\""));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn search_is_diacritics_insensitive() {
        let d = fixture_dir("search");
        let h = search(&d, "suhlasim", 10);
        assert_eq!(h.len(), 1);
        assert!(h[0].matches[0].starts_with("[01:10] S2: Dobre, súhlasím."));
        assert_eq!(search(&d, "zmluva", 10).len(), 1, "inflected form");
        let h = search(&d, "CENA zmluvu", 10);
        assert_eq!(h[0].id, "2026-11-26-1000-ab12");
        assert!(search(&d, "xyzzy", 10).is_empty());
        assert!(search(&d, " ", 10).is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn inbox_request_and_answers() {
        let d = fixture_dir("inbox");
        let audio = d.join("call.m4a");
        std::fs::write(&audio, b"x").unwrap();
        assert!(enqueue(&d, "relative.m4a", None, None).unwrap_err().contains("absolute"));
        assert!(enqueue(&d, &d.join("missing.m4a").to_string_lossy(), None, None).unwrap_err().contains("not found"));
        std::fs::write(d.join("notes.txt"), b"x").unwrap();
        assert!(enqueue(&d, &d.join("notes.txt").to_string_lossy(), None, None).unwrap_err().contains("unsupported"));
        let q = enqueue(&d, &audio.to_string_lossy(), Some("sk"), Some("Klient")).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&q.request_file).unwrap()).unwrap();
        assert!(v["path"].as_str().unwrap().ends_with("call.m4a"));
        assert!(!v["path"].as_str().unwrap().starts_with(r"\\?\"));
        assert_eq!(v["meetingId"], q.expected_meeting_id.as_str());
        assert_eq!(v["language"], "sk");
        assert!(!std::fs::read_dir(d.join("inbox")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".tmp")));
        assert_eq!(q.expected_meeting_id.len(), "2026-11-29-2141-0a1b".len());
        assert_eq!(answer(&d, &q.request_id), None);
        std::fs::write(d.join("inbox").join(format!("{}.accepted.json", q.request_id)), br#"{"path":"x","meetingId":"2026-11-29-2141-0a1b"}"#).unwrap();
        assert_eq!(answer(&d, &q.request_id), Some(Ok("2026-11-29-2141-0a1b".into())));
        std::fs::write(d.join("inbox").join("r2.rejected.json"), br#"{"path":"x","error":"nope"}"#).unwrap();
        assert_eq!(answer(&d, "r2"), Some(Err("nope".into())));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil(1_795_990_000), (2026, 11, 29, 22, 6, 40));
    }
}
