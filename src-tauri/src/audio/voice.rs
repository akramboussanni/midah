//! "Remove other voices": VoxLock voice isolation on the microphone, before Midah's sounds are
//! added, so the soundboard never goes through it (crates/voxlock).
//!
//! Midah records the real mic (Linux: pacat, in the PipeWire graph; Windows: the raw mic the
//! effect sends up through shared memory), isolates the voice, and hands it to the mic mixer,
//! which adds the sounds and sends both where sounds already go. Until the model is ready the
//! mic passes through untouched. If recording fails the raw mic comes back on its own: on
//! Windows the effect stops replacing the mic once Midah stops sending, on Linux the graph is
//! rebuilt without isolation.
//!
//! ONNX Runtime (about 10-20 MB) and the model (74 MB) are downloaded the first time it's
//! turned on, into the same folder as yt-dlp and ffmpeg.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tracing::{info, warn};

use crate::audio::mic::mic_mixer;

const SETTING: &str = "voice_isolation";
const ORT_VERSION: &str = "1.22.0";
/// Seconds of near-silence while learning a voice before saying so.
const CANT_HEAR: f32 = 8.0;
// Keep the neural model on whole 8 ms hops. Noise suppression consumes 10 ms frames.
fn model_threads() -> usize {
    if std::thread::available_parallelism().map_or(1, |n| n.get()) >= 4 { 2 } else { 1 }
}

fn block_samples(denoise: bool) -> usize {
    let ms = if denoise { 10 } else if model_threads() == 2 { 16 } else { 32 };
    48 * ms
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    pub enabled: bool,
    pub strength: String,
    pub noise_model: String,
    pub noise_supported: bool,
    pub filter_ready: bool,
    /// off, downloading, loading, learning, on, waiting, unsupported, error
    pub state: String,
    pub progress: Option<f32>,
    pub file: Option<String>,
    pub received: u64,
    pub size: Option<u64>,
    pub folder: String,
    pub installed: bool,
    pub learned: bool,
    pub message: Option<String>,
}

impl VoiceStatus {
    fn new(enabled: bool, state: &str) -> Self {
        let model = selected_model();
        Self {
            strength: selected_strength(),
            filter_ready: filter_ready(&model),
            noise_model: model,
            noise_supported: CAN_DENOISE,
            enabled, state: state.into(), progress: None, message: None,
            file: None, received: 0, size: None, folder: dir().display().to_string(),
            installed: files_ready(), learned: sample_path().exists(),
        }
    }
}

const CAN_DENOISE: bool = cfg!(all(target_os = "linux", target_arch = "x86_64"));
static LIMIT_DB: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(80);

fn selected_model() -> String {
    if CAN_DENOISE && std::env::var_os("MIDAH_VOICE_ISOLATION").is_none() {
        match crate::database::get_setting("noise_model").ok().flatten().as_deref() {
            Some("voxlock") => (),
            Some(id @ ("deepfilter" | "dpdfnet2" | "dpdfnet8")) => return id.into(),
            _ if crate::database::get_setting("gentle_suppression").ok().flatten().as_deref() != Some("false") => return "deepfilter".into(),
            _ => (),
        }
    }
    "voxlock".into()
}

fn limit_db(strength: &str) -> Option<u8> {
    match strength {
        "Light" => Some(12),
        "Balanced" => Some(30),
        "Strong" => Some(80),
        _ => None,
    }
}

fn selected_strength() -> String {
    crate::database::get_setting("deepfilter_strength").ok().flatten()
        .filter(|v| limit_db(v).is_some()).unwrap_or_else(|| "Strong".into())
}

#[test]
fn backend_modes_are_distinct() {
    assert_eq!(block_samples(true), 480);
    assert!(limit_db("Light") < limit_db("Balanced"));
    assert!(limit_db("Balanced") < limit_db("Strong"));
    assert_eq!(limit_db("Voice isolation"), None);
}

fn filter_ready(_model: &str) -> bool {
    #[cfg(target_os = "linux")]
    if let Some(w) = super::denoise::weights(_model) {
        return dir().join(w.file).is_file() && runtime_path().is_some_and(|p| p.is_file());
    } else {
        return _model == "deepfilter" && dir().join(super::denoise::DF_FILE).is_file();
    }
    #[cfg(not(target_os = "linux"))]
    false
}

#[cfg(target_os = "linux")]
async fn load_filter(model: String, flag: &AtomicBool) -> Result<super::denoise::Filter, String> {
    use super::denoise::{DF_FILE, DF_SHA, Filter};
    if !filter_ready(&model) {
        let client = reqwest::Client::builder().connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(120)).build().map_err(|e| e.to_string())?;
        std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
        let (file, url, sha) = if let Some(w) = super::denoise::weights(&model) {
            ensure_runtime(flag, &client).await?;
            (w.file, w.url, w.sha)
        } else {
            (DF_FILE, "https://github.com/Rikorose/DeepFilterNet/releases/download/v0.5.6/libdeep_filter_ladspa-0.5.6-x86_64-unknown-linux-gnu.so", DF_SHA)
        };
        if !dir().join(file).is_file() {
            let bytes = fetch(flag, &client, url, sha).await?;
            if flag.load(Ordering::Acquire) { return Err("Cancelled".into()); }
            write_atomic(&dir().join(file), &bytes)?;
        }
        update(flag, |s| {
            s.filter_ready = true;
            s.state = "loading".into();
            s.progress = None;
            s.file = None;
        });
    }
    tauri::async_runtime::spawn_blocking(move || Filter::start(&model)).await.map_err(|e| e.to_string())?
}

enum Processor {
    Speaker(voxlock::Isolator),
    #[cfg(target_os = "linux")]
    Noise(super::denoise::Filter),
}

struct Inner {
    status: VoiceStatus,
    stop: Option<Arc<AtomicBool>>,
    relearn: Arc<AtomicBool>,
    app: Option<AppHandle>,
}

static INNER: Mutex<Option<Inner>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut Inner) -> T) -> T {
    let mut g = INNER.lock().unwrap();
    let inner = g.get_or_insert_with(|| Inner {
        status: VoiceStatus::new(false, "off"),
        stop: None,
        relearn: Arc::new(AtomicBool::new(false)),
        app: None,
    });
    f(inner)
}

fn set_status(s: VoiceStatus) {
    let app = with(|i| {
        if i.status == s {
            return None;
        }
        i.status = s.clone();
        i.app.clone()
    });
    if let Some(app) = app {
        let _ = app.emit("voice-status", s);
    }
}

// A cancelled model load must never overwrite a newer mode or its progress.
fn update(stop: &AtomicBool, f: impl FnOnce(&mut VoiceStatus)) {
    let change = with(|i| {
        if stop.load(Ordering::Acquire) { return None; }
        let before = i.status.clone();
        f(&mut i.status);
        if before == i.status { return None; }
        Some((i.app.clone(), i.status.clone()))
    });
    if let Some((Some(app), status)) = change {
        let _ = app.emit("voice-status", status);
    }
}

pub fn enabled_setting() -> bool {
    if let Ok(v) = std::env::var("MIDAH_VOICE_ISOLATION") {
        return v == "1";
    }
    crate::database::get_setting(SETTING).ok().flatten().as_deref() == Some("true")
}

pub fn status() -> VoiceStatus {
    with(|i| i.status.clone())
}

// ---------------------------------------------------------------------------------------------
// Files

pub fn dir() -> PathBuf {
    if let Ok(d) = std::env::var("MIDAH_VOXLOCK_DIR") {
        return PathBuf::from(d);
    }
    dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("midah").join("voxlock")
}

fn sample_path() -> PathBuf {
    dir().join("voice_sample.f32")
}

struct RuntimeDownload {
    url: String,
    sha256: &'static str,
    /// Path of the library inside the archive.
    inner: String,
    file: &'static str,
}

fn runtime_download() -> Option<RuntimeDownload> {
    let v = ORT_VERSION;
    let base = format!("https://github.com/microsoft/onnxruntime/releases/download/v{v}");
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some(RuntimeDownload {
            url: format!("{base}/onnxruntime-win-x64-{v}.zip"),
            sha256: "174c616efc0271194488642a72f1a514e01487da4dfe84c49296d66e40ebe0da",
            inner: format!("onnxruntime-win-x64-{v}/lib/onnxruntime.dll"),
            file: "onnxruntime.dll",
        }),
        ("linux", "x86_64") => Some(RuntimeDownload {
            url: format!("{base}/onnxruntime-linux-x64-{v}.tgz"),
            sha256: "8344d55f93d5bc5021ce342db50f62079daf39aaafb5d311a451846228be49b3",
            inner: format!("onnxruntime-linux-x64-{v}/lib/libonnxruntime.so.{v}"),
            file: "libonnxruntime.so",
        }),
        ("linux", "aarch64") => Some(RuntimeDownload {
            url: format!("{base}/onnxruntime-linux-aarch64-{v}.tgz"),
            sha256: "bb76395092d150b52c7092dc6b8f2fe4d80f0f3bf0416d2f269193e347e24702",
            inner: format!("onnxruntime-linux-aarch64-{v}/lib/libonnxruntime.so.{v}"),
            file: "libonnxruntime.so",
        }),
        _ => None,
    }
}

const MODEL_SHA256: [(&str, &str); 2] = [
    ("enroll.onnx", "81f305c9b7a32f13d1401f53bb4c6301826a607c9e807e60912f36ef1b9fae29"),
    ("chunk_int8.onnx", "c50ffdc8d723fd4f91cb08889f3d0143491f95967b705f35c444a0b4afe88172"),
];

fn runtime_path() -> Option<PathBuf> {
    runtime_download().map(|r| dir().join(r.file))
}

fn files_ready() -> bool {
    runtime_path().map_or(false, |p| p.exists()) && MODEL_SHA256.iter().all(|(f, _)| dir().join(f).exists())
}

async fn fetch(stop: &AtomicBool, client: &reqwest::Client, url: &str, sha256: &str) -> Result<Vec<u8>, String> {
    use futures_util::StreamExt;
    update(stop, |s| {
        s.state = "downloading".into();
        s.file = url.rsplit('/').next().map(str::to_owned);
        s.size = None;
        s.received = 0;
        s.progress = None;
    });
    let resp = client.get(url).send().await.map_err(|e| format!("Download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download failed: HTTP {} for {}", resp.status(), url));
    }
    let mut bytes = Vec::with_capacity(resp.content_length().unwrap_or(0) as usize);
    let size = resp.content_length().filter(|n| *n > 0);
    update(stop, |s| s.size = size);
    let mut stream = resp.bytes_stream();
    let mut last = Instant::now();
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(15), stream.next()).await
        .map_err(|_| "No download data for 15 seconds. Check your connection.")? {
        let chunk = chunk.map_err(|e| format!("Download failed: {e}"))?;
        bytes.extend_from_slice(&chunk);
        if last.elapsed() > Duration::from_millis(250) {
            last = Instant::now();
            update(stop, |s| {
                s.received = bytes.len() as u64;
                s.progress = size.map(|n| (s.received as f32 / n as f32).min(1.0));
            });
        }
    }
    update(stop, |s| {
        s.state = "verifying".into();
        s.received = bytes.len() as u64;
        s.progress = Some(1.0);
    });
    let got = hex(&Sha256::digest(&bytes));
    if got != sha256 {
        return Err(format!("Download of {url} was corrupted (sha256 {got})"));
    }
    Ok(bytes)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn extract(archive: &[u8], inner: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    if archive.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive)).map_err(|e| e.to_string())?;
        let mut f = zip.by_name(inner).map_err(|e| format!("{inner} not in archive: {e}"))?;
        let mut out = Vec::new();
        f.read_to_end(&mut out).map_err(|e| e.to_string())?;
        Ok(out)
    } else {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
        for entry in tar.entries().map_err(|e| e.to_string())? {
            let mut entry = entry.map_err(|e| e.to_string())?;
            if entry.path().map_err(|e| e.to_string())?.to_string_lossy() == inner {
                let mut out = Vec::new();
                entry.read_to_end(&mut out).map_err(|e| e.to_string())?;
                return Ok(out);
            }
        }
        Err(format!("{inner} not in archive"))
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, bytes).map_err(|e| format!("Saving {}: {e}", path.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("Saving {}: {e}", path.display()))
}

async fn ensure_files(stop: &AtomicBool) -> Result<(), String> {
    if files_ready() {
        return Ok(());
    }
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder().connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120)).build().map_err(|e| e.to_string())?;
    ensure_runtime(stop, &client).await?;
    ensure_speaker_weights(stop, &client).await
}

async fn ensure_runtime(stop: &AtomicBool, client: &reqwest::Client) -> Result<(), String> {
    let rt = runtime_download().ok_or("ONNX Runtime is unavailable on this computer.")?;
    if !dir().join(rt.file).exists() {
        let archive = fetch(stop, client, &rt.url, rt.sha256).await?;

        let lib = extract(&archive, &rt.inner)?;
        write_atomic(&dir().join(rt.file), &lib)?;
    }
    Ok(())
}

async fn ensure_speaker_weights(stop: &AtomicBool, client: &reqwest::Client) -> Result<(), String> {
    for (file, sha) in MODEL_SHA256 {
        let path = dir().join(file);
        if path.exists() {
            continue;
        }
        let bytes = fetch(stop, client, &voxlock::model_url(file), sha).await?;

        write_atomic(&path, &bytes)?;
    }
    Ok(())
}

fn load_isolator() -> Result<voxlock::Isolator, String> {
    let lib = runtime_path().ok_or("Voice isolation isn't available on this kind of computer.")?;
    // ort panics when the library can't be loaded; keep that from taking Midah down.
    let loaded = std::panic::catch_unwind(|| -> Result<voxlock::Model, String> {
        voxlock::init_runtime(&lib).map_err(|e| e.to_string())?;
        voxlock::Model::load(&dir(), model_threads()).map_err(|e| e.to_string())
    });
    let model = match loaded {
        Ok(r) => r?,
        Err(_) => return Err("ONNX Runtime couldn't be loaded on this computer.".into()),
    };
    let sample = std::fs::read(sample_path()).ok().map(|b| {
        b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect::<Vec<f32>>()
    });
    voxlock::Isolator::new(model, sample.as_deref()).map_err(|e| e.to_string())
}

fn save_sample(sample: &[f32]) {
    let bytes: Vec<u8> = sample.iter().flat_map(|v| v.to_le_bytes()).collect();
    if let Err(e) = write_atomic(&sample_path(), &bytes) {
        warn!("Couldn't save the voice sample: {e}");
    }
}

// ---------------------------------------------------------------------------------------------
// Recording the real mic

trait Capture {
    /// One block of 48 kHz mono, blocking briefly. Empty = nothing yet.
    fn read(&mut self, out: &mut Vec<f32>) -> Result<(), String>;
}

#[cfg(target_os = "linux")]
mod capture {
    use super::Capture;
    use std::io::Read;
    use std::process::{Child, Command, Stdio};

    pub struct Pacat {
        child: Child,
        blocks: std::sync::mpsc::Receiver<Vec<u8>>,
    }

    impl Pacat {
        pub fn open(block_samples: usize) -> Result<Self, String> {
            let (device, props) = crate::external::pipewire::voice_capture().ok_or("Midah isn't in the mic yet")?;
            let mut args = vec![
                "--record".to_string(),
                "--raw".into(),
                format!("--device={device}"),
                "--format=float32le".into(),
                "--rate=48000".into(),
                "--channels=1".into(),
                "--latency-msec=10".into(),
                "--client-name=Midah".into(),
                "--stream-name=Midah voice isolation".into(),
            ];
            for p in props {
                args.push(format!("--property={p}"));
            }
            let mut child = Command::new("pacat")
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Couldn't record the mic: {e}"))?;
            let mut stdout = child.stdout.take().ok_or("No mic stream")?;
            // Keep the capture pipe drained even if inference misses its deadline.
            let (tx, blocks) = std::sync::mpsc::sync_channel(3);
            std::thread::spawn(move || loop {
                let mut bytes = vec![0u8; block_samples * 4];
                if stdout.read_exact(&mut bytes).is_err() { break; }
                if let Err(std::sync::mpsc::TrySendError::Disconnected(_)) = tx.try_send(bytes) {
                    break;
                }
            });
            Ok(Self { child, blocks })
        }
    }

    impl Capture for Pacat {
        fn read(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
            let bytes = self.blocks.recv_timeout(std::time::Duration::from_secs(2))
                .map_err(|_| "No audio from the microphone. Check the input in Settings.".to_string())?;
            out.extend(bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])));
            Ok(())
        }
    }

    impl Drop for Pacat {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(target_os = "windows")]
mod capture {
    use super::Capture;
    use micfeed::{Reader, Ring, TOTAL_BYTES, WINDOWS_MIC_UP_NAME};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Memory::{
        MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS,
    };
    use windows::Win32::System::SystemInformation::GetTickCount64;

    /// The raw mic the effect sends up. The section exists while some app has the mic open.
    pub struct MicUp {
        handle: HANDLE,
        view: MEMORY_MAPPED_VIEW_ADDRESS,
        ring: Ring,
        reader: Reader,
        block_samples: usize,
        buf: Vec<f32>,
    }

    unsafe impl Send for MicUp {}

    impl MicUp {
        pub fn open(block_samples: usize) -> Result<Self, String> {
            let name: Vec<u16> = WINDOWS_MIC_UP_NAME.encode_utf16().chain(Some(0)).collect();
            unsafe {
                let handle = OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(name.as_ptr()))
                    .map_err(|_| "No app is using the mic yet".to_string())?;
                let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, TOTAL_BYTES);
                if view.Value.is_null() {
                    let _ = CloseHandle(handle);
                    return Err("Couldn't map the mic".into());
                }
                let ring = Ring::from_raw(view.Value as *mut u8);
                Ok(Self { handle, view, ring, block_samples, reader: Reader::new(48_000), buf: vec![0.0; 480] })
            }
        }
    }

    impl Capture for MicUp {
        fn read(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
            // Reading also tells the effect someone wants the mic (the heartbeat).
            let start = std::time::Instant::now();
            while out.len() < self.block_samples && start.elapsed().as_millis() < 100 {
                self.buf.fill(0.0);
                let now = unsafe { GetTickCount64() };
                let want = (self.block_samples - out.len()).min(self.buf.len());
                let n = self.reader.mix_count(&self.ring, &mut self.buf[..want], 1, want, now);
                out.extend_from_slice(&self.buf[..n]);
                if n < want {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            Ok(())
        }
    }

    impl Drop for MicUp {
        fn drop(&mut self) {
            unsafe {
                let _ = UnmapViewOfFile(self.view);
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

fn open_capture(samples: usize) -> Result<Box<dyn Capture + Send>, String> {
    #[cfg(target_os = "linux")]
    return Ok(Box::new(capture::Pacat::open(samples)?));
    #[cfg(target_os = "windows")]
    return Ok(Box::new(capture::MicUp::open(samples)?));
    #[allow(unreachable_code)]
    Err("Voice isolation isn't available on this system.".into())
}

// ---------------------------------------------------------------------------------------------
// The worker

fn run(denoise: bool, stop: Arc<AtomicBool>, relearn: Arc<AtomicBool>, model_rx: std::sync::mpsc::Receiver<Result<Processor, String>>) {
    let mixer = mic_mixer();
    let mut isolator: Option<voxlock::Isolator> = None;
    let mut capture: Option<Box<dyn Capture + Send>> = None;
    let mut last_open = Instant::now() - Duration::from_secs(10);
    let mut feeding = false;
    let samples = block_samples(denoise);
    #[cfg(target_os = "linux")]
    let mut filter: Option<super::denoise::Filter> = None;
    let mut block = Vec::with_capacity(samples);
    #[cfg(target_os = "linux")]
    let mut original = Vec::with_capacity(samples);
    let mut out = Vec::with_capacity(samples * 2);
    let mut failures = 0u32;
    #[cfg(target_os = "linux")]
    let mut test_delay = std::collections::VecDeque::new();
    #[cfg(target_os = "linux")]
    let mut align_test = false;
    let mut connected = false;

    while !stop.load(Ordering::Relaxed) {
        match model_rx.try_recv() {
            #[cfg(target_os = "linux")]
            Ok(Ok(Processor::Noise(ready))) => {
                align_test = status().noise_model.starts_with("dpdfnet");
                filter = Some(ready);
                update(&stop, |s| s.state = "connecting".into());
            }
            Ok(Ok(Processor::Speaker(iso))) => {
                info!("Voice isolation ready (voice saved: {})", iso.locked());
                update(&stop, |s| {
                    s.learned = iso.locked();
                    s.state = if iso.locked() { "on" } else { "learning" }.into();
                    s.progress = None;
                    s.message = None;
                });
                isolator = Some(iso);
            }
            Ok(Err(e)) => {
                warn!("Voice isolation unavailable: {e}");
                update(&stop, |s| {
                    s.state = "error".into();
                    s.progress = None;
                    s.message = Some(e);
                });
                break;
            }
            Err(_) => {}
        }
        if relearn.swap(false, Ordering::Relaxed) {
            let _ = std::fs::remove_file(sample_path());
            if let Some(iso) = isolator.as_mut() {
                iso.relearn();
                update(&stop, |s| { s.learned = false; s.state = "learning".into(); });
            }
        }

        // On Windows the effect must be new enough to swap the mic for the voice; until then
        // keep out of the way (the raw mic and sounds work as before).
        let support = mixer.sink_voice_support();
        let supported = support == Some(true);
        if supported != feeding {
            mixer.set_live_voice(supported.then_some(samples));
            feeding = supported;
        }
        if !supported {
            capture = None;
            let state = if support == Some(false) { "unsupported" } else { "waiting" };
            update(&stop, |s| {
                if !matches!(s.state.as_str(), "downloading" | "verifying" | "loading" | "error") {
                    s.state = state.into();
                }
            });
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }

        if capture.is_none() {
            if last_open.elapsed() < Duration::from_secs(1) {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            last_open = Instant::now();
            match open_capture(samples) {
                Ok(c) => {
                    capture = Some(c);
                    connected = false;
                    let st = match isolator.as_ref() {
                        Some(i) if i.locked() => "on",
                        Some(_) => "learning",
                        None => "",
                    };
                    if !st.is_empty() {
                        update(&stop, |s| s.state = st.into());
                    }
                }
                Err(e) => {
                    failures += 1;
                    if failures >= 2 {
                        update(&stop, |s| { s.state = "error".into(); s.message = Some(e); });
                        break;
                    }
                    continue;
                }
            }
        }

        block.clear();
        if let Err(e) = capture.as_mut().unwrap().read(&mut block) {
            warn!("{e}");
            capture = None;
            failures += 1;
            if failures >= 2 {
                update(&stop, |s| {
                    s.state = "error".into();
                    s.message = Some(e);
                });
                break;
            }
            continue;
        }
        failures = 0;
        if block.is_empty() {
            continue;
        }
        if stop.load(Ordering::Relaxed) { break; }
        #[cfg(target_os = "linux")]
        if let Some(processor) = filter.as_mut() {
            let testing = super::mic_test::recording();
            if testing {
                original.clone_from(&block);
                if align_test {
                    test_delay.push_back(original.clone());
                }
            } else {
                test_delay.clear();
            }
            if let Err(e) = processor.process(&mut block, LIMIT_DB.load(Ordering::Relaxed)) {
                update(&stop, |s| { s.state = "error".into(); s.message = Some(e); });
                break;
            }
            if stop.load(Ordering::Acquire) { return; }
            if !connected {
                connected = true;
                info!("Noise suppression running: {}", status().noise_model);
                update(&stop, |s| s.state = "on".into());
            }
            if testing && !align_test {
                super::mic_test::capture(&original, &block);
            } else if test_delay.len() > voxlock::dpdf::DELAY_HOPS {
                super::mic_test::capture(&test_delay.pop_front().unwrap(), &block);
            }
            mixer.push_voice(&block);
            continue;
        }
        out.clear();
        match isolator.as_mut() {
            Some(iso) => {
                if let Err(e) = iso.process(&block, &mut out) {
                    warn!("Voice isolation failed, passing the mic through: {e}");
                    isolator = None;
                    out.clear();
                    out.extend_from_slice(&block);
                    update(&stop, |s| {
                        s.state = "error".into();
                        s.message = Some(e.to_string());
                    });
                } else if let Some(sample) = iso.take_new_sample() {
                    save_sample(&sample);
                    update(&stop, |s| {
                        s.learned = true;
                        s.state = "on".into();
                        s.message = None;
                    });
                } else if !iso.locked() {
                    let quiet = iso.silence() > CANT_HEAR;
                    update(&stop, |s| s.message = quiet.then(|| "Midah can't hear you".into()));
                }
            }
            // Not ready yet: the mic passes through as it is.
            None => out.extend_from_slice(&block),
        }
        if stop.load(Ordering::Acquire) { return; }
        if isolator.as_ref().is_some_and(|iso| iso.locked()) {
            super::mic_test::capture(&block, &out);
        }
        mixer.push_voice(&out);
    }

    if stop.load(Ordering::Relaxed) { return; }
    mixer.set_live_voice(None);
    // Linux: if isolation stopped on its own, put the raw mic back into the graph.
    #[cfg(target_os = "linux")]
    if !stop.load(Ordering::Relaxed) {
        let mic = crate::external::pipewire::running_mic();
        let _ = crate::external::pipewire::start_with(mic, false);
    }
}

/// Starts isolation if the setting is on. Linux: call after the PipeWire graph is up.
pub fn start(app: Option<AppHandle>) {
    stop();
    with(|i| {
        if app.is_some() {
            i.app = app.clone();
        }
    });
    if !enabled_setting() {
        set_status(VoiceStatus::new(false, "off"));
        return;
    }
    let initial = VoiceStatus::new(true, "loading");
    let model = initial.noise_model.clone();
    let denoise = model != "voxlock";
    LIMIT_DB.store(limit_db(&initial.strength).unwrap_or(80), Ordering::Relaxed);
    let stop_flag = Arc::new(AtomicBool::new(false));
    let relearn = with(|i| {
        i.stop = Some(stop_flag.clone());
        i.relearn.clone()
    });
    set_status(initial);

    let (tx, rx) = std::sync::mpsc::channel();
    let flag = stop_flag.clone();
    tauri::async_runtime::spawn(async move {
        #[cfg(target_os = "linux")]
        if denoise {
            let result = tokio::select! {
                filter = load_filter(model, &flag) => filter.map(Processor::Noise),
                _ = async { while !flag.load(Ordering::Acquire) {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }} => return,
            };
            let _ = tx.send(result);
            return;
        }
        let files = tokio::select! {
            files = ensure_files(&flag) => files,
            _ = async { while !flag.load(Ordering::Acquire) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }} => return,
        };
        let r = match files {
            Ok(()) => {
                if flag.load(Ordering::Acquire) { return; }
                update(&flag, |s| {
                    s.installed = true;
                    s.file = None;
                    s.state = "loading".into();
                    s.progress = None;
                });
                match tokio::time::timeout(Duration::from_secs(10), tauri::async_runtime::spawn_blocking(load_isolator)).await {
                    Ok(result) => result.unwrap_or_else(|e| Err(e.to_string())),
                    Err(_) => Err("The voice model took too long to load. Try turning the filter off and back on.".into()),
                }
            }
            Err(e) => Err(e),
        };
        if !flag.load(Ordering::Relaxed) {
            let _ = tx.send(r.map(Processor::Speaker));
        }
    });
    std::thread::Builder::new()
        .name("midah-voice".into())
        .spawn(move || run(denoise, stop_flag, relearn, rx))
        .expect("spawn voice thread");
}

pub fn stop() {
    with(|i| {
        if let Some(flag) = i.stop.take() { flag.store(true, Ordering::Release); }
    });
    mic_mixer().set_live_voice(None);
}

#[tauri::command]
pub async fn get_voice_status() -> Result<VoiceStatus, String> {
    Ok(status())
}

#[tauri::command]
pub async fn set_noise_model(app: AppHandle, model: String) -> Result<VoiceStatus, String> {
    if model != "voxlock" && !(CAN_DENOISE && matches!(model.as_str(), "deepfilter" | "dpdfnet2" | "dpdfnet8")) {
        return Err("Unknown noise model".into());
    }
    crate::database::save_setting("noise_model", &model).map_err(|e| e.to_string())?;
    if status().enabled {
        return set_voice_isolation(app, true, None).await;
    }
    set_status(VoiceStatus::new(false, "off"));
    Ok(status())
}

#[tauri::command]
pub async fn set_voice_isolation(app: AppHandle, enabled: bool, strength: Option<String>) -> Result<VoiceStatus, String> {
    if let Some(strength) = strength {
        if selected_model() == "voxlock" { return Err("Select a noise suppression model first".into()); }
        let limit = limit_db(&strength).ok_or("Unknown suppression level")?;
        crate::database::save_setting("deepfilter_strength", &strength).map_err(|e| e.to_string())?;
        LIMIT_DB.store(limit, Ordering::Relaxed);
        let mut current = status();
        if enabled && current.enabled && current.noise_model != "voxlock" && current.state == "on" {
            current.strength = strength;
            set_status(current);
            return Ok(status());
        }
    }
    let reuse = enabled && status().enabled && status().state != "error";
    crate::database::save_setting(SETTING, if enabled { "true" } else { "false" }).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        stop();
        // Linux: the graph changes (the raw mic stops or starts going straight in).
        #[cfg(target_os = "linux")]
        if !reuse && crate::external::pipewire::is_running() {
            let mic = crate::external::pipewire::running_mic();
            if let Err(error) = crate::external::pipewire::start_with(mic.clone(), enabled) {
                let _ = crate::database::save_setting(SETTING, "false");
                let _ = crate::external::pipewire::start_with(mic, false);
                set_status(VoiceStatus::new(false, "off"));
                return Err(error);
            }
        }
        start(Some(app));
        Ok::<_, String>(())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(status())
}

#[tauri::command]
pub async fn relearn_voice() -> Result<(), String> {
    let _ = std::fs::remove_file(sample_path());
    with(|i| i.relearn.store(true, Ordering::Relaxed));
    Ok(())
}

#[tauri::command]
pub fn open_voice_folder() -> Result<(), String> {
    let path = dir();
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    let opener = if cfg!(windows) { "explorer" } else { "xdg-open" };
    std::process::Command::new(opener).arg(path).spawn().map_err(|e| e.to_string())?;
    Ok(())
}
