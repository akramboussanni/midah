//! Compares the Rust port with the Python package's output on the same clip.
//! Needs VOXLOCK_TEST_DIR with onnxruntime (libonnxruntime.so), the model files, and the
//! clips ref.py writes. Skipped when unset.

use std::path::PathBuf;
use std::time::Instant;
use voxlock::{init_runtime, LiveStream, Model, Stream};

fn read(dir: &PathBuf, name: &str) -> Vec<f32> {
    std::fs::read(dir.join(name)).unwrap().chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn compare(label: &str, got: &[f32], want: &[f32]) {
    let n = got.len().min(want.len());
    let err = got[..n].iter().zip(&want[..n]).map(|(a, b)| (a - b) * (a - b)).sum::<f32>();
    let sig = want[..n].iter().map(|b| b * b).sum::<f32>();
    let snr = 10.0 * (sig / err.max(1e-20)).log10();
    println!("{label}: {} vs {} samples, match {:.1} dB", got.len(), want.len(), snr);
    assert!(n + 2000 >= want.len(), "{label}: too short");
    assert!(snr > 40.0, "{label}: differs from Python ({snr:.1} dB)");
}

#[test]
fn matches_python() {
    let Ok(dir) = std::env::var("VOXLOCK_TEST_DIR") else { return };
    let dir = PathBuf::from(dir);
    init_runtime(&dir.join("libonnxruntime.so")).unwrap();
    let mut model = Model::load(&dir, 1).unwrap();
    let mix = read(&dir, "mix.f32");
    let sample = read(&dir, "sample.f32");

    let t = Instant::now();
    let mut s = Stream::new(&mut model, &sample).unwrap();
    let mut out = Vec::new();
    for c in mix.chunks(640) {
        s.push(&mut model, c, &mut out).unwrap();
    }
    let secs = t.elapsed().as_secs_f64();
    println!("stream: {:.2} s for {:.1} s of audio (real-time factor {:.2})", secs, mix.len() as f64 / 16000.0, secs / (mix.len() as f64 / 16000.0));
    compare("stream", &out, &read(&dir, "ref_stream.f32"));

    let mut live = LiveStream::new(3.0);
    let mut out = Vec::new();
    for c in mix.chunks(640) {
        live.push(&mut model, c, &mut out).unwrap();
    }
    assert!(live.locked());
    compare("live", &out, &read(&dir, "ref_live.f32"));
}
