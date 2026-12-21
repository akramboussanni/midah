pub mod youtube;
pub mod dependencies;
pub mod mic;
#[cfg(target_os = "windows")]
pub mod mic_windows;
#[cfg(target_os = "linux")]
pub mod pipewire;
pub mod shell;
