//! Meeting folders on disk, on top of recap-core: new ids, audio import, summaries for the
//! recent list and the notes.md written next to meeting.json.
use recap_core::{meeting_dir, meetings_dir, Meeting, Source, SourceKind, Status};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const AUDIO_EXTENSIONS: &[&str] = &["m4a", "mp3", "wav", "mp4", "mov", "webm", "ogg", "opus"];

/// What the recent list and the tray need, without shipping whole transcripts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingSummary {
    pub id: String,
    pub created_at: String,
    pub title: Option<String>,
    pub duration_sec: Option<f64>,
    pub speaker_count: usize,
    pub open_actions: usize,
    pub source_kind: SourceKind,
    pub source_name: Option<String>,
    pub status: Status,
    pub error: Option<String>,
}

pub fn summarize(m: &Meeting) -> MeetingSummary {
    MeetingSummary {
        id: m.id.clone(),
        created_at: m.created_at.clone(),
        title: m.notes.as_ref().map(|n| n.title.clone()).filter(|t| !t.is_empty()),
        duration_sec: m.transcript.as_ref().map(|t| t.duration_sec),
        speaker_count: m.transcript.as_ref().map(|t| t.speakers.len()).unwrap_or(0),
        open_actions: m.notes.as_ref().map(|n| n.action_items.iter().filter(|a| !a.done).count()).unwrap_or(0),
        source_kind: m.source.kind.clone(),
        source_name: m.source.path.as_deref().and_then(|p| Path::new(p).file_name()).map(|f| f.to_string_lossy().into_owned()),
        status: m.status.clone(),
        error: m.error.clone(),
    }
}

pub fn is_supported(path: &Path) -> bool {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.as_str()))
}

/// UTC timestamp as RFC 3339 without pulling in a date crate.
pub fn now_rfc3339() -> String {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (y, mo, d, h, mi, s) = civil(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

fn civil(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Howard Hinnant's days-to-civil.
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

/// Folder-safe, sortable id: 2026-11-29-2141-<4 hex>.
pub fn new_id() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let (y, mo, d, h, mi, _) = civil(now.as_secs() as i64);
    format!("{y:04}-{mo:02}-{d:02}-{h:02}{mi:02}-{:04x}", (now.subsec_nanos() >> 8) & 0xffff)
}

pub fn new_meeting(kind: SourceKind, source_path: Option<String>, audio_path: String, status: Status) -> Meeting {
    Meeting {
        id: new_id(),
        created_at: now_rfc3339(),
        source: Source { kind, path: source_path },
        audio_path,
        transcript: None,
        notes: None,
        chat: vec![],
        status,
        error: None,
    }
}

/// Copy an imported recording into the meeting folder as audio.<ext>; returns the new path.
pub fn import_audio(data_dir: &Path, id: &str, src: &Path) -> Result<PathBuf, String> {
    let dir = meeting_dir(data_dir, id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ext = src.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_else(|| "bin".into());
    let dst = dir.join(format!("audio.{ext}"));
    std::fs::copy(src, &dst).map_err(|e| format!("Could not copy the recording: {e}"))?;
    Ok(dst)
}

/// Absolute audio path for a meeting (audio_path may be relative to the meeting folder).
pub fn audio_abs(data_dir: &Path, m: &Meeting) -> PathBuf {
    let p = Path::new(&m.audio_path);
    if p.is_absolute() { p.to_path_buf() } else { meeting_dir(data_dir, &m.id).join(p) }
}

/// Deleted meetings move to <data_dir>/trash so nothing is lost by a misclick.
pub fn trash_meeting(data_dir: &Path, id: &str) -> Result<(), String> {
    let src = meeting_dir(data_dir, id);
    let trash = data_dir.join("trash");
    std::fs::create_dir_all(&trash).map_err(|e| e.to_string())?;
    std::fs::rename(&src, trash.join(id)).map_err(|e| e.to_string())
}

pub fn ensure_dirs(data_dir: &Path) {
    let _ = std::fs::create_dir_all(meetings_dir(data_dir));
    let _ = std::fs::create_dir_all(data_dir.join("inbox"));
}

/// notes.md next to meeting.json, written by recap-ai's renderer (the same Markdown the export
/// and recap-mcp's `get_notes` produce). The preview backend (no `ai` feature) writes none.
pub fn write_notes_md(data_dir: &Path, m: &Meeting) {
    #[cfg(feature = "ai")]
    if let Some(n) = &m.notes {
        let _ = std::fs::write(meeting_dir(data_dir, &m.id).join("notes.md"), crate::backend::notes_markdown(n));
    }
    #[cfg(not(feature = "ai"))]
    let _ = (data_dir, m);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rfc3339_epoch_and_leap_day() {
        assert_eq!(civil(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(civil(1_709_164_800), (2024, 2, 29, 0, 0, 0));
    }
    #[test]
    fn supported_extensions() {
        assert!(is_supported(Path::new("a/b/Call.M4A")));
        assert!(is_supported(Path::new("x.opus")));
        assert!(!is_supported(Path::new("notes.txt")));
    }
}
