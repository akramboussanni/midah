//! Converts a sound to stereo at another sample rate with a windowed-sinc filter. rodio's own
//! converter draws straight lines between samples, which at 44.1 -> 48 kHz puts distortion only
//! 20 dB below a 10 kHz tone.

use std::collections::VecDeque;

/// Filter length per output sample, in input samples (more when lowering the rate).
const TAPS: usize = 64;
/// Kaiser window shape: about 80 dB of rejection.
const BETA: f64 = 8.0;
/// Where the filter starts to cut, as a share of the lower Nyquist frequency.
const CUTOFF: f64 = 0.93;

pub struct StereoResampler<I> {
    input: I,
    channels: usize,
    /// Output/input rate as a reduced fraction.
    up: usize,
    down: usize,
    taps: usize,
    /// `up` filters of `taps` coefficients each.
    table: Vec<f32>,
    window: VecDeque<[f32; 2]>,
    phase: usize,
    /// Silent frames left to push the filter's tail out once the input ends.
    tail: usize,
    right: Option<f32>,
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-12 {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

fn filters(up: usize, down: usize, taps: usize) -> Vec<f32> {
    let cutoff = CUTOFF * (up as f64 / down as f64).min(1.0);
    let half = taps as f64 / 2.0;
    let mut table = Vec::with_capacity(up * taps);
    for phase in 0..up {
        let frac = phase as f64 / up as f64;
        let row: Vec<f64> = (0..taps)
            .map(|k| {
                // Distance from the output sample, which sits `frac` after tap half - 1.
                let x = k as f64 - (half - 1.0) - frac;
                let arg = std::f64::consts::PI * x * cutoff;
                let sinc = if arg.abs() < 1e-9 { 1.0 } else { arg.sin() / arg };
                let w = (1.0 - (x / half).powi(2)).max(0.0).sqrt();
                sinc * bessel_i0(BETA * w)
            })
            .collect();
        let sum: f64 = row.iter().sum();
        table.extend(row.iter().map(|v| (v / sum) as f32));
    }
    table
}

impl<I: Iterator<Item = f32>> StereoResampler<I> {
    pub fn new(input: I, channels: u16, from: u32, to: u32) -> Self {
        let (from, to) = (from.max(1) as usize, to.max(1) as usize);
        let g = gcd(from, to);
        let (up, down) = (to / g, from / g);
        let taps = if up == down { 0 } else { (TAPS * down.div_ceil(up)).max(TAPS) };
        let mut r = Self {
            input,
            channels: channels.max(1) as usize,
            up,
            down,
            taps,
            table: if taps == 0 { Vec::new() } else { filters(up, down, taps) },
            window: VecDeque::from(vec![[0.0; 2]; (taps / 2).saturating_sub(1)]),
            phase: 0,
            tail: taps / 2,
            right: None,
        };
        while r.window.len() < taps && r.pull() {}
        r
    }

    /// One input frame as stereo: mono goes to both sides, channels past two are dropped.
    fn frame(&mut self) -> Option<[f32; 2]> {
        let left = self.input.next()?;
        let mut right = left;
        for ch in 1..self.channels {
            let s = self.input.next()?;
            if ch == 1 {
                right = s;
            }
        }
        Some([left, right])
    }

    fn pull(&mut self) -> bool {
        let frame = match self.frame() {
            Some(f) => f,
            None if self.tail > 0 => {
                self.tail -= 1;
                [0.0; 2]
            }
            None => return false,
        };
        self.window.push_back(frame);
        true
    }

    fn next_frame(&mut self) -> Option<[f32; 2]> {
        if self.taps == 0 {
            return self.frame();
        }
        if self.window.len() < self.taps {
            return None;
        }
        let row = &self.table[self.phase * self.taps..][..self.taps];
        let mut out = [0.0f32; 2];
        for (c, f) in row.iter().zip(self.window.iter()) {
            out[0] += c * f[0];
            out[1] += c * f[1];
        }
        self.phase += self.down;
        while self.phase >= self.up {
            self.phase -= self.up;
            self.window.pop_front();
            self.pull();
        }
        Some(out)
    }
}

impl<I: Iterator<Item = f32>> Iterator for StereoResampler<I> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if let Some(r) = self.right.take() {
            return Some(r);
        }
        let [l, r] = self.next_frame()?;
        self.right = Some(r);
        Some(l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    /// Signal-to-everything-else in dB, and the level, of a tone after conversion.
    fn tone(from: u32, to: u32, freq: f64) -> (f64, f64) {
        let input = (0..from).map(|i| ((i as f64 / from as f64 * freq * TAU).sin() * 0.5) as f32);
        let out: Vec<f64> = StereoResampler::new(input, 1, from, to).step_by(2).map(f64::from).collect();
        assert!((out.len() as i64 - to as i64).abs() <= 2, "{} frames from one second", out.len());
        let mid = &out[to as usize / 4..to as usize / 4 + to as usize / 2];
        let w = freq * TAU / to as f64;
        let n = mid.len() as f64;
        let s = 2.0 / n * mid.iter().enumerate().map(|(i, x)| x * (w * i as f64).sin()).sum::<f64>();
        let c = 2.0 / n * mid.iter().enumerate().map(|(i, x)| x * (w * i as f64).cos()).sum::<f64>();
        let rest = mid.iter().enumerate().map(|(i, x)| (x - s * (w * i as f64).sin() - c * (w * i as f64).cos()).powi(2)).sum::<f64>() / n;
        (10.0 * ((s * s + c * c) / 2.0 / rest.max(1e-20)).log10(), s.hypot(c))
    }

    #[test]
    fn tones_stay_clean_and_level() {
        for (from, to) in [(44_100, 48_000), (22_050, 48_000), (96_000, 48_000), (48_000, 48_000)] {
            for freq in [100.0, 1000.0, 5000.0, 9000.0] {
                let (clean, level) = tone(from, to, freq);
                assert!(clean > 70.0, "{from} -> {to}, {freq} Hz: {clean:.1} dB");
                assert!((level - 0.5).abs() < 0.01, "{from} -> {to}, {freq} Hz: level {level:.3}");
            }
        }
        let (clean, level) = tone(44_100, 48_000, 16_000.0);
        assert!(clean > 70.0 && level > 0.49, "16 kHz: {clean:.1} dB, level {level:.3}");
    }

    #[test]
    fn keeps_left_and_right_apart() {
        let input = (0..4410).flat_map(|_| [0.5f32, -0.25]);
        let out: Vec<f32> = StereoResampler::new(input, 2, 44_100, 48_000).collect();
        let mid = out.len() / 4 * 2;
        assert!((out[mid] - 0.5).abs() < 0.001 && (out[mid + 1] + 0.25).abs() < 0.001);
    }
}
