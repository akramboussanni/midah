//! Global hotkeys on Wayland, where an app can't watch the keyboard itself: the desktop owns the
//! keys and tells Midah when one is pressed (the GlobalShortcuts portal).
//!
//! The desktop asks the user to approve each shortcut once and remembers it, with its key, by the
//! shortcut's id, so every sound keeps one id for good. The portal has no way to change a key after
//! that. On KDE Midah asks the shortcut service directly; elsewhere the user changes it in the
//! desktop's settings. Either way the desktop tells us the key it really uses.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut, Shortcut};
use ashpd::desktop::Session;
use ashpd::zbus::{self, zvariant::Value};
use ashpd::WindowIdentifier;
use futures_util::StreamExt;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tracing::{info, warn};

use crate::hotkeys::{HotkeyAction, HotkeyBinding, HotkeyManager, HotkeyStatus, Modifiers};

const APP_ID: &str = "io.github.akramboussanni.midah";

pub enum Msg {
    /// The hotkeys in Midah changed.
    Changed,
    /// The user pressed a new key for this binding.
    Picked(String),
    /// Show the desktop's own page for these shortcuts.
    Configure,
}

pub fn on_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

fn on_kde() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").map_or(false, |d| d.split(':').any(|d| d == "KDE"))
}

const KDE: &str = "org.kde.kglobalaccel";

async fn kde_call<B>(bus: &zbus::Connection, method: &str, body: &B) -> zbus::Result<zbus::Message>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    bus.call_method(Some(KDE), "/kglobalaccel", Some("org.kde.KGlobalAccel"), method, body).await
}

/// KDE keeps (and may keep blocking) shortcuts Midah no longer asks for. Take ours out, so a
/// hotkey that was cleared and set again is asked for afresh.
async fn forget_removed(bus: &zbus::Connection, want: &[Wanted]) -> zbus::Result<()> {
    let reply = kde_call(bus, "getComponent", &(APP_ID,)).await?;
    let path: zbus::zvariant::OwnedObjectPath = reply.body().deserialize()?;
    let reply = bus.call_method(Some(KDE), &path, Some("org.kde.kglobalaccel.Component"), "shortcutNames", &()).await?;
    let names: Vec<String> = reply.body().deserialize()?;
    for name in names.iter().filter(|n| !want.iter().any(|w| &w.id == *n)) {
        kde_call(bus, "unregister", &(APP_ID, name)).await?;
    }
    Ok(())
}

/// Gives an approved shortcut another key. Err holds what to tell the user.
async fn kde_set_key(bus: &zbus::Connection, w: &Wanted, key: i32) -> zbus::Result<Result<(), String>> {
    // Unique and friendly name, the same for its app, the same for its context, keys, default keys.
    type Owner = (String, String, String, String, String, String, Vec<i32>, Vec<i32>);
    // KDE silently drops a key that's taken, which would leave the hotkey without one.
    let owners: Vec<Owner> = kde_call(bus, "getGlobalShortcutsByKey", &(key,)).await?.body().deserialize()?;
    if let Some(o) = owners.iter().find(|o| !(o.0 == w.id && o.2 == APP_ID)) {
        let app = if o.2 == APP_ID { String::new() } else { format!(" ({})", o.3) };
        return Ok(Err(format!("That key is already used for \"{}\"{app}", o.1)));
    }
    kde_call(bus, "setForeignShortcut", &(vec![APP_ID, &w.id, "Midah", &w.description], vec![key])).await?;
    Ok(Ok(()))
}

/// A key as Qt numbers them, for KDE.
fn qt_key(key: &str, m: &Modifiers) -> Option<i32> {
    let trigger = trigger(key, m, true)?;
    let mut code = 0;
    let mut rest = trigger.as_str();
    for (part, bit) in [("CTRL+", 0x0400_0000), ("ALT+", 0x0800_0000), ("SHIFT+", 0x0200_0000), ("LOGO+", 0x1000_0000), ("NUM+", 0x2000_0000)] {
        if let Some(r) = rest.strip_prefix(part) {
            code |= bit;
            rest = r;
        }
    }
    let key = match rest {
        "space" => 0x20,
        "Escape" => 0x0100_0000,
        "Tab" => 0x0100_0001,
        "BackSpace" => 0x0100_0003,
        "Return" => 0x0100_0004,
        "Insert" => 0x0100_0006,
        "Delete" => 0x0100_0007,
        "Pause" => 0x0100_0008,
        "Print" => 0x0100_0009,
        "Home" => 0x0100_0010,
        "End" => 0x0100_0011,
        "Left" => 0x0100_0012,
        "Up" => 0x0100_0013,
        "Right" => 0x0100_0014,
        "Down" => 0x0100_0015,
        "Page_Up" => 0x0100_0016,
        "Page_Down" => 0x0100_0017,
        "Scroll_Lock" => 0x0100_0026,
        k if k.len() == 1 => k.to_ascii_uppercase().as_bytes()[0] as i32,
        k if k.starts_with('U') => {
            let c = char::from_u32(u32::from_str_radix(&k[1..], 16).ok()?)?;
            c.to_uppercase().next()? as i32
        }
        k => 0x0100_002F + k.strip_prefix('F')?.parse::<i32>().ok()?,
    };
    Some(code | key)
}

/// A trigger in the form portals take, like "CTRL+ALT+a" (XKB key names).
pub fn trigger(key: &str, m: &Modifiers, kde: bool) -> Option<String> {
    let mut chars = key.chars();
    let (name, numpad) = match (chars.next()?, chars.next()) {
        (c, None) if c.is_ascii_alphanumeric() => (c.to_ascii_lowercase().to_string(), false),
        (' ', None) => ("space".into(), false),
        (c, None) => (format!("U{:04X}", c as u32), false),
        _ => {
            let upper = key.to_ascii_uppercase();
            let digit = upper.strip_prefix("NUM").filter(|d| d.len() == 1 && d.as_bytes()[0].is_ascii_digit());
            match (digit, upper.as_str()) {
                (Some(d), _) => (d.to_string(), true),
                (_, "SPACE") => ("space".into(), false),
                (_, "ENTER" | "RETURN") => ("Return".into(), false),
                (_, "ESCAPE") => ("Escape".into(), false),
                (_, "BACKSPACE") => ("BackSpace".into(), false),
                (_, "ARROWUP") => ("Up".into(), false),
                (_, "ARROWDOWN") => ("Down".into(), false),
                (_, "ARROWLEFT") => ("Left".into(), false),
                (_, "ARROWRIGHT") => ("Right".into(), false),
                (_, "PAGEUP") => ("Page_Up".into(), false),
                (_, "PAGEDOWN") => ("Page_Down".into(), false),
                (_, "SCROLLLOCK") => ("Scroll_Lock".into(), false),
                (_, "PRINTSCREEN") => ("Print".into(), false),
                (_, "TAB" | "INSERT" | "DELETE" | "HOME" | "END" | "PAUSE") => {
                    (format!("{}{}", &upper[..1], upper[1..].to_lowercase()), false)
                }
                (_, f) if f.starts_with('F') && f[1..].parse::<u8>().map_or(false, |n| (1..=35).contains(&n)) => (upper.clone(), false),
                _ => return None,
            }
        }
    };
    // KDE goes by what the keys type: Shift+1 is just "!" there.
    let symbol = key.chars().count() == 1 && !key.chars().all(char::is_alphanumeric) && key != " ";
    let shift = m.shift && !(kde && symbol);
    let mut out = String::new();
    for (on, part) in [(m.ctrl, "CTRL+"), (m.alt, "ALT+"), (shift, "SHIFT+"), (m.meta, "LOGO+"), (numpad, "NUM+")] {
        if on {
            out.push_str(part);
        }
    }
    Some(out + &name)
}

#[derive(Clone, PartialEq)]
struct Wanted {
    id: String,
    description: String,
    /// The key to suggest; none if portals have no name for it, so the user picks one there.
    trigger: Option<String>,
    action: ActionKey,
}

/// HotkeyAction, comparable.
#[derive(Clone, PartialEq)]
enum ActionKey {
    Play(String),
    Stop,
    PauseLast,
    ResumeLast,
    StopLast,
}

impl From<&ActionKey> for HotkeyAction {
    fn from(a: &ActionKey) -> Self {
        match a {
            ActionKey::Play(id) => HotkeyAction::PlaySound { sound_id: id.clone() },
            ActionKey::PauseLast => HotkeyAction::PauseLast,
            ActionKey::ResumeLast => HotkeyAction::ResumeLast,
            ActionKey::StopLast => HotkeyAction::StopLast,
            ActionKey::Stop => HotkeyAction::StopAllSounds,
        }
    }
}

fn wanted(bindings: Vec<HotkeyBinding>) -> Vec<Wanted> {
    let kde = on_kde();
    let mut list: Vec<Wanted> = bindings
        .into_iter()
        .filter_map(|b| {
            let trigger = trigger(&b.key, &b.modifiers, kde);
            let (description, action) = match b.action {
                HotkeyAction::PlaySound { sound_id } => {
                    let sound = crate::database::get_sound_by_id(&sound_id).ok().flatten()?;
                    let name = sound.display_name.filter(|n| !n.is_empty()).unwrap_or(sound.name);
                    (format!("Play {}", name), ActionKey::Play(sound_id))
                }
                HotkeyAction::PauseLast => ("Pause last played sound".to_string(), ActionKey::PauseLast),
                HotkeyAction::ResumeLast => ("Resume last paused sound".to_string(), ActionKey::ResumeLast),
                HotkeyAction::StopLast => ("Stop last played sound".to_string(), ActionKey::StopLast),
                HotkeyAction::StopAllSounds => ("Stop all sounds".to_string(), ActionKey::Stop),
            };
            Some(Wanted { id: b.id, description, trigger, action })
        })
        .collect();
    list.sort_by(|a, b| a.id.cmp(&b.id));
    list
}

fn write_if_changed(path: &Path, bytes: &[u8]) -> std::io::Result<bool> {
    if std::fs::read(path).ok().as_deref() == Some(bytes) {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, bytes)?;
    Ok(true)
}

/// Portals only know apps by a desktop file with their id. The packages install one under
/// another name and AppImages none at all, so keep a hidden one of our own.
fn ensure_desktop_file() -> std::io::Result<bool> {
    let Some(data) = dirs::data_dir() else { return Ok(false) };
    let exe = std::env::var("APPIMAGE").ok().map(Into::into).map_or_else(std::env::current_exe, Ok)?;
    let exec = exe.to_string_lossy().replace('\\', "\\\\\\\\").replace('"', "\\\\\"").replace('%', "%%");
    let _ = write_if_changed(
        &data.join(format!("icons/hicolor/128x128/apps/{APP_ID}.png")),
        include_bytes!("../../../icons/128x128.png"),
    );
    let entry = format!("[Desktop Entry]\nType=Application\nName=Midah\nExec=\"{exec}\"\nIcon={APP_ID}\nNoDisplay=true\n");
    write_if_changed(&data.join(format!("applications/{APP_ID}.desktop")), entry.as_bytes())
}

async fn register_app() {
    if let Err(e) = ensure_desktop_file() {
        warn!("Couldn't write Midah's desktop file: {e}");
    }
    let mut last = None;
    // The portal needs a moment to notice a desktop file that was just written.
    for _ in 0..6 {
        match ashpd::register_host_app(APP_ID.parse().expect("valid app id")).await {
            Ok(()) => return,
            Err(e) => last = Some(e),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    // Portals before 1.20 don't have this; they go by how the app was started.
    if let Some(e) = last {
        info!("Couldn't register with the desktop portal: {e}");
    }
}

pub fn start(app: AppHandle, manager: Arc<HotkeyManager>) -> UnboundedSender<Msg> {
    let (tx, rx) = unbounded_channel();
    // Its own thread: window handles can't move between threads.
    std::thread::spawn(move || {
        if let Err(e) = tauri::async_runtime::block_on(run(&app, &manager, rx)) {
            warn!("Wayland hotkeys unavailable: {e}");
            manager.set_portal_active(false);
            publish(&app, &manager, |s| {
                *s = HotkeyStatus { backend: "x11".into(), error: Some(e.to_string()), ..Default::default() }
            });
        }
    });
    tx
}

fn publish(app: &AppHandle, manager: &HotkeyManager, f: impl FnOnce(&mut HotkeyStatus)) {
    let _ = app.emit("hotkey-status", manager.update_status(f));
}

fn triggers(wanted: &[Wanted], got: &[Shortcut]) -> HashMap<String, String> {
    wanted
        .iter()
        .map(|w| {
            let t = got.iter().find(|s| s.id() == w.id).map(|s| s.trigger_description()).unwrap_or_default();
            (w.id.clone(), t.to_string())
        })
        .collect()
}

/// Midah's window, so the desktop keeps its dialog in front of it.
async fn window(app: &AppHandle) -> Option<WindowIdentifier> {
    let window = app.get_webview_window("main")?;
    // Only a window that's on screen can be a parent; asking for a hidden one is a protocol
    // error, which would end the app.
    if !window.is_visible().unwrap_or(false) {
        return None;
    }
    let (surface, display) = (window.window_handle().ok()?.as_raw(), window.display_handle().ok()?.as_raw());
    WindowIdentifier::from_raw_handle(&surface, Some(&display)).await
}

/// Whether the desktop would see the same list; a different key alone changes nothing for it.
fn same_shortcuts(a: &[Wanted], b: &[Wanted]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.id == b.id && a.description == b.description)
}

async fn bind(
    portal: &GlobalShortcuts<'_>,
    session: &Session<'_, GlobalShortcuts<'_>>,
    list: &[NewShortcut],
    parent: Option<&WindowIdentifier>,
) -> ashpd::Result<Vec<Shortcut>> {
    Ok(portal.bind_shortcuts(session, list, parent).await?.response()?.shortcuts().to_vec())
}

async fn run(app: &AppHandle, manager: &HotkeyManager, mut rx: UnboundedReceiver<Msg>) -> ashpd::Result<()> {
    register_app().await;
    // Let the window appear before anything asks for it (see `window`).
    for _ in 0..50 {
        if app.get_webview_window("main").map_or(false, |w| w.is_visible().unwrap_or(false)) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let portal = GlobalShortcuts::new().await?;
    let version: u32 = portal.get_property("version").await?;
    let mut activated = Box::pin(portal.receive_activated().await?);
    let mut changed = Box::pin(portal.receive_shortcuts_changed().await?);
    manager.set_portal_active(true);
    publish(app, manager, |s| {
        s.backend = "portal".into();
        s.can_configure = version >= 2;
        s.can_set = on_kde();
    });

    let mut session: Option<Session<'_, GlobalShortcuts<'_>>> = None;
    let mut bound: Vec<Wanted> = Vec::new();
    loop {
        let want = wanted(manager.get_bindings());
        if !same_shortcuts(&want, &bound) {
            // A session takes one list, so each change needs a new one. The old one goes first:
            // ending a session also switches off its shortcuts.
            if let Some(old) = session.take() {
                let _ = old.close().await;
            }
            if on_kde() {
                if let Err(e) = forget_removed(portal.connection(), &want).await {
                    tracing::debug!("Couldn't clean up removed hotkeys: {e}");
                }
            }
            bound = want;
            let list: Vec<NewShortcut> = bound
                .iter()
                .map(|w| NewShortcut::new(&w.id, &w.description).preferred_trigger(w.trigger.as_deref()))
                .collect();
            publish(app, manager, |s| s.waiting = true);
            let parent = window(app).await;
            let new = portal.create_session().await?;
            // Returns once the user has answered the desktop's dialog, if it needs to ask.
            let answer = bind(&portal, &new, &list, parent.as_ref()).await;
            session = Some(new);
            let (got, error) = match answer {
                Ok(got) => (got, None),
                Err(ashpd::Error::Response(_)) => (Vec::new(), None),
                Err(e) => {
                    warn!("Couldn't set hotkeys: {e}");
                    (Vec::new(), Some(e.to_string()))
                }
            };
            let map = triggers(&bound, &got);
            info!("Hotkeys set with the desktop: {} of {} active", map.values().filter(|t| !t.is_empty()).count(), bound.len());
            publish(app, manager, |s| {
                s.waiting = false;
                s.error = error;
                s.triggers = map;
                s.rejected.clear();
            });
        }
        tokio::select! {
            msg = rx.recv() => match msg {
                // A change often comes as remove + add; take them as one.
                Some(Msg::Changed) => tokio::time::sleep(Duration::from_millis(150)).await,
                Some(Msg::Picked(id)) => {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    let want = wanted(manager.get_bindings());
                    // A new one, or one the user hasn't approved: that takes asking, above.
                    let approved = manager.update_status(|_| {}).triggers.get(&id).map_or(false, |t| !t.is_empty());
                    let known = bound.iter().any(|w| w.id == id);
                    if known && !approved {
                        bound.retain(|w| w.id != id);
                        if on_kde() {
                            let _ = forget_removed(portal.connection(), &bound).await;
                        }
                    } else if let Some(w) = want.iter().find(|w| known && on_kde() && w.id == id) {
                        let picked = manager.get_bindings().into_iter().find(|b| b.id == id);
                        let problem = match picked.and_then(|b| qt_key(&b.key, &b.modifiers)) {
                            None => Some("That key can't be used as a hotkey".to_string()),
                            Some(key) => match kde_set_key(portal.connection(), w, key).await {
                                Ok(r) => r.err(),
                                Err(e) => Some(format!("Couldn't change the key: {e}")),
                            },
                        };
                        info!("Changed the key for {}: {}", w.description, problem.as_deref().unwrap_or("ok"));
                        publish(app, manager, |s| {
                            s.rejected.clear();
                            if let Some(p) = problem {
                                s.rejected.insert(id, p);
                            }
                        });
                    }
                }
                Some(Msg::Configure) => {
                    if let Some(s) = &session {
                        let options: HashMap<&str, Value<'_>> = HashMap::new();
                        if let Err(e) = portal.call_method("ConfigureShortcuts", &(s, "", options)).await {
                            warn!("Couldn't open the desktop's shortcut settings: {e}");
                        }
                    }
                }
                None => return Ok(()),
            },
            Some(a) = activated.next() => {
                if let Some(w) = bound.iter().find(|w| w.id == a.shortcut_id()) {
                    info!("Hotkey pressed: {}", w.description);
                    manager.trigger((&w.action).into()).await;
                }
            }
            Some(c) = changed.next() => {
                let map = triggers(&bound, c.shortcuts());
                publish(app, manager, |s| s.triggers = map);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keys_the_way_qt_does() {
        let none = Modifiers::default();
        let ctrl = Modifiers { ctrl: true, ..none };
        let shift = Modifiers { shift: true, ..none };
        assert_eq!(qt_key("K", &Modifiers { alt: true, ..ctrl }), Some(0x0C00_004B));
        assert_eq!(qt_key("1", &ctrl), Some(0x0400_0031));
        assert_eq!(qt_key("!", &shift), Some(0x21));
        assert_eq!(qt_key("A", &shift), Some(0x0200_0041));
        assert_eq!(qt_key("Num1", &none), Some(0x2000_0031));
        assert_eq!(qt_key("F1", &none), Some(0x0100_0030));
        assert_eq!(qt_key("F12", &none), Some(0x0100_003B));
        assert_eq!(qt_key("U", &none), Some(0x55));
        assert_eq!(qt_key("é", &none), Some(0xC9));
        assert_eq!(qt_key("Dead", &none), None);
    }

    #[test]
    fn names_keys_the_way_portals_expect() {
        let none = Modifiers::default();
        let ctrl_alt = Modifiers { ctrl: true, alt: true, ..none };
        assert_eq!(trigger("A", &ctrl_alt, true).as_deref(), Some("CTRL+ALT+a"));
        assert_eq!(trigger("1", &Modifiers { shift: true, ..none }, true).as_deref(), Some("SHIFT+1"));
        assert_eq!(trigger("F9", &none, true).as_deref(), Some("F9"));
        assert_eq!(trigger("NUM4", &none, true).as_deref(), Some("NUM+4"));
        assert_eq!(trigger("-", &ctrl_alt, true).as_deref(), Some("CTRL+ALT+U002D"));
        assert_eq!(trigger("PageUp", &none, true).as_deref(), Some("Page_Up"));
        assert_eq!(trigger("Delete", &none, true).as_deref(), Some("Delete"));
        let shift = Modifiers { shift: true, ..none };
        assert_eq!(trigger("!", &shift, true).as_deref(), Some("U0021"));
        assert_eq!(trigger("!", &shift, false).as_deref(), Some("SHIFT+U0021"));
        assert_eq!(trigger("Dead", &none, true), None);
        assert_eq!(trigger("", &none, true), None);
    }
}
