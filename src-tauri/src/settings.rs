//! App settings: one small JSON file in the app config dir. API keys are never stored here
//! (they go to the OS keychain through the backend).
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_SHORTCUT: &str = "CommandOrControl+Shift+R";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// whisper model id: "large-v3-turbo" (default, multilingual), "small", "base".
    pub transcription_model: String,
    /// "auto", "mixed", or a whisper language code ("sk", "en", ...).
    pub language: String,
    /// Provider id for notes and chat: "ollama", "anthropic", "openai", "gemini", "openrouter".
    pub provider: String,
    /// Model id within the provider; None = the provider's recommended default.
    pub model: Option<String>,
    /// None = the app data dir.
    pub storage_dir: Option<String>,
    /// "system", "en", "sk", "cs", "de".
    pub ui_language: String,
    /// Global start/stop shortcut (Tauri accelerator syntax).
    pub shortcut: String,
    /// Microphone device id; None = system default.
    pub input_device: Option<String>,
    /// Record the computer's audio (other participants) together with the microphone.
    pub capture_system_audio: bool,
    /// The one-time recording consent note has been acknowledged.
    pub consent_acknowledged: bool,
    /// Upper bound on speakers for diarization; None = decided by the clustering threshold.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_speakers: Option<usize>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            transcription_model: "large-v3-turbo".into(),
            language: "auto".into(),
            provider: "ollama".into(),
            model: None,
            storage_dir: None,
            ui_language: "system".into(),
            shortcut: DEFAULT_SHORTCUT.into(),
            input_device: None,
            capture_system_audio: true,
            consent_acknowledged: false,
            max_speakers: None,
        }
    }
}

pub fn path(config_dir: &Path) -> PathBuf {
    config_dir.join("settings.json")
}

pub fn load(config_dir: &Path) -> Settings {
    std::fs::read(path(config_dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save(config_dir: &Path, s: &Settings) -> Result<(), String> {
    std::fs::create_dir_all(config_dir).map_err(|e| e.to_string())?;
    let tmp = config_dir.join("settings.json.tmp");
    let bytes = serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(tmp, path(config_dir)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_fields_take_defaults() {
        let s: Settings = serde_json::from_str(r#"{"language":"sk"}"#).unwrap();
        assert_eq!(s.language, "sk");
        assert_eq!(s.transcription_model, "large-v3-turbo");
        assert_eq!(s.shortcut, DEFAULT_SHORTCUT);
    }
}
