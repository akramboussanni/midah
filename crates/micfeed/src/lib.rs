//! The audio Midah sends into a microphone, laid out in one block of shared memory.
//!
//! One writer (the Midah app) appends 48 kHz stereo float frames. Any number of readers
//! (one per microphone effect instance Windows creates) each keep their own read position,
//! so nothing a reader does can disturb the writer or another reader. The writer never
//! waits: it overwrites the oldest audio, and a reader that falls behind skips ahead.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const MAGIC: u32 = 0x4D49_4441; // "MIDA"
pub const VERSION: u32 = 1;
pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u32 = 2;
/// Power of two, about 1.4 s of audio.
pub const CAPACITY_FRAMES: u32 = 65_536;
/// How far behind the newest audio a reader aims to sit.
pub const TARGET_LEAD_FRAMES: u64 = 960; // 20 ms
/// A reader further behind than this jumps forward to TARGET_LEAD_FRAMES.
pub const MAX_LEAD_FRAMES: u64 = 4_800; // 100 ms

/// Name of the section on Windows. The microphone effect runs as a service, so it creates the
/// section in the global namespace and the app opens it.
pub const WINDOWS_SECTION_NAME: &str = "Global\\MidahMicFeed";
/// The raw microphone, written by the effect and read by the app (same layout, the other way),
/// for voice isolation. Only written while the app reads it.
pub const WINDOWS_MIC_UP_NAME: &str = "Global\\MidahMicUp";

/// Set by an effect that can swap the microphone for the app's isolated voice.
pub const CAP_VOICE_REPLACE: u64 = 1;
/// The effect keeps using the app's isolated voice for this long after the app last wrote it,
/// then goes back to the raw microphone.
pub const VOICE_STALE_MS: u64 = 250;

#[repr(C)]
pub struct Header {
    pub magic: AtomicU32,
    pub version: AtomicU32,
    pub sample_rate: u32,
    pub channels: u32,
    pub capacity_frames: u32,
    /// Gain applied by readers, as f32 bits. Lets the app change volume instantly.
    pub gain_bits: AtomicU32,
    /// Total frames ever written.
    pub write_frame: AtomicU64,
    /// Milliseconds counter bumped by readers while a microphone is open.
    pub reader_heartbeat: AtomicU64,
    /// Main feed only: bumped by the app while the ring carries the isolated voice, so the
    /// effect replaces the raw microphone with it. 0 = never.
    pub voice_heartbeat: AtomicU64,
    /// Main feed only: what the effect reading it can do (CAP_* bits).
    pub reader_caps: AtomicU64,
    _reserved: [u64; 2],
}

pub const HEADER_BYTES: usize = std::mem::size_of::<Header>();
pub const DATA_BYTES: usize = CAPACITY_FRAMES as usize * CHANNELS as usize * 4;
pub const TOTAL_BYTES: usize = HEADER_BYTES + DATA_BYTES;

/// A view over a mapped block of TOTAL_BYTES.
pub struct Ring {
    base: *mut u8,
}

unsafe impl Send for Ring {}
unsafe impl Sync for Ring {}

impl Ring {
    /// # Safety
    /// `base` must point to at least TOTAL_BYTES of zeroed or previously initialised memory,
    /// aligned to 8, that stays mapped for the lifetime of the Ring.
    pub unsafe fn from_raw(base: *mut u8) -> Self {
        Self { base }
    }

    pub fn header(&self) -> &Header {
        unsafe { &*(self.base as *const Header) }
    }

    fn data(&self) -> *mut f32 {
        unsafe { self.base.add(HEADER_BYTES) as *mut f32 }
    }

    /// Fill in the header if this block is new. Safe to call from every party.
    pub fn init_if_needed(&self) {
        let h = self.header();
        if h.magic.load(Ordering::Acquire) == MAGIC {
            return;
        }
        unsafe {
            let hp = self.base as *mut Header;
            (*hp).sample_rate = SAMPLE_RATE;
            (*hp).channels = CHANNELS;
            (*hp).capacity_frames = CAPACITY_FRAMES;
        }
        h.gain_bits.store(1.0f32.to_bits(), Ordering::Relaxed);
        h.version.store(VERSION, Ordering::Relaxed);
        h.magic.store(MAGIC, Ordering::Release);
    }

    pub fn is_valid(&self) -> bool {
        let h = self.header();
        h.magic.load(Ordering::Acquire) == MAGIC && h.version.load(Ordering::Relaxed) == VERSION
    }

    pub fn set_gain(&self, gain: f32) {
        self.header().gain_bits.store(gain.max(0.0).to_bits(), Ordering::Relaxed);
    }

    pub fn gain(&self) -> f32 {
        f32::from_bits(self.header().gain_bits.load(Ordering::Relaxed))
    }

    /// Writer: append interleaved stereo frames.
    pub fn write(&self, interleaved: &[f32]) {
        let frames = interleaved.len() / 2;
        let h = self.header();
        let start = h.write_frame.load(Ordering::Relaxed);
        let data = self.data();
        let mask = (CAPACITY_FRAMES - 1) as u64;
        for i in 0..frames {
            let idx = ((start + i as u64) & mask) as usize * 2;
            unsafe {
                *data.add(idx) = interleaved[i * 2];
                *data.add(idx + 1) = interleaved[i * 2 + 1];
            }
        }
        h.write_frame.store(start + frames as u64, Ordering::Release);
    }

    pub fn write_frame(&self) -> u64 {
        self.header().write_frame.load(Ordering::Acquire)
    }

    /// Writer side: has any microphone read from the ring in the last `within_ms`?
    pub fn reader_alive(&self, now_ms: u64, within_ms: u64) -> bool {
        let beat = self.header().reader_heartbeat.load(Ordering::Relaxed);
        beat != 0 && now_ms.saturating_sub(beat) <= within_ms
    }

    /// Writer: the ring now carries the isolated voice (call on every write while it does).
    pub fn mark_voice(&self, now_ms: u64) {
        self.header().voice_heartbeat.store(now_ms.max(1), Ordering::Relaxed);
    }

    /// Reader: should the raw microphone be replaced by what the ring carries?
    pub fn voice_active(&self, now_ms: u64) -> bool {
        let beat = self.header().voice_heartbeat.load(Ordering::Relaxed);
        beat != 0 && now_ms.saturating_sub(beat) <= VOICE_STALE_MS
    }

    pub fn set_reader_caps(&self, caps: u64) {
        self.header().reader_caps.fetch_or(caps, Ordering::Relaxed);
    }

    pub fn reader_caps(&self) -> u64 {
        self.header().reader_caps.load(Ordering::Relaxed)
    }

    fn frame(&self, frame: u64) -> (f32, f32) {
        let mask = (CAPACITY_FRAMES - 1) as u64;
        let idx = (frame & mask) as usize * 2;
        unsafe { (*self.data().add(idx), *self.data().add(idx + 1)) }
    }
}

/// One reader's position. Converts the ring's 48 kHz stereo to whatever the microphone runs at.
pub struct Reader {
    /// Position in source frames, fractional for resampling. None until first read.
    pos: Option<f64>,
    step: f64,
}

impl Reader {
    pub fn new(out_rate: u32) -> Self {
        Self { pos: None, step: SAMPLE_RATE as f64 / out_rate.max(1) as f64 }
    }

    /// Add up to `frames` frames of ring audio onto `out` (interleaved, `out_channels` wide).
    /// Returns true if anything was added.
    pub fn mix_into(&mut self, ring: &Ring, out: &mut [f32], out_channels: usize, frames: usize, now_ms: u64) -> bool {
        self.mix_count(ring, out, out_channels, frames, now_ms) > 0
    }

    /// Like mix_into, returning how many frames were added (fewer than asked when caught up).
    pub fn mix_count(&mut self, ring: &Ring, out: &mut [f32], out_channels: usize, frames: usize, now_ms: u64) -> usize {
        if out_channels == 0 || !ring.is_valid() {
            return 0;
        }
        ring.header().reader_heartbeat.store(now_ms.max(1), Ordering::Relaxed);
        let w = ring.write_frame();
        let lead_target = TARGET_LEAD_FRAMES as f64;
        let mut pos = match self.pos {
            Some(p) if p <= w as f64 && (w as f64 - p) <= MAX_LEAD_FRAMES as f64 => p,
            // First read, writer restarted, or we fell behind: sit just behind the newest audio.
            _ => (w as f64 - lead_target).max(0.0),
        };
        let gain = ring.gain();
        let mut added = 0usize;
        for f in 0..frames {
            // Need pos and pos+1 available for interpolation.
            if pos + 1.0 >= w as f64 {
                break;
            }
            let i = pos.floor();
            let t = (pos - i) as f32;
            let (l0, r0) = ring.frame(i as u64);
            let (l1, r1) = ring.frame(i as u64 + 1);
            let l = (l0 + (l1 - l0) * t) * gain;
            let r = (r0 + (r1 - r0) * t) * gain;
            let o = &mut out[f * out_channels..(f + 1) * out_channels];
            match out_channels {
                1 => o[0] += (l + r) * 0.5,
                _ => {
                    o[0] += l;
                    o[1] += r;
                    // Extra channels (rare on mics) get the mono mix.
                    for c in o.iter_mut().skip(2) {
                        *c += (l + r) * 0.5;
                    }
                }
            }
            added += 1;
            pos += self.step;
        }
        self.pos = Some(pos);
        added
    }
}

/// Writes audio of any rate and channel count into a ring as 48 kHz stereo (used by the
/// effect to send the raw microphone up). Real-time safe: no allocation.
pub struct UpWriter {
    step: f64,
    pos: f64,
    last: (f32, f32),
}

impl UpWriter {
    pub fn new(in_rate: u32) -> Self {
        Self { step: in_rate.max(1) as f64 / SAMPLE_RATE as f64, pos: 0.0, last: (0.0, 0.0) }
    }

    pub fn write(&mut self, ring: &Ring, input: &[f32], in_channels: usize) {
        if in_channels == 0 || !ring.is_valid() {
            return;
        }
        let frames = input.len() / in_channels;
        let get = |i: usize| -> (f32, f32) {
            let f = &input[i * in_channels..(i + 1) * in_channels];
            if in_channels == 1 { (f[0], f[0]) } else { (f[0], f[1]) }
        };
        let mut out = [0.0f32; 512];
        let mut n = 0;
        // pos is the position of the next output frame, in input frames, relative to this
        // block; -1..0 interpolates from the previous block's last frame.
        while frames > 0 && self.pos <= frames as f64 - 1.0 {
            let i = self.pos.floor();
            let t = (self.pos - i) as f32;
            let a = if i < 0.0 { self.last } else { get(i as usize) };
            let b = get(((i + 1.0).max(0.0) as usize).min(frames - 1));
            out[n] = a.0 + (b.0 - a.0) * t;
            out[n + 1] = a.1 + (b.1 - a.1) * t;
            n += 2;
            if n == out.len() {
                ring.write(&out[..n]);
                n = 0;
            }
            self.pos += self.step;
        }
        if n > 0 {
            ring.write(&out[..n]);
        }
        if frames > 0 {
            self.last = get(frames - 1);
            self.pos -= frames as f64;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block() -> Vec<u64> {
        vec![0u64; TOTAL_BYTES / 8 + 1]
    }

    #[test]
    fn reads_back_what_was_written_mono() {
        let mut mem = block();
        let ring = unsafe { Ring::from_raw(mem.as_mut_ptr() as *mut u8) };
        ring.init_if_needed();
        let mut reader = Reader::new(48_000);
        // Prime the reader at position 0.
        let mut out = vec![0.0f32; 10];
        reader.mix_into(&ring, &mut out, 1, 10, 1);
        let frames: Vec<f32> = (0..2000).flat_map(|i| [i as f32 / 2000.0, i as f32 / 2000.0]).collect();
        ring.write(&frames);
        let mut out = vec![0.0f32; 100];
        assert!(reader.mix_into(&ring, &mut out, 1, 100, 2));
        assert!((out[0] - 0.0).abs() < 1e-6);
        assert!((out[99] - 99.0 / 2000.0).abs() < 1e-6);
    }

    #[test]
    fn late_reader_skips_ahead() {
        let mut mem = block();
        let ring = unsafe { Ring::from_raw(mem.as_mut_ptr() as *mut u8) };
        ring.init_if_needed();
        let frames = vec![0.5f32; 20_000 * 2];
        ring.write(&frames);
        let mut reader = Reader::new(48_000);
        let mut out = vec![0.0f32; 2 * 480];
        reader.mix_into(&ring, &mut out, 2, 480, 1);
        // Started TARGET_LEAD_FRAMES behind the writer, read 480 of them.
        assert!((reader.pos.unwrap() - (20_000.0 - TARGET_LEAD_FRAMES as f64 + 480.0)).abs() < 1e-9);
        assert!((out[0] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn up_writer_converts_rate_and_channels() {
        let mut mem = block();
        let ring = unsafe { Ring::from_raw(mem.as_mut_ptr() as *mut u8) };
        ring.init_if_needed();
        // 48 kHz stereo passes through unchanged, across block boundaries.
        let mut w = UpWriter::new(48_000);
        let input: Vec<f32> = (0..2000).map(|i| i as f32).collect();
        for c in input.chunks(300) {
            w.write(&ring, c, 2);
        }
        assert_eq!(ring.write_frame(), 1000);
        assert_eq!(ring.frame(10), (20.0, 21.0));
        assert_eq!(ring.frame(999), (1998.0, 1999.0));
        // 16 kHz mono comes out 3x as many stereo frames, a ramp stays a ramp.
        let mut mem = block();
        let ring = unsafe { Ring::from_raw(mem.as_mut_ptr() as *mut u8) };
        ring.init_if_needed();
        let mut w = UpWriter::new(16_000);
        let input: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        for c in input.chunks(160) {
            w.write(&ring, c, 1);
        }
        let n = ring.write_frame();
        assert!((2995..=3000).contains(&n), "{n}");
        for f in 1..n - 1 {
            let (l, r) = ring.frame(f);
            assert!((l - f as f32 / 3.0).abs() < 1e-3 && l == r, "frame {f}: {l}");
        }
    }

    #[test]
    fn no_audio_no_change() {
        let mut mem = block();
        let ring = unsafe { Ring::from_raw(mem.as_mut_ptr() as *mut u8) };
        ring.init_if_needed();
        let mut reader = Reader::new(44_100);
        let mut out = vec![0.25f32; 64];
        assert!(!reader.mix_into(&ring, &mut out, 2, 32, 1));
        assert!(out.iter().all(|s| *s == 0.25));
    }
}
