//! Short, in-memory microphone comparison. Playback never enters the soundboard mixer.
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};
use rodio::Source;
use serde::Serialize;

const RATE: usize = 48_000;
const MAX: usize = RATE * 8;
static TEST: Mutex<Option<Test>> = Mutex::new(None);
static RECORDING: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Take {
    original: Vec<f32>,
    filtered: Vec<f32>,
}

impl Take {
    fn len(&self) -> usize {
        self.original.len().min(self.filtered.len())
    }

    fn append(&mut self, original: &[f32], filtered: &[f32]) {
        for (track, samples) in [(&mut self.original, original), (&mut self.filtered, filtered)] {
            track.extend_from_slice(&samples[..samples.len().min(MAX - track.len())]);
        }
    }
}

struct Test {
    take: Arc<Take>,
    started: Instant,
    last_data: Instant,
    level: f32,
    playback: Option<Arc<Playback>>,
}

#[derive(Default)]
struct Playback {
    filtered: AtomicBool,
    paused: AtomicBool,
    stop: AtomicBool,
    position: AtomicUsize,
    error: Mutex<Option<String>>,
}

impl Drop for Test {
    fn drop(&mut self) {
        if let Some(play) = &self.playback { play.stop.store(true, Relaxed); }
    }
}

#[derive(Serialize)]
pub struct TestStatus {
    recording: bool,
    paused: bool,
    playing: bool,
    duration: f32,
    position: f32,
    level: f32,
}

pub fn recording() -> bool { RECORDING.load(Relaxed) }

pub fn capture(raw: &[f32], processed: &[f32]) {
    if !recording() { return; }
    let mut guard = TEST.lock().unwrap();
    if !recording() { return; }
    let Some(test) = guard.as_mut() else { return };
    let Some(take) = Arc::get_mut(&mut test.take) else { return };
    take.append(raw, processed);
    test.last_data = Instant::now();
    test.level = raw.iter().fold(test.level * 0.86, |peak, x| peak.max(x.abs()));
    if take.len() >= MAX || test.started.elapsed() > Duration::from_secs(9) {
        RECORDING.store(false, Relaxed);
    }
}

struct Comparison {
    take: Arc<Take>,
    play: Arc<Playback>,
    mix: f32,
    index: usize,
}

impl Iterator for Comparison {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if self.index >= self.take.len() || self.play.stop.load(Relaxed) { return None; }
        if self.play.paused.load(Relaxed) { return Some(0.0); }
        // A five millisecond fade avoids a click when switching mid-sentence.
        let target = if self.play.filtered.load(Relaxed) { 1.0 } else { 0.0 };
        self.mix += (target - self.mix).clamp(-1.0 / 240.0, 1.0 / 240.0);
        let sample = self.take.original[self.index] * (1.0 - self.mix)
            + self.take.filtered[self.index] * self.mix;
        self.index += 1;
        self.play.position.store(self.index, Relaxed);
        Some(sample.clamp(-1.0, 1.0))
    }
}

impl Source for Comparison {
    fn current_frame_len(&self) -> Option<usize> { None }
    fn channels(&self) -> u16 { 1 }
    fn sample_rate(&self) -> u32 { RATE as u32 }
    fn total_duration(&self) -> Option<Duration> {
        Some(Duration::from_secs_f64(self.take.len() as f64 / RATE as f64))
    }
}

fn play_local(take: Arc<Take>, play: Arc<Playback>) {
    std::thread::spawn(move || {
        let manager = super::get_audio_manager();
        let Some((_stream, sink)) = super::engine::monitor_sink(manager, "mic test") else {
            *play.error.lock().unwrap() = Some("Check your playback device in Settings.".into());
            play.stop.store(true, Relaxed);
            return;
        };
        let mix = if play.filtered.load(Relaxed) { 1.0 } else { 0.0 };
        sink.set_volume(manager.get_output_volume());
        sink.append(Comparison { take, play: play.clone(), mix, index: 0 });
        while !sink.empty() && !play.stop.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(10));
        }
        sink.stop();
        play.stop.store(true, Relaxed);
    });
}

#[tauri::command]
pub fn mic_test(action: String) -> Result<Option<TestStatus>, String> {
    let mut session = TEST.lock().unwrap();
    if action == "clear" {
        RECORDING.store(false, Relaxed);
        *session = None;
        return Ok(None);
    }
    if action == "record" {
        if super::voice::status().state != "on" {
            return Err("Turn on suppression and wait for the filter to be ready.".into());
        }
        *session = Some(Test {
            take: Arc::new(Take {
                original: Vec::with_capacity(MAX),
                filtered: Vec::with_capacity(MAX),
            }),
            started: Instant::now(), last_data: Instant::now(), level: 0.0, playback: None,
        });
        RECORDING.store(true, Relaxed);
    }
    let Some(test) = session.as_mut() else { return Ok(None) };
    if recording() && test.last_data.elapsed() > Duration::from_secs(2) {
        RECORDING.store(false, Relaxed);
        *session = None;
        return Err("No mic audio arrived. Check the selected input and try again.".into());
    }
    let frames = test.take.len();
    match action.as_str() {
        "record" | "status" => (),
        "finish" => {
            RECORDING.store(false, Relaxed);
            if frames < RATE / 5 {
                *session = None;
                return Err("Record a little longer to compare the two versions.".into());
            }
        }
        "pause" => {
            if let Some(play) = &test.playback { play.paused.store(true, Relaxed); }
        }
        "stop" => {
            if let Some(play) = test.playback.take() { play.stop.store(true, Relaxed); }
        }
        "original" | "filtered" if !recording() && frames > 0 => {
            let filtered = action == "filtered";
            if let Some(play) = test.playback.as_ref().filter(|p| !p.stop.load(Relaxed)) {
                play.filtered.store(filtered, Relaxed);
                play.paused.store(false, Relaxed);
            } else {
                let play = Arc::new(Playback::default());
                play.filtered.store(filtered, Relaxed);
                test.playback = Some(play.clone());
                play_local(test.take.clone(), play);
            }
        }
        _ => return Err("Record a microphone test first.".into()),
    }
    let mut position = 0;
    let mut paused = false;
    let mut playing = false;
    if let Some(play) = &test.playback {
        if let Some(error) = play.error.lock().unwrap().take() { return Err(error); }
        let live = !play.stop.load(Relaxed);
        paused = live && play.paused.load(Relaxed);
        playing = live && !paused;
        position = play.position.load(Relaxed);
    }
    Ok(Some(TestStatus {
        recording: recording(), playing, paused,
        duration: frames as f32 / RATE as f32,
        position: position as f32 / RATE as f32,
        level: test.level,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switches_tracks_without_restarting_and_stops() {
        let mut take = Take::default();
        take.append(&vec![0.4; 600], &vec![0.1; 500]);
        let play = Arc::new(Playback::default());
        let mut source = Comparison { take: Arc::new(take), play: play.clone(), mix: 0.0, index: 0 };
        assert_eq!(source.next(), Some(0.4));
        play.paused.store(true, Relaxed);
        assert_eq!(source.nth(100), Some(0.0));
        assert_eq!(play.position.load(Relaxed), 1);
        play.paused.store(false, Relaxed);
        play.filtered.store(true, Relaxed);
        assert!((source.nth(241).unwrap() - 0.1).abs() < 0.001);
        assert_eq!(play.position.load(Relaxed), 243);
        play.stop.store(true, Relaxed);
        assert!(source.next().is_none());
    }

    #[test]
    fn caps_both_tracks_and_uses_their_common_length() {
        let mut take = Take::default();
        take.append(&vec![0.0; MAX + 20], &[0.5; 10]);
        assert_eq!(take.len(), 10);
        take.append(&[], &vec![0.1; MAX]);
        assert_eq!(take.original.len(), MAX);
        assert_eq!(take.filtered.len(), MAX);
    }
}
