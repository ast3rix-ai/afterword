//! System tray (Windows) / menu-bar item (macOS): record, open, the last three meetings, quit.
//! Labels come from the UI's i18n strings (set_tray_labels), English until the window loads.
use crate::{events, recording, storage, AppState};
use serde::Deserialize;
use tauri::image::Image;
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

const TRAY_ID: &str = "afterword";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayLabels {
    pub start: String,
    pub stop: String,
    pub open: String,
    pub recent: String,
    pub untitled: String,
    pub quit: String,
}

impl Default for TrayLabels {
    fn default() -> Self {
        Self {
            start: "Start Recording".into(),
            stop: "Stop Recording".into(),
            open: "Open Afterword".into(),
            recent: "Recent".into(),
            untitled: "Untitled meeting".into(),
            quit: "Quit Afterword".into(),
        }
    }
}

fn idle_icon() -> Image<'static> {
    #[cfg(target_os = "macos")]
    { Image::from_bytes(include_bytes!("../icons/tray-template.png")).expect("tray icon") }
    #[cfg(not(target_os = "macos"))]
    { Image::from_bytes(include_bytes!("../icons/tray.png")).expect("tray icon") }
}

fn recording_icon() -> Image<'static> {
    Image::from_bytes(include_bytes!("../icons/tray-recording.png")).expect("tray icon")
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let st = app.state::<AppState>();
    let labels = st.tray_labels.lock().unwrap().clone();
    let rec = recording::is_active(app);
    let shortcut = st.settings.lock().unwrap().shortcut.clone();
    let record = MenuItem::with_id(app, "record", if rec { &labels.stop } else { &labels.start }, true, Some(shortcut.as_str()))?;
    let open = MenuItem::with_id(app, "open", &labels.open, true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", &labels.quit, true, None::<&str>)?;

    let recent: Vec<MenuItem<Wry>> = recap_core::list_meetings(&st.data_dir())
        .iter()
        .filter(|m| m.status != recap_core::Status::Recording)
        .take(3)
        .filter_map(|m| {
            let s = storage::summarize(m);
            let title = s.title.unwrap_or_else(|| labels.untitled.clone());
            let title = if title.chars().count() > 42 { format!("{}…", title.chars().take(41).collect::<String>()) } else { title };
            MenuItem::with_id(app, format!("meeting:{}", m.id), title, true, None::<&str>).ok()
        })
        .collect();
    let recent_header = MenuItem::with_id(app, "recent", &labels.recent, false, None::<&str>)?;

    let mut items: Vec<&dyn IsMenuItem<Wry>> = vec![&record, &open];
    if !recent.is_empty() {
        items.push(&sep1);
        items.push(&recent_header);
        for r in &recent { items.push(r); }
    }
    items.push(&sep2);
    items.push(&quit);
    Menu::with_items(app, &items)
}

pub fn init(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_menu(app)?;
    let builder = TrayIconBuilder::with_id(TRAY_ID)
        .icon(idle_icon())
        .tooltip("Afterword")
        .menu(&menu)
        // Windows: left click opens the window, right click the menu. macOS: click opens the menu.
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            match id {
                "record" => recording::toggle(app),
                "open" => crate::show_main(app),
                "quit" => app.exit(0),
                _ => {
                    if let Some(mid) = id.strip_prefix("meeting:") {
                        crate::show_main(app);
                        let _ = app.emit(events::NAVIGATE, serde_json::json!({ "view": "meeting", "id": mid }));
                    }
                }
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                if !cfg!(target_os = "macos") {
                    crate::show_main(tray.app_handle());
                }
            }
        });
    #[cfg(target_os = "macos")]
    let builder = builder.icon_as_template(true);
    builder.build(app)?;
    Ok(())
}

/// Rebuild the menu and icon after recording or the meeting list changed.
pub fn refresh(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return };
    if let Ok(menu) = build_menu(app) {
        let _ = tray.set_menu(Some(menu));
    }
    let rec = recording::is_active(app);
    let _ = tray.set_icon(Some(if rec { recording_icon() } else { idle_icon() }));
    #[cfg(target_os = "macos")]
    let _ = tray.set_icon_as_template(!rec);
    let _ = tray.set_tooltip(Some(if rec { "Afterword — Recording" } else { "Afterword" }));
}
