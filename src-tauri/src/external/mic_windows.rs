//! Puts Midah's microphone effect on a Windows recording device, and takes it off again.
//!
//! What this writes, all under HKLM / HKCR (so it runs elevated, in a second copy of Midah
//! started with `--mic-effect`):
//! - the effect DLL, copied to `%ProgramFiles%\Midah\midah_apo.dll`, where the Windows Audio
//!   service (which runs as LOCAL SERVICE and can't read your profile folder) can load it;
//! - its COM registration and its entry under `AudioEngine\AudioProcessingObjects`;
//! - on the chosen endpoint's `FxProperties`, the endpoint effect slot. If the driver had its
//!   own effect there, that CLSID is saved under `HKLM\SOFTWARE\Midah\MicEffect\Chain` and the
//!   Midah effect runs it first. Drivers that use the newer composite list just get Midah
//!   appended to the list.
//! Then the Windows Audio service is restarted so the change takes effect.

use serde::Serialize;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HANDLE, LUID, WIN32_ERROR};
use windows::Win32::Media::Audio::{
    eCapture, eConsole, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NO_CONSOLE, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

pub const CLSID: &str = "{8F3C2A61-5B7D-4E19-A6C4-3D2E9B71F0A5}";
const IID_AUDIO_PROCESSING_OBJECT: &str = "{FD7F2B29-24D0-4B5C-B177-592C39F9CA10}";
/// PKEY_FX_EndpointEffectClsid
const FX_EFX: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},7";
/// PKEY_CompositeFX_StreamEffectClsid / ModeEffectClsid / EndpointEffectClsid (REG_MULTI_SZ).
/// Newer drivers (Realtek on Windows 11, for one) list their effects here instead of in the
/// single-CLSID slots, and an endpoint must not mix the two kinds.
const FX_COMPOSITE_SFX: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},13";
const FX_COMPOSITE_MFX: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},14";
const FX_COMPOSITE_EFX: &str = "{d04e05a6-594b-4fb6-a80d-01af5eed7d1d},15";
/// PKEY_AudioEndpoint_Disable_SysFx: 0 means "audio enhancements" are on, which effects need.
const DISABLE_SYSFX: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";
const CAPTURE_KEY: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\MMDevices\\Audio\\Capture";
const CHAIN_KEY: &str = "SOFTWARE\\Midah\\MicEffect\\Chain";
const BACKUP_KEY: &str = "SOFTWARE\\Midah\\MicEffect\\Backup";
const NONE_MARK: &str = "<none>";

#[derive(Debug, Clone, Serialize)]
pub struct CaptureDevice {
    pub id: String,
    pub label: String,
    pub is_default: bool,
    pub enabled: bool,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// "{0.0.1.00000000}.{guid}" -> "{guid}"
fn endpoint_guid(id: &str) -> &str {
    id.rsplit('.').next().unwrap_or(id)
}

fn fx_path(id: &str) -> String {
    format!("{}\\{}\\FxProperties", CAPTURE_KEY, endpoint_guid(id))
}

// ---- registry helpers -----------------------------------------------------------------------

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn check(e: WIN32_ERROR, what: &str) -> Result<(), String> {
    if e == ERROR_SUCCESS { Ok(()) } else { Err(format!("{} failed ({})", what, e.0)) }
}

fn open_read(root: HKEY, path: &str) -> Option<Key> {
    let p = wide(path);
    let mut k = HKEY::default();
    let r = unsafe { RegOpenKeyExW(root, PCWSTR(p.as_ptr()), 0, KEY_READ | KEY_WOW64_64KEY, &mut k) };
    (r == ERROR_SUCCESS).then(|| Key(k))
}

/// Opens or creates a key for writing. With backup/restore privileges enabled this works on
/// keys whose ACL only lets the audio service write, like the MMDevices ones.
fn open_write(root: HKEY, path: &str) -> Result<Key, String> {
    let p = wide(path);
    let mut k = HKEY::default();
    let r = unsafe {
        RegCreateKeyExW(
            root,
            PCWSTR(p.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_BACKUP_RESTORE,
            KEY_ALL_ACCESS | KEY_WOW64_64KEY,
            None,
            &mut k,
            None,
        )
    };
    check(r, &format!("Opening {}", path))?;
    Ok(Key(k))
}

fn get_raw(key: &Key, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
    let n = wide(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut size = 0u32;
    unsafe {
        if RegQueryValueExW(key.0, PCWSTR(n.as_ptr()), None, Some(&mut ty), None, Some(&mut size)) != ERROR_SUCCESS {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if RegQueryValueExW(key.0, PCWSTR(n.as_ptr()), None, Some(&mut ty), Some(buf.as_mut_ptr()), Some(&mut size)) != ERROR_SUCCESS {
            return None;
        }
        buf.truncate(size as usize);
        Some((ty, buf))
    }
}

fn utf16(bytes: &[u8]) -> Vec<u16> {
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn get_sz(key: &Key, name: &str) -> Option<String> {
    let (_, b) = get_raw(key, name)?;
    let w = utf16(&b);
    let end = w.iter().position(|c| *c == 0).unwrap_or(w.len());
    Some(String::from_utf16_lossy(&w[..end]))
}

fn get_multi_sz(key: &Key, name: &str) -> Option<Vec<String>> {
    let (ty, b) = get_raw(key, name)?;
    if ty != REG_MULTI_SZ {
        return None;
    }
    let w = utf16(&b);
    Some(w.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect())
}

fn get_dword(key: &Key, name: &str) -> Option<u32> {
    let (ty, b) = get_raw(key, name)?;
    (ty == REG_DWORD && b.len() >= 4).then(|| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn set_raw(key: &Key, name: &str, ty: REG_VALUE_TYPE, data: &[u8]) -> Result<(), String> {
    let n = wide(name);
    check(unsafe { RegSetValueExW(key.0, PCWSTR(n.as_ptr()), 0, ty, Some(data)) }, &format!("Writing {}", name))
}

fn wide_bytes(w: &[u16]) -> Vec<u8> {
    w.iter().flat_map(|c| c.to_le_bytes()).collect()
}

fn set_sz(key: &Key, name: &str, value: &str) -> Result<(), String> {
    set_raw(key, name, REG_SZ, &wide_bytes(&wide(value)))
}

fn set_multi_sz(key: &Key, name: &str, values: &[String]) -> Result<(), String> {
    let mut w: Vec<u16> = Vec::new();
    for v in values {
        w.extend(v.encode_utf16());
        w.push(0);
    }
    w.push(0);
    set_raw(key, name, REG_MULTI_SZ, &wide_bytes(&w))
}

fn set_dword(key: &Key, name: &str, value: u32) -> Result<(), String> {
    set_raw(key, name, REG_DWORD, &value.to_le_bytes())
}

fn delete_value(key: &Key, name: &str) -> Result<(), String> {
    let n = wide(name);
    let r = unsafe { RegDeleteValueW(key.0, PCWSTR(n.as_ptr())) };
    if r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND { Ok(()) } else { check(r, &format!("Deleting {}", name)) }
}

fn same_clsid(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

// ---- status (no admin needed) ---------------------------------------------------------------

fn is_enabled_on(id: &str) -> bool {
    let Some(k) = open_read(HKEY_LOCAL_MACHINE, &fx_path(id)) else { return false };
    if let Some(list) = get_multi_sz(&k, FX_COMPOSITE_EFX) {
        if list.iter().any(|c| same_clsid(c, CLSID)) {
            return true;
        }
    }
    get_sz(&k, FX_EFX).map_or(false, |c| same_clsid(&c, CLSID))
}

fn read_device(dev: &IMMDevice) -> Option<(String, String)> {
    unsafe {
        let id_p: PWSTR = dev.GetId().ok()?;
        let id = id_p.to_string().ok();
        CoTaskMemFree(Some(id_p.0 as *const c_void));
        let id = id?;
        let props = dev.OpenPropertyStore(STGM_READ).ok()?;
        let name = props.GetValue(&PKEY_Device_FriendlyName).ok().map(|v| v.to_string()).unwrap_or_default();
        Some((id, name))
    }
}

pub fn list_capture_devices() -> Result<Vec<CaptureDevice>, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let default_id = en.GetDefaultAudioEndpoint(eCapture, eConsole).ok().and_then(|d| read_device(&d)).map(|(id, _)| id);
        let col = en.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for i in 0..col.GetCount().map_err(|e| e.to_string())? {
            let Ok(dev) = col.Item(i) else { continue };
            let Some((id, label)) = read_device(&dev) else { continue };
            out.push(CaptureDevice {
                is_default: default_id.as_deref() == Some(id.as_str()),
                enabled: is_enabled_on(&id),
                id,
                label,
            });
        }
        Ok(out)
    }
}

pub fn installed_dll() -> PathBuf {
    let pf = std::env::var("ProgramW6432").or_else(|_| std::env::var("ProgramFiles")).unwrap_or_else(|_| "C:\\Program Files".into());
    Path::new(&pf).join("Midah").join("midah_apo.dll")
}

// ---- elevated work --------------------------------------------------------------------------

fn enable_privilege(name: &str) -> Result<(), String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token).map_err(|e| e.to_string())?;
        let mut luid = LUID::default();
        let n = wide(name);
        let r = LookupPrivilegeValueW(PCWSTR::null(), PCWSTR(n.as_ptr()), &mut luid);
        if let Err(e) = r {
            let _ = CloseHandle(token);
            return Err(e.to_string());
        }
        let tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
        };
        let r = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        let _ = CloseHandle(token);
        r.map_err(|e| e.to_string())
    }
}

fn run_hidden(prog: &str, args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new(prog)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn stop_audio() {
    run_hidden("net", &["stop", "audiosrv", "/y"]);
}

fn start_audio() {
    run_hidden("net", &["start", "audiosrv"]);
    run_hidden("net", &["start", "AudioEndpointBuilder"]);
}

fn register_com(dll: &Path) -> Result<(), String> {
    let dll_s = dll.to_string_lossy().to_string();
    let clsid_key = open_write(HKEY_CLASSES_ROOT, &format!("CLSID\\{}", CLSID))?;
    set_sz(&clsid_key, "", "Midah microphone effect")?;
    let inproc = open_write(HKEY_CLASSES_ROOT, &format!("CLSID\\{}\\InprocServer32", CLSID))?;
    set_sz(&inproc, "", &dll_s)?;
    set_sz(&inproc, "ThreadingModel", "Both")?;

    let apo = open_write(HKEY_CLASSES_ROOT, &format!("AudioEngine\\AudioProcessingObjects\\{}", CLSID))?;
    set_sz(&apo, "FriendlyName", "Midah")?;
    set_sz(&apo, "Copyright", "Midah Soundboard")?;
    set_dword(&apo, "MajorVersion", 1)?;
    set_dword(&apo, "MinorVersion", 0)?;
    set_dword(&apo, "Flags", 0xF)?;
    set_dword(&apo, "MinInputConnections", 1)?;
    set_dword(&apo, "MaxInputConnections", 1)?;
    set_dword(&apo, "MinOutputConnections", 1)?;
    set_dword(&apo, "MaxOutputConnections", 1)?;
    set_dword(&apo, "MaxInstances", u32::MAX)?;
    set_dword(&apo, "NumAPOInterfaces", 1)?;
    set_sz(&apo, "APOInterface0", IID_AUDIO_PROCESSING_OBJECT)?;
    Ok(())
}

fn install(endpoint_id: &str, dll_src: &Path) -> Result<(), String> {
    enable_privilege("SeBackupPrivilege")?;
    enable_privilege("SeRestorePrivilege")?;
    let guid = endpoint_guid(endpoint_id).to_string();

    stop_audio();
    let result = (|| {
        let dest = installed_dll();
        if let Some(dir) = dest.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("Creating {}: {}", dir.display(), e))?;
        }
        std::fs::copy(dll_src, &dest).map_err(|e| format!("Copying the effect to {}: {}", dest.display(), e))?;
        register_com(&dest)?;

        let fx = open_write(HKEY_LOCAL_MACHINE, &fx_path(endpoint_id))?;
        let backup = open_write(HKEY_LOCAL_MACHINE, &format!("{}\\{}", BACKUP_KEY, guid))?;
        let chain = open_write(HKEY_LOCAL_MACHINE, CHAIN_KEY)?;

        // Save what was there the first time only, so reinstalling never loses the original.
        if get_sz(&backup, "saved").is_none() {
            match get_sz(&fx, FX_EFX) {
                Some(v) if !same_clsid(&v, CLSID) => set_sz(&backup, "efx", &v)?,
                _ => set_sz(&backup, "efx", NONE_MARK)?,
            }
            match get_multi_sz(&fx, FX_COMPOSITE_EFX) {
                Some(list) => set_multi_sz(&backup, "composite", &list.into_iter().filter(|c| !same_clsid(c, CLSID)).collect::<Vec<_>>())?,
                None => set_sz(&backup, "composite", NONE_MARK)?,
            }
            match get_dword(&fx, DISABLE_SYSFX) {
                Some(v) => set_dword(&backup, "sysfx", v)?,
                None => set_sz(&backup, "sysfx", NONE_MARK)?,
            }
            set_sz(&backup, "saved", "1")?;
        }

        if uses_composite(&fx) {
            // Windows runs every effect in the list in order; Midah goes last, after the driver's.
            let mut list = get_multi_sz(&fx, FX_COMPOSITE_EFX).unwrap_or_default();
            if !list.iter().any(|c| same_clsid(c, CLSID)) {
                list.push(CLSID.to_string());
                set_multi_sz(&fx, FX_COMPOSITE_EFX, &list)?;
            }
            // Midah 1.4.0 put itself in the single slot on these drivers, which silenced the mic.
            if get_sz(&fx, FX_EFX).map_or(false, |v| same_clsid(&v, CLSID)) {
                delete_value(&fx, FX_EFX)?;
            }
            let _ = delete_value(&chain, &guid);
        } else {
            if let Some(orig) = get_sz(&backup, "efx").filter(|v| v != NONE_MARK) {
                set_sz(&chain, &guid, &orig)?;
            }
            set_sz(&fx, FX_EFX, CLSID)?;
        }
        set_dword(&fx, DISABLE_SYSFX, 0)?;
        Ok(())
    })();
    start_audio();
    result
}

/// The driver lists its effects (any composite key), so Midah must join the list.
fn uses_composite(fx: &Key) -> bool {
    [FX_COMPOSITE_SFX, FX_COMPOSITE_MFX, FX_COMPOSITE_EFX].iter().any(|k| get_raw(fx, k).is_some())
}

fn uninstall(endpoint_id: &str) -> Result<(), String> {
    enable_privilege("SeBackupPrivilege")?;
    enable_privilege("SeRestorePrivilege")?;
    let guid = endpoint_guid(endpoint_id).to_string();
    let fx = open_write(HKEY_LOCAL_MACHINE, &fx_path(endpoint_id))?;
    let backup = open_read(HKEY_LOCAL_MACHINE, &format!("{}\\{}", BACKUP_KEY, guid));

    if let Some(mut list) = get_multi_sz(&fx, FX_COMPOSITE_EFX) {
        if list.iter().any(|c| same_clsid(c, CLSID)) {
            list.retain(|c| !same_clsid(c, CLSID));
            if list.is_empty() {
                delete_value(&fx, FX_COMPOSITE_EFX)?;
            } else {
                set_multi_sz(&fx, FX_COMPOSITE_EFX, &list)?;
            }
        }
    }
    if get_sz(&fx, FX_EFX).map_or(false, |v| same_clsid(&v, CLSID)) {
        match backup.as_ref().and_then(|b| get_sz(b, "efx")).filter(|v| v != NONE_MARK) {
            Some(orig) => set_sz(&fx, FX_EFX, &orig)?,
            None => delete_value(&fx, FX_EFX)?,
        }
    }
    if let Some(b) = backup.as_ref() {
        match get_dword(b, "sysfx") {
            Some(v) => set_dword(&fx, DISABLE_SYSFX, v)?,
            None => delete_value(&fx, DISABLE_SYSFX)?,
        }
    }
    drop(backup);
    let chain = open_write(HKEY_LOCAL_MACHINE, CHAIN_KEY)?;
    delete_value(&chain, &guid)?;
    let p = wide(&format!("{}\\{}", BACKUP_KEY, guid));
    unsafe {
        let _ = RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(p.as_ptr()));
    }
    stop_audio();
    start_audio();
    Ok(())
}

/// Called first thing in main(). `midah --mic-effect install <endpoint> <dll> <error file>` or
/// `--mic-effect remove <endpoint> - <error file>`.
pub fn run_elevated_from_args() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let i = args.iter().position(|a| a == "--mic-effect")?;
    let action = args.get(i + 1).cloned().unwrap_or_default();
    let endpoint = args.get(i + 2).cloned().unwrap_or_default();
    let dll = args.get(i + 3).cloned().unwrap_or_default();
    let err_file = args.get(i + 4).cloned();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let result = match action.as_str() {
        "install" => install(&endpoint, Path::new(&dll)),
        "remove" => uninstall(&endpoint),
        _ => Err(format!("Unknown action {}", action)),
    };
    match result {
        Ok(()) => Some(0),
        Err(e) => {
            if let Some(f) = err_file {
                let _ = std::fs::write(f, &e);
            }
            Some(1)
        }
    }
}

/// Runs the elevated copy and waits for it. Windows shows its usual admin prompt.
pub fn run_elevated(action: &str, endpoint_id: &str, dll: Option<&Path>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let err_file = std::env::temp_dir().join(format!("midah-mic-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&err_file);
    let params = format!(
        "--mic-effect {} \"{}\" \"{}\" \"{}\"",
        action,
        endpoint_id,
        dll.map(|d| d.to_string_lossy().to_string()).unwrap_or_else(|| "-".into()),
        err_file.to_string_lossy()
    );
    let verb = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let params_w = wide(&params);
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NO_CONSOLE,
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(params_w.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        ShellExecuteExW(&mut info).map_err(|_| "Windows didn't get permission to change the microphone.".to_string())?;
        if info.hProcess.is_invalid() {
            return Err("Couldn't start the setup.".into());
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        if code == 0 {
            Ok(())
        } else {
            Err(std::fs::read_to_string(&err_file).unwrap_or_else(|_| "Setting up the microphone failed.".into()))
        }
    }
}
