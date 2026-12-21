use std::cell::RefCell;
use std::ffi::c_void;

use micfeed::{Reader, Ring, UpWriter, CAP_VOICE_REPLACE, TOTAL_BYTES, WINDOWS_MIC_UP_NAME, WINDOWS_SECTION_NAME};
use windows::core::{implement, Interface, IUnknown, Result, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, BOOL, CLASS_E_CLASSNOTAVAILABLE, E_POINTER, HANDLE, INVALID_HANDLE_VALUE, S_FALSE,
};
use windows::Win32::Media::Audio::Apo::{
    IAudioMediaType, IAudioProcessingObject, IAudioProcessingObjectConfiguration,
    IAudioProcessingObjectConfiguration_Impl, IAudioProcessingObjectRT, IAudioProcessingObjectRT_Impl,
    IAudioProcessingObject_Impl, IAudioSystemEffects, IAudioSystemEffects_Impl, APO_CONNECTION_DESCRIPTOR,
    APO_CONNECTION_PROPERTY, APO_FLAG, APO_REG_PROPERTIES, BUFFER_SILENT, BUFFER_VALID,
    UNCOMPRESSEDAUDIOFORMAT,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemAlloc, IClassFactory, IClassFactory_Impl, CLSCTX_INPROC_SERVER,
};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};
use windows::Win32::Foundation::{LocalFree, HLOCAL};

pub const CLSID_MIDAH_APO: GUID = GUID::from_u128(0x8F3C2A61_5B7D_4E19_A6C4_3D2E9B71F0A5);
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
/// PKEY_AudioEndpoint_GUID
const PKEY_AUDIOENDPOINT_GUID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
    pid: 4,
};
/// APO_FLAG_INPLACE | FRAMESPERSECOND_MUST_MATCH | BITSPERSAMPLE_MUST_MATCH | SAMPLESPERFRAME_MUST_MATCH
const DEFAULT_FLAGS: u32 = 0x1 | 0x2 | 0x4 | 0x8;

/// Leading fields shared by APOInitSystemEffects and APOInitSystemEffects2/3.
#[repr(C)]
struct InitSystemEffectsHead {
    cb_size: u32,
    clsid: GUID,
    endpoint_properties: *mut c_void,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// The shared section the app writes into. Created here because audiodg runs as a service and
/// may create global objects; the app (an ordinary user process) opens it.
struct Section {
    handle: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    ring: Ring,
}

impl Section {
    fn open() -> Option<Self> {
        Self::open_named(WINDOWS_SECTION_NAME)
    }

    fn open_named(section_name: &str) -> Option<Self> {
        unsafe {
            // Everyone and low integrity processes may read and write; it only carries audio.
            let sddl = wide("D:(A;;GA;;;WD)(A;;GA;;;SY)(A;;GA;;;LS)S:(ML;;NW;;;LW)");
            let mut sd = PSECURITY_DESCRIPTOR::default();
            let have_sd = ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .is_ok();
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: BOOL(0),
            };
            let name = wide(section_name);
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                if have_sd { Some(&sa) } else { None },
                PAGE_READWRITE,
                0,
                TOTAL_BYTES as u32,
                PCWSTR(name.as_ptr()),
            );
            if have_sd {
                let _ = LocalFree(HLOCAL(sd.0));
            }
            let handle = handle.ok()?;
            let view = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, TOTAL_BYTES);
            if view.Value.is_null() {
                let _ = CloseHandle(handle);
                return None;
            }
            let ring = Ring::from_raw(view.Value as *mut u8);
            ring.init_if_needed();
            Some(Self { handle, view, ring })
        }
    }
}

impl Drop for Section {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.handle);
        }
    }
}

/// The effect Midah replaced on this endpoint, if any. It runs first.
struct Original {
    apo: IAudioProcessingObject,
    rt: IAudioProcessingObjectRT,
    config: IAudioProcessingObjectConfiguration,
}

/// What the real-time thread touches. Set in LockForProcess, read in APOProcess; Windows never
/// runs those two at once.
struct Rt {
    original: Option<IAudioProcessingObjectRT>,
    section: Option<Section>,
    reader: Reader,
    channels: usize,
    is_float: bool,
    last_retry_ms: u64,
    /// The raw microphone goes up to the app through this, for voice isolation.
    up: Option<Section>,
    up_writer: UpWriter,
}

#[implement(IAudioProcessingObject, IAudioProcessingObjectRT, IAudioProcessingObjectConfiguration, IAudioSystemEffects)]
pub struct MidahApo {
    original: RefCell<Option<Original>>,
    rt: RefCell<Rt>,
}

impl MidahApo {
    fn new() -> Self {
        Self {
            original: RefCell::new(None),
            rt: RefCell::new(Rt {
                original: None,
                section: None,
                reader: Reader::new(48_000),
                channels: 0,
                is_float: false,
                last_retry_ms: 0,
                up: None,
                up_writer: UpWriter::new(48_000),
            }),
        }
    }

    fn with_original<T>(&self, f: impl FnOnce(&Original) -> T) -> Option<T> {
        self.original.try_borrow().ok()?.as_ref().map(f)
    }
}

fn endpoint_guid(init: &InitSystemEffectsHead) -> Option<String> {
    if init.endpoint_properties.is_null() {
        return None;
    }
    unsafe {
        let store = IPropertyStore::from_raw_borrowed(&init.endpoint_properties)?;
        let value = store.GetValue(&PKEY_AUDIOENDPOINT_GUID).ok()?;
        let s = value.to_string();
        if s.is_empty() { None } else { Some(s) }
    }
}

fn chained_clsid(endpoint: &str) -> Option<GUID> {
    unsafe {
        let key = wide(crate::CHAIN_KEY);
        let name = wide(endpoint);
        let mut buf = [0u16; 64];
        let mut size = (buf.len() * 2) as u32;
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..len]);
        let g = GUID::try_from(s.trim_matches(|c| c == '{' || c == '}')).ok()?;
        if g == CLSID_MIDAH_APO || g == GUID::zeroed() { None } else { Some(g) }
    }
}

fn media_format(t: Option<&IAudioMediaType>) -> Option<UNCOMPRESSEDAUDIOFORMAT> {
    let t = t?;
    let mut f = UNCOMPRESSEDAUDIOFORMAT::default();
    unsafe { t.GetUncompressedAudioFormat(&mut f).ok()? };
    Some(f)
}

impl IAudioProcessingObject_Impl for MidahApo_Impl {
    fn Reset(&self) -> Result<()> {
        if let Some(r) = self.with_original(|o| unsafe { o.apo.Reset() }) {
            r?;
        }
        if let Ok(mut rt) = self.rt.try_borrow_mut() {
            let rate = 48_000;
            rt.reader = Reader::new(rate);
        }
        Ok(())
    }

    fn GetLatency(&self) -> Result<i64> {
        match self.with_original(|o| unsafe { o.apo.GetLatency() }) {
            Some(r) => r,
            None => Ok(0),
        }
    }

    fn GetRegistrationProperties(&self) -> Result<*mut APO_REG_PROPERTIES> {
        unsafe {
            let p = CoTaskMemAlloc(std::mem::size_of::<APO_REG_PROPERTIES>()) as *mut APO_REG_PROPERTIES;
            if p.is_null() {
                return Err(E_POINTER.into());
            }
            let mut props: APO_REG_PROPERTIES = std::mem::zeroed();
            props.clsid = CLSID_MIDAH_APO;
            // Report the original's flags when chaining so the engine sets up buffers it can use.
            let mut flags = DEFAULT_FLAGS;
            if let Some(Ok(orig)) = self.with_original(|o| o.apo.GetRegistrationProperties()) {
                if !orig.is_null() {
                    flags = (*orig).Flags.0 as u32;
                    windows::Win32::System::Com::CoTaskMemFree(Some(orig as *const c_void));
                }
            }
            props.Flags = APO_FLAG(flags as _);
            for (i, c) in "Midah".encode_utf16().enumerate() {
                props.szFriendlyName[i] = c;
            }
            for (i, c) in "Midah Soundboard".encode_utf16().enumerate() {
                props.szCopyrightInfo[i] = c;
            }
            props.u32MajorVersion = 1;
            props.u32MinorVersion = 0;
            props.u32MinInputConnections = 1;
            props.u32MaxInputConnections = 1;
            props.u32MinOutputConnections = 1;
            props.u32MaxOutputConnections = 1;
            props.u32MaxInstances = u32::MAX;
            props.u32NumAPOInterfaces = 1;
            props.iidAPOInterfaceList[0] = IAudioProcessingObject::IID;
            p.write(props);
            Ok(p)
        }
    }

    fn Initialize(&self, cbdatasize: u32, pbydata: *const u8) -> Result<()> {
        if pbydata.is_null() || (cbdatasize as usize) < std::mem::size_of::<InitSystemEffectsHead>() {
            return Ok(());
        }
        let head = unsafe { &*(pbydata as *const InitSystemEffectsHead) };
        let Some(endpoint) = endpoint_guid(head) else { return Ok(()) };
        let Some(clsid) = chained_clsid(&endpoint) else { return Ok(()) };
        unsafe {
            let apo: IAudioProcessingObject = match CoCreateInstance(&clsid, None::<&IUnknown>, CLSCTX_INPROC_SERVER) {
                Ok(a) => a,
                // If the original can't load, the microphone still works, just without it.
                Err(_) => return Ok(()),
            };
            // The original expects its own CLSID in the init block.
            let mut copy = std::slice::from_raw_parts(pbydata, cbdatasize as usize).to_vec();
            let h = copy.as_mut_ptr() as *mut InitSystemEffectsHead;
            (*h).clsid = clsid;
            if apo.Initialize(&copy).is_err() {
                return Ok(());
            }
            let (Ok(rt), Ok(config)) = (apo.cast::<IAudioProcessingObjectRT>(), apo.cast::<IAudioProcessingObjectConfiguration>()) else {
                return Ok(());
            };
            if let Ok(mut o) = self.original.try_borrow_mut() {
                *o = Some(Original { apo, rt, config });
            }
        }
        Ok(())
    }

    fn IsInputFormatSupported(&self, poppositeformat: Option<&IAudioMediaType>, prequestedinputformat: Option<&IAudioMediaType>) -> Result<IAudioMediaType> {
        if let Some(r) = self.with_original(|o| unsafe { o.apo.IsInputFormatSupported(poppositeformat, prequestedinputformat) }) {
            return r;
        }
        prequestedinputformat.cloned().ok_or_else(|| E_POINTER.into())
    }

    fn IsOutputFormatSupported(&self, poppositeformat: Option<&IAudioMediaType>, prequestedoutputformat: Option<&IAudioMediaType>) -> Result<IAudioMediaType> {
        if let Some(r) = self.with_original(|o| unsafe { o.apo.IsOutputFormatSupported(poppositeformat, prequestedoutputformat) }) {
            return r;
        }
        prequestedoutputformat.cloned().ok_or_else(|| E_POINTER.into())
    }

    fn GetInputChannelCount(&self) -> Result<u32> {
        if let Some(r) = self.with_original(|o| unsafe { o.apo.GetInputChannelCount() }) {
            return r;
        }
        let rt = self.rt.try_borrow().map_err(|_| windows::core::Error::from(S_FALSE))?;
        Ok(rt.channels as u32)
    }
}

impl IAudioProcessingObjectConfiguration_Impl for MidahApo_Impl {
    fn LockForProcess(
        &self,
        u32numinputconnections: u32,
        ppinputconnections: *const *const APO_CONNECTION_DESCRIPTOR,
        u32numoutputconnections: u32,
        ppoutputconnections: *const *const APO_CONNECTION_DESCRIPTOR,
    ) -> Result<()> {
        let original_rt = match self.with_original(|o| unsafe {
            let ins = if ppinputconnections.is_null() { &[][..] } else { std::slice::from_raw_parts(ppinputconnections, u32numinputconnections as usize) };
            let outs = if ppoutputconnections.is_null() { &[][..] } else { std::slice::from_raw_parts(ppoutputconnections, u32numoutputconnections as usize) };
            o.config
                .LockForProcess(ins, outs)
                .map(|_| o.rt.clone())
        }) {
            Some(r) => Some(r?),
            None => None,
        };
        let format = if u32numoutputconnections > 0 && !ppoutputconnections.is_null() {
            unsafe {
                let d = *ppoutputconnections;
                if d.is_null() { None } else { media_format((*d).pFormat.as_ref()) }
            }
        } else {
            None
        };
        let mut rt = self.rt.try_borrow_mut().map_err(|_| windows::core::Error::from(S_FALSE))?;
        rt.original = original_rt;
        match format {
            Some(f) => {
                rt.channels = f.dwSamplesPerFrame as usize;
                rt.is_float = f.guidFormatType == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && f.dwBytesPerSampleContainer == 4;
                let rate = f.fFramesPerSecond.round().max(1.0) as u32;
                rt.reader = Reader::new(rate);
                rt.up_writer = UpWriter::new(rate);
            }
            None => {
                rt.channels = 0;
                rt.is_float = false;
            }
        }
        rt.section = Section::open();
        if let Some(sec) = rt.section.as_ref() {
            sec.ring.set_reader_caps(CAP_VOICE_REPLACE);
        }
        rt.up = Section::open_named(WINDOWS_MIC_UP_NAME);
        rt.last_retry_ms = now_ms();
        Ok(())
    }

    fn UnlockForProcess(&self) -> Result<()> {
        if let Ok(mut rt) = self.rt.try_borrow_mut() {
            rt.original = None;
            rt.section = None;
            rt.up = None;
        }
        if let Some(r) = self.with_original(|o| unsafe { o.config.UnlockForProcess() }) {
            r?;
        }
        Ok(())
    }
}

impl IAudioProcessingObjectRT_Impl for MidahApo_Impl {
    fn APOProcess(
        &self,
        u32numinputconnections: u32,
        ppinputconnections: *const *const APO_CONNECTION_PROPERTY,
        u32numoutputconnections: u32,
        ppoutputconnections: *mut *mut APO_CONNECTION_PROPERTY,
    ) {
        let Ok(mut rt) = self.rt.try_borrow_mut() else { return };
        if u32numinputconnections == 0 || u32numoutputconnections == 0 || ppinputconnections.is_null() || ppoutputconnections.is_null() {
            return;
        }
        unsafe {
            let input = *ppinputconnections;
            let output = *ppoutputconnections;
            if input.is_null() || output.is_null() {
                return;
            }
            if let Some(orig) = rt.original.as_ref() {
                orig.APOProcess(u32numinputconnections, ppinputconnections, u32numoutputconnections, ppoutputconnections);
            } else {
                let frames = (*input).u32ValidFrameCount;
                if (*input).pBuffer != (*output).pBuffer && rt.channels > 0 && rt.is_float {
                    let n = frames as usize * rt.channels;
                    if (*input).u32BufferFlags == BUFFER_SILENT {
                        std::ptr::write_bytes((*output).pBuffer as *mut f32, 0, n);
                    } else {
                        std::ptr::copy_nonoverlapping((*input).pBuffer as *const f32, (*output).pBuffer as *mut f32, n);
                    }
                }
                (*output).u32ValidFrameCount = frames;
                (*output).u32BufferFlags = (*input).u32BufferFlags;
            }

            if !rt.is_float || rt.channels == 0 {
                return;
            }
            let now = now_ms();
            // The section is opened outside the real-time path; if it failed, try again now and
            // then, never every cycle.
            if (rt.section.is_none() || rt.up.is_none()) && now.saturating_sub(rt.last_retry_ms) > 2_000 {
                rt.last_retry_ms = now;
                if rt.section.is_none() {
                    rt.section = Section::open();
                    if let Some(sec) = rt.section.as_ref() {
                        sec.ring.set_reader_caps(CAP_VOICE_REPLACE);
                    }
                }
                if rt.up.is_none() {
                    rt.up = Section::open_named(WINDOWS_MIC_UP_NAME);
                }
            }
            let channels = rt.channels;
            let Rt { section, reader, up, up_writer, .. } = &mut *rt;
            let frames = (*output).u32ValidFrameCount as usize;
            if frames == 0 {
                return;
            }
            let out = std::slice::from_raw_parts_mut((*output).pBuffer as *mut f32, frames * channels);
            let was_silent = (*output).u32BufferFlags == BUFFER_SILENT;
            if was_silent {
                out.fill(0.0);
            }
            // The app isolating the voice gets the raw microphone, only while it reads it.
            if let Some(up) = up.as_ref() {
                if up.ring.reader_alive(now, 1_000) {
                    up_writer.write(&up.ring, out, channels);
                }
            }
            let Some(section) = section.as_ref() else { return };
            // While the app sends the isolated voice, it replaces the raw microphone. If the app
            // stops, this lapses within VOICE_STALE_MS and the raw microphone comes back.
            let replacing = section.ring.voice_active(now);
            if replacing {
                out.fill(0.0);
            }
            if reader.mix_into(&section.ring, out, channels, frames, now) || replacing {
                for s in out.iter_mut() {
                    *s = s.clamp(-1.0, 1.0);
                }
                (*output).u32BufferFlags = BUFFER_VALID;
            }
        }
    }

    fn CalcInputFrames(&self, u32outputframecount: u32) -> u32 {
        if let Ok(rt) = self.rt.try_borrow() {
            if let Some(o) = rt.original.as_ref() {
                return unsafe { o.CalcInputFrames(u32outputframecount) };
            }
        }
        u32outputframecount
    }

    fn CalcOutputFrames(&self, u32inputframecount: u32) -> u32 {
        if let Ok(rt) = self.rt.try_borrow() {
            if let Some(o) = rt.original.as_ref() {
                return unsafe { o.CalcOutputFrames(u32inputframecount) };
            }
        }
        u32inputframecount
    }
}

impl IAudioSystemEffects_Impl for MidahApo_Impl {}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, punkouter: Option<&IUnknown>, riid: *const GUID, ppvobject: *mut *mut c_void) -> Result<()> {
        if ppvobject.is_null() || riid.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *ppvobject = std::ptr::null_mut() };
        if punkouter.is_some() {
            return Err(windows::Win32::Foundation::CLASS_E_NOAGGREGATION.into());
        }
        let unk: IUnknown = MidahApo::new().into();
        unsafe { unk.query(riid, ppvobject).ok() }
    }

    fn LockServer(&self, _flock: BOOL) -> Result<()> {
        Ok(())
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(rclsid: *const GUID, riid: *const GUID, ppv: *mut *mut c_void) -> HRESULT {
    if rclsid.is_null() || riid.is_null() || ppv.is_null() {
        return E_POINTER;
    }
    *ppv = std::ptr::null_mut();
    if *rclsid != CLSID_MIDAH_APO {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = Factory.into();
    factory.query(riid, ppv)
}

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    // Keep it simple and safe: audiodg unloads us when the service restarts.
    S_FALSE
}
