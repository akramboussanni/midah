use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    sync::mpsc::{self, Sender, Receiver, RecvTimeoutError},
    thread,
    time::{Instant, Duration},
};
use tracing::info;
use tauri::Emitter;
use once_cell::sync::OnceCell;
use rodio::Source;
use crate::audio::{AudioManager, get_audio_manager};
use crate::audio::mic::mic_mixer;

//ik this looks dumb. but i had an old implementation
fn combine_volume(volume1: f32, volume2: f32) -> f32 {
    volume1.max(0.0) * volume2.max(0.0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDevice {
    pub name: String,
    /// What to show for it.
    pub label: String,
    pub is_default: bool,
    pub device_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioSettings {
    pub volume: f32,
    pub output_device: Option<String>,
}

pub enum AudioCommand {
    Play {
        file_path: String,
        sound_id: String,
        start_position: Option<f32>,
        sound_volume: f32,
        local_only: bool,
    },
    Stop {
        sound_id: String,
    },
    StopAll,
    Playback(PlaybackAction, tauri::AppHandle),
    UpdateSoundVolume {
        sound_id: String,
        sound_volume: f32,
    },
    UpdateDeviceVolumes,
    Shutdown,
}

#[derive(Clone)]
pub enum PlaybackAction {
    Pause(String),
    Resume(String),
    PauseLast,
    ResumeLast,
    StopLast,
}

type Playing = HashMap<String, (Instant, f32, f32)>;

struct Paused {
    at: Instant,
    elapsed: Duration,
    duration: f32,
    offset: f32,
}

/// Local sinks and the mic decoder stay at their current sample while paused.
struct SoundInstance {
    paused: Option<Paused>,
    sinks: Vec<rodio::Sink>,
    _streams: Vec<(rodio::OutputStream, rodio::OutputStreamHandle)>, // keep alive
    output_volume: f32,
    sound_volume: f32,
    on_mic: bool,
    sound_id: String,
}

impl SoundInstance {
    fn apply_volume_updates(&mut self) {
        let v = combine_volume(self.output_volume, self.sound_volume);
        for sink in &self.sinks {
            sink.set_volume(v);
        }
        if self.on_mic {
            mic_mixer().set_volume(&self.sound_id, self.sound_volume);
        }
    }

    fn update_sound_volume(&mut self, new_volume: f32) {
        self.sound_volume = new_volume;
        self.apply_volume_updates();
    }

    fn update_output_volume(&mut self, output_volume: f32) {
        self.output_volume = output_volume;
        self.apply_volume_updates();
    }

    fn is_finished(&self) -> bool {
        self.sinks.iter().all(|sink| sink.empty()) && !(self.on_mic && mic_mixer().is_playing(&self.sound_id))
    }

    fn set_paused(&self, paused: bool) {
        for sink in &self.sinks {
            if paused { sink.pause(); } else { sink.play(); }
        }
        if self.on_mic {
            mic_mixer().set_paused(&self.sound_id, paused);
        }
    }

    fn stop(&self) {
        for sink in &self.sinks {
            sink.stop();
        }
        if self.on_mic {
            mic_mixer().stop(&self.sound_id);
        }
    }
}

fn create_stream_and_sink(device: Option<&cpal::Device>, sound_id: &str) -> Result<(rodio::OutputStream, rodio::OutputStreamHandle, rodio::Sink), String> {
    let (stream, handle) = if let Some(device) = device {
        rodio::OutputStream::try_from_device(device)
            .map_err(|e| format!("Failed to create output stream from device: {}", e))?
    } else {
        rodio::OutputStream::try_default()
            .map_err(|e| format!("Failed to create default output stream: {}", e))?
    };
    let sink = rodio::Sink::try_new(&handle)
        .map_err(|e| format!("Failed to create sink for {}: {}", sound_id, e))?;
    Ok((stream, handle, sink))
}

/// The device you hear sounds on: the chosen output, or the system default.
pub(super) fn monitor_sink(manager: &AudioManager, sound_id: &str) -> Option<((rodio::OutputStream, rodio::OutputStreamHandle), rodio::Sink)> {
    let device = manager.get_output_device();
    match create_stream_and_sink(device.as_ref(), sound_id).or_else(|_| create_stream_and_sink(None, sound_id)) {
        Ok((stream, handle, sink)) => Some(((stream, handle), sink)),
        Err(e) => {
            tracing::error!("No output device for {}: {}", sound_id, e);
            None
        }
    }
}

fn handle_play_command(
    file_path: &str,
    sound_id: &str,
    start_position: Option<f32>,
    sound_volume: f32,
    local_only: bool,
    sound_instances: &mut HashMap<String, SoundInstance>,
    playing_thread: &Arc<Mutex<Playing>>,
) {
    if let Some(existing_instance) = sound_instances.remove(sound_id) {
        existing_instance.stop();
        playing_thread.lock().unwrap().remove(sound_id);
    }

    let manager = get_audio_manager();
    let start = start_position.unwrap_or(0.0);
    let source = match crate::audio::SymphoniaAudioSource::new(file_path, start) {
        Ok(src) => src,
        Err(e) => {
            tracing::error!("Failed to create audio source for {}: {}", sound_id, e);
            return;
        }
    };
    let total_duration = source.total_duration().map(|d| d.as_secs_f32()).unwrap_or(0.0);
    // total_duration is measured from the start position already.
    let remaining_duration = total_duration.max(0.0);

    let output_volume = if local_only { 1.0 } else { manager.get_output_volume() };
    let mut sinks = Vec::new();
    let mut streams = Vec::new();
    if let Some((stream, sink)) = monitor_sink(&manager, sound_id) {
        sink.set_volume(combine_volume(output_volume, sound_volume));
        sink.append(source);
        sinks.push(sink);
        streams.push(stream);
    }

    let on_mic = !local_only;
    if on_mic {
        // A second decoder for the mic, so the two paths never wait on each other.
        match crate::audio::SymphoniaAudioSource::new(file_path, start) {
            Ok(src) => {
                mic_mixer().play(sound_id, src, sound_volume);
                crate::external::mic::watch_mute();
            }
            Err(e) => tracing::error!("Failed to open {} for the mic: {}", sound_id, e),
        }
    }

    sound_instances.insert(
        sound_id.to_string(),
        SoundInstance { paused: None, sinks, _streams: streams, output_volume, sound_volume, on_mic, sound_id: sound_id.to_string() },
    );
    playing_thread.lock().expect("Lock poisoned").insert(sound_id.to_string(), (Instant::now(), remaining_duration, start));
    info!("Started playing sound: {} with volume: {} (local_only: {})", sound_id, sound_volume, local_only);
}

fn cleanup_finished_sounds(
    sound_instances: &mut HashMap<String, SoundInstance>,
    playing_thread: &Arc<Mutex<Playing>>,
) {
    let mut to_remove = vec![];
    for (id, instance) in sound_instances.iter() {
        if instance.is_finished() {
            info!("Sound {} finished playing on all {} devices, removing from active sounds", id, instance.sinks.len());
            to_remove.push(id.clone());
        }
    }
    for id in to_remove {
        sound_instances.remove(&id);
        playing_thread.lock().expect("Lock poisoned").remove(&id);
        info!("Removed sound {} from all tracking structures", id);
    }
}

fn control_playback(
    action: PlaybackAction,
    instances: &mut HashMap<String, SoundInstance>,
    playing: &mut Playing,
) -> Option<(String, bool, bool)> {
    if matches!(action, PlaybackAction::ResumeLast | PlaybackAction::Resume(_)) {
        let instance = instances.values_mut()
            .filter(|s| s.paused.is_some() && !matches!(&action, PlaybackAction::Resume(id) if id != &s.sound_id))
            .max_by_key(|s| s.paused.as_ref().map(|p| p.at))?;
        let paused = instance.paused.take()?;
        instance.set_paused(false);
        let id = instance.sound_id.clone();
        let elapsed = paused.elapsed.as_secs_f32();
        // Zero denotes an unknown duration. Count a resume as the latest play.
        let remaining = if paused.duration == 0.0 { 0.0 }
            else { (paused.duration - elapsed).max(f32::EPSILON) };
        playing.insert(id.clone(), (Instant::now(), remaining, paused.offset + elapsed));
        if instance.on_mic {
            crate::external::mic::watch_mute();
        }
        return Some((id, true, !instance.on_mic));
    }

    let id = match &action {
        PlaybackAction::Pause(id) => id.clone(),
        _ => playing.iter().max_by_key(|(_, timing)| timing.0)?.0.clone(),
    };
    let (start, duration, offset) = playing.remove(&id)?;
    if matches!(action, PlaybackAction::PauseLast | PlaybackAction::Pause(_)) {
        let instance = instances.get_mut(&id)?;
        instance.set_paused(true);
        let at = Instant::now();
        instance.paused = Some(Paused { at, elapsed: at - start, duration, offset });
        return Some((id, false, !instance.on_mic));
    } else {
        instances.remove(&id)?.stop();
    }
    Some((id, false, false))
}

#[test]
fn playback_shortcuts_preserve_position_and_pause_order() {
    use PlaybackAction::*;
    let mut instances = HashMap::new();
    let mut playing = Playing::new();
    let now = Instant::now();
    for (id, seconds) in [("first", 5), ("second", 2)] {
        let (sink, _queue) = rodio::Sink::new_idle();
        instances.insert(id.to_string(), SoundInstance {
            sound_id: id.into(), sinks: vec![sink], _streams: vec![], paused: None,
            sound_volume: 1.0, output_volume: 1.0, on_mic: false,
        });
        playing.insert(id.into(), (now - Duration::from_secs(seconds), 10.0, 3.0));
    }
    assert_eq!(control_playback(PauseLast, &mut instances, &mut playing).unwrap().0, "second");
    assert!(instances["second"].sinks[0].is_paused());
    assert_eq!(control_playback(PauseLast, &mut instances, &mut playing).unwrap().0, "first");
    assert!(control_playback(PauseLast, &mut instances, &mut playing).is_none());
    assert_eq!(control_playback(ResumeLast, &mut instances, &mut playing), Some(("first".into(), true, true)));
    assert!(!instances["first"].sinks[0].is_paused());
    assert!((playing["first"].2 - 8.0).abs() < 0.2);
    assert_eq!(control_playback(StopLast, &mut instances, &mut playing).unwrap().0, "first");
    assert!(!instances.contains_key("first"));
    assert_eq!(control_playback(ResumeLast, &mut instances, &mut playing).unwrap().0, "second");
    assert!(control_playback(ResumeLast, &mut instances, &mut playing).is_none());
    assert!(control_playback(Pause("missing".into()), &mut instances, &mut playing).is_none());
    assert!(playing.contains_key("second"));
    assert_eq!(control_playback(Pause("second".into()), &mut instances, &mut playing), Some(("second".into(), false, true)));
    assert!(control_playback(Resume("missing".into()), &mut instances, &mut playing).is_none());
    assert!(instances["second"].sinks[0].is_paused());
    assert!(control_playback(Resume("second".into()), &mut instances, &mut playing).is_some());
    assert!(!instances["second"].sinks[0].is_paused());
}

fn audio_thread_worker(
    command_rx: Receiver<AudioCommand>,
    playing_thread: Arc<Mutex<Playing>>,
) {
    let mut sound_instances: HashMap<String, SoundInstance> = HashMap::new();
    let tick = Duration::from_millis(50);

    loop {
        match command_rx.recv_timeout(tick) {
            Ok(cmd) => {
                match cmd {
                    AudioCommand::Play { file_path, sound_id, start_position, sound_volume, local_only } => {
                        handle_play_command(
                            &file_path,
                            &sound_id,
                            start_position,
                            sound_volume,
                            local_only,
                            &mut sound_instances,
                            &playing_thread,
                        );
                    }
                    AudioCommand::Stop { sound_id } => {
                        if let Some(instance) = sound_instances.remove(&sound_id) {
                            instance.stop();
                        }
                        playing_thread.lock().expect("Lock poisoned").remove(&sound_id);
                    }
                    AudioCommand::Playback(action, app) => {
                        cleanup_finished_sounds(&mut sound_instances, &playing_thread);
                        let change = control_playback(action, &mut sound_instances, &mut playing_thread.lock().unwrap());
                        if let Some((id, active, local)) = change {
                            let position = sound_instances.get(&id)
                                .and_then(|instance| instance.paused.as_ref())
                                .map(|p| p.offset + p.elapsed.as_secs_f32());
                            let _ = app.emit("playback-change", (id, active, local, position));
                        }
                    }
                    AudioCommand::StopAll => {
                        for (_id, instance) in sound_instances.drain() {
                            instance.stop();
                        }
                        mic_mixer().stop_all();
                        playing_thread.lock().expect("Lock poisoned").clear();
                    }
                    AudioCommand::UpdateSoundVolume { sound_id, sound_volume } => {
                        if let Some(instance) = sound_instances.get_mut(&sound_id) {
                            instance.update_sound_volume(sound_volume);
                        }
                    }
                    AudioCommand::UpdateDeviceVolumes => {
                        let manager = get_audio_manager();
                        let mic_volume = manager.get_virtual_volume();
                        let output_volume = manager.get_output_volume();
                        mic_mixer().set_master(mic_volume);
                        for instance in sound_instances.values_mut() {
                            if instance.on_mic {
                                instance.update_output_volume(output_volume);
                            }
                        }
                        info!("Updated volumes (mic: {}, output: {})", mic_volume, output_volume);
                    }
                    AudioCommand::Shutdown => {
                        info!("Audio thread received shutdown signal");
                        for (_id, instance) in sound_instances.drain() {
                            instance.stop();
                        }
                        playing_thread.lock().expect("Lock poisoned").clear();
                        break;
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                // No command this tick
            }
            Err(RecvTimeoutError::Disconnected) => {
                info!("Audio thread channel closed, shutting down");
                break;
            }
        }
        cleanup_finished_sounds(&mut sound_instances, &playing_thread);
    }
}

pub struct AudioEngine {
    command_tx: Sender<AudioCommand>,
    playing: Arc<Mutex<Playing>>,
}

impl AudioEngine {
    pub fn new() -> Self {
        let (command_tx, command_rx): (Sender<AudioCommand>, Receiver<AudioCommand>) = mpsc::channel();
        let playing = Arc::new(Mutex::new(HashMap::new()));
        let playing_thread = playing.clone();
        
        thread::spawn(move || {
            audio_thread_worker(command_rx, playing_thread);
        });
        
        Self { command_tx, playing }
    }

    pub fn send_command(&self, cmd: AudioCommand) {
        let _ = self.command_tx.send(cmd);
    }

    pub fn get_playing_sounds(&self) -> Vec<String> {
        // duration stored here is already the remaining duration from the start position
        self
            .playing
            .lock()
            .expect("Lock poisoned")
            .iter()
            .filter_map(|(id, (start_time, remaining_duration, _start_position))| {
                let elapsed = start_time.elapsed().as_secs_f32();
                if *remaining_duration == 0.0 || elapsed < *remaining_duration {
                    Some(id.clone())
                } else {
                    None
                }
            })
            .collect()
    }

    pub fn get_playback_position(&self, sound_id: &str) -> Option<f32> {
        let playing = self.playing.lock().expect("Lock poisoned");
        if let Some((start_time, remaining_duration, start_position)) = playing.get(sound_id) {
            let elapsed = start_time.elapsed().as_secs_f32();
            if *remaining_duration == 0.0 || elapsed < *remaining_duration {
                Some(*start_position + elapsed)
            } else {
                None
            }
        } else {
            None
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        let _ = self.command_tx.send(AudioCommand::Shutdown);
    }
}

static AUDIO_ENGINE: OnceCell<AudioEngine> = OnceCell::new();

pub fn get_audio_engine() -> &'static AudioEngine {
    AUDIO_ENGINE.get_or_init(|| AudioEngine::new())
} 