//! Afterword desktop shell: window, tray / menu-bar item, global shortcut, recording pill, meeting
//! storage and the processing pipeline. Engine and AI work goes through `backend`.

pub mod backend;
pub mod inbox;
pub mod pipeline;
pub mod recording;
pub mod settings;
pub mod storage;
pub mod tray;

use recap_core::{load_meeting, save_meeting, ChatMessage, Meeting, Notes, SourceKind, Status};
use serde::Serialize;
use settings::Settings;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

pub mod events {
    pub const PROGRESS: &str = "recap://progress";
    pub const MEETING: &str = "recap://meeting";
    pub const MEETING_REMOVED: &str = "recap://meeting-removed";
    pub const RECORDING: &str = "recap://recording";
    pub const CHAT: &str = "recap://chat";
    pub const NAVIGATE: &str = "recap://navigate";
    pub const MODEL_DOWNLOAD: &str = "recap://model-download";
}

pub struct AppState {
    pub config_dir: PathBuf,
    pub default_data_dir: PathBuf,
    pub settings: Mutex<Settings>,
    /// Cancel flags of running pipeline jobs, by meeting id.
    pub jobs: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Cancel flags of streaming chat answers, by meeting id.
    pub chats: Mutex<HashMap<String, Arc<AtomicBool>>>,
    pub recording: Mutex<Option<recording::Active>>,
    pub tray_labels: Mutex<tray::TrayLabels>,
    /// Bundled sidecar binaries (Tauri resource dir), handed to the engine.
    pub resource_dir: Option<PathBuf>,
}

impl AppState {
    pub fn data_dir(&self) -> PathBuf {
        self.settings.lock().unwrap().storage_dir.clone().map(PathBuf::from).unwrap_or_else(|| self.default_data_dir.clone())
    }
    /// Models, GPU pack and engine work files always live in the app data dir, not in a
    /// user-chosen meetings folder.
    pub fn engine_env(&self) -> backend::EngineEnv {
        backend::EngineEnv { data_dir: self.default_data_dir.clone(), bin_dir: self.resource_dir.clone() }
    }
}

type Res<T> = Result<T, String>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        // Development on a second monitor (RECAP_DEV_WINDOW) never takes focus.
        if std::env::var_os("RECAP_DEV_WINDOW").is_none() {
            let _ = w.set_focus();
        }
    }
}

// ------------------------------------------------------------------------------ app

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo { version: String, platform: &'static str, data_dir: String, backend: backend::BackendMode }

#[tauri::command]
fn app_info(app: AppHandle, state: State<AppState>) -> AppInfo {
    AppInfo {
        version: app.package_info().version.to_string(),
        platform: if cfg!(target_os = "macos") { "macos" } else if cfg!(windows) { "windows" } else { "linux" },
        data_dir: state.data_dir().to_string_lossy().into_owned(),
        backend: backend::mode(),
    }
}

#[tauri::command]
fn get_settings(state: State<AppState>) -> Settings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
fn save_settings(app: AppHandle, state: State<AppState>, settings: Settings) -> Res<Settings> {
    let old = state.settings.lock().unwrap().clone();
    if old.shortcut != settings.shortcut {
        register_shortcut(&app, &settings.shortcut).map_err(|e| {
            let _ = register_shortcut(&app, &old.shortcut);
            format!("shortcut-unavailable: {e}")
        })?;
    }
    settings::save(&state.config_dir, &settings)?;
    *state.settings.lock().unwrap() = settings.clone();
    storage::ensure_dirs(&state.data_dir());
    tray::refresh(&app);
    Ok(settings)
}

#[tauri::command]
fn acknowledge_consent(state: State<AppState>) -> Res<()> {
    let mut s = state.settings.lock().unwrap();
    s.consent_acknowledged = true;
    settings::save(&state.config_dir, &s)
}

#[tauri::command]
fn set_tray_labels(app: AppHandle, state: State<AppState>, labels: tray::TrayLabels) {
    *state.tray_labels.lock().unwrap() = labels;
    tray::refresh(&app);
}

#[tauri::command]
fn reveal_path(path: String) -> Res<()> {
    let p = Path::new(&path);
    #[cfg(windows)]
    let r = std::process::Command::new("explorer").arg(if p.is_dir() { path.clone() } else { format!("/select,{path}") }).spawn();
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("open").arg(if p.is_dir() { "" } else { "-R" }).arg(&path).spawn();
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let r = std::process::Command::new("xdg-open").arg(p.parent().unwrap_or(p)).spawn();
    r.map(|_| ()).map_err(|e| e.to_string())
}

/// Markdown export of a meeting's notes, rendered by recap-ai (same text as notes.md and
/// recap-mcp's `get_notes`). Errors with "no-markdown" in the preview backend.
#[tauri::command]
fn export_notes_markdown(state: State<AppState>, id: String, path: String) -> Res<()> {
    let m = load_meeting(&state.data_dir(), &id).map_err(|e| e.to_string())?;
    let n = m.notes.ok_or("no-notes")?;
    #[cfg(feature = "ai")]
    return std::fs::write(&path, backend::notes_markdown(&n)).map_err(|e| format!("Could not save {path}: {e}"));
    #[cfg(not(feature = "ai"))]
    { let _ = (n, path); Err("no-markdown".into()) }
}

#[tauri::command]
fn write_text_file(path: String, contents: String) -> Res<()> {
    std::fs::write(&path, contents).map_err(|e| format!("Could not save {path}: {e}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct McpInfo {
    /// afterword-mcp installed next to the app (or built next to it in development).
    path: String,
    found: bool,
    /// Ready to paste into claude_desktop_config.json.
    desktop_config: String,
    /// One line for Claude Code.
    claude_code_command: String,
}

/// Settings → "Use Afterword in Claude": where afterword-mcp is and how to add it.
#[tauri::command]
fn mcp_info() -> McpInfo {
    let name = if cfg!(windows) { "afterword-mcp.exe" } else { "afterword-mcp" };
    let path = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(name))).unwrap_or_else(|| PathBuf::from(name));
    let shown = path.to_string_lossy().into_owned();
    let config = serde_json::json!({ "mcpServers": { "afterword": { "command": shown, "args": [] } } });
    McpInfo {
        found: path.is_file(),
        desktop_config: serde_json::to_string_pretty(&config).unwrap_or_default(),
        claude_code_command: format!("claude mcp add afterword --scope user -- \"{shown}\""),
        path: shown,
    }
}

// ------------------------------------------------------------------------------ meetings

#[tauri::command]
fn list_meetings(state: State<AppState>) -> Vec<storage::MeetingSummary> {
    recap_core::list_meetings(&state.data_dir()).iter().map(storage::summarize).collect()
}

#[tauri::command]
fn get_meeting(state: State<AppState>, id: String) -> Res<Meeting> {
    load_meeting(&state.data_dir(), &id).map_err(|e| e.to_string())
}

#[tauri::command]
fn import_recording(app: AppHandle, path: String) -> Res<storage::MeetingSummary> {
    let p = Path::new(&path);
    if !p.is_file() { return Err("not-found".into()); }
    if !storage::is_supported(p) { return Err("unsupported".into()); }
    let state = app.state::<AppState>();
    let data_dir = state.data_dir();
    let m = storage::new_meeting(SourceKind::File, Some(path.clone()), path.clone(), Status::Transcribing);
    save_meeting(&data_dir, &m).map_err(|e| e.to_string())?;
    let summary = storage::summarize(&m);
    pipeline::spawn(app.clone(), m);
    tray::refresh(&app);
    Ok(summary)
}

#[tauri::command]
fn cancel_processing(state: State<AppState>, id: String) -> bool {
    state.jobs.lock().unwrap().get(&id).map(|c| c.store(true, Ordering::Relaxed)).is_some()
}

#[tauri::command]
fn retry_processing(app: AppHandle, state: State<AppState>, id: String) -> Res<()> {
    if state.jobs.lock().unwrap().contains_key(&id) { return Ok(()); }
    let m = load_meeting(&state.data_dir(), &id).map_err(|e| e.to_string())?;
    pipeline::spawn(app, m);
    Ok(())
}

/// Saves edits from the window (title, speaker names, checked action items).
#[tauri::command]
fn update_meeting(app: AppHandle, state: State<AppState>, meeting: Meeting) -> Res<()> {
    let dir = state.data_dir();
    save_meeting(&dir, &meeting).map_err(|e| e.to_string())?;
    storage::write_notes_md(&dir, &meeting);
    let _ = app.emit(events::MEETING, storage::summarize(&meeting));
    tray::refresh(&app);
    Ok(())
}

#[tauri::command]
fn delete_meeting(app: AppHandle, state: State<AppState>, id: String) -> Res<()> {
    storage::trash_meeting(&state.data_dir(), &id)?;
    let _ = app.emit(events::MEETING_REMOVED, id);
    tray::refresh(&app);
    Ok(())
}

#[tauri::command]
async fn translate_notes(app: AppHandle, id: String, language: String) -> Res<Notes> {
    let state = app.state::<AppState>();
    let dir = state.data_dir();
    let (provider, model) = { let s = state.settings.lock().unwrap(); (s.provider.clone(), s.model.clone()) };
    blocking(move || {
        let mut m = load_meeting(&dir, &id).map_err(|e| e.to_string())?;
        let notes = m.notes.clone().ok_or("no-notes")?;
        let out = backend::translate_notes(&notes, &language, &provider, model.as_deref())?;
        m.notes = Some(out.clone());
        save_meeting(&dir, &m).map_err(|e| e.to_string())?;
        storage::write_notes_md(&dir, &m);
        Ok(out)
    }).await
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ChatToken { meeting_id: String, token: String }

#[tauri::command]
async fn chat_send(app: AppHandle, id: String, question: String, provider: Option<String>, model: Option<String>) -> Res<ChatMessage> {
    let state = app.state::<AppState>();
    let dir = state.data_dir();
    let (provider, model) = {
        let s = state.settings.lock().unwrap();
        (provider.unwrap_or_else(|| s.provider.clone()), model.or_else(|| s.model.clone()))
    };
    let cancel = Arc::new(AtomicBool::new(false));
    state.chats.lock().unwrap().insert(id.clone(), cancel.clone());
    let app2 = app.clone();
    let id2 = id.clone();
    let r = blocking(move || {
        let mut m = load_meeting(&dir, &id2).map_err(|e| e.to_string())?;
        let history = m.chat.clone();
        let emit_id = id2.clone();
        let mut on_token = move |t: &str| { let _ = app2.emit(events::CHAT, ChatToken { meeting_id: emit_id.clone(), token: t.to_string() }); };
        let answer = backend::chat_stream(&m, &history, &question, &provider, model.as_deref(), &mut on_token, &cancel)?;
        let now = storage::now_rfc3339();
        m.chat.push(ChatMessage { role: "user".into(), content: question, at: now.clone() });
        let reply = ChatMessage { role: "assistant".into(), content: answer, at: now };
        m.chat.push(reply.clone());
        save_meeting(&dir, &m).map_err(|e| e.to_string())?;
        Ok(reply)
    }).await;
    app.state::<AppState>().chats.lock().unwrap().remove(&id);
    r
}

#[tauri::command]
fn chat_cancel(state: State<AppState>, id: String) {
    if let Some(c) = state.chats.lock().unwrap().get(&id) { c.store(true, Ordering::Relaxed); }
}

// ------------------------------------------------------------------------------ providers and models

#[tauri::command]
async fn list_providers() -> Res<Vec<backend::ProviderInfo>> {
    blocking(|| Ok(backend::providers())).await
}

/// Stored in the OS keychain (Windows Credential Manager / macOS Keychain), never on disk.
#[tauri::command]
async fn set_api_key(provider: String, key: String) -> Res<()> {
    blocking(move || backend::set_key(&provider, &key)).await
}

#[tauri::command]
async fn delete_api_key(provider: String) -> Res<()> {
    blocking(move || backend::delete_key(&provider)).await
}

#[tauri::command]
async fn transcription_models(app: AppHandle) -> Res<Vec<backend::ModelInfo>> {
    let env = app.state::<AppState>().engine_env();
    blocking(move || Ok(backend::transcription_models(&env))).await
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ModelDownload { id: String, fraction: f32, done: bool, error: Option<String> }

#[tauri::command]
async fn download_model(app: AppHandle, id: String) -> Res<()> {
    let env = app.state::<AppState>().engine_env();
    let app2 = app.clone();
    let id2 = id.clone();
    let r = blocking(move || {
        let cancel = AtomicBool::new(false);
        backend::ensure_model(&env, &id2, &|f| { let _ = app2.emit(events::MODEL_DOWNLOAD, ModelDownload { id: id2.clone(), fraction: f, done: false, error: None }); }, &cancel)
    }).await;
    let _ = app.emit(events::MODEL_DOWNLOAD, ModelDownload { id, fraction: 1.0, done: true, error: r.clone().err() });
    r
}

#[tauri::command]
async fn input_devices() -> Res<Vec<backend::InputDevice>> {
    blocking(|| Ok(backend::list_input_devices())).await
}

// ------------------------------------------------------------------------------ recording

// Async on purpose: these open or close the pill window, and building a window inside a
// synchronous command (which runs on the main thread) deadlocks on Windows.
#[tauri::command]
async fn start_recording(app: AppHandle) -> Res<recording::RecordingState> {
    recording::start(&app)
}

#[tauri::command]
async fn stop_recording(app: AppHandle) -> Res<storage::MeetingSummary> {
    recording::stop(&app).map(|m| storage::summarize(&m))
}

#[tauri::command]
fn pause_recording(app: AppHandle, paused: bool) -> recording::RecordingState {
    recording::set_paused(&app, paused)
}

#[tauri::command]
fn recording_state(app: AppHandle) -> recording::RecordingState {
    recording::state(&app)
}

// ------------------------------------------------------------------------------ setup

fn register_shortcut(app: &AppHandle, accel: &str) -> Res<()> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    gs.register(accel).map_err(|e| e.to_string())
}

/// Meetings left mid-pipeline by a crash or quit are marked, never silently stuck.
fn recover_interrupted(data_dir: &Path) {
    for mut m in recap_core::list_meetings(data_dir) {
        if matches!(m.status, Status::Recording | Status::Transcribing | Status::Diarizing | Status::WritingNotes) {
            m.status = Status::Error;
            m.error = Some("interrupted".into());
            let _ = save_meeting(data_dir, &m);
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        recording::toggle(app);
                    }
                })
                .build(),
        )
        .setup(|app| {
            let h = app.handle();
            // AFTERWORD_DATA_DIR (same variable afterword-mcp reads) points the whole app at another
            // folder: meetings, models and settings (in <dir>/config). Used for scratch data in
            // development and tests.
            let (config_dir, default_data_dir) = match std::env::var_os("AFTERWORD_DATA_DIR").filter(|v| !v.is_empty()) {
                Some(d) => { let d = std::path::absolute(PathBuf::from(d))?; (d.join("config"), d) }
                None => (h.path().app_config_dir()?, h.path().app_data_dir()?),
            };
            let settings = settings::load(&config_dir);
            let shortcut = settings.shortcut.clone();
            app.manage(AppState {
                config_dir,
                default_data_dir,
                settings: Mutex::new(settings),
                jobs: Mutex::default(),
                chats: Mutex::default(),
                recording: Mutex::new(None),
                tray_labels: Mutex::default(),
                resource_dir: h.path().resource_dir().ok(),
            });
            let data_dir = h.state::<AppState>().data_dir();
            storage::ensure_dirs(&data_dir);
            recover_interrupted(&data_dir);
            tray::init(h)?;
            // Development: RECAP_DEV_NO_SHORTCUT leaves the system-wide shortcut alone.
            if std::env::var_os("RECAP_DEV_NO_SHORTCUT").is_none() {
                if let Err(e) = register_shortcut(h, &shortcut) {
                    eprintln!("recap: global shortcut {shortcut} unavailable: {e}");
                }
            }
            inbox::spawn_watcher(h.clone());

            // The window is created hidden so it never flashes; `--hidden` (autostart) keeps it in the tray.
            if !std::env::args().any(|a| a == "--hidden") {
                if let Some(w) = app.get_webview_window("main") {
                    // Development: RECAP_DEV_WINDOW="x,y" places the window (e.g. on a second monitor).
                    if let Some((x, y)) = std::env::var("RECAP_DEV_WINDOW").ok().and_then(|v| {
                        let (a, b) = v.split_once(',')?;
                        Some((a.trim().parse::<i32>().ok()?, b.trim().parse::<i32>().ok()?))
                    }) {
                        // Shown without taking focus from whatever the developer is doing.
                        let _ = w.set_focusable(false);
                        let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
                        let _ = w.show();
                    } else {
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the main window keeps Afterword in the tray / menu bar.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
            get_settings,
            save_settings,
            acknowledge_consent,
            set_tray_labels,
            reveal_path,
            write_text_file,
            export_notes_markdown,
            mcp_info,
            list_meetings,
            get_meeting,
            import_recording,
            cancel_processing,
            retry_processing,
            update_meeting,
            delete_meeting,
            translate_notes,
            chat_send,
            chat_cancel,
            list_providers,
            set_api_key,
            delete_api_key,
            transcription_models,
            download_model,
            input_devices,
            start_recording,
            stop_recording,
            pause_recording,
            recording_state,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Afterword");

    app.run(|_app, _event| {
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = _event {
            show_main(_app);
        }
    });
}
