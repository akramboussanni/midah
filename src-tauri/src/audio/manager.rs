use anyhow::{Context, Result};
use cpal::{
    traits::{DeviceTrait, HostTrait},
    Device, Host,
};
use std::sync::{Arc, Mutex};
use tracing::{info, warn};
use once_cell::sync::OnceCell;

/// Devices and volumes. Sounds reach the microphone through `audio::mic`; this only tracks the
/// output you monitor on, the microphone you picked, and the two volumes.
pub struct AudioManager {
    host: Host,
    output_device: Arc<Mutex<Option<Device>>>,
    input_device_name: Arc<Mutex<Option<String>>>,
    /// Volume of sounds in the microphone. Called "virtual" in the commands for compatibility.
    virtual_volume: Arc<Mutex<f32>>,
    output_volume: Arc<Mutex<f32>>,
}

impl AudioManager {
    pub fn new() -> Result<Self> {
        let host = cpal::default_host();
        let manager = Self {
            host,
            output_device: Arc::new(Mutex::new(None)),
            input_device_name: Arc::new(Mutex::new(None)),
            virtual_volume: Arc::new(Mutex::new(1.0)),
            output_volume: Arc::new(Mutex::new(1.0)),
        };

        if let Some(default_device) = manager.host.default_output_device() {
            let device_name = default_device.name().unwrap_or_default();
            // ALSA can name a default it doesn't list; open without it rather than not at all.
            match manager.set_output_device(&device_name) {
                Ok(()) => info!("Set default output device: {}", device_name),
                Err(e) => warn!("Default output device {} is unavailable: {}", device_name, e),
            }
        } else {
            warn!("No default output device found");
        }

        Ok(manager)
    }

    pub fn set_output_device(&self, device_name: &str) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            use crate::audio::outputs;
            let is_sink = outputs::sinks().is_some_and(|sinks| sinks.iter().any(|s| s.name == device_name));
            // Choose first: cpal opens the device while listing it, and plays to where it opened.
            let before = outputs::chosen();
            outputs::choose(is_sink.then_some(device_name));
            if device_name == outputs::SYSTEM_DEFAULT {
                // No device: playback opens the current default each time.
                *self.output_device.lock().unwrap() = None;
            } else if let Err(e) = self.open_output(if is_sink { outputs::ALSA_DEVICE } else { device_name }) {
                outputs::choose(before.as_deref());
                return Err(e);
            }
            info!("Sounds go to {}", device_name);
            return Ok(());
        }
        #[cfg(not(target_os = "linux"))]
        self.open_output(device_name)
    }

    fn open_output(&self, device_name: &str) -> Result<()> {
        let device = self
            .host
            .output_devices()?
            .find(|d| d.name().unwrap_or_default() == device_name)
            .context("Device not found")?;
        *self.output_device.lock().unwrap() = Some(device);
        info!("Set output device to: {}", device_name);
        Ok(())
    }

    pub fn set_input_device(&self, device_name: &str) -> Result<()> {
        *self.input_device_name.lock().unwrap() = Some(device_name.to_string());
        info!("Set input device to: {}", device_name);
        Ok(())
    }

    pub fn get_virtual_volume(&self) -> f32 {
        *self.virtual_volume.lock().unwrap()
    }

    pub fn set_virtual_volume(&self, volume: f32) -> Result<()> {
        let v = volume.clamp(0.0, 1.0);
        *self.virtual_volume.lock().unwrap() = v;
        crate::audio::mic::mic_mixer().set_master(v);
        Ok(())
    }

    pub fn get_output_volume(&self) -> f32 {
        *self.output_volume.lock().unwrap()
    }

    pub fn set_output_volume(&self, volume: f32) -> Result<()> {
        *self.output_volume.lock().unwrap() = volume.clamp(0.0, 1.0);
        Ok(())
    }

    pub fn get_output_device(&self) -> Option<cpal::Device> {
        self.output_device.lock().unwrap().clone()
    }
}

static AUDIO_MANAGER: OnceCell<AudioManager> = OnceCell::new();

pub fn get_audio_manager() -> &'static AudioManager {
    AUDIO_MANAGER.get_or_init(|| AudioManager::new().expect("Failed to initialize audio manager"))
}
