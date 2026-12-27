//! Closing the main window can hide it without ending the audio or shortcut sessions.
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, WindowEvent,
};

const KEY: &str = "close_to_tray";
const ID: &str = "midah";
static ENABLED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "linux")]
fn has_host() -> bool {
    use gtk::gio::{self, prelude::DBusProxyExt};
    gio::DBusProxy::for_bus_sync(
        gio::BusType::Session, gio::DBusProxyFlags::DO_NOT_AUTO_START, None,
        "org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher", None::<&gio::Cancellable>,
    ).ok().and_then(|p| p.cached_property("IsStatusNotifierHostRegistered"))
        .and_then(|v| v.get::<bool>()).unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn has_host() -> bool { true }

pub fn restore(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn install(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "tray-show", "Show Midah", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "tray-quit", "Quit Midah", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &quit])?;
    let icon = app.default_window_icon().expect("Midah has a bundled window icon");
    TrayIconBuilder::with_id(ID)
        .icon(icon.clone())
        .tooltip("Midah")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray-show" => restore(app),
            "tray-quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(event, TrayIconEvent::Click {
                button: MouseButton::Left, button_state: MouseButtonState::Up, ..
            }) {
                restore(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

fn apply(app: &AppHandle, enabled: bool) -> Result<(), String> {
    if enabled && !has_host() {
        return Err("No system tray detected. Enable a tray on your desktop first.".into());
    }
    if let Some(icon) = app.tray_by_id(ID) {
        icon.set_visible(enabled).map_err(|e| e.to_string())?;
    } else if enabled {
        // tray-icon loads AppIndicator dynamically and panics if neither library exists.
        #[cfg(target_os = "linux")]
        if !["libayatana-appindicator3.so.1", "libappindicator3.so.1"].iter()
            .any(|lib| unsafe { libloading::Library::new(lib) }.is_ok()) {
            return Err("Install AppIndicator or Ayatana AppIndicator to use the tray.".into());
        }
        install(app).map_err(|e| e.to_string())?;
    }
    ENABLED.store(enabled, Ordering::Release);
    Ok(())
}

pub fn init(app: &AppHandle) {
    if crate::database::get_setting(KEY).ok().flatten().as_deref() == Some("true") {
        if let Err(e) = apply(app, true) {
            tracing::warn!("Close to tray unavailable: {e}");
        }
    }
}

#[tauri::command]
pub fn close_to_tray_enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}

#[tauri::command]
pub fn set_close_to_tray(app: AppHandle, enabled: bool) -> Result<(), String> {
    let previous = close_to_tray_enabled();
    apply(&app, enabled)?;
    if let Err(e) = crate::database::save_setting(KEY, &enabled.to_string()) {
        let _ = apply(&app, previous);
        return Err(e.to_string());
    }
    Ok(())
}

pub fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event {
        if window.label() == "main" && close_to_tray_enabled()
            && window.app_handle().tray_by_id(ID).is_some() && has_host()
            && window.hide().is_ok()
        {
            api.prevent_close();
            tracing::info!("Midah hidden in the system tray");
        }
    }
}
