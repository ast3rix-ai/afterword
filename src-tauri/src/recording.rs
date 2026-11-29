//! Live recording: start/pause/stop, the level stream and the floating recording pill.
use crate::backend::Recorder;
use crate::{events, pipeline, storage, tray, AppState};
use recap_core::{save_meeting, Meeting, SourceKind, Status};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const PILL_LABEL: &str = "pill";
const PILL_W: f64 = 296.0;
const PILL_H: f64 = 56.0;

pub struct Active {
    pub meeting: Meeting,
    pub recorder: Recorder,
    pub stop_levels: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RecordingState {
    pub active: bool,
    pub paused: bool,
    pub elapsed_sec: f64,
    pub meeting_id: Option<String>,
    pub mic: f32,
    pub system: f32,
}

pub fn state(app: &AppHandle) -> RecordingState {
    let st = app.state::<AppState>();
    let guard = st.recording.lock().unwrap();
    match guard.as_ref() {
        None => RecordingState::default(),
        Some(a) => {
            let (mic, system) = a.recorder.levels();
            RecordingState { active: true, paused: a.recorder.is_paused(), elapsed_sec: a.recorder.elapsed().as_secs_f64(), meeting_id: Some(a.meeting.id.clone()), mic, system }
        }
    }
}

pub fn is_active(app: &AppHandle) -> bool {
    app.state::<AppState>().recording.lock().unwrap().is_some()
}

pub fn start(app: &AppHandle) -> Result<RecordingState, String> {
    let st = app.state::<AppState>();
    if !st.settings.lock().unwrap().consent_acknowledged {
        // The one-time consent note lives in the main window.
        crate::show_main(app);
        let _ = app.emit(events::NAVIGATE, serde_json::json!({ "view": "consent" }));
        return Err("consent-required".into());
    }
    {
        let mut guard = st.recording.lock().unwrap();
        if guard.is_some() { return Err("already-recording".into()); }
        let data_dir = st.data_dir();
        let settings = st.settings.lock().unwrap().clone();
        let mut m = storage::new_meeting(SourceKind::Live, None, String::new(), Status::Recording);
        let out = recap_core::meeting_dir(&data_dir, &m.id).join("audio.wav");
        m.audio_path = out.to_string_lossy().into_owned();
        let recorder = Recorder::start(&st.engine_env(), &out, settings.input_device.as_deref(), settings.capture_system_audio)?;
        save_meeting(&data_dir, &m).map_err(|e| e.to_string())?;
        let stop_levels = Arc::new(AtomicBool::new(false));
        *guard = Some(Active { meeting: m, recorder, stop_levels: stop_levels.clone() });
        spawn_level_stream(app.clone(), stop_levels);
    }
    open_pill(app);
    tray::refresh(app);
    Ok(state(app))
}

fn spawn_level_stream(app: AppHandle, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            let _ = app.emit(events::RECORDING, state(&app));
            std::thread::sleep(Duration::from_millis(80));
        }
    });
}

pub fn set_paused(app: &AppHandle, paused: bool) -> RecordingState {
    if let Some(a) = app.state::<AppState>().recording.lock().unwrap().as_mut() {
        if paused { a.recorder.pause() } else { a.recorder.resume() }
    }
    let s = state(app);
    let _ = app.emit(events::RECORDING, s.clone());
    s
}

/// Stop, close the pill, process the recording and show its progress.
pub fn stop(app: &AppHandle) -> Result<Meeting, String> {
    let st = app.state::<AppState>();
    let active = st.recording.lock().unwrap().take().ok_or("not-recording")?;
    active.stop_levels.store(true, Ordering::Relaxed);
    close_pill(app);
    let _ = app.emit(events::RECORDING, RecordingState::default());
    let mut m = active.meeting;
    let path = active.recorder.stop()?;
    m.audio_path = path.to_string_lossy().into_owned();
    m.status = Status::Transcribing;
    save_meeting(&st.data_dir(), &m).map_err(|e| e.to_string())?;
    pipeline::spawn(app.clone(), m.clone());
    tray::refresh(app);
    crate::show_main(app);
    let _ = app.emit(events::NAVIGATE, serde_json::json!({ "view": "processing", "id": m.id }));
    Ok(m)
}

/// Tray and global-shortcut entry point. Those handlers run on the main thread, where the pill
/// window can't be built synchronously, so the work moves to a background task.
pub fn toggle(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = if is_active(&app) { stop(&app).map(|_| ()) } else { start(&app).map(|_| ()) };
    });
}

fn open_pill(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(PILL_LABEL) {
        let _ = w.show();
        return;
    }
    // Top centre of the screen the main window is on (or the primary one), below the menu bar.
    let monitor = app.get_webview_window("main").and_then(|w| w.current_monitor().ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let (x, y) = monitor.map(|m| {
        let scale = m.scale_factor();
        let pos = m.position().to_logical::<f64>(scale);
        let size = m.size().to_logical::<f64>(scale);
        (pos.x + (size.width - PILL_W) / 2.0, pos.y + if cfg!(target_os = "macos") { 38.0 } else { 14.0 })
    }).unwrap_or((400.0, 14.0));
    let builder = WebviewWindowBuilder::new(app, PILL_LABEL, WebviewUrl::App("index.html?view=pill".into()))
        .title("Afterword — Recording")
        .inner_size(PILL_W, PILL_H)
        .position(x, y)
        .decorations(false)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .focused(false)
        .shadow(false)
        // macOS: needs tauri's macos-private-api feature (enabled for that target in Cargo.toml).
        .transparent(true);
    let _ = builder.build();
}

fn close_pill(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(PILL_LABEL) {
        let _ = w.destroy();
    }
}
