//! Shared types and on-disk storage for Recap. Mirrors src/types.ts (camelCase JSON).
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Word { pub text: String, pub start: f64, pub end: f64 }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub id: String, pub speaker: String, pub start: f64, pub end: f64, pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub words: Option<Vec<Word>>,
    /// Whisper language code of this segment (mixed-language meetings); None = `Transcript::language`.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub language: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    pub language: String, pub duration_sec: f64, pub segments: Vec<Segment>,
    /// speaker id -> display name
    #[serde(default)] pub speakers: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ActionItem {
    pub id: String, pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub due: Option<String>,
    #[serde(default)] pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Notes {
    pub title: String, pub date: String, pub participants: Vec<String>,
    pub summary: String, pub key_points: Vec<String>, pub decisions: Vec<String>,
    pub action_items: Vec<ActionItem>, pub open_questions: Vec<String>,
    pub language: String, pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChatMessage { pub role: String, pub content: String, pub at: String }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind { File, Live }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Source { pub kind: SourceKind, #[serde(default, skip_serializing_if = "Option::is_none")] pub path: Option<String> }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Status { Recording, Transcribing, Diarizing, WritingNotes, Ready, Error }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Meeting {
    pub id: String, pub created_at: String, pub source: Source, pub audio_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub transcript: Option<Transcript>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub notes: Option<Notes>,
    #[serde(default)] pub chat: Vec<ChatMessage>,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub error: Option<String>,
}

/// Root folder for all meetings: <data_dir>/meetings. The app passes its data dir;
/// recap-mcp uses RECAP_DATA_DIR or the same default the app uses.
pub fn meetings_dir(data_dir: &Path) -> PathBuf { data_dir.join("meetings") }
pub fn meeting_dir(data_dir: &Path, id: &str) -> PathBuf { meetings_dir(data_dir).join(id) }

pub fn save_meeting(data_dir: &Path, m: &Meeting) -> std::io::Result<()> {
    let dir = meeting_dir(data_dir, &m.id);
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join("meeting.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(m).map_err(std::io::Error::other)?)?;
    std::fs::rename(tmp, dir.join("meeting.json"))
}

pub fn load_meeting(data_dir: &Path, id: &str) -> std::io::Result<Meeting> {
    let b = std::fs::read(meeting_dir(data_dir, id).join("meeting.json"))?;
    serde_json::from_slice(&b).map_err(std::io::Error::other)
}

/// All meetings, newest first. Unreadable folders are skipped.
pub fn list_meetings(data_dir: &Path) -> Vec<Meeting> {
    let mut out: Vec<Meeting> = std::fs::read_dir(meetings_dir(data_dir)).into_iter().flatten().flatten()
        .filter_map(|e| load_meeting(data_dir, &e.file_name().to_string_lossy()).ok()).collect();
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_camel_case() {
        let dir = std::env::temp_dir().join(format!("recap-core-test-{}", std::process::id()));
        let m = Meeting { id: "m1".into(), created_at: "2026-11-29T21:00:00Z".into(),
            source: Source { kind: SourceKind::File, path: Some("a.m4a".into()) }, audio_path: "a.m4a".into(),
            transcript: None, notes: Some(Notes { title: "T".into(), ..Default::default() }), chat: vec![],
            status: Status::WritingNotes, error: None };
        save_meeting(&dir, &m).unwrap();
        let raw = std::fs::read_to_string(meeting_dir(&dir, "m1").join("meeting.json")).unwrap();
        assert!(raw.contains("\"createdAt\"") && raw.contains("\"writing-notes\"") && raw.contains("\"keyPoints\""));
        assert_eq!(load_meeting(&dir, "m1").unwrap(), m);
        assert_eq!(list_meetings(&dir).len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
