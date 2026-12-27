//! DPDFNet2/8 HR streaming inference for the 48 kHz ONNX exports.
//! https://github.com/ceva-ip/DPDFNet (Apache-2.0)
use ort::{session::Session, value::TensorRef};
use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use std::{path::Path, sync::Arc};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const H: usize = 480;
const N: usize = H * 2;
// Four model hops plus the overlap-add hop, measured against aligned speech.
pub const DELAY_HOPS: usize = 5;


pub struct Dpdf {
    session: Session,
    state: Vec<f32>,
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
    window: [f32; N],
    history: [[f32; H]; DELAY_HOPS],
    cursor: usize,
    tail: [f32; H],
}

fn window() -> [f32; N] {
    use std::f64::consts::PI;
    std::array::from_fn(|i| {
        let s = (PI * (i as f64 + 0.5) / N as f64).sin();
        (PI * 0.5 * s * s).sin() as f32
    })
}

impl Dpdf {
    pub fn load(path: &Path) -> Result<Self> {
        let session = Session::builder()?.with_intra_threads(1)?.with_inter_threads(1)?.commit_from_file(path)?;
        let mut state = Vec::new();
        {
            let meta = session.metadata()?;
            // The 8-block export shares the 2-block profile tag. Their state lengths differ.
            let size = meta.custom("state_size")?.ok_or("Missing state size")?.parse::<usize>()?;
            if !matches!(size, 56436 | 90228) || meta.custom("sample_rate")?.as_deref() != Some("48000") {
                return Err("Expected DPDFNet HR at 48 kHz".into());
            }
            for (name, count) in [("erb_norm_init", 481), ("spec_norm_init", 96)] {
                let values = meta.custom(name)?.ok_or("Missing DPDFNet normalization")?;
                let initial = values.split(',').map(str::parse::<f32>).collect::<std::result::Result<Vec<_>, _>>()?;
                if initial.len() != count { return Err("Invalid DPDFNet normalization".into()); }
                state.extend(initial);
            }
            state.resize(size, 0.);
        }
        let mut planner = FftPlanner::new();
        let forward = planner.plan_fft_forward(N);
        let inverse = planner.plan_fft_inverse(N);
        let size = forward.get_inplace_scratch_len().max(inverse.get_inplace_scratch_len());
        Ok(Self { session, state, forward, inverse, scratch: vec![Complex32::default(); size],
            window: window(), history: [[0.; H]; DELAY_HOPS], cursor: 0, tail: [0.; H] })
    }

    pub fn process(&mut self, src: &[f32; H], dst: &mut [f32; H], limit: u8) -> Result<()> {
        let mut bins = [Complex32::default(); N];
        for (i, &x) in self.history[(self.cursor + DELAY_HOPS - 1) % DELAY_HOPS].iter().chain(src).enumerate() {
            bins[i].re = x * self.window[i];
        }
        self.forward.process_with_scratch(&mut bins, &mut self.scratch);
        let mut spec = [0f32; N+2];
        for (pair, bin) in spec.chunks_exact_mut(2).zip(&bins) {
            pair.copy_from_slice(&[bin.re, bin.im]);
        }
        let input = TensorRef::from_array_view(([1, 1, H+1, 2], &spec[..]))?;
        let state = TensorRef::from_array_view(([self.state.len()], self.state.as_slice()))?;
        let result = self.session.run(ort::inputs![input, state])?;
        let (_, enhanced) = result["spec_e"].try_extract_tensor::<f32>()?;
        let (_, next) = result["state_out"].try_extract_tensor::<f32>()?;
        self.state.copy_from_slice(next);
        for (bin, p) in bins.iter_mut().zip(enhanced.chunks_exact(2)) {
            *bin = Complex32::new(p[0],p[1]);
        }
        for k in 1..H { bins[N-k] = bins[k].conj(); }
        self.inverse.process_with_scratch(&mut bins, &mut self.scratch);
        // The dry path must match the model and overlap-add delay.
        let dry = if limit >= 80 { 0. } else { 10f32.powf(-(limit as f32)/20.) };
        for i in 0..H {
            let wet = self.tail[i] + bins[i].re * self.window[i] / N as f32;
            self.tail[i] = bins[i+H].re * self.window[i+H] / N as f32;
            dst[i] = wet + dry * (self.history[self.cursor][i] - wet);
        }
        self.history[self.cursor].copy_from_slice(src);
        self.cursor = (self.cursor + 1) % DELAY_HOPS;
        Ok(())
    }
}

#[test]
fn vorbis_window_reconstructs_unity_gain() {
    let w = window();
    for i in 0..H { assert!((w[i]*w[i] + w[i+H]*w[i+H] - 1.).abs() < 1e-6); }
}
