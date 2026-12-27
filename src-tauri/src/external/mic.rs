//! What the UI sees of Midah's microphone, on every platform.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct MicDevice {
    pub id: String,
    pub label: String,
    pub is_default: bool,
    /// Windows: Midah's effect is on this microphone. Linux: this is the mic Midah wraps.
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MicStatus {
    pub platform: String,
    pub supported: bool,
    /// Sounds reach at least one microphone.
    pub active: bool,
    pub devices: Vec<MicDevice>,
    pub message: Option<String>,
    /// Linux: "filter" (inside your mic) or "virtual" (a separate Midah Microphone).
    pub mode: Option<String>,
}

/// Set once Midah has tried to get into the mic at launch.
static LAUNCHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct LaunchDone;

impl Drop for LaunchDone {
    fn drop(&mut self) {
        LAUNCHED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// The window opens while the mic is still being set up; without waiting it would report that
/// nobody can hear the sounds.
async fn wait_for_launch() {
    let start = std::time::Instant::now();
    while !LAUNCHED.load(std::sync::atomic::Ordering::Relaxed) && start.elapsed().as_secs() < 10 {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// Starts whatever the platform needs so sounds reach the mic. Called once at launch.
pub fn start_on_launch(app: tauri::AppHandle) {
    let _ = APP.set(app.clone());
    // Dropped on every way out, so the UI never waits for a start that isn't coming.
    let _done = LaunchDone;
    #[cfg(target_os = "windows")]
    {
        crate::audio::mic::mic_mixer().set_sink(Some(Box::new(crate::audio::mic::windows_sink::SectionSink::new())));
    }
    #[cfg(target_os = "linux")]
    {
        let enabled = crate::database::get_setting("mic_enabled").ok().flatten().map_or(true, |v| v != "false");
        if enabled {
            let mic = crate::database::get_setting("mic_device").ok().flatten();
            if let Err(e) = crate::external::pipewire::start(mic) {
                tracing::warn!("Midah not added to the mic: {}", e);
            }
        }
    }
    crate::audio::mic::log_sink_change(std::env::consts::OS);
    crate::audio::voice::start(Some(app));
}

/// Undo anything that shouldn't outlive the app.
pub fn shutdown() {
    crate::audio::voice::stop();
    #[cfg(target_os = "linux")]
    crate::external::pipewire::stop();
}

static APP: once_cell::sync::OnceCell<tauri::AppHandle> = once_cell::sync::OnceCell::new();
/// The last answer the user was told about, so one mute gives one notification.
static MUTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WATCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Checks whether the system has Midah's sounds muted, and tells the UI if that changed.
/// Returns (muted, changed).
fn check_mute() -> (bool, bool) {
    use std::sync::atomic::Ordering;
    #[cfg(target_os = "linux")]
    let muted = match crate::external::pipewire::sounds_muted() {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!("Couldn't check whether Midah is muted: {}", e);
            return (MUTED.load(Ordering::SeqCst), false);
        }
    };
    #[cfg(not(target_os = "linux"))]
    let muted = false;
    let changed = MUTED.swap(muted, Ordering::SeqCst) != muted;
    if changed {
        if muted {
            tracing::warn!("Midah's sounds are muted in the system's volume mixer; the mic gets silence");
        } else {
            tracing::info!("Midah's sounds are no longer muted");
        }
        if let Some(app) = APP.get() {
            use tauri::Emitter;
            let _ = app.emit("sounds-muted", muted);
        }
    }
    (muted, changed)
}

/// Called when a sound starts going into the mic: watches for a mute until the sounds end.
/// Hotkeys are mostly used with Midah out of sight, so this also sends a notification.
pub fn watch_mute() {
    use std::sync::atomic::Ordering;
    if !cfg!(target_os = "linux") || WATCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        loop {
            if let (true, true) = check_mute() {
                #[cfg(target_os = "linux")]
                let _ = std::process::Command::new("notify-send")
                    .args(["--app-name=Midah", "Nobody can hear your sounds", "Midah is muted in your system's volume mixer. Open Midah to unmute it."])
                    .status();
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
            if crate::audio::mic::mic_mixer().is_idle() {
                break;
            }
        }
        WATCHING.store(false, Ordering::SeqCst);
    });
}

#[tauri::command]
pub async fn get_sounds_muted() -> Result<bool, String> {
    wait_for_launch().await;
    tauri::async_runtime::spawn_blocking(|| check_mute().0).await.map_err(|e| e.to_string())
}

/// Undoes a mute made in the system's volume mixer. Returns whether it's still muted.
#[tauri::command]
pub async fn unmute_sounds() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(target_os = "linux")]
        crate::external::pipewire::unmute_sounds()?;
        Ok(check_mute().0)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_mic_status() -> Result<MicStatus, String> {
    wait_for_launch().await;
    tauri::async_runtime::spawn_blocking(status).await.map_err(|e| e.to_string())?
}

fn status() -> Result<MicStatus, String> {
    let platform = std::env::consts::OS.to_string();
    #[cfg(target_os = "windows")]
    {
        let devices: Vec<MicDevice> = crate::external::mic_windows::list_capture_devices()?
            .into_iter()
            .map(|d| MicDevice { id: d.id, label: d.label, is_default: d.is_default, enabled: d.enabled })
            .collect();
        let active = devices.iter().any(|d| d.enabled);
        return Ok(MicStatus { platform, supported: true, active, devices, message: None, mode: None });
    }
    #[cfg(target_os = "linux")]
    {
        use crate::external::pipewire;
        if let Err(e) = pipewire::pipewire_running() {
            return Ok(MicStatus { platform, supported: false, active: false, devices: vec![], message: Some(e), mode: None });
        }
        let running = pipewire::is_running();
        let wrapped = pipewire::running_mic();
        let devices = pipewire::list_sources()
            .into_iter()
            .map(|s| MicDevice { enabled: running && wrapped.as_deref() == Some(s.id.as_str()), id: s.id, label: s.label, is_default: s.is_default })
            .collect();
        let mode = pipewire::running_mode().map(|m| match m {
            pipewire::Mode::Filter => "filter".to_string(),
            pipewire::Mode::Virtual => "virtual".to_string(),
        });
        return Ok(MicStatus { platform, supported: true, active: running, devices, message: pipewire::fallback_reason(), mode });
    }
    #[allow(unreachable_code)]
    Ok(MicStatus {
        platform,
        supported: false,
        active: false,
        devices: vec![],
        message: Some("Playing into the microphone isn't available on this system yet.".into()),
        mode: None,
    })
}

#[cfg(target_os = "windows")]
fn find_effect_dll(app: &tauri::AppHandle) -> Option<std::path::PathBuf> {
    use tauri::Manager;
    let mut candidates = Vec::new();
    if let Ok(res) = app.path().resource_dir() {
        candidates.push(res.join("resources").join("midah_apo.dll"));
        candidates.push(res.join("midah_apo.dll"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("midah_apo.dll"));
            candidates.push(dir.join("resources").join("midah_apo.dll"));
        }
    }
    candidates.into_iter().find(|p| p.exists())
}

/// Windows: put Midah's effect on this microphone (admin prompt). Linux: wrap this mic.
#[tauri::command]
pub async fn enable_mic(app: tauri::AppHandle, device_id: String) -> Result<MicStatus, String> {
    #[cfg(target_os = "windows")]
    {
        let dll = find_effect_dll(&app).ok_or("Midah's microphone effect is missing from this install. Reinstall Midah.")?;
        let id = device_id.clone();
        tauri::async_runtime::spawn_blocking(move || crate::external::mic_windows::run_elevated("install", &id, Some(&dll)))
            .await
            .map_err(|e| e.to_string())??;
    }
    #[cfg(target_os = "linux")]
    {
        let _ = &app;
        let _ = crate::database::save_setting("mic_enabled", "true");
        let _ = crate::database::save_setting("mic_device", &device_id);
        let id = device_id.clone();
        tauri::async_runtime::spawn_blocking(move || {
            crate::audio::voice::stop();
            crate::external::pipewire::start(Some(id))?;
            crate::audio::voice::start(None);
            Ok::<_, String>(())
        })
            .await
            .map_err(|e| e.to_string())??;
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (&app, &device_id);
    }
    get_mic_status().await
}

/// Windows: take Midah's effect off this microphone. Linux: take Midah out of the mic.
#[tauri::command]
pub async fn disable_mic(device_id: String) -> Result<MicStatus, String> {
    #[cfg(target_os = "windows")]
    {
        let id = device_id.clone();
        tauri::async_runtime::spawn_blocking(move || crate::external::mic_windows::run_elevated("remove", &id, None))
            .await
            .map_err(|e| e.to_string())??;
    }
    #[cfg(target_os = "linux")]
    {
        let _ = &device_id;
        let _ = crate::database::save_setting("mic_enabled", "false");
        tauri::async_runtime::spawn_blocking(|| { crate::audio::voice::stop(); crate::external::pipewire::stop(); }).await.map_err(|e| e.to_string())?;
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = &device_id;
    }
    get_mic_status().await
}
