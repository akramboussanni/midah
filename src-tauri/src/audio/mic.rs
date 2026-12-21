//! Mixes playing sounds into one 48 kHz stereo stream and hands it to the microphone.
//!
//! Windows: the stream goes into shared memory that Midah's microphone effect (crates/midah-apo)
//! reads inside the Windows audio engine, the way Soundpad does it, with no virtual cable.
//! Linux: the stream goes into the "Midah Microphone" PipeWire source, alongside the real mic.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use once_cell::sync::OnceCell;
use rodio::source::UniformSourceIterator;
use tracing::info;

pub const RATE: u32 = micfeed::SAMPLE_RATE;
const CHANNELS: usize = 2;
/// How far ahead of real time the mixer writes.
const LEAD: Duration = Duration::from_millis(30);
const TICK: Duration = Duration::from_millis(5);

/// Where mixed audio goes.
pub trait MicSink: Send {
    fn write(&mut self, interleaved: &[f32]);
    /// Volume for sounds in the mic, applied by the sink if it can do it instantly.
    fn set_gain(&mut self, _gain: f32) -> bool {
        false
    }
}

struct Voice {
    samples: Box<dyn Iterator<Item = f32> + Send>,
    volume: f32,
}

struct State {
    voices: HashMap<String, Voice>,
    master: f32,
    sink: Option<Box<dyn MicSink>>,
}

pub struct MicMixer {
    state: Arc<Mutex<State>>,
}

impl MicMixer {
    fn new() -> Self {
        let state = Arc::new(Mutex::new(State { voices: HashMap::new(), master: 1.0, sink: None }));
        let thread_state = state.clone();
        std::thread::Builder::new()
            .name("midah-mic-mixer".into())
            .spawn(move || mixer_loop(thread_state))
            .expect("spawn mic mixer");
        Self { state }
    }

    pub fn set_sink(&self, sink: Option<Box<dyn MicSink>>) {
        let mut st = self.state.lock().unwrap();
        st.sink = sink;
        let master = st.master;
        if let Some(s) = st.sink.as_mut() {
            s.set_gain(master);
        }
    }

    pub fn play(&self, sound_id: &str, source: crate::audio::SymphoniaAudioSource, volume: f32) {
        let uniform: UniformSourceIterator<_, f32> = UniformSourceIterator::new(source, CHANNELS as u16, RATE);
        let mut st = self.state.lock().unwrap();
        st.voices.insert(sound_id.to_string(), Voice { samples: Box::new(uniform), volume });
    }

    pub fn stop(&self, sound_id: &str) {
        self.state.lock().unwrap().voices.remove(sound_id);
    }

    pub fn stop_all(&self) {
        self.state.lock().unwrap().voices.clear();
    }

    pub fn is_playing(&self, sound_id: &str) -> bool {
        self.state.lock().unwrap().voices.contains_key(sound_id)
    }

    pub fn set_volume(&self, sound_id: &str, volume: f32) {
        if let Some(v) = self.state.lock().unwrap().voices.get_mut(sound_id) {
            v.volume = volume.max(0.0);
        }
    }

    pub fn set_master(&self, volume: f32) {
        let mut st = self.state.lock().unwrap();
        st.master = volume.max(0.0);
        let master = st.master;
        if let Some(s) = st.sink.as_mut() {
            s.set_gain(master);
        }
    }
}

fn mixer_loop(state: Arc<Mutex<State>>) {
    let frames_per_chunk = (RATE as usize) / 200; // 5 ms
    let mut buf = vec![0.0f32; frames_per_chunk * CHANNELS];
    // Real-time clock the output is paced against; reset whenever the mixer goes idle.
    let mut started: Option<Instant> = None;
    let mut written_frames: u64 = 0;

    loop {
        std::thread::sleep(TICK);
        let mut st = state.lock().unwrap();
        if st.voices.is_empty() || st.sink.is_none() {
            started = None;
            written_frames = 0;
            continue;
        }
        let start = *started.get_or_insert_with(Instant::now);
        let target = ((start.elapsed() + LEAD).as_secs_f64() * RATE as f64) as u64;

        while written_frames < target && !st.voices.is_empty() {
            buf.fill(0.0);
            let mut finished = Vec::new();
            for (id, voice) in st.voices.iter_mut() {
                for s in buf.iter_mut() {
                    match voice.samples.next() {
                        Some(x) => *s += x * voice.volume,
                        None => {
                            finished.push(id.clone());
                            break;
                        }
                    }
                }
            }
            for id in finished {
                st.voices.remove(&id);
            }
            let State { sink, master, .. } = &mut *st;
            if let Some(sink) = sink.as_mut() {
                // Sinks that can't apply gain themselves get it baked in.
                let gain = *master;
                if !sink.set_gain(gain) {
                    for s in buf.iter_mut() {
                        *s *= gain;
                    }
                }
                for s in buf.iter_mut() {
                    *s = s.clamp(-1.0, 1.0);
                }
                sink.write(&buf);
            }
            written_frames += frames_per_chunk as u64;
        }
    }
}

static MIC_MIXER: OnceCell<MicMixer> = OnceCell::new();

pub fn mic_mixer() -> &'static MicMixer {
    MIC_MIXER.get_or_init(MicMixer::new)
}

// ---------------------------------------------------------------------------------------------
// Windows: shared memory read by Midah's microphone effect.

#[cfg(target_os = "windows")]
pub mod windows_sink {
    use super::MicSink;
    use micfeed::{Ring, TOTAL_BYTES, WINDOWS_SECTION_NAME};
    use std::time::Instant;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Memory::{
        MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS,
    };

    struct Mapping {
        handle: HANDLE,
        view: MEMORY_MAPPED_VIEW_ADDRESS,
        ring: Ring,
    }

    // The handle and view are only used by the mixer thread that owns the sink.
    unsafe impl Send for Mapping {}

    impl Drop for Mapping {
        fn drop(&mut self) {
            unsafe {
                let _ = UnmapViewOfFile(self.view);
                let _ = CloseHandle(self.handle);
            }
        }
    }

    fn open() -> Option<Mapping> {
        let name: Vec<u16> = WINDOWS_SECTION_NAME.encode_utf16().chain(Some(0)).collect();
        unsafe {
            let handle = OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(name.as_ptr())).ok()?;
            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, TOTAL_BYTES);
            if view.Value.is_null() {
                let _ = CloseHandle(handle);
                return None;
            }
            let ring = Ring::from_raw(view.Value as *mut u8);
            if !ring.is_valid() {
                return None;
            }
            Some(Mapping { handle, view, ring })
        }
    }

    /// Writes into the section the microphone effect creates. The section only exists while an
    /// app has a microphone open, so this keeps trying to open it.
    pub struct SectionSink {
        mapping: Option<Mapping>,
        last_try: Option<Instant>,
        gain: f32,
    }

    impl SectionSink {
        pub fn new() -> Self {
            Self { mapping: open(), last_try: Some(Instant::now()), gain: 1.0 }
        }
    }

    impl MicSink for SectionSink {
        fn write(&mut self, interleaved: &[f32]) {
            if self.mapping.is_none() && self.last_try.map_or(true, |t| t.elapsed().as_millis() > 1000) {
                self.last_try = Some(Instant::now());
                self.mapping = open();
                if let Some(m) = &self.mapping {
                    m.ring.set_gain(self.gain);
                }
            }
            if let Some(m) = &self.mapping {
                m.ring.write(interleaved);
            }
        }

        fn set_gain(&mut self, gain: f32) -> bool {
            self.gain = gain;
            if let Some(m) = &self.mapping {
                m.ring.set_gain(gain);
            }
            true
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Linux: raw PCM piped into the "Midah Microphone" PipeWire source.

#[cfg(target_os = "linux")]
pub mod linux_sink {
    use super::{MicSink, RATE};
    use std::io::Write;
    use std::process::{Child, Command, Stdio};
    use std::time::Instant;
    use tracing::warn;

    pub struct PipeSink {
        target: String,
        child: Option<Child>,
        last_spawn: Option<Instant>,
        bytes: Vec<u8>,
    }

    impl PipeSink {
        pub fn new(target: &str) -> Self {
            let mut s = Self { target: target.to_string(), child: None, last_spawn: None, bytes: Vec::new() };
            s.spawn();
            s
        }

        fn spawn(&mut self) {
            self.last_spawn = Some(Instant::now());
            // pacat comes with pipewire-pulse (which pactl needs anyway) and takes raw PCM on
            // every PipeWire version; pw-cat only gained raw stdin recently.
            let args = [
                "--playback".to_string(),
                "--raw".into(),
                format!("--device={}", self.target),
                "--format=float32le".into(),
                format!("--rate={}", RATE),
                "--channels=2".into(),
                "--latency-msec=20".into(),
                "--client-name=Midah".into(),
                "--stream-name=Midah sounds".into(),
            ];
            match Command::new("pacat").args(&args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                Ok(child) => self.child = Some(child),
                Err(e) => warn!("Could not start pacat: {}", e),
            }
        }
    }

    impl MicSink for PipeSink {
        fn write(&mut self, interleaved: &[f32]) {
            let alive = match self.child.as_mut() {
                Some(c) => matches!(c.try_wait(), Ok(None)),
                None => false,
            };
            if !alive {
                self.child = None;
                if self.last_spawn.map_or(true, |t| t.elapsed().as_millis() > 1000) {
                    self.spawn();
                }
            }
            let Some(child) = self.child.as_mut() else { return };
            self.bytes.clear();
            for s in interleaved {
                self.bytes.extend_from_slice(&s.to_le_bytes());
            }
            if let Some(stdin) = child.stdin.as_mut() {
                if stdin.write_all(&self.bytes).is_err() {
                    let _ = child.kill();
                    self.child = None;
                }
            }
        }
    }

    impl Drop for PipeSink {
        fn drop(&mut self) {
            if let Some(mut c) = self.child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

pub fn log_sink_change(name: &str) {
    info!("Mic sink: {}", name);
}
