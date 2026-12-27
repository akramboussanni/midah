// rm console win
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod external;
mod database;
mod soundboard;
mod hotkeys;
mod app_handlers;
mod updater;
mod tray;

use external::*;

use tauri::{Manager, Emitter};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use std::sync::Mutex;
use crate::hotkeys::{init_hotkeys, HotkeyAction};

pub const GITHUB_REPO: &str = "akramboussanni/midah";




fn main() {
    #[cfg(target_os = "linux")]
    if std::env::args().nth(1).as_deref() == Some("--midah-denoise") {
        let model = std::env::args().nth(2).unwrap_or_default();
        if let Err(e) = audio::denoise::worker(&model, &audio::voice::dir()) {
            eprintln!("Noise filter unavailable: {e}");
            std::process::exit(1);
        }
        return;
    }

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

    let context = tauri::generate_context!();
    // Tao installs its own GTK header on Wayland. Delay the first show on KDE
    // so GTK can negotiate a native frame before the window is realized.
    #[cfg(target_os = "linux")]
    let (context, use_kde_frame) = {
        let mut context = context;
        let kde = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()
            .split(':').any(|desktop| desktop.eq_ignore_ascii_case("KDE"));
        let defer = kde && std::env::var_os("WAYLAND_DISPLAY").is_some()
            && context.config_mut().app.windows.iter_mut().any(|window| {
                if window.label == "main" && window.visible && window.decorations {
                    window.visible = false;
                    true
                } else {
                    false
                }
            });
        (context, defer)
    };

    tauri::Builder::default()
        // Register before any plugin or setup that opens devices or binds shortcuts.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            tracing::info!("Restoring existing Midah window");
            tray::restore(app);
        }))
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_dialog::init())
        .on_window_event(tray::on_window_event)
        .setup(move |app| {
            app.manage(Mutex::new(audio::AudioManager::new()?));
            std::thread::spawn(|| { audio::get_audio_manager(); });
            audio::get_audio_engine();
            #[cfg(target_os = "linux")]
            if use_kde_frame {
                use gtk::prelude::{GtkWindowExt, WidgetExt};
                let main = app.get_webview_window("main").ok_or("Missing main window")?;
                let window = main.gtk_window()?;
                if window.titlebar().is_some() {
                    window.set_titlebar(None::<&gtk::Widget>);
                }
                window.show_all();
                tracing::info!("KDE window shown, GTK title bar present: {}", window.titlebar().is_some());
            }
            if let Some(arg) = std::env::args().find(|a| a.starts_with("--update-launched-signal=")) {
                let path = arg.splitn(2, '=').nth(1).unwrap_or("");
                if !path.is_empty() {
                    let _ = std::fs::write(path, b"ok");
                }
            }
            let db_path = app.path().app_data_dir().unwrap().join("soundboard.db");
            database::init_database(&db_path)?;
            tray::init(app.handle());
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
                                // The webview may be suspended while hidden. Only notify it of state changes.
                                let single = database::get_setting("concurrent_audio").ok().flatten().as_deref() == Some("false");
                                if single {
                                    audio::get_audio_engine().send_command(audio::AudioCommand::StopAll);
                                    let _ = app_handle.emit("playback-reset", ());
                                }
                                match tauri::async_runtime::block_on(soundboard::play_sound(sound_id.clone())) {
                                    Ok(()) => {
                                        let _ = app_handle.emit("playback-change", (sound_id, true, false, None::<f32>));
                                    }
                                    Err(e) => tracing::warn!("Hotkey playback failed: {e}"),
                                }
                            }
                            HotkeyAction::PauseLast => audio::get_audio_engine().send_command(audio::AudioCommand::Playback(audio::PlaybackAction::PauseLast, app_handle.clone())),
                            HotkeyAction::ResumeLast => audio::get_audio_engine().send_command(audio::AudioCommand::Playback(audio::PlaybackAction::ResumeLast, app_handle.clone())),
                            HotkeyAction::StopLast => audio::get_audio_engine().send_command(audio::AudioCommand::Playback(audio::PlaybackAction::StopLast, app_handle.clone())),
                            HotkeyAction::StopAllSounds => {
                                audio::get_audio_engine().send_command(audio::AudioCommand::StopAll);
                                let _ = app_handle.emit("playback-reset", ());
                            }
                        }
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            tray::close_to_tray_enabled,
            tray::set_close_to_tray,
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
            audio::set_sound_paused,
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
            hotkeys::set_playback_hotkey,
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
            external::mic::get_sounds_muted,
            external::mic::unmute_sounds,
            external::mic::enable_mic,
            external::mic::disable_mic,
            audio::mic_test::mic_test,
            audio::voice::get_voice_status,
            audio::voice::open_voice_folder,
            audio::voice::set_voice_isolation,
            audio::voice::set_noise_model,
            audio::voice::relearn_voice,
            external::youtube::search_videos,
            external::youtube::get_video_info,
            external::youtube::get_video_info_by_url,
            external::youtube::download_video,
            updater::download_and_install_update,
        ])
        .build(context)
        .expect("error while building tauri app")
        .run(|_app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                external::mic::shutdown();
            }
        });
}


