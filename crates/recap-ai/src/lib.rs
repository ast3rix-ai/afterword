//! Recap AI layer.
//!
//! * [`Provider`] — one interface over Ollama (local), OpenAI-compatible endpoints (OpenAI,
//!   OpenRouter, LM Studio, Groq), Anthropic and Google Gemini.
//! * [`keys`] — API keys in the OS keychain (Windows Credential Manager / macOS Keychain).
//! * [`generate_notes`] — professional minutes from a [`Transcript`], in the meeting's language,
//!   map-reduce over time chunks for long meetings, strict JSON with one repair attempt and
//!   grounding checks (no invented owners or deadlines).
//! * [`translate_notes`], [`chat_stream`] — translation and grounded chat about a meeting.
//!
//! Runtime: async on tokio + reqwest (rustls). Tauri 2 already runs a tokio runtime, so the app
//! calls these from `async` commands; plain programs use `#[tokio::main]`. Every call streams the
//! HTTP response (NDJSON for Ollama, SSE for the rest) so long local generations never hit a
//! request timeout; only an idle read timeout applies (see [`http`]).

pub mod chat;
pub mod http;
pub mod keys;
pub mod lang;
pub mod markdown;
pub mod notes;
pub mod provider;

pub use chat::chat_stream;
pub use keys::{delete_key, has_key, set_key};
pub use markdown::notes_to_markdown;
pub use notes::{generate_notes, generate_notes_with_progress, translate_notes, NotesOptions, NotesProgress};
pub use provider::{detect, list_local_models, list_remote_models, pick_local_model, Detection, LocalModel, Provider, ProviderKind};
pub use recap_core::{ActionItem, ChatMessage, Meeting, Notes, Segment, Transcript};

/// Errors are plain data so the app can show them (and send them over Tauri IPC) as strings.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("network error: {0}")]
    Http(String),
    #[error("{provider} returned HTTP {status}: {body}")]
    Api { provider: String, status: u16, body: String },
    #[error("no API key stored for {0}")]
    NoKey(String),
    #[error("keychain error: {0}")]
    Keyring(String),
    #[error("the model's answer could not be used: {0}")]
    Parse(String),
    #[error("{0}")]
    Invalid(String),
    #[error("the provider declined the request: {0}")]
    Refused(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl serde::Serialize for Error {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}
