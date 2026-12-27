use anyhow::Result;
use chrono::{DateTime, Utc};
use rdev::{listen, Event, EventType, Key};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::AppHandle;
use tokio::sync::mpsc;
use once_cell::sync::OnceCell;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum HotkeyAction {
    PlaySound { sound_id: String },
    StopAllSounds,
    PauseLast,
    ResumeLast,
    StopLast,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hotkey {
    pub key: String,
    pub modifiers: Modifiers,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotkeyBinding {
    pub id: String,
    pub key: String,
    pub modifiers: Modifiers,
    pub action: HotkeyAction,
    pub sound_id: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, Default)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

#[derive(Debug)]
pub struct HotkeyManager {
    bindings: Mutex<HashMap<String, HotkeyBinding>>,
    key_map: Mutex<HashMap<(String, Modifiers), String>>,
    event_sender: mpsc::Sender<HotkeyAction>,
    held: Mutex<std::collections::HashSet<Key>>,
    modifier_state: Mutex<Modifiers>,
    status: Mutex<HotkeyStatus>,
    /// The desktop delivers the hotkeys; ignore what rdev sees, or they'd fire twice.
    portal_active: AtomicBool,
    #[cfg(target_os = "linux")]
    portal: OnceCell<mpsc::UnboundedSender<crate::external::shortcuts_portal::Msg>>,
}

/// How hotkeys work on this system, for the settings page.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyStatus {
    /// "native", "portal" (Wayland, through the desktop) or "x11" (Wayland without the portal).
    pub backend: String,
    pub error: Option<String>,
    /// The desktop is asking the user to approve shortcuts.
    pub waiting: bool,
    /// Portal: the key the desktop uses per binding id; empty when it isn't active.
    pub triggers: HashMap<String, String>,
    pub can_configure: bool,
    /// Midah can change the key itself; otherwise it's done in the desktop's settings.
    pub can_set: bool,
    /// Why the last key picked for a binding wasn't taken.
    pub rejected: HashMap<String, String>,
}

/// One spelling per key: the UI says "Enter" and " ", rdev's names here are "ENTER" and "SPACE".
fn normalize_key(key: &str) -> String {
    if key == " " { "SPACE".into() } else { key.to_uppercase() }
}

impl HotkeyManager {
    pub fn new(event_sender: mpsc::Sender<HotkeyAction>) -> Self {
        Self {
            bindings: Mutex::new(HashMap::new()),
            key_map: Mutex::new(HashMap::new()),
            event_sender,
            held: Mutex::default(),
            modifier_state: Mutex::new(Modifiers::default()),
            status: Mutex::new(HotkeyStatus { backend: "native".into(), ..Default::default() }),
            portal_active: AtomicBool::new(false),
            #[cfg(target_os = "linux")]
            portal: OnceCell::new(),
        }
    }

    pub fn update_status(&self, f: impl FnOnce(&mut HotkeyStatus)) -> HotkeyStatus {
        let mut s = self.status.lock().unwrap();
        f(&mut s);
        s.clone()
    }

    #[cfg(target_os = "linux")]
    pub fn set_portal_active(&self, on: bool) {
        self.portal_active.store(on, Ordering::Relaxed);
    }

    #[cfg(target_os = "linux")]
    pub async fn trigger(&self, action: HotkeyAction) {
        let _ = self.event_sender.send(action).await;
    }

    fn changed(&self) {
        #[cfg(target_os = "linux")]
        if let Some(tx) = self.portal.get() {
            let _ = tx.send(crate::external::shortcuts_portal::Msg::Changed);
        }
    }

    pub fn add_binding(&self, key: String, modifiers: Modifiers, action: HotkeyAction, sound_id: Option<String>) -> anyhow::Result<String> {
        self.add_binding_with_persist(key, modifiers, action, sound_id, true)
    }

    pub fn add_binding_no_persist(&self, key: String, modifiers: Modifiers, action: HotkeyAction, sound_id: Option<String>) -> anyhow::Result<String> {
        self.add_binding_with_persist(key, modifiers, action, sound_id, false)
    }

    fn add_binding_with_persist(&self, key: String, modifiers: Modifiers, action: HotkeyAction, sound_id: Option<String>, persist: bool) -> anyhow::Result<String> {
        let id = match &action {
            HotkeyAction::PlaySound { sound_id } => format!("sound_{}", sound_id),
            HotkeyAction::StopAllSounds => "global_stop".to_string(),
            HotkeyAction::PauseLast => "global_pause_last".to_string(),
            HotkeyAction::ResumeLast => "global_resume_last".to_string(),
            HotkeyAction::StopLast => "global_stop_last".to_string(),
        };
        let binding = HotkeyBinding {
            id: id.clone(),
            key: key.clone(),
            modifiers,
            action: action.clone(),
            sound_id: sound_id.clone(),
            created_at: Utc::now(),
        };
        let old = self.bindings.lock().unwrap().insert(id.clone(), binding);
        {
            let mut key_map = self.key_map.lock().unwrap();
            if let Some(old) = old {
                key_map.remove(&(normalize_key(&old.key), old.modifiers));
            }
            key_map.insert((normalize_key(&key), modifiers), id.clone());
        }
        #[cfg(target_os = "linux")]
        if let Some(tx) = self.portal.get() {
            let _ = tx.send(crate::external::shortcuts_portal::Msg::Picked(id.clone()));
        }

        if persist {
            if let HotkeyAction::PlaySound { sound_id: _ } = action {
                if let Some(ref s_id) = sound_id {
                    let hotkey = crate::hotkeys::Hotkey { key, modifiers };
                    crate::database::update_sound_hotkey(s_id, Some(&hotkey))?;
                }
            }
        }
        Ok(id)
    }

    pub fn remove_binding(&self, id: &str) -> bool {
        let mut bindings = self.bindings.lock().unwrap();
        if let Some(binding) = bindings.remove(id) {
            self.key_map.lock().unwrap().remove(&(normalize_key(&binding.key), binding.modifiers));
            self.changed();
            if id == "global_stop" {
                let _ = crate::database::remove_hotkey_binding(id);
            }
            true
        } else {
            false
        }
    }

    pub fn update_binding(&self, id: &str, key: String, modifiers: Modifiers) -> bool {
        let mut bindings = self.bindings.lock().unwrap();
        if let Some(binding) = bindings.get_mut(id) {
            self.key_map.lock().unwrap().remove(&(normalize_key(&binding.key), binding.modifiers));
            binding.key = key.clone();
            binding.modifiers = modifiers;
            self.key_map.lock().unwrap().insert((normalize_key(&key), modifiers), id.to_string());
            self.changed();
            true
        } else {
            false
        }
    }

    pub fn get_bindings(&self) -> Vec<HotkeyBinding> {
        self.bindings.lock().unwrap().values().cloned().collect()
    }

    pub fn handle_event(&self, event: &Event) {
        if self.portal_active.load(Ordering::Relaxed) {
            return;
        }
        match event.event_type {
            EventType::KeyPress(key) => {
                self.update_modifier_state(key, true);
                
                let key_str = key_to_string(key);
                
                if !is_modifier_key(key) {
                    let current_modifiers = *self.modifier_state.lock().unwrap();
                    let first = self.held.lock().unwrap().insert(key);
                    let bindings = self.bindings.lock().unwrap();
                    let key_map = self.key_map.lock().unwrap();
                    // The UI stores what a key types ("!"), which rdev only sometimes knows.
                    let typed = event.name.as_deref().map(normalize_key);
                    let shifted = current_modifiers.shift.then(|| us_shifted_digit(&key_str)).flatten();

                    if let Some(binding_id) = [Some(key_str), typed, shifted]
                        .into_iter()
                        .flatten()
                        .find_map(|k| key_map.get(&(k, current_modifiers)))
                    {
                        if let Some(binding) = bindings.get(binding_id) {
                            if !first && !matches!(binding.action, HotkeyAction::PlaySound { .. }) { return; }
                            let _ = self.event_sender.blocking_send(binding.action.clone());
                        }
                    }
                }
            }
            EventType::KeyRelease(key) => {
                self.held.lock().unwrap().remove(&key);
                self.update_modifier_state(key, false);
            }
            _ => {}
        }
    }

    fn update_modifier_state(&self, key: Key, pressed: bool) {
        let mut modifier_state = self.modifier_state.lock().unwrap();
        match key {
            Key::ControlLeft | Key::ControlRight => modifier_state.ctrl = pressed,
            Key::Alt | Key::AltGr => modifier_state.alt = pressed,
            Key::ShiftLeft | Key::ShiftRight => modifier_state.shift = pressed,
            Key::MetaLeft | Key::MetaRight => modifier_state.meta = pressed,
            _ => {}
        }
    }

    pub fn start_listening(self: Arc<Self>) {
        std::thread::spawn(move || {
            if let Err(e) = listen(move |event| {
                self.handle_event(&event);
            }) {
                tracing::error!("rdev listen failed: {:?}", e);
            }
        });
    }
}

pub static HOTKEY_MANAGER: OnceCell<Arc<HotkeyManager>> = OnceCell::new();

#[tauri::command]
pub async fn register_hotkey(_app: AppHandle, key: String, modifiers: Modifiers, sound_id: String) -> Result<String, String> {
    if let Some(manager) = HOTKEY_MANAGER.get() {
        if manager.get_bindings().iter().any(|b| b.id.starts_with("global_")
            && b.modifiers == modifiers && normalize_key(&b.key) == normalize_key(&key)) {
            return Err("That shortcut is assigned to playback.".into());
        }
        let id = manager.add_binding(
            key,
            modifiers,
            HotkeyAction::PlaySound { sound_id: sound_id.clone() },
            Some(sound_id),
        ).map_err(|e| e.to_string())?;
        Ok(id)
    } else {
        Err("Hotkey manager not initialized".into())
    }
}

#[tauri::command]
pub async fn unregister_hotkey(_app: AppHandle, binding_id: String) -> Result<(), String> {
    if let Some(manager) = HOTKEY_MANAGER.get() {
        if manager.remove_binding(&binding_id) {
            Ok(())
        } else {
            Err("Binding not found".into())
        }
    } else {
        Err("Hotkey manager not initialized".into())
    }
}

#[tauri::command]
pub async fn update_hotkey(_app: AppHandle, binding_id: String, key: String, modifiers: Modifiers) -> Result<(), String> {
    if let Some(manager) = HOTKEY_MANAGER.get() {
        if manager.update_binding(&binding_id, key, modifiers) {
            Ok(())
    } else {
            Err("Binding not found".into())
}
    } else {
        Err("Hotkey manager not initialized".into())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrontendHotkeyBinding {
    pub id: String,
    pub hotkey: String,
    pub action: String,
    #[serde(rename = "soundId")]
    pub sound_id: Option<String>,
    #[serde(rename = "createdAt")]
    pub created_at: String,
}

impl From<HotkeyBinding> for FrontendHotkeyBinding {
    fn from(binding: HotkeyBinding) -> Self {
        let hotkey_string = hotkey_to_string(&binding.key, &binding.modifiers);
        let action_string = match binding.action {
            HotkeyAction::PlaySound { .. } => "PlaySound".to_string(),
            action => format!("{action:?}"),
        };
        
        FrontendHotkeyBinding {
            id: binding.id,
            hotkey: hotkey_string,
            action: action_string,
            sound_id: binding.sound_id,
            created_at: binding.created_at.to_rfc3339(),
        }
    }
}

fn hotkey_to_string(key: &str, modifiers: &Modifiers) -> String {
    let mut parts = Vec::new();
    if modifiers.ctrl { parts.push("Ctrl"); }
    if modifiers.alt { parts.push("Alt"); }
    if modifiers.shift { parts.push("Shift"); }
    if modifiers.meta { parts.push("Meta"); }
    if !key.is_empty() { parts.push(key); }
    parts.join("+")
}

#[tauri::command]
pub async fn get_hotkey_bindings(_app: AppHandle) -> Result<Vec<FrontendHotkeyBinding>, String> {
    if let Some(manager) = HOTKEY_MANAGER.get() {
        let bindings = manager.get_bindings();
        Ok(bindings.into_iter().map(FrontendHotkeyBinding::from).collect())
    } else {
        Err("Hotkey manager not initialized".into())
    }
}

#[tauri::command]
pub async fn set_playback_hotkey(id: String, hotkey: Option<Hotkey>) -> Result<(), String> {
    let manager = HOTKEY_MANAGER.get().ok_or("Hotkey manager not initialized")?;
    let action = match id.as_str() {
        "global_stop" => HotkeyAction::StopAllSounds,
        "global_pause_last" => HotkeyAction::PauseLast,
        "global_resume_last" => HotkeyAction::ResumeLast,
        "global_stop_last" => HotkeyAction::StopLast,
        _ => return Err("Unknown playback shortcut".into()),
    };
    if let Some(Hotkey { key, modifiers }) = hotkey {
        if manager.get_bindings().iter().any(|b| b.id != id && b.modifiers == modifiers && normalize_key(&b.key) == normalize_key(&key)) {
            return Err("That shortcut is already assigned.".into());
        }
        crate::database::save_hotkey_binding(&HotkeyBinding {
            id: id.clone(), key: key.clone(), modifiers, action: action.clone(),
            sound_id: None, created_at: Utc::now(),
        }).map_err(|e| e.to_string())?;
        manager.add_binding_no_persist(key, modifiers, action, None).map_err(|e| e.to_string())?;
    } else {
        crate::database::remove_hotkey_binding(&id).map_err(|e| e.to_string())?;
        manager.remove_binding(&id);
    }
    if id == "global_stop" {
        crate::database::save_setting("hotkey_stop_playback", "").map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub async fn get_hotkey_status() -> Result<HotkeyStatus, String> {
    let manager = HOTKEY_MANAGER.get().ok_or("Hotkey manager not initialized")?;
    Ok(manager.update_status(|_| {}))
}

/// Opens the desktop's own settings page for Midah's hotkeys.
#[tauri::command]
pub async fn open_hotkey_settings() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if let Some(tx) = HOTKEY_MANAGER.get().and_then(|m| m.portal.get()) {
        let _ = tx.send(crate::external::shortcuts_portal::Msg::Configure);
    }
    Ok(())
}

pub fn init_hotkeys(_app: &AppHandle) -> mpsc::Receiver<HotkeyAction> {
    let (tx, rx) = mpsc::channel(100);
    let manager = Arc::new(HotkeyManager::new(tx));
    
    if let Ok(sounds) = crate::database::get_sounds() {
        for sound in sounds {
            if let Some(hotkey) = sound.hotkey {
                let _ = manager.add_binding_no_persist(
                    hotkey.key,
                    hotkey.modifiers,
                    HotkeyAction::PlaySound { sound_id: sound.id.clone() },
                    Some(sound.id),
                );
            }
        }
    }
    
    if let Ok(bindings) = crate::database::get_hotkey_bindings() {
        for binding in bindings {
            let _ = manager.add_binding_no_persist(
                binding.key,
                binding.modifiers,
                binding.action,
                binding.sound_id,
            );
        }
    }
    
    if let Ok(Some(hotkey_json)) = crate::database::get_setting("hotkey_stop_playback") {
        if !hotkey_json.is_empty() {
            if let Ok(hotkey) = serde_json::from_str::<Hotkey>(&hotkey_json) {
                let _ = manager.add_binding_no_persist(
                    hotkey.key,
                    hotkey.modifiers,
                    HotkeyAction::StopAllSounds,
                    Some("global_stop".to_string()),
                );
            }
        }
    }
    
    #[cfg(target_os = "linux")]
    if crate::external::shortcuts_portal::on_wayland() {
        let _ = manager.portal.set(crate::external::shortcuts_portal::start(_app.clone(), manager.clone()));
    }
    manager.clone().start_listening();
    HOTKEY_MANAGER.set(manager).unwrap();
    rx
}

fn us_shifted_digit(key: &str) -> Option<String> {
    let i = "1234567890".find(key).filter(|_| key.len() == 1)?;
    Some(")!@#$%^&*("[(i + 1) % 10..][..1].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shifted_digits() {
        assert_eq!(us_shifted_digit("1").as_deref(), Some("!"));
        assert_eq!(us_shifted_digit("9").as_deref(), Some("("));
        assert_eq!(us_shifted_digit("0").as_deref(), Some(")"));
        assert_eq!(us_shifted_digit("A"), None);
    }

    #[test]
    fn playback_bindings_coexist_and_ignore_key_repeat() {
        let (tx, mut rx) = mpsc::channel(8);
        let manager = HotkeyManager::new(tx);
        for (key, action) in [("1", HotkeyAction::PauseLast), ("2", HotkeyAction::ResumeLast), ("3", HotkeyAction::StopLast)] {
            manager.add_binding_no_persist(key.into(), Modifiers::default(), action, None).unwrap();
        }
        let send = |event_type| manager.handle_event(&Event {
            time: std::time::SystemTime::now(), name: None, event_type,
        });
        send(EventType::KeyPress(Key::Num1));
        send(EventType::KeyPress(Key::Num1));
        assert!(matches!(rx.try_recv(), Ok(HotkeyAction::PauseLast)));
        assert!(rx.try_recv().is_err());
        send(EventType::KeyRelease(Key::Num1));
        send(EventType::KeyPress(Key::Num2));
        send(EventType::KeyPress(Key::Num3));
        assert!(matches!(rx.try_recv(), Ok(HotkeyAction::ResumeLast)));
        assert!(matches!(rx.try_recv(), Ok(HotkeyAction::StopLast)));
    }

    #[test]
    fn a_new_key_replaces_the_old_one() {
        let (tx, mut rx) = mpsc::channel(4);
        let m = HotkeyManager::new(tx);
        let press = |k, name: Option<&str>| m.handle_event(&Event { time: std::time::SystemTime::now(), name: name.map(Into::into), event_type: EventType::KeyPress(k) });
        m.add_binding_no_persist("Enter".into(), Modifiers::default(), HotkeyAction::StopAllSounds, None).unwrap();
        press(Key::Return, None);
        assert!(rx.try_recv().is_ok());
        m.add_binding_no_persist("5".into(), Modifiers::default(), HotkeyAction::StopAllSounds, None).unwrap();
        press(Key::Return, None);
        assert!(rx.try_recv().is_err(), "the old key no longer works");
        press(Key::Num5, Some("5"));
        assert!(rx.try_recv().is_ok());
    }
}

fn is_modifier_key(key: Key) -> bool {
    use rdev::Key::*;
    matches!(key, ControlLeft | ControlRight | Alt | AltGr | ShiftLeft | ShiftRight | MetaLeft | MetaRight)
}

fn key_to_string(key: Key) -> String {
    use rdev::Key::*;
    match key {
        KeyA => "A",
        KeyB => "B",
        KeyC => "C",
        KeyD => "D",
        KeyE => "E",
        KeyF => "F",
        KeyG => "G",
        KeyH => "H",
        KeyI => "I",
        KeyJ => "J",
        KeyK => "K",
        KeyL => "L",
        KeyM => "M",
        KeyN => "N",
        KeyO => "O",
        KeyP => "P",
        KeyQ => "Q",
        KeyR => "R",
        KeyS => "S",
        KeyT => "T",
        KeyU => "U",
        KeyV => "V",
        KeyW => "W",
        KeyX => "X",
        KeyY => "Y",
        KeyZ => "Z",
        F1 => "F1",
        F2 => "F2",
        F3 => "F3",
        F4 => "F4",
        F5 => "F5",
        F6 => "F6",
        F7 => "F7",
        F8 => "F8",
        F9 => "F9",
        F10 => "F10",
        F11 => "F11",
        F12 => "F12",
        Escape => "ESCAPE",
        Space => "SPACE",
        Return => "ENTER",
        Tab => "TAB",
        Backspace => "BACKSPACE",
        Num0 => "0",
        Num1 => "1",
        Num2 => "2",
        Num3 => "3",
        Num4 => "4",
        Num5 => "5",
        Num6 => "6",
        Num7 => "7",
        Num8 => "8",
        Num9 => "9",
        Kp0 => "NUM0",
        Kp1 => "NUM1",
        Kp2 => "NUM2",
        Kp3 => "NUM3",
        Kp4 => "NUM4",
        Kp5 => "NUM5",
        Kp6 => "NUM6",
        Kp7 => "NUM7",
        Kp8 => "NUM8",
        Kp9 => "NUM9",
        UpArrow => "ARROWUP",
        DownArrow => "ARROWDOWN",
        LeftArrow => "ARROWLEFT",
        RightArrow => "ARROWRIGHT",
        Insert => "INSERT",
        Delete => "DELETE",
        Home => "HOME",
        End => "END",
        PageUp => "PAGEUP",
        PageDown => "PAGEDOWN",
        _ => "UNKNOWN",
    }.to_string()
}


