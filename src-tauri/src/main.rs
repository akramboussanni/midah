// rm console win
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod external;
mod database;
mod soundboard;
mod hotkeys;
mod app_handlers;
mod updater;

use external::*;

use tauri::{Manager, Emitter};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use std::sync::Mutex;
use crate::hotkeys::{init_hotkeys, HotkeyAction};

pub const GITHUB_REPO: &str = "akramboussanni/midah";




fn main() {
    // Elevated helper run: put Midah's effect on (or take it off) a Windows microphone.
    #[cfg(target_os = "windows")]
    if let Some(code) = external::mic_windows::run_elevated_from_args() {
        std::process::exit(code);
    }

    // WebKitGTK dies with "Error 71 (Protocol error)" on Wayland with NVIDIA's explicit sync.
    // Set before any thread or GTK starts; a value set by the user wins.
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        && std::path::Path::new("/proc/driver/nvidia/version").exists()
        && std::env::var_os("__NV_DISABLE_EXPLICIT_SYNC").is_none()
    {
        std::env::set_var("__NV_DISABLE_EXPLICIT_SYNC", "1");
    }

    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new(
            std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into()),
        ))
        .with(tracing_subscriber::fmt::layer())
        .init();

    std::thread::spawn(|| { audio::get_audio_manager(); });
    audio::get_audio_engine();

    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(Mutex::new(audio::AudioManager::new().expect("Failed to initialize AudioManager")))
        .setup(move |app| {
            if let Some(arg) = std::env::args().find(|a| a.starts_with("--update-launched-signal=")) {
                let path = arg.splitn(2, '=').nth(1).unwrap_or("");
                if !path.is_empty() {
                    let _ = std::fs::write(path, b"ok");
                }
            }
            let db_path = app.path().app_data_dir().unwrap().join("soundboard.db");
            database::init_database(&db_path)?;
            let app_for_mic = app.handle().clone();
            std::thread::spawn(move || external::mic::start_on_launch(app_for_mic));

            let mut event_receiver = init_hotkeys(app.handle());

            let app_handle = app.handle().clone();

            let app_for_update = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                crate::updater::check_for_update(app_for_update).await;
            });
            std::thread::spawn(move || {
                loop {
                    if let Some(action) = event_receiver.blocking_recv() {
                        match action {
                            HotkeyAction::PlaySound { sound_id } => {
                                let _ = crate::soundboard::play_sound(sound_id.clone(), app_handle.state::<std::sync::Mutex<audio::AudioManager>>());
                                let _ = app_handle.emit("hotkey-play-sound", sound_id);
                            }
                            HotkeyAction::StopAllSounds => {
                                let _ = crate::soundboard::stop_all_sounds();
                                let _ = app_handle.emit("hotkey-stop-all-sounds", ());
                            }
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            audio::get_audio_devices,
            audio::set_output_device,
            audio::set_input_device,
            audio::get_virtual_volume,
            audio::set_virtual_volume,
            audio::get_output_volume,
            audio::set_output_volume,
            audio::list_all_devices,
            audio::get_audio_status,
            audio::play_audio_file_command,
            audio::stop_sound_command,
            audio::stop_all_sounds_command,
            audio::update_sound_volume_command,
            audio::update_device_volumes_command,
            audio::get_playing_sounds_command,
            audio::get_playback_position,
            audio::restart_sound_from_position,
            soundboard::get_sounds,
            soundboard::add_sound,
            soundboard::remove_sound,
            soundboard::remove_all_sounds,
            soundboard::play_sound,
            soundboard::stop_sound,
            soundboard::stop_all_sounds,
            soundboard::get_categories,
            soundboard::add_category,
            soundboard::remove_category,
            soundboard::import_audio_file,
            soundboard::update_sound_volume,
            soundboard::update_sound_hotkey,
            soundboard::update_sound_display_name,
            soundboard::update_sound_category,
            soundboard::update_sound_categories,
            soundboard::play_sound_local,
            soundboard::update_sound_start_position,
            soundboard::get_playing_sounds,
            soundboard::seek_sound,
            hotkeys::register_hotkey,
            hotkeys::unregister_hotkey,
            hotkeys::update_hotkey,
            hotkeys::get_hotkey_bindings,
            hotkeys::get_hotkey_status,
            hotkeys::open_hotkey_settings,
            hotkeys::register_global_stop_hotkey,
            hotkeys::unregister_global_stop_hotkey,
            app_handlers::get_app_data_dir,
            app_handlers::create_directory,
            app_handlers::save_setting,
            app_handlers::get_setting,
            app_handlers::minimize_window,
            app_handlers::close_window,
            app_handlers::toggle_maximize,
            app_handlers::get_app_version,
            app_handlers::register_global_shortcut,
            app_handlers::test_hotkey,
            app_handlers::check_dependencies,
            app_handlers::download_dependencies,
            app_handlers::update_yt_dlp,
            external::shell::open_browser,
            external::mic::get_mic_status,
            external::mic::enable_mic,
            external::mic::disable_mic,
            audio::voice::get_voice_status,
            audio::voice::set_voice_isolation,
            audio::voice::relearn_voice,
            external::youtube::search_videos,
            external::youtube::get_video_info,
            external::youtube::get_video_info_by_url,
            external::youtube::download_video,
            updater::download_and_install_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri app")
        .run(|_app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                external::mic::shutdown();
            }
        });
}


