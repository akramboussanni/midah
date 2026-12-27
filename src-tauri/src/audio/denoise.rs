//! Local speech denoisers, isolated from the GUI and audio engine in a child process.
//! Each call exchanges one 10 ms frame of mono f32 PCM at 48 kHz.
use std::ffi::{c_char, c_ulong, c_void, CStr};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver};
use std::time::Duration;
use libloading::Library;
use sha2::{Digest, Sha256};

pub const DF_FILE: &str = "libdeep_filter_ladspa-0.5.6-x86_64-unknown-linux-gnu.so";
pub const DF_SHA: &str = "2ca3205c2911d389604a826a240e745597d50252b5cab81c8248252b335e2236";
pub struct Weights {
    pub file: &'static str,
    pub sha: &'static str,
    pub url: &'static str,
}

pub fn weights(model: &str) -> Option<Weights> {
    match model {
        "dpdfnet2" => Some(Weights {
            file: "dpdfnet2_48khz_hr.onnx",
            sha: "0b399f8a58dc4d70d8cd97541f5c39869406145193b957d00a03b66070944928",
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speech-enhancement-models/dpdfnet2_48khz_hr.onnx",
        }),
        "dpdfnet8" => Some(Weights {
            file: "dpdfnet8_48khz_hr.onnx",
            sha: "7b3afbb260a08fe9af3d16e3bda992971be1e7e951d1dee7c2d235f5c43f5631",
            url: "https://huggingface.co/Ceva-IP/DPDFNet/resolve/dd6818d00f50c836fed43a6243ebe49116de5964/onnx/dpdfnet8_48khz_hr.onnx",
        }),
        _ => None,
    }
}

const N: usize = 480;
type Handle = *mut c_void;
type Control = unsafe extern "C" fn(Handle);

// LADSPA 1.1 descriptor layout. Only the pinned DeepFilter mono plugin is accepted.
#[repr(C)]
struct Descriptor {
    id: c_ulong,
    label: *const c_char,
    properties: i32,
    name: *const c_char,
    maker: *const c_char,
    copyright: *const c_char,
    count: c_ulong,
    ports: *const i32,
    names: *const *const c_char,
    hints: *const c_void,
    data: Handle,
    create: unsafe extern "C" fn(*const Descriptor, c_ulong) -> Handle,
    connect: unsafe extern "C" fn(Handle, c_ulong, *mut f32),
    activate: Option<Control>,
    run: unsafe extern "C" fn(Handle, c_ulong),
    run_adding: Option<unsafe extern "C" fn(Handle, c_ulong)>,
    gain: Option<unsafe extern "C" fn(Handle, f32)>,
    deactivate: Option<Control>,
    cleanup: Control,
}

fn stream(mut filter: impl FnMut(u8, &mut [f32; N], &mut [f32; N]) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut bytes = [0u8; N*4];
    let mut src = [0.0; N];
    let mut dst = [0.0; N];
    output.write_all(b"READY")?;
    output.flush()?;
    let mut strength = [0u8; 1];
    while input.read_exact(&mut strength).is_ok() {
        input.read_exact(&mut bytes)?;
        for (sample, chunk) in src.iter_mut().zip(bytes.chunks_exact(4)) {
            *sample = f32::from_le_bytes(chunk.try_into().unwrap());
        }
        filter(strength[0], &mut src, &mut dst)?;
        for (sample, chunk) in dst.iter().zip(bytes.chunks_exact_mut(4)) {
            chunk.copy_from_slice(&sample.clamp(-1.0, 1.0).to_le_bytes());
        }
        output.write_all(&bytes)?;
        output.flush()?;
    }
    Ok(())
}

pub fn worker(model: &str, folder: &Path) -> anyhow::Result<()> {
    if let Some(weights) = weights(model) {
        let path = folder.join(weights.file);
        anyhow::ensure!(format!("{:x}", Sha256::digest(std::fs::read(&path)?)) == weights.sha);
        voxlock::init_runtime(&folder.join("libonnxruntime.so")).map_err(anyhow::Error::from_boxed)?;
        let mut net = voxlock::dpdf::Dpdf::load(&path).map_err(anyhow::Error::from_boxed)?;
        return stream(|limit, src, dst| net.process(src, dst, limit).map_err(anyhow::Error::from_boxed));
    }
    // Keep the library and all buffers alive until the last native call.
    unsafe {
        anyhow::ensure!(model == "deepfilter");
        let path = folder.join(DF_FILE);
        anyhow::ensure!(format!("{:x}", Sha256::digest(std::fs::read(&path)?)) == DF_SHA);
        let lib = Library::new(path)?;
        let describe = lib.get::<unsafe extern "C" fn(c_ulong) -> *const Descriptor>(b"ladspa_descriptor")?;
        let d = describe(0).as_ref().ok_or_else(|| anyhow::anyhow!("No descriptor"))?;
        anyhow::ensure!(d.count == 8 && CStr::from_ptr(d.label).to_bytes() == b"deep_filter_mono");
        let state = (d.create)(d, 48000);
        anyhow::ensure!(!state.is_null());
        // Limit, minimum SNR, ERB and DF thresholds, extra buffer frames, postfilter beta.
        let mut controls = [80.0, -15.0, 35.0, 35.0, 0.0, 0.0];
        for (i, value) in controls.iter_mut().enumerate() {
            (d.connect)(state, i as c_ulong + 2, value);
        }
        let result = stream(|limit, src, dst| {
            controls[0] = f32::from(limit.min(80));
            (d.connect)(state, 2, controls.as_mut_ptr());
            (d.connect)(state, 0, src.as_mut_ptr());
            (d.connect)(state, 1, dst.as_mut_ptr());
            (d.run)(state, N as c_ulong);
            Ok(())
        });
        (d.cleanup)(state);
        // The plugin has a background inference thread. Leave it mapped until process exit.
        std::mem::forget(lib);
        result?;
    }
    Ok(())
}

pub struct Filter {
    child: Child,
    input: ChildStdin,
    output: Receiver<[u8; N*4]>,
}

impl Filter {
    pub fn start(model: &str) -> Result<Self, String> {
        // Launch this exact Linux binary even after an update replaces it on disk.
        // Resolving current_exe() first would yield an unusable " (deleted)" path.
        let mut child = Command::new("/proc/self/exe")
            .args(["--midah-denoise", model])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()
            .map_err(|e| format!("Could not launch noise suppression. Restart Midah and try again. ({e})"))?;
        let input = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, output) = sync_channel(1);
        std::thread::spawn(move || {
            let mut frame = [0u8; N*4];
            if stdout.read_exact(&mut frame[..5]).is_err() || &frame[..5] != b"READY" { return; }
            if tx.send(frame).is_err() { return; }
            while stdout.read_exact(&mut frame).is_ok() {
                if tx.send(frame).is_err() { break; }
            }
        });
        let filter = Self { child, input, output };
        filter.output.recv_timeout(Duration::from_secs(6))
            .map_err(|_| format!("Could not start {model}. Check the model in Settings → General."))?;
        Ok(filter)
    }

    pub fn process(&mut self, block: &mut [f32], limit: u8) -> Result<(), String> {
        if block.len() != N { return Err("Unexpected microphone frame length".into()); }
        let mut bytes = [0u8; 1 + N*4];
        bytes[0] = limit;
        for (x, buf) in block.iter().zip(bytes[1..].chunks_exact_mut(4)) {
            buf.copy_from_slice(&x.to_le_bytes());
        }
        self.input.write_all(&bytes).map_err(|e| e.to_string())?;
        let data = self.output.recv_timeout(Duration::from_millis(250))
            .map_err(|_| "The noise filter stopped responding. Try another model.")?;
        for (x, buf) in block.iter_mut().zip(data.chunks_exact(4)) {
            *x = f32::from_le_bytes(buf.try_into().unwrap());
            if !x.is_finite() { return Err("Invalid audio from the noise filter".into()); }
        }
        Ok(())
    }
}

impl Drop for Filter {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
