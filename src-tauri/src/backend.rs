//! The one seam between the app shell and the engine / AI crates.
//!
//! Every function here has the shape the UI needs. Without the `engine` / `ai` cargo features
//! they answer with realistic preview data (the same fixtures the browser preview uses), so
//! the whole app is reviewable before crates/recap-engine and crates/recap-ai are linked.
//! With the features on, the same functions call the real crates (`engine_real`, `ai_real`).
use recap_core::{ChatMessage, Meeting, Notes, Transcript};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Stage { Transcribing, Diarizing }

#[derive(Debug, Clone, Copy)]
pub struct Progress { pub stage: Stage, pub fraction: f32 }

/// Where the engine keeps models and finds its sidecar binaries.
#[derive(Debug, Clone)]
pub struct EngineEnv {
    /// App data dir (models/, gpu/, bin/, work/ live under it).
    pub data_dir: PathBuf,
    /// Bundled binaries (Tauri resource dir); None = engine's own search.
    pub bin_dir: Option<PathBuf>,
}

pub struct TranscribeOptions {
    pub model: String,
    /// None = auto-detect.
    pub language: Option<String>,
    /// Keep each segment's own language (detect per ~30 s window).
    pub mixed: bool,
    /// Upper bound on speakers; None = decided by the clustering threshold.
    pub max_speakers: Option<usize>,
}

/// Where notes generation is (long meetings are read in parts first).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NotesStep {
    /// Reading part `index` (1-based) of `total`.
    Part { index: usize, total: usize },
    /// Writing the final notes.
    Writing,
}

pub struct NotesRequest<'a> {
    pub provider: &'a str,
    pub model: Option<&'a str>,
    /// None = the meeting's language.
    pub language: Option<&'a str>,
    pub date: &'a str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub local: bool,
    /// Local: the server answers. Cloud: a key is stored.
    pub available: bool,
    pub needs_key: bool,
    pub has_key: bool,
    pub models: Vec<String>,
    pub default_model: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub id: String,
    pub size_mb: u32,
    pub downloaded: bool,
    pub multilingual: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputDevice { pub id: String, pub name: String, pub is_default: bool }

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendMode { pub engine: bool, pub ai: bool }

pub fn mode() -> BackendMode {
    BackendMode { engine: cfg!(feature = "engine"), ai: cfg!(feature = "ai") }
}

#[allow(dead_code)]
fn fixture(lang: &str) -> Meeting {
    let raw = if lang == "sk" {
        include_str!("../../src/lib/fixtures/meeting-sk.json")
    } else {
        include_str!("../../src/lib/fixtures/meeting-en.json")
    };
    serde_json::from_str(raw).expect("fixture parses")
}

#[allow(dead_code)]
fn sleep_steps(total: Duration, steps: u32, cancel: &AtomicBool, mut on_step: impl FnMut(f32)) -> Result<(), String> {
    for i in 1..=steps {
        if cancel.load(Ordering::Relaxed) { return Err("cancelled".into()); }
        std::thread::sleep(total / steps);
        on_step(i as f32 / steps as f32);
    }
    Ok(())
}

#[cfg(not(feature = "engine"))]
pub use engine_stub::*;
#[cfg(feature = "engine")]
pub use engine_real::*;
#[cfg(not(feature = "ai"))]
pub use ai_stub::*;
#[cfg(feature = "ai")]
pub use ai_real::*;

// ============================================================================ engine: preview
#[cfg(not(feature = "engine"))]
mod engine_stub {
    use super::*;
    use std::time::Instant;

    /// Speaker-labelled transcript of an audio or video file.
    pub fn transcribe(env: &EngineEnv, path: &Path, opts: &TranscribeOptions, on_progress: &(dyn Fn(Progress) + Send + Sync), cancel: &AtomicBool) -> Result<Transcript, String> {
        let _ = (env, path, opts.mixed, &opts.model);
        sleep_steps(Duration::from_millis(4200), 42, cancel, |f| on_progress(Progress { stage: Stage::Transcribing, fraction: f }))?;
        sleep_steps(Duration::from_millis(1600), 16, cancel, |f| on_progress(Progress { stage: Stage::Diarizing, fraction: f }))?;
        let lang = opts.language.as_deref().unwrap_or("en");
        Ok(fixture(lang).transcript.unwrap_or_default())
    }

    pub fn transcription_models(env: &EngineEnv) -> Vec<ModelInfo> {
        let _ = env;
        vec![
            ModelInfo { id: "large-v3-turbo".into(), size_mb: 1620, downloaded: true, multilingual: true },
            ModelInfo { id: "small".into(), size_mb: 488, downloaded: false, multilingual: true },
            ModelInfo { id: "base".into(), size_mb: 148, downloaded: false, multilingual: true },
        ]
    }

    pub fn ensure_model(env: &EngineEnv, id: &str, on_progress: &(dyn Fn(f32) + Send + Sync), cancel: &AtomicBool) -> Result<(), String> {
        let _ = (env, id);
        sleep_steps(Duration::from_millis(3000), 30, cancel, on_progress)
    }

    pub fn list_input_devices() -> Vec<InputDevice> {
        vec![
            InputDevice { id: "Microphone (Realtek Audio)".into(), name: "Microphone (Realtek Audio)".into(), is_default: true },
            InputDevice { id: "Shure MV7".into(), name: "Shure MV7".into(), is_default: false },
        ]
    }

    /// One live recording: system audio + microphone, mixed into `out`.
    pub struct Recorder {
        out: PathBuf,
        started: Instant,
        paused_at: Option<Instant>,
        paused_total: Duration,
        seed: std::sync::atomic::AtomicU32,
    }

    impl Recorder {
        pub fn start(env: &EngineEnv, out: &Path, device: Option<&str>, capture_system: bool) -> Result<Self, String> {
            let _ = (env, device, capture_system);
            Ok(Self { out: out.to_path_buf(), started: Instant::now(), paused_at: None, paused_total: Duration::ZERO, seed: 0x9e37_79b9.into() })
        }

        pub fn elapsed(&self) -> Duration {
            let end = self.paused_at.unwrap_or_else(Instant::now);
            end.saturating_duration_since(self.started).saturating_sub(self.paused_total)
        }

        pub fn is_paused(&self) -> bool { self.paused_at.is_some() }

        /// (microphone, system) levels in 0..1.
        pub fn levels(&self) -> (f32, f32) {
            if self.is_paused() { return (0.0, 0.0); }
            let t = self.started.elapsed().as_secs_f32();
            let mut x = self.seed.load(Ordering::Relaxed);
            x ^= x << 13; x ^= x >> 17; x ^= x << 5;
            self.seed.store(x, Ordering::Relaxed);
            let noise = (x % 1000) as f32 / 1000.0;
            let talk_a = ((t * 0.7).sin() * 0.5 + 0.5).powf(2.0);
            let talk_b = ((t * 0.43 + 2.0).sin() * 0.5 + 0.5).powf(2.0);
            (0.08 + talk_a * 0.6 * noise, 0.06 + talk_b * 0.7 * (1.0 - noise * 0.5))
        }

        pub fn pause(&mut self) { if self.paused_at.is_none() { self.paused_at = Some(Instant::now()); } }

        pub fn resume(&mut self) {
            if let Some(p) = self.paused_at.take() { self.paused_total += p.elapsed(); }
        }

        /// Writes a silent 16 kHz mono WAV of the recorded length so the pipeline has a file.
        pub fn stop(self) -> Result<PathBuf, String> {
            let secs = self.elapsed().as_secs_f32().max(1.0);
            write_silent_wav(&self.out, secs).map_err(|e| e.to_string())?;
            Ok(self.out)
        }
    }

    fn write_silent_wav(path: &Path, secs: f32) -> std::io::Result<()> {
        let rate: u32 = 16_000;
        let data_len = (secs * rate as f32) as u32 * 2;
        let mut b = Vec::with_capacity(44 + data_len as usize);
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        for v in [16u32.to_le_bytes().as_slice(), &1u16.to_le_bytes(), &1u16.to_le_bytes(), &rate.to_le_bytes(), &(rate * 2).to_le_bytes(), &2u16.to_le_bytes(), &16u16.to_le_bytes()] {
            b.extend_from_slice(v);
        }
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        b.resize(44 + data_len as usize, 0);
        if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
        std::fs::write(path, b)
    }
}

// ============================================================================ engine: real
#[cfg(feature = "engine")]
mod engine_real {
    use super::*;
    use recap_engine as eng;

    fn cfg(env: &EngineEnv) -> eng::EngineConfig {
        eng::EngineConfig { data_dir: env.data_dir.clone(), bin_dir: env.bin_dir.clone() }
    }

    pub fn transcribe(env: &EngineEnv, path: &Path, opts: &TranscribeOptions, on_progress: &(dyn Fn(Progress) + Send + Sync), cancel: &AtomicBool) -> Result<Transcript, String> {
        let o = eng::TranscribeOptions {
            model: opts.model.clone(),
            language: opts.language.clone(),
            mixed_language: opts.mixed,
            diarize: true,
            max_speakers: opts.max_speakers,
        };
        let on = |p: eng::Progress| match p.stage {
            // Model download and audio extraction happen before any text exists: shown as the
            // start of transcription, with no invented percentage.
            eng::Stage::DownloadingModel | eng::Stage::Extracting => on_progress(Progress { stage: Stage::Transcribing, fraction: 0.0 }),
            eng::Stage::Transcribing => on_progress(Progress { stage: Stage::Transcribing, fraction: p.fraction }),
            eng::Stage::Diarizing => on_progress(Progress { stage: Stage::Diarizing, fraction: p.fraction }),
            eng::Stage::Done => {}
        };
        eng::transcribe_file(&cfg(env), path, &o, on, cancel).map_err(|e| e.to_string())
    }

    pub fn transcription_models(env: &EngineEnv) -> Vec<ModelInfo> {
        eng::models::list(&cfg(env))
            .into_iter()
            .map(|m| ModelInfo { multilingual: !m.id.ends_with(".en"), id: m.id, size_mb: m.size_mb, downloaded: m.installed })
            .collect()
    }

    pub fn ensure_model(env: &EngineEnv, id: &str, on_progress: &(dyn Fn(f32) + Send + Sync), cancel: &AtomicBool) -> Result<(), String> {
        let _ = cancel;
        let o = eng::TranscribeOptions { model: id.to_string(), ..Default::default() };
        eng::ensure_models(&cfg(env), &o, |p| on_progress(p.fraction)).map_err(|e| e.to_string())
    }

    pub fn list_input_devices() -> Vec<InputDevice> {
        eng::list_input_devices().into_iter().enumerate().map(|(i, n)| InputDevice { id: n.clone(), name: n, is_default: i == 0 }).collect()
    }

    pub struct Recorder { inner: eng::LiveRecorder }

    impl Recorder {
        pub fn start(env: &EngineEnv, out: &Path, device: Option<&str>, capture_system: bool) -> Result<Self, String> {
            let opts = eng::LiveOptions { system_audio: capture_system, microphone: true, mic_device: device.map(str::to_string) };
            eng::LiveRecorder::start(&cfg(env), out, opts).map(|inner| Self { inner }).map_err(|e| e.to_string())
        }
        pub fn elapsed(&self) -> Duration { Duration::from_secs_f64(self.inner.elapsed_sec().max(0.0)) }
        pub fn is_paused(&self) -> bool { self.inner.is_paused() }
        /// (microphone, system); the engine reports (system, mic).
        pub fn levels(&self) -> (f32, f32) {
            let (system, mic) = self.inner.levels();
            (mic, system)
        }
        pub fn pause(&mut self) { self.inner.pause() }
        pub fn resume(&mut self) { self.inner.resume() }
        pub fn stop(self) -> Result<PathBuf, String> { self.inner.stop().map_err(|e| e.to_string()) }
    }
}

// ============================================================================ AI: preview
#[cfg(not(feature = "ai"))]
mod ai_stub {
    use super::*;
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};

    /// Preview keychain: remembers which providers have a key for this run only. Keys are
    /// never written anywhere.
    fn keys() -> &'static Mutex<HashSet<String>> {
        static K: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
        K.get_or_init(Default::default)
    }

    pub fn set_key(provider: &str, key: &str) -> Result<(), String> {
        if key.trim().is_empty() { return Err("empty-key".into()); }
        keys().lock().unwrap().insert(provider.to_string());
        Ok(())
    }

    pub fn delete_key(provider: &str) -> Result<(), String> {
        keys().lock().unwrap().remove(provider);
        Ok(())
    }

    pub fn generate_notes(t: &Transcript, req: &NotesRequest, on_step: &(dyn Fn(NotesStep) + Send + Sync), cancel: &AtomicBool) -> Result<Notes, String> {
        on_step(NotesStep::Writing);
        sleep_steps(Duration::from_millis(2400), 24, cancel, |_| {})?;
        let lang = req.language.unwrap_or(&t.language);
        let mut n = fixture(if lang == "sk" { "sk" } else { "en" }).notes.unwrap_or_default();
        n.date = req.date.to_string();
        n.participants = t.speakers.values().cloned().collect();
        n.model = req.model.unwrap_or("llama3.1:8b").to_string();
        Ok(n)
    }

    pub fn translate_notes(n: &Notes, language: &str, provider: &str, model: Option<&str>) -> Result<Notes, String> {
        let _ = provider;
        std::thread::sleep(Duration::from_millis(1800));
        let mut out = if language == "sk" || language == "en" { fixture(language).notes.unwrap_or_else(|| n.clone()) } else { n.clone() };
        out.date = n.date.clone();
        out.participants = n.participants.clone();
        out.action_items.iter_mut().zip(n.action_items.iter()).for_each(|(a, b)| a.done = b.done);
        out.language = language.to_string();
        out.model = model.unwrap_or(&n.model).to_string();
        Ok(out)
    }

    pub fn chat_stream(meeting: &Meeting, history: &[ChatMessage], question: &str, provider: &str, model: Option<&str>, on_token: &mut (dyn FnMut(&str) + Send), cancel: &AtomicBool) -> Result<String, String> {
        let _ = (history, provider, model);
        let sk = meeting.notes.as_ref().map(|n| n.language == "sk").unwrap_or(false);
        let answer = canned_answer(meeting, question, sk);
        let mut out = String::new();
        for word in answer.split_inclusive(' ') {
            if cancel.load(Ordering::Relaxed) { break; }
            std::thread::sleep(Duration::from_millis(28));
            on_token(word);
            out.push_str(word);
        }
        Ok(out)
    }

    fn canned_answer(m: &Meeting, q: &str, sk: bool) -> String {
        let q = q.to_lowercase();
        let notes = m.notes.clone().unwrap_or_default();
        let steps = notes.action_items.iter().map(|a| format!("- {}{}", a.text, a.owner.as_ref().map(|o| format!(" ({o})")).unwrap_or_default())).collect::<Vec<_>>().join("\n");
        if q.contains("email") || q.contains("mail") {
            return if sk {
                format!("Predmet: {} — zhrnutie a ďalšie kroky\n\nAhojte,\n\nďakujem za dnešné stretnutie. {}\n\nĎalšie kroky:\n{steps}\n\nAk som niečo vynechala, dajte vedieť.", notes.title, notes.decisions.join(" "))
            } else {
                format!("Subject: {} — summary and next steps\n\nHi all,\n\nThanks for today. {}\n\nNext steps:\n{steps}\n\nLet me know if I missed anything.", notes.title, notes.decisions.join(" "))
            };
        }
        if q.contains("task") || q.contains("úloh") {
            return notes.action_items.iter().map(|a| format!("- [ ] {}{}{}", a.text, a.owner.as_ref().map(|o| format!(" — {o}")).unwrap_or_default(), a.due.as_ref().map(|d| format!(", {d}")).unwrap_or_default())).collect::<Vec<_>>().join("\n");
        }
        if sk { format!("Podľa prepisu: {}", notes.summary) } else { format!("From the transcript: {}", notes.summary) }
    }

    pub fn providers() -> Vec<ProviderInfo> {
        let keys = keys().lock().unwrap().clone();
        let cloud = |id: &str, name: &str, models: &[&str]| ProviderInfo {
            id: id.into(), name: name.into(), local: false, available: keys.contains(id), needs_key: true, has_key: keys.contains(id),
            models: models.iter().map(|s| s.to_string()).collect(), default_model: models.first().map(|s| s.to_string()),
        };
        vec![
            ProviderInfo { id: "ollama".into(), name: "Ollama".into(), local: true, available: true, needs_key: false, has_key: false,
                models: vec!["llama3.1:8b".into(), "qwen2.5:14b".into(), "gemma2:9b".into()], default_model: Some("llama3.1:8b".into()) },
            cloud("anthropic", "Claude", &["claude-sonnet-4-5", "claude-haiku-4-5"]),
            cloud("openai", "OpenAI", &["gpt-4.1", "gpt-4.1-mini"]),
            cloud("gemini", "Gemini", &["gemini-2.5-pro", "gemini-2.5-flash"]),
            cloud("openrouter", "OpenRouter", &["openrouter/auto"]),
        ]
    }
}

// ============================================================================ AI: real
#[cfg(feature = "ai")]
mod ai_real {
    use super::*;
    use recap_ai as ai;
    use tauri::async_runtime::block_on;

    /// Cloud providers shown in Settings, with the models offered before the account is queried.
    const CLOUD: &[(&str, &str, &[&str])] = &[
        ("anthropic", "Claude", ai::provider::ANTHROPIC_MODELS),
        ("openai", "OpenAI", &["gpt-4.1", "gpt-4.1-mini"]),
        ("gemini", "Gemini", &[ai::provider::DEFAULT_GEMINI_MODEL, "gemini-2.5-pro"]),
        ("openrouter", "OpenRouter", &["openrouter/auto"]),
    ];

    /// Settings (provider id + optional model) → a recap-ai Provider. Local default: the best
    /// installed Ollama model.
    fn provider(id: &str, model: Option<&str>) -> Result<ai::Provider, String> {
        let m = |d: &str| model.filter(|s| !s.is_empty()).unwrap_or(d).to_string();
        Ok(match id {
            "ollama" => {
                let pick = match model.filter(|s| !s.is_empty()) {
                    Some(m) => m.to_string(),
                    None => {
                        let installed = block_on(ai::list_local_models()).unwrap_or_default();
                        ai::pick_local_model(&installed).unwrap_or_else(|| ai::provider::DEFAULT_LOCAL_MODEL.to_string())
                    }
                };
                ai::Provider::ollama(pick)
            }
            "anthropic" => ai::Provider::anthropic(m(ai::provider::DEFAULT_ANTHROPIC_MODEL)),
            "gemini" => ai::Provider::gemini(m(ai::provider::DEFAULT_GEMINI_MODEL)),
            "openai" => ai::Provider::openai(m("gpt-4.1-mini")),
            "openrouter" => ai::Provider::openrouter(m("openrouter/auto")),
            "groq" => ai::Provider::groq(m("llama-3.3-70b-versatile")),
            "lmstudio" => ai::Provider::lm_studio(m("local-model")),
            other => return Err(format!("unknown provider {other}")),
        })
    }

    pub fn set_key(provider: &str, key: &str) -> Result<(), String> {
        if key.trim().is_empty() { return Err("empty-key".into()); }
        ai::set_key(provider, key.trim()).map_err(|e| e.to_string())
    }

    pub fn delete_key(provider: &str) -> Result<(), String> {
        ai::delete_key(provider).map_err(|e| e.to_string())
    }

    /// Runs on a worker thread: drives recap-ai's async generation to completion, stopping
    /// within ~0.2 s of a cancel (the in-flight HTTP stream is dropped).
    pub fn generate_notes(t: &Transcript, req: &NotesRequest, on_step: &(dyn Fn(NotesStep) + Send + Sync), cancel: &AtomicBool) -> Result<Notes, String> {
        let p = provider(req.provider, req.model)?;
        let mut opts = ai::NotesOptions::new(p);
        opts.language = req.language.map(str::to_string);
        opts.meeting_date = Some(req.date.to_string()).filter(|d| !d.is_empty());
        if cancel.load(Ordering::Relaxed) { return Err("cancelled".into()); }
        let mut progress = |p: ai::NotesProgress| match p {
            ai::NotesProgress::Part { index, total } => on_step(NotesStep::Part { index, total }),
            ai::NotesProgress::Writing { tokens: 0 } => on_step(NotesStep::Writing),
            _ => {}
        };
        block_on(async {
            tokio::select! {
                r = ai::generate_notes_with_progress(t, &opts, &mut progress) => r.map_err(|e| e.to_string()),
                _ = wait_cancel(cancel) => Err("cancelled".to_string()),
            }
        })
    }

    async fn wait_cancel(cancel: &AtomicBool) {
        while !cancel.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// Markdown for notes.md and the Markdown export (headings in the notes' language).
    pub fn notes_markdown(n: &Notes) -> String { ai::notes_to_markdown(n) }

    pub fn translate_notes(n: &Notes, language: &str, provider_id: &str, model: Option<&str>) -> Result<Notes, String> {
        let p = provider(provider_id, model)?;
        block_on(ai::translate_notes(n, language, &p)).map_err(|e| e.to_string())
    }

    pub fn chat_stream(meeting: &Meeting, history: &[ChatMessage], question: &str, provider_id: &str, model: Option<&str>, on_token: &mut (dyn FnMut(&str) + Send), cancel: &AtomicBool) -> Result<String, String> {
        let p = provider(provider_id, model)?;
        // Stop shows immediately: tokens after a cancel are dropped (the request itself ends
        // when the provider finishes).
        let mut forward = |t: &str| if !cancel.load(Ordering::Relaxed) { on_token(t) };
        block_on(ai::chat_stream(meeting, history, question, &p, &mut forward)).map_err(|e| e.to_string())
    }

    pub fn providers() -> Vec<ProviderInfo> {
        let d = block_on(ai::detect());
        let mut out = vec![ProviderInfo {
            id: "ollama".into(),
            name: "Ollama".into(),
            local: true,
            available: d.ollama_version.is_some() && !d.ollama_models.is_empty(),
            needs_key: false,
            has_key: false,
            default_model: ai::pick_local_model(&d.ollama_models),
            models: d.ollama_models.iter().map(|m| m.name.clone()).collect(),
        }];
        if let Some(models) = d.lm_studio_models {
            out.push(ProviderInfo { id: "lmstudio".into(), name: "LM Studio".into(), local: true, available: !models.is_empty(), needs_key: false, has_key: false, default_model: models.first().cloned(), models });
        }
        for (id, name, models) in CLOUD {
            let has = d.keys.iter().any(|k| k == id);
            out.push(ProviderInfo { id: (*id).into(), name: (*name).into(), local: false, available: has, needs_key: true, has_key: has, models: models.iter().map(|s| s.to_string()).collect(), default_model: models.first().map(|s| s.to_string()) });
        }
        out
    }
}
