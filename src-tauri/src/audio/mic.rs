//! Mixes playing sounds into one 48 kHz stereo stream and hands it to the microphone.
//!
//! Windows: the stream goes into shared memory that Midah's microphone effect (crates/midah-apo)
//! reads inside the Windows audio engine, the way Soundpad does it, with no virtual cable.
//! Linux: the stream goes into the "Midah Microphone" PipeWire source, alongside the real mic.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use once_cell::sync::OnceCell;
use rodio::Source;
use tracing::info;

use super::resample::StereoResampler;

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
    /// The next writes carry the isolated voice, which replaces the raw microphone.
    fn mark_voice(&mut self) {}
    /// Whether whatever reads this sink can swap the raw microphone for the isolated voice.
    /// None: can't tell yet (on Windows, until an app opens the mic).
    fn voice_support(&mut self) -> Option<bool> {
        Some(true)
    }
}

/// The isolated voice waiting to be mixed: 48 kHz mono. It arrives in bursts (the model works
/// in blocks), so the mixer holds back PREBUFFER before it starts taking from it.
struct LiveVoice {
    queue: VecDeque<f32>,
    primed: bool,
    prebuffer: usize,
}

impl LiveVoice {
    fn new(block_samples: usize) -> Self {
        // Two input blocks allow one block of scheduling jitter.
        let prebuffer = 2 * block_samples;
        Self { queue: VecDeque::with_capacity(prebuffer * 2), primed: false, prebuffer }
    }

    fn push(&mut self, samples: &[f32]) {
        self.queue.extend(samples.iter().copied());
        // Keep the newest audio on recovery instead of carrying a long delay.
        if self.queue.len() > self.prebuffer * 2 {
            self.queue.drain(..self.queue.len() - self.prebuffer);
        }
    }
}

#[test]
fn live_voice_limits_delay_after_stalls() {
    for block in [480, 768, 1536] {
        let mut live = LiveVoice::new(block);
        live.push(&vec![0.1; block]);
        assert!(live.queue.len() < live.prebuffer);
        live.push(&vec![0.2; block]);
        assert_eq!(live.queue.len(), live.prebuffer);
        live.push(&vec![0.3; 3 * block]);
        assert_eq!(live.queue.len(), live.prebuffer);
        assert!(live.queue.iter().all(|&v| v == 0.3));
    }
}

struct Voice {
    paused: bool,
    samples: Box<dyn Iterator<Item = f32> + Send>,
    volume: f32,
}

struct State {
    voices: HashMap<String, Voice>,
    master: f32,
    sink: Option<Box<dyn MicSink>>,
    live: Option<LiveVoice>,
}

pub struct MicMixer {
    state: Arc<Mutex<State>>,
}

impl MicMixer {
    fn new() -> Self {
        let state = Arc::new(Mutex::new(State { voices: HashMap::new(), master: 1.0, sink: None, live: None }));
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
        // The mixer applies the sound volume itself, so it never touches the voice.
        if let Some(s) = st.sink.as_mut() {
            s.set_gain(1.0);
        }
    }

    /// Start or stop mixing the isolated voice (push_voice) into the mic.
    pub fn set_live_voice(&self, block_samples: Option<usize>) {
        self.state.lock().unwrap().live = block_samples.map(LiveVoice::new);
    }

    pub fn push_voice(&self, samples: &[f32]) {
        if let Some(live) = self.state.lock().unwrap().live.as_mut() {
            live.push(samples);
        }
    }

    /// Whether the sink can carry the voice (on Windows: the mic effect is new enough).
    pub fn sink_voice_support(&self) -> Option<bool> {
        let mut st = self.state.lock().unwrap();
        st.sink.as_mut().and_then(|s| s.voice_support())
    }

    pub fn play(&self, sound_id: &str, source: crate::audio::SymphoniaAudioSource, volume: f32) {
        let (channels, rate) = (source.channels(), source.sample_rate());
        let samples = StereoResampler::new(source, channels, rate, RATE);
        let mut st = self.state.lock().unwrap();
        st.voices.insert(sound_id.to_string(), Voice { paused: false, samples: Box::new(samples), volume });
    }

    pub fn set_paused(&self, sound_id: &str, paused: bool) {
        if let Some(voice) = self.state.lock().unwrap().voices.get_mut(sound_id) {
            voice.paused = paused;
        }
    }

    pub fn stop(&self, sound_id: &str) {
        self.state.lock().unwrap().voices.remove(sound_id);
    }

    pub fn stop_all(&self) {
        self.state.lock().unwrap().voices.clear();
    }

    pub fn is_idle(&self) -> bool {
        self.state.lock().unwrap().voices.values().all(|v| v.paused)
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
        self.state.lock().unwrap().master = volume.max(0.0);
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
        if (st.voices.values().all(|v| v.paused) && st.live.is_none()) || st.sink.is_none() {
            started = None;
            written_frames = 0;
            continue;
        }
        let start = *started.get_or_insert_with(Instant::now);
        let lead = if st.live.is_some() { Duration::from_millis(10) } else { LEAD };
        let target = ((start.elapsed() + lead).as_secs_f64() * RATE as f64) as u64;

        while written_frames < target && (!st.voices.is_empty() || st.live.is_some()) {
            buf.fill(0.0);
            let master = st.master;
            let mut finished = Vec::new();
            for (id, voice) in st.voices.iter_mut() {
                if voice.paused { continue; }
                let gain = voice.volume * master;
                for s in buf.iter_mut() {
                    match voice.samples.next() {
                        Some(x) => *s += x * gain,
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
            let State { sink, live, .. } = &mut *st;
            if let Some(live) = live.as_mut() {
                if !live.primed && live.queue.len() >= live.prebuffer {
                    live.primed = true;
                }
                if live.primed {
                    for f in 0..frames_per_chunk {
                        match live.queue.pop_front() {
                            Some(v) => {
                                buf[f * 2] += v;
                                buf[f * 2 + 1] += v;
                            }
                            None => {
                                // Ran dry: wait for a full prebuffer again rather than stutter.
                                live.primed = false;
                                break;
                            }
                        }
                    }
                }
            }
            // Only while voice actually flows does it replace the raw microphone.
            let carrying_voice = live.as_ref().map_or(false, |l| l.primed);
            if let Some(sink) = sink.as_mut() {
                for s in buf.iter_mut() {
                    *s = s.clamp(-1.0, 1.0);
                }
                if carrying_voice {
                    sink.mark_voice();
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

        fn reopen(&mut self) {
            if self.mapping.is_none() && self.last_try.map_or(true, |t| t.elapsed().as_millis() > 1000) {
                self.last_try = Some(Instant::now());
                self.mapping = open();
                if let Some(m) = &self.mapping {
                    m.ring.set_gain(self.gain);
                }
            }
        }
    }

    fn now_ms() -> u64 {
        unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
    }

    impl MicSink for SectionSink {
        fn mark_voice(&mut self) {
            if let Some(m) = &self.mapping {
                m.ring.mark_voice(now_ms());
            }
        }

        fn voice_support(&mut self) -> Option<bool> {
            self.reopen();
            self.mapping.as_ref().map(|m| m.ring.reader_caps() & micfeed::CAP_VOICE_REPLACE != 0)
        }

        fn write(&mut self, interleaved: &[f32]) {
            self.reopen();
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
                // Never follow a disappearing virtual sink to the headset.
                "--property=node.dont-reconnect=true".into(),
                "--property=node.dont-fallback=true".into(),
                "--format=float32le".into(),
                format!("--rate={}", RATE),
                "--channels=2".into(),
                "--latency-msec=10".into(),
                "--client-name=Midah".into(),
                format!("--stream-name={}", crate::external::pipewire::STREAM_NAME),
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
