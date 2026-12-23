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
/// 40 ms at 48 kHz: the model keeps up comfortably at this block size.
const BLOCK: usize = 1920;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    pub enabled: bool,
    /// off, downloading, loading, learning, on, waiting, unsupported, error
    pub state: String,
    pub progress: Option<f32>,
    pub message: Option<String>,
}

impl VoiceStatus {
    fn new(enabled: bool, state: &str) -> Self {
        Self { enabled, state: state.into(), progress: None, message: None }
    }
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

fn update(f: impl FnOnce(&mut VoiceStatus)) {
    let mut s = with(|i| i.status.clone());
    f(&mut s);
    set_status(s);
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

fn dir() -> PathBuf {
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

async fn fetch(client: &reqwest::Client, url: &str, sha256: &str, done: u64, total: u64) -> Result<Vec<u8>, String> {
    use futures_util::StreamExt;
    let resp = client.get(url).send().await.map_err(|e| format!("Download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download failed: HTTP {} for {}", resp.status(), url));
    }
    let mut bytes = Vec::with_capacity(resp.content_length().unwrap_or(0) as usize);
    let mut stream = resp.bytes_stream();
    let mut last = Instant::now();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("Download failed: {e}"))?;
        bytes.extend_from_slice(&chunk);
        if last.elapsed() > Duration::from_millis(250) {
            last = Instant::now();
            let p = ((done + bytes.len() as u64) as f32 / total as f32).min(1.0);
            update(|s| s.progress = Some(p));
        }
    }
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

async fn ensure_files() -> Result<(), String> {
    if files_ready() {
        return Ok(());
    }
    let rt = runtime_download().ok_or("Voice isolation isn't available on this kind of computer.")?;
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    update(|s| {
        s.state = "downloading".into();
        s.progress = Some(0.0);
    });
    let client = reqwest::Client::builder().timeout(Duration::from_secs(600)).build().map_err(|e| e.to_string())?;
    // Rough sizes, only for the progress bar.
    let total: u64 = if cfg!(windows) { 72_400_000 } else { 8_000_000 } + 21_000_000 + 56_600_000;
    let mut done = 0u64;
    if !dir().join(rt.file).exists() {
        let archive = fetch(&client, &rt.url, rt.sha256, done, total).await?;
        done += archive.len() as u64;
        let lib = extract(&archive, &rt.inner)?;
        write_atomic(&dir().join(rt.file), &lib)?;
    }
    for (file, sha) in MODEL_SHA256 {
        let path = dir().join(file);
        if path.exists() {
            continue;
        }
        let bytes = fetch(&client, &voxlock::model_url(file), sha, done, total).await?;
        done += bytes.len() as u64;
        write_atomic(&path, &bytes)?;
    }
    Ok(())
}

fn load_isolator() -> Result<voxlock::Isolator, String> {
    let lib = runtime_path().ok_or("Voice isolation isn't available on this kind of computer.")?;
    // ort panics when the library can't be loaded; keep that from taking Midah down.
    let loaded = std::panic::catch_unwind(|| -> Result<voxlock::Model, String> {
        voxlock::init_runtime(&lib).map_err(|e| e.to_string())?;
        voxlock::Model::load(&dir(), 1).map_err(|e| e.to_string())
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
    /// Up to BLOCK samples of 48 kHz mono, blocking briefly. Empty = nothing yet.
    fn read(&mut self, out: &mut Vec<f32>) -> Result<(), String>;
}

#[cfg(target_os = "linux")]
mod capture {
    use super::{Capture, BLOCK};
    use std::io::Read;
    use std::process::{Child, Command, Stdio};

    pub struct Pacat {
        child: Child,
    }

    impl Pacat {
        pub fn open() -> Result<Self, String> {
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
            let child = Command::new("pacat")
                .args(&args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("Couldn't record the mic: {e}"))?;
            Ok(Self { child })
        }
    }

    impl Capture for Pacat {
        fn read(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
            let stdout = self.child.stdout.as_mut().ok_or("no recording")?;
            let mut bytes = vec![0u8; BLOCK * 4];
            stdout.read_exact(&mut bytes).map_err(|e| format!("Mic recording stopped: {e}"))?;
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
    use super::{Capture, BLOCK};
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
        buf: Vec<f32>,
    }

    unsafe impl Send for MicUp {}

    impl MicUp {
        pub fn open() -> Result<Self, String> {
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
                Ok(Self { handle, view, ring, reader: Reader::new(48_000), buf: vec![0.0; 480] })
            }
        }
    }

    impl Capture for MicUp {
        fn read(&mut self, out: &mut Vec<f32>) -> Result<(), String> {
            // Reading also tells the effect someone wants the mic (the heartbeat).
            let start = std::time::Instant::now();
            while out.len() < BLOCK && start.elapsed().as_millis() < 100 {
                self.buf.fill(0.0);
                let now = unsafe { GetTickCount64() };
                let want = (BLOCK - out.len()).min(self.buf.len());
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

fn open_capture() -> Result<Box<dyn Capture + Send>, String> {
    #[cfg(target_os = "linux")]
    return Ok(Box::new(capture::Pacat::open()?));
    #[cfg(target_os = "windows")]
    return Ok(Box::new(capture::MicUp::open()?));
    #[allow(unreachable_code)]
    Err("Voice isolation isn't available on this system.".into())
}

// ---------------------------------------------------------------------------------------------
// The worker

fn run(stop: Arc<AtomicBool>, relearn: Arc<AtomicBool>, model_rx: std::sync::mpsc::Receiver<Result<voxlock::Isolator, String>>) {
    let mixer = mic_mixer();
    let mut isolator: Option<voxlock::Isolator> = None;
    let mut capture: Option<Box<dyn Capture + Send>> = None;
    let mut last_open = Instant::now() - Duration::from_secs(10);
    let mut feeding = false;
    let mut block = Vec::with_capacity(BLOCK);
    let mut out = Vec::with_capacity(BLOCK * 2);
    let mut failures = 0u32;

    while !stop.load(Ordering::Relaxed) {
        match model_rx.try_recv() {
            Ok(Ok(iso)) => {
                info!("Voice isolation ready (voice saved: {})", iso.locked());
                update(|s| {
                    s.state = if iso.locked() { "on" } else { "learning" }.into();
                    s.progress = None;
                    s.message = None;
                });
                isolator = Some(iso);
            }
            Ok(Err(e)) => {
                warn!("Voice isolation unavailable: {e}");
                update(|s| {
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
                update(|s| s.state = "learning".into());
            }
        }

        // On Windows the effect must be new enough to swap the mic for the voice; until then
        // keep out of the way (the raw mic and sounds work as before).
        let support = mixer.sink_voice_support();
        let supported = support == Some(true);
        if supported != feeding {
            mixer.set_live_voice(supported);
            feeding = supported;
        }
        if !supported {
            capture = None;
            let state = if support == Some(false) { "unsupported" } else { "waiting" };
            update(|s| {
                if s.state != "downloading" && s.state != "loading" && s.state != "error" {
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
            match open_capture() {
                Ok(c) => {
                    capture = Some(c);
                    let st = match isolator.as_ref() {
                        Some(i) if i.locked() => "on",
                        Some(_) => "learning",
                        None => "",
                    };
                    if !st.is_empty() {
                        update(|s| s.state = st.into());
                    }
                }
                Err(e) => {
                    tracing::debug!("Voice capture not open: {e}");
                    continue;
                }
            }
        }

        block.clear();
        if let Err(e) = capture.as_mut().unwrap().read(&mut block) {
            warn!("{e}");
            capture = None;
            failures += 1;
            if failures > 5 {
                update(|s| {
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
        out.clear();
        match isolator.as_mut() {
            Some(iso) => {
                if let Err(e) = iso.process(&block, &mut out) {
                    warn!("Voice isolation failed, passing the mic through: {e}");
                    isolator = None;
                    out.clear();
                    out.extend_from_slice(&block);
                    update(|s| {
                        s.state = "error".into();
                        s.message = Some(e.to_string());
                    });
                } else if let Some(sample) = iso.take_new_sample() {
                    save_sample(&sample);
                    update(|s| {
                        s.state = "on".into();
                        s.message = None;
                    });
                } else if !iso.locked() {
                    let quiet = iso.silence() > CANT_HEAR;
                    update(|s| s.message = quiet.then(|| "Midah can't hear you".into()));
                }
            }
            // Not ready yet: the mic passes through as it is.
            None => out.extend_from_slice(&block),
        }
        mixer.push_voice(&out);
    }

    mixer.set_live_voice(false);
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
    let stop_flag = Arc::new(AtomicBool::new(false));
    let relearn = with(|i| {
        i.stop = Some(stop_flag.clone());
        i.relearn.clone()
    });
    set_status(VoiceStatus { enabled: true, state: "loading".into(), progress: None, message: None });

    let (tx, rx) = std::sync::mpsc::channel();
    let flag = stop_flag.clone();
    tauri::async_runtime::spawn(async move {
        let r = match ensure_files().await {
            Ok(()) => {
                update(|s| {
                    s.state = "loading".into();
                    s.progress = None;
                });
                tauri::async_runtime::spawn_blocking(load_isolator).await.unwrap_or_else(|e| Err(e.to_string()))
            }
            Err(e) => Err(e),
        };
        if !flag.load(Ordering::Relaxed) {
            let _ = tx.send(r);
        }
    });
    std::thread::Builder::new()
        .name("midah-voice".into())
        .spawn(move || run(stop_flag, relearn, rx))
        .expect("spawn voice thread");
}

pub fn stop() {
    if let Some(flag) = with(|i| i.stop.take()) {
        flag.store(true, Ordering::Relaxed);
    }
    mic_mixer().set_live_voice(false);
}

#[tauri::command]
pub async fn get_voice_status() -> Result<VoiceStatus, String> {
    Ok(status())
}

#[tauri::command]
pub async fn set_voice_isolation(app: AppHandle, enabled: bool) -> Result<VoiceStatus, String> {
    crate::database::save_setting(SETTING, if enabled { "true" } else { "false" }).map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        stop();
        // Linux: the graph changes (the raw mic stops or starts going straight in).
        #[cfg(target_os = "linux")]
        if crate::external::pipewire::is_running() {
            let mic = crate::external::pipewire::running_mic();
            crate::external::pipewire::start_with(mic, enabled)?;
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
