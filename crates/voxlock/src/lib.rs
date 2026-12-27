//! VoxLock voice isolation, streaming, in Rust.
//!
//! A port of `voxlock/core.py` from https://github.com/arbazsiddiqui/voxlock (Apache-2.0,
//! Copyright 2026 Arbaz Siddiqui; weights fine-tuned from the REAL-TSE WeSep baseline by Ke Zhang).
//! The network is two ONNX files: `enroll.onnx` turns a 3 s voice sample into the voice to keep,
//! and `chunk_int8.onnx` runs STFT frames through a causal band-split RNN. Everything around them
//! (centre padding, overlap-add, the gain) is here, kept sample for sample with the Python.
//!
//! The model works at 16 kHz mono. [`Isolator`] wraps it for a 48 kHz microphone.

#[cfg(target_os = "linux")]
pub mod dpdf;
mod resample;

pub use resample::{Down3, Up3};

use std::collections::VecDeque;
use std::path::Path;

use ort::session::Session;
use ort::value::Tensor;

pub const SR: usize = 16_000;
const HOP: usize = 128;
const NFFT: usize = 512;
const PAD: usize = 256;
/// The network returns the caller at about -2x (trained with a scale-invariant loss).
const GAIN: f32 = -0.5;
/// The voice sample the network takes: exactly 3 s.
pub const SAMPLE: usize = 3 * SR;

/// Model files, pinned to the revision the Python package uses.
pub const MODEL_REVISION: &str = "2413b292bc2c337bfc19a9802aaf3e011e68e9c4";
pub const MODEL_FILES: [&str; 2] = ["enroll.onnx", "chunk_int8.onnx"];
pub fn model_url(file: &str) -> String {
    format!("https://huggingface.co/arbazsiddiqui/voxlock/resolve/{}/onnx/v2/{}", MODEL_REVISION, file)
}

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

fn win2() -> Vec<f32> {
    (0..NFFT)
        .map(|i| {
            let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / NFFT as f64).cos();
            (w as f32) * (w as f32)
        })
        .collect()
}

/// Loads ONNX Runtime from `dylib` once per process. Later calls do nothing.
pub fn init_runtime(dylib: &Path) -> Result<()> {
    static INIT: std::sync::OnceLock<std::result::Result<(), String>> = std::sync::OnceLock::new();
    INIT.get_or_init(|| {
        ort::init_from(dylib.to_string_lossy().to_string())
            .with_name("midah-voxlock")
            .commit()
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
    .clone()
    .map_err(|e| e.into())
}

/// The two sessions. Expensive to build (about 75 MB of weights), cheap to share.
pub struct Model {
    enroll: Session,
    chunk: Session,
    state_shape: Vec<i64>,
}

impl Model {
    /// `dir` holds `enroll.onnx` and `chunk_int8.onnx`. Call [`init_runtime`] first.
    pub fn load(dir: &Path, threads: usize) -> Result<Self> {
        let build = |file: &str| -> Result<Session> {
            let mut b = Session::builder()?;
            if threads > 0 {
                b = b.with_intra_threads(threads)?;
            }
            Ok(b.commit_from_file(dir.join(file))?)
        };
        let enroll = build(MODEL_FILES[0])?;
        let chunk = build(MODEL_FILES[1])?;
        let state_shape = chunk
            .inputs
            .iter()
            .find(|i| i.name == "h")
            .and_then(|i| i.input_type.tensor_shape().map(|s| s.iter().copied().collect::<Vec<i64>>()))
            .ok_or("chunk model has no h input")?;
        Ok(Self { enroll, chunk, state_shape })
    }
}

fn tensor(shape: Vec<i64>, data: Vec<f32>) -> Result<Tensor<f32>> {
    Ok(Tensor::from_array((shape, data.into_boxed_slice()))?)
}

/// The voice to keep, as the enroll network describes it.
#[derive(Clone)]
struct Voice {
    parts: Vec<(Vec<i64>, Vec<f32>)>, // enroll_n, k, v
}

/// The loudest `sec` seconds within the first `within` seconds (how VoxLock picks a sample).
pub fn loud_sample(mix: &[f32], sec: f64, within: f64) -> Vec<f32> {
    let seg = &mix[..mix.len().min((within * SR as f64) as usize)];
    let n = seg.len() / 160;
    let w = (sec * SR as f64 / 160.0) as usize;
    if n <= w {
        return seg.to_vec();
    }
    let e: Vec<f64> = (0..n).map(|i| seg[i * 160..(i + 1) * 160].iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>() / 160.0).collect();
    let mut best = (f64::MIN, 0usize);
    let mut acc: f64 = e[..w].iter().sum();
    for st in 0..=(n - w) {
        if st > 0 {
            acc += e[st + w - 1] - e[st - 1];
        }
        if acc > best.0 {
            best = (acc, st);
        }
    }
    let st = best.1 * 160;
    seg[st..(st + (sec * SR as f64) as usize).min(seg.len())].to_vec()
}

fn fit_sample(sample: &[f32]) -> Result<Vec<f32>> {
    if sample.len() < SAMPLE {
        return Err(format!("the voice sample must be at least 3 s long, got {:.2} s", sample.len() as f64 / SR as f64).into());
    }
    if sample.len() == SAMPLE {
        return Ok(sample.to_vec());
    }
    let mut s = loud_sample(sample, 3.0, 30.0);
    s.truncate(SAMPLE);
    Ok(s)
}

/// A live stream locked to one voice. 16 kHz in, 16 kHz out, 24 ms behind.
pub struct Stream {
    voice: Voice,
    h: Vec<f32>,
    c: Vec<f32>,
    head: Vec<f32>,
    buf: Option<Vec<f32>>,
    ola: Vec<f32>,
    env: Vec<f32>,
    dropped: usize,
    win2: Vec<f32>,
}

impl Stream {
    pub fn new(model: &mut Model, sample: &[f32]) -> Result<Self> {
        let sample = fit_sample(sample)?;
        let out = model.enroll.run(ort::inputs!["enroll" => tensor(vec![1, SAMPLE as i64], sample)?])?;
        let mut parts = Vec::new();
        for name in ["enroll_n", "k", "v"] {
            let (shape, data) = out[name].try_extract_tensor::<f32>()?;
            parts.push((shape.iter().copied().collect(), data.to_vec()));
        }
        let n: i64 = model.state_shape.iter().product();
        Ok(Self {
            voice: Voice { parts },
            h: vec![0.0; n as usize],
            c: vec![0.0; n as usize],
            head: Vec::new(),
            buf: None,
            ola: vec![0.0; NFFT],
            env: vec![0.0; NFFT],
            dropped: 0,
            win2: win2(),
        })
    }

    fn run(&mut self, model: &mut Model, frames_per_run: usize, out: &mut Vec<f32>) -> Result<()> {
        loop {
            let Some(buf) = self.buf.as_ref() else { return Ok(()) };
            if buf.len() < NFFT {
                return Ok(());
            }
            let k = frames_per_run.min(1 + (buf.len() - NFFT) / HOP);
            let seg = buf[..(k - 1) * HOP + NFFT].to_vec();
            let seg_len = seg.len() as i64;
            let v = &self.voice.parts;
            let outputs = model.chunk.run(ort::inputs![
                "wav" => tensor(vec![1, seg_len], seg)?,
                "enroll_n" => tensor(v[0].0.clone(), v[0].1.clone())?,
                "k" => tensor(v[1].0.clone(), v[1].1.clone())?,
                "v" => tensor(v[2].0.clone(), v[2].1.clone())?,
                "h" => tensor(model.state_shape.clone(), std::mem::take(&mut self.h))?,
                "c" => tensor(model.state_shape.clone(), std::mem::take(&mut self.c))?,
            ])?;
            let (_, frames) = outputs["frames"].try_extract_tensor::<f32>()?;
            self.h = outputs["h_out"].try_extract_tensor::<f32>()?.1.to_vec();
            self.c = outputs["c_out"].try_extract_tensor::<f32>()?.1.to_vec();

            self.ola.resize(NFFT + k * HOP, 0.0);
            self.env.resize(NFFT + k * HOP, 0.0);
            for j in 0..k {
                let fr = &frames[j * NFFT..(j + 1) * NFFT];
                for i in 0..NFFT {
                    self.ola[j * HOP + i] += fr[i];
                    self.env[j * HOP + i] += self.win2[i];
                }
            }
            let done = k * HOP;
            let mut cut = self.dropped.min(done);
            self.dropped -= cut;
            for i in 0..done {
                if cut > 0 {
                    cut -= 1;
                    continue;
                }
                let e = self.env[i];
                out.push(self.ola[i] / if e > 1e-11 { e } else { 1.0 } * GAIN);
            }
            self.ola.drain(..done);
            self.env.drain(..done);
            self.buf.as_mut().unwrap().drain(..done);
        }
    }

    /// Any number of samples in; the isolated audio that is ready comes out.
    pub fn push(&mut self, model: &mut Model, chunk: &[f32], out: &mut Vec<f32>) -> Result<()> {
        match self.buf.as_mut() {
            None => {
                self.head.extend_from_slice(chunk);
                if self.head.len() <= PAD {
                    return Ok(());
                }
                // torch.stft centre padding (reflect)
                let mut b: Vec<f32> = self.head[1..PAD + 1].iter().rev().copied().collect();
                b.extend_from_slice(&self.head);
                self.head.clear();
                self.buf = Some(b);
                self.dropped = PAD;
            }
            Some(b) => b.extend_from_slice(chunk),
        }
        self.run(model, 100, out)
    }
}

/// Passes audio through until it has heard `sec` seconds of speech, then isolates that voice.
/// A port of voxlock's LiveStream: speech is 10 ms frames 10 dB over the quietest frame of the
/// last 2 s, loud enough and long enough to be someone talking; at the switch the stream first runs over the last 30 s (output dropped) and fades in.
pub struct LiveStream {
    need: usize,
    margin: f64,
    stream: Option<Stream>,
    voiced: Vec<f32>,
    /// Speech frames in a row that don't count yet (see MIN_RUN).
    run: Vec<f32>,
    run_len: usize,
    /// 10 ms frames since anything was loud enough to be speech.
    silent: usize,
    energy: VecDeque<f64>,
    rest: Vec<f32>,
    recent: VecDeque<f32>,
    skip: usize,
    after: Vec<f32>,
    faded: usize,
    /// The 3 s the stream locked onto, kept so the app can save it for next time.
    locked_sample: Option<Vec<f32>>,
}

const WARM: usize = 30 * SR;
const FADE: usize = 160;
const FLOOR: usize = 200;
/// Quieter than this (dBFS, 10 ms frame) isn't someone talking into the mic. Being louder than the
/// background isn't enough: in a silent room, hiss alone would be learned as the voice.
const MIN_SPEECH: f64 = -50.0;
/// Speech holds for a while; clicks and taps don't. Frames in a row before they count.
const MIN_RUN: usize = 8;

fn level(frame: &[f32]) -> f64 {
    10.0 * ((frame.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / frame.len().max(1) as f64) + 1e-10).log10()
}

/// Whether a saved sample holds a voice, and not the near-silence older versions could save.
fn has_speech(sample: &[f32]) -> bool {
    let n = sample.len() / 160;
    n > 0 && sample.chunks_exact(160).filter(|f| level(f) > MIN_SPEECH).count() * 2 >= n
}

impl LiveStream {
    pub fn new(sec: f64) -> Self {
        Self {
            need: (sec * SR as f64 / 160.0) as usize,
            margin: 10.0,
            stream: None,
            voiced: Vec::new(),
            run: Vec::new(),
            run_len: 0,
            silent: 0,
            energy: VecDeque::with_capacity(FLOOR),
            rest: Vec::new(),
            recent: VecDeque::new(),
            skip: 0,
            after: Vec::new(),
            faded: FADE,
            locked_sample: None,
        }
    }

    /// Starts locked to a saved voice sample, isolating from the first chunk.
    pub fn with_sample(model: &mut Model, sample: &[f32]) -> Result<Self> {
        let mut s = Self::new(3.0);
        s.stream = Some(Stream::new(model, sample)?);
        s.locked_sample = Some(sample.to_vec());
        Ok(s)
    }

    pub fn locked(&self) -> bool {
        self.stream.is_some()
    }

    pub fn take_new_sample(&mut self) -> Option<Vec<f32>> {
        self.locked_sample.take()
    }

    fn out(&mut self, y: Vec<f32>, out: &mut Vec<f32>) {
        let cut = self.skip.min(y.len());
        self.skip -= cut;
        let y = &y[cut..];
        for (i, &s) in y.iter().enumerate() {
            if self.faded < FADE {
                let r = (self.faded + 1) as f32 / FADE as f32;
                let dry = self.after.get(self.faded).copied().unwrap_or(0.0);
                out.push(r * s + (1.0 - r) * dry);
                self.faded += 1;
                if self.faded >= FADE {
                    self.after.clear();
                }
            } else {
                out.extend_from_slice(&y[i..]);
                break;
            }
        }
    }

    /// Seconds of audio since anything was loud enough to be speech.
    pub fn silence(&self) -> f32 {
        self.silent as f32 / 100.0
    }

    /// Collects the speech in `chunk` for the voice sample.
    fn listen(&mut self, chunk: &[f32]) {
        let mut x = std::mem::take(&mut self.rest);
        x.extend_from_slice(chunk);
        let n = x.len() / 160;
        for f in x[..n * 160].chunks_exact(160) {
            let e = level(f);
            self.silent = if e > MIN_SPEECH { 0 } else { self.silent + 1 };
            if e > -90.0 {
                if self.energy.len() == FLOOR {
                    self.energy.pop_front();
                }
                self.energy.push_back(e);
            }
            let floor = self.energy.iter().copied().fold(f64::MAX, f64::min);
            if e > MIN_SPEECH && self.energy.len() >= 20 && e >= floor + self.margin {
                self.run_len += 1;
                self.run.extend_from_slice(f);
                if self.run_len >= MIN_RUN {
                    self.voiced.append(&mut self.run);
                }
            } else {
                self.run_len = 0;
                self.run.clear();
            }
        }
        self.rest = x[n * 160..].to_vec();
    }

    pub fn push(&mut self, model: &mut Model, chunk: &[f32], out: &mut Vec<f32>) -> Result<()> {
        if let Some(stream) = self.stream.as_mut() {
            if self.faded < FADE {
                self.after.extend_from_slice(chunk);
            }
            let mut y = Vec::new();
            stream.push(model, chunk, &mut y)?;
            self.out(y, out);
            return Ok(());
        }
        self.recent.extend(chunk.iter().copied());
        while self.recent.len() > WARM {
            self.recent.pop_front();
        }
        self.listen(chunk);
        out.extend_from_slice(chunk);
        if self.voiced.len() / 160 >= self.need {
            let sample: Vec<f32> = self.voiced[..self.need * 160].to_vec();
            let mut stream = Stream::new(model, &sample)?;
            self.voiced.clear();
            self.energy.clear();
            let warm: Vec<f32> = self.recent.drain(..).collect();
            self.skip = warm.len();
            let mut y = Vec::new();
            stream.push(model, &warm, &mut y)?;
            self.skip -= self.skip.min(y.len());
            self.stream = Some(stream);
            self.faded = 0;
            self.after.clear();
            self.locked_sample = Some(sample);
        }
        Ok(())
    }
}

/// Voice isolation for a 48 kHz mono microphone: resamples to 16 kHz, isolates, and back.
pub struct Isolator {
    model: Model,
    live: LiveStream,
    down: Down3,
    up: Up3,
    buf16: Vec<f32>,
    out16: Vec<f32>,
}

impl Isolator {
    pub fn new(model: Model, sample: Option<&[f32]>) -> Result<Self> {
        let mut model = model;
        let live = match sample {
            Some(s) if s.len() >= SAMPLE && has_speech(s) => LiveStream::with_sample(&mut model, s)?,
            _ => LiveStream::new(3.0),
        };
        Ok(Self { model, live, down: Down3::new(), up: Up3::new(), buf16: Vec::new(), out16: Vec::new() })
    }

    pub fn locked(&self) -> bool {
        self.live.locked()
    }

    /// The voice sample (16 kHz) it just locked onto, once.
    pub fn take_new_sample(&mut self) -> Option<Vec<f32>> {
        self.live.take_new_sample()
    }

    /// Seconds since it last heard anything like speech; only counted while learning a voice.
    pub fn silence(&self) -> f32 {
        self.live.silence()
    }

    /// Forget the voice and learn it again from the next 3 s of speech.
    pub fn relearn(&mut self) {
        self.live = LiveStream::new(3.0);
    }

    /// 48 kHz mono in; whatever isolated 48 kHz audio is ready is appended to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<()> {
        self.buf16.clear();
        self.down.process(input, &mut self.buf16);
        self.out16.clear();
        let chunk = std::mem::take(&mut self.buf16);
        let r = self.live.push(&mut self.model, &chunk, &mut self.out16);
        self.buf16 = chunk;
        r?;
        self.up.process(&self.out16, out);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noise at `db` dBFS.
    fn noise(secs: f64, db: f32, seed: &mut u32) -> Vec<f32> {
        let gain = 10f32.powf(db / 20.0) * 3f32.sqrt();
        (0..(secs * SR as f64) as usize)
            .map(|_| {
                *seed ^= *seed << 13;
                *seed ^= *seed >> 17;
                *seed ^= *seed << 5;
                (*seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * gain
            })
            .collect()
    }

    fn heard(live: &LiveStream) -> f64 {
        live.voiced.len() as f64 / SR as f64
    }

    #[test]
    fn hiss_is_not_learned_as_a_voice() {
        let mut seed = 7;
        let mut live = LiveStream::new(3.0);
        for _ in 0..20 {
            live.listen(&noise(0.3, -80.0, &mut seed));
            live.listen(&noise(0.3, -60.0, &mut seed)); // well over the floor, but still hiss
        }
        assert_eq!(heard(&live), 0.0);
        assert!(live.silence() > 11.0);
    }

    #[test]
    fn clicks_are_not_learned_but_talking_is() {
        let mut seed = 7;
        let mut live = LiveStream::new(3.0);
        for _ in 0..20 {
            live.listen(&noise(0.2, -75.0, &mut seed));
            live.listen(&noise(0.03, -20.0, &mut seed));
        }
        assert_eq!(heard(&live), 0.0);
        for _ in 0..5 {
            live.listen(&noise(0.2, -75.0, &mut seed));
            live.listen(&noise(0.5, -30.0, &mut seed));
        }
        assert!((heard(&live) - 2.5).abs() < 0.15, "{}", heard(&live));
        assert!(live.silence() < 0.1);
    }

    #[test]
    fn near_silent_samples_are_thrown_out() {
        let mut seed = 7;
        assert!(!has_speech(&noise(3.0, -61.0, &mut seed)));
        assert!(has_speech(&noise(3.0, -30.0, &mut seed)));
        assert!(!has_speech(&[]));
    }
}
