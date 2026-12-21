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
    _reserved: [u64; 4],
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
        if out_channels == 0 || !ring.is_valid() {
            return false;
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
        let mut added = false;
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
            added = true;
            pos += self.step;
        }
        self.pos = Some(pos);
        added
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
