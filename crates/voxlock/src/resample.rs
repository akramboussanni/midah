//! 48 kHz <-> 16 kHz by a factor of 3, with a windowed-sinc low-pass so nothing above 8 kHz
//! folds back into the voice. Streaming: state carries across calls.

const TAPS: usize = 96;

fn lowpass() -> Vec<f32> {
    // Cutoff 7.4 kHz at 48 kHz, Blackman window.
    let fc = 7_400.0 / 48_000.0;
    let m = (TAPS - 1) as f64;
    let mut h: Vec<f64> = (0..TAPS)
        .map(|i| {
            let x = i as f64 - m / 2.0;
            let sinc = if x == 0.0 { 2.0 * fc } else { (2.0 * std::f64::consts::PI * fc * x).sin() / (std::f64::consts::PI * x) };
            let w = 0.42 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / m).cos() + 0.08 * (4.0 * std::f64::consts::PI * i as f64 / m).cos();
            sinc * w
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter_mut().for_each(|v| *v /= sum);
    h.into_iter().map(|v| v as f32).collect()
}

/// 48 kHz in, 16 kHz out.
pub struct Down3 {
    h: Vec<f32>,
    hist: Vec<f32>,
    phase: usize,
}

impl Down3 {
    pub fn new() -> Self {
        Self { h: lowpass(), hist: vec![0.0; TAPS], phase: 0 }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        for &x in input {
            self.hist.rotate_left(1);
            self.hist[TAPS - 1] = x;
            if self.phase == 0 {
                out.push(self.hist.iter().zip(self.h.iter().rev()).map(|(a, b)| a * b).sum());
            }
            self.phase = (self.phase + 1) % 3;
        }
    }
}

impl Default for Down3 {
    fn default() -> Self {
        Self::new()
    }
}

/// 16 kHz in, 48 kHz out.
pub struct Up3 {
    h: Vec<f32>,
    hist: Vec<f32>,
}

impl Up3 {
    pub fn new() -> Self {
        Self { h: lowpass().into_iter().map(|v| v * 3.0).collect(), hist: vec![0.0; TAPS] }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        for &x in input {
            for k in 0..3 {
                self.hist.rotate_left(1);
                self.hist[TAPS - 1] = if k == 0 { x } else { 0.0 };
                // Only every third history slot is non-zero; skip the zeros.
                let mut acc = 0.0f32;
                let mut i = TAPS - 1;
                loop {
                    let v = self.hist[i];
                    if v != 0.0 {
                        acc += v * self.h[TAPS - 1 - i];
                    }
                    if i == 0 {
                        break;
                    }
                    i -= 1;
                }
                out.push(acc);
            }
        }
    }
}

impl Default for Up3 {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(f: f64, rate: f64, n: usize) -> Vec<f32> {
        (0..n).map(|i| (2.0 * std::f64::consts::PI * f * i as f64 / rate).sin() as f32 * 0.5).collect()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    #[test]
    fn keeps_voice_band_and_drops_highs() {
        let mut d = Down3::new();
        let mut out = Vec::new();
        d.process(&tone(1000.0, 48_000.0, 48_000), &mut out);
        assert_eq!(out.len(), 16_000);
        assert!((rms(&out[1000..]) - 0.3535).abs() < 0.01, "1 kHz passes: {}", rms(&out[1000..]));
        let mut out = Vec::new();
        Down3::new().process(&tone(12_000.0, 48_000.0, 48_000), &mut out);
        assert!(rms(&out[1000..]) < 0.01, "12 kHz is removed: {}", rms(&out[1000..]));
        let mut up = Vec::new();
        Up3::new().process(&tone(1000.0, 16_000.0, 16_000), &mut up);
        assert_eq!(up.len(), 48_000);
        assert!((rms(&up[3000..]) - 0.3535).abs() < 0.01, "up keeps level: {}", rms(&up[3000..]));
    }
}
