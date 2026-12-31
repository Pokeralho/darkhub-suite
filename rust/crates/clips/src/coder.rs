//! The encoder of the graphics card, through Media Foundation: the one way of Windows that is the same for NVIDIA, AMD, Intel and the
//! card inside a processor. The picture goes from the drawing to the video without ever leaving the card.
use std::io::Write;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{E_FAIL, HMODULE, LUID};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{Error, GUID, HRESULT, IUnknown, Interface, PCSTR, Result, s, w};

/// The door of Media Foundation, asked for by name: an edition N of Windows does not have it, and DarkHub opens there too.
struct Door(HMODULE);
type Raw = *mut std::ffi::c_void;
impl Door {
    fn open() -> Result<Self> {
        // SAFETY: a library of Windows, from its own folder; it stays loaded
        let d = Self(unsafe { LoadLibraryExW(w!("mfplat.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)? });
        // SAFETY: the signature is the one of mfapi.h
        unsafe { std::mem::transmute::<Raw, extern "system" fn(u32, u32) -> HRESULT>(d.get(s!("MFStartup"))?)(MF_VERSION, MFSTARTUP_LITE).ok()? };
        Ok(d)
    }
    fn get(&self, name: PCSTR) -> Result<Raw> {
        // SAFETY: a name that ends in zero
        unsafe { GetProcAddress(self.0, name) }.map(|f| f as Raw).ok_or_else(Error::from_thread)
    }
    /// A function whose only argument is where the new thing goes.
    fn make<T: Interface>(&self, name: PCSTR) -> Result<T> {
        let mut o: Option<T> = None;
        // SAFETY: an `Option` of an interface is a pointer; the signature is the one of mfapi.h
        unsafe { std::mem::transmute::<Raw, extern "system" fn(*mut Option<T>) -> HRESULT>(self.get(name)?)(&mut o).ok()? };
        o.ok_or_else(|| E_FAIL.into())
    }
    fn attributes(&self) -> Result<IMFAttributes> {
        let mut o = None;
        // SAFETY: as above
        unsafe { std::mem::transmute::<Raw, extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT>(self.get(s!("MFCreateAttributes"))?)(&mut o, 4).ok()? };
        o.ok_or_else(|| E_FAIL.into())
    }
    fn manager(&self, d: &ID3D11Device) -> Result<IMFDXGIDeviceManager> {
        let (mut token, mut o) = (0, None::<IMFDXGIDeviceManager>);
        // SAFETY: as above
        unsafe {
            std::mem::transmute::<Raw, extern "system" fn(*mut u32, *mut Option<IMFDXGIDeviceManager>) -> HRESULT>(self.get(s!("MFCreateDXGIDeviceManager"))?)(&mut token, &mut o).ok()?;
            let m = o.ok_or(Error::from(E_FAIL))?;
            m.ResetDevice(d, token)?;
            Ok(m)
        }
    }
    /// The encoder that belongs to this card.
    fn encoder(&self, luid: LUID, kind: GUID) -> Result<IMFTransform> {
        type Enum = extern "system" fn(GUID, MFT_ENUM_FLAG, *const MFT_REGISTER_TYPE_INFO, *const MFT_REGISTER_TYPE_INFO, Raw, *mut *mut Option<IMFActivate>, *mut u32) -> HRESULT;
        let t = |g| MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: g };
        let (from, to, a) = (t(MFVideoFormat_NV12), t(kind), self.attributes()?);
        let (mut l, mut n) = (std::ptr::null_mut(), 0);
        // SAFETY: Windows gives an array of `n`, each one ours to let go, and then the array
        unsafe {
            a.SetBlob(&MFT_ENUM_ADAPTER_LUID, std::slice::from_raw_parts((&raw const luid).cast(), size_of::<LUID>()))?;
            std::mem::transmute::<Raw, Enum>(self.get(s!("MFTEnum2"))?)(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, &from, &to, a.as_raw(), &mut l, &mut n).ok()?;
            let all: Vec<_> = (0..n as usize).filter_map(|k| l.add(k).read()).collect();
            CoTaskMemFree(Some(l.cast()));
            let mut e = Error::from(E_FAIL);
            for a in all {
                match a.ActivateObject() {
                    Ok(t) => return Ok(t),
                    Err(x) => e = x,
                }
            }
            Err(e)
        }
    }
}

pub struct Coder {
    t: IMFTransform,
    events: IMFMediaEventGenerator,
    codec: Option<ICodecAPI>,
    pool: IMFVideoSampleAllocatorEx,
    c: ID3D11DeviceContext,
    fps: u32,
    /// Pictures that it asked for.
    wants: u32,
    drained: bool,
    /// It was told to end what it has.
    ending: bool,
    /// The time of the last picture that came out.
    last: i64,
    /// Bytes of video that came out.
    pub made: u64,
}
fn pair(a: u32, b: u32) -> u64 {
    u64::from(a) << 32 | u64::from(b)
}
impl Coder {
    /// `d`: made for video, and safe with more than one thread.
    pub fn new(d: &ID3D11Device, luid: LUID, size: (u32, u32), fps: u32, rate: u64, hevc: bool) -> Result<Self> {
        Self::with(d, luid, size, fps, rate, hevc, 0)
    }
    /// `b`: pictures made from the one after them. Only a test wants any.
    pub(crate) fn with(d: &ID3D11Device, luid: LUID, (w, h): (u32, u32), fps: u32, rate: u64, hevc: bool, b: u32) -> Result<Self> {
        let door = Door::open()?;
        let kind = if hevc { MFVideoFormat_HEVC } else { MFVideoFormat_H264 };
        let t = door.encoder(luid, kind)?;
        let rate = rate.min(u64::from(u32::MAX / 2)) as u32;
        // SAFETY: calls to Media Foundation with objects that live through them
        unsafe {
            t.GetAttributes()?.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            let m = door.manager(d)?;
            t.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, m.as_raw() as usize)?;
            let codec: Option<ICodecAPI> = t.cast().ok();
            // each maker knows some of these; what it does not know it refuses, and the video is still good
            let set = |k: &GUID, v: VARIANT| codec.as_ref().is_some_and(|c| c.SetValue(k, &v).is_ok());
            set(&CODECAPI_AVEncCommonRateControlMode, (eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32).into());
            // measured with VMAF on moving pictures: with this room for the hard ones it is above what OBS makes of the same bytes
            set(&CODECAPI_AVEncCommonMeanBitRate, rate.into());
            set(&CODECAPI_AVEncCommonMaxBitRate, (rate / 2 * 3).into());
            set(&CODECAPI_AVEncMPVGOPSize, fps.into());
            if !set(&CODECAPI_AVEncMPVDefaultBPictureCount, b.into()) {
                // by its contract, pictures do not change their order in this mode
                set(&CODECAPI_AVLowLatencyMode, true.into());
            }
            set(&CODECAPI_AVEncCommonQualityVsSpeed, 33u32.into());
            let kind_of = |sub: GUID| -> Result<IMFMediaType> {
                let k: IMFMediaType = door.make(s!("MFCreateMediaType"))?;
                k.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                k.SetGUID(&MF_MT_SUBTYPE, &sub)?;
                k.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
                k.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
                k.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                k.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                k.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
                k.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
                k.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
                k.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
                Ok(k)
            };
            let out = kind_of(kind)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, rate)?;
            if !hevc {
                out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            }
            t.SetOutputType(0, &out, 0)?;
            let from = kind_of(MFVideoFormat_NV12)?;
            t.SetInputType(0, &from, 0)?;
            let pool: IMFVideoSampleAllocatorEx = {
                let mut o: Option<IMFVideoSampleAllocatorEx> = None;
                std::mem::transmute::<Raw, extern "system" fn(*const GUID, *mut Option<IMFVideoSampleAllocatorEx>) -> HRESULT>(door.get(s!("MFCreateVideoSampleAllocatorEx"))?)(&IMFVideoSampleAllocatorEx::IID, &mut o).ok()?;
                o.ok_or(Error::from(E_FAIL))?
            };
            pool.SetDirectXManager(&m.cast::<IUnknown>()?)?;
            let a = door.attributes()?;
            a.SetUINT32(&MF_SA_D3D11_BINDFLAGS, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32)?;
            a.SetUINT32(&MF_SA_D3D11_USAGE, D3D11_USAGE_DEFAULT.0 as u32)?;
            pool.InitializeSampleAllocatorEx(4, 16, &a, &from)?;
            t.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            t.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(Self { events: t.cast()?, t, codec, pool, c: d.GetImmediateContext()?, fps, wants: 0, drained: false, ending: false, last: i64::MIN, made: 0 })
        }
    }
    /// What it has to say, without waiting: pictures that it wants and video that is ready.
    #[allow(non_upper_case_globals)]
    pub fn hear(&mut self, out: &mut impl Write) -> Result<std::io::Result<()>> {
        loop {
            // SAFETY: calls to Media Foundation with objects of ours
            let e = match unsafe { self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(e) => e,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(Ok(())),
                Err(e) => return Err(e),
            };
            // SAFETY: as above
            let (kind, status) = unsafe { (MF_EVENT_TYPE(e.GetType()? as i32), e.GetStatus()?) };
            status.ok()?;
            match kind {
                METransformNeedInput => self.wants += 1,
                METransformDrainComplete => self.drained = true,
                METransformHaveOutput => if let Err(e) = self.take(out)? {
                    return Ok(Err(e));
                },
                _ => {}
            }
        }
    }
    fn take(&mut self, out: &mut impl Write) -> Result<std::io::Result<()>> {
        let (mut o, mut s) = ([MFT_OUTPUT_DATA_BUFFER::default()], 0);
        // SAFETY: an encoder of a card brings its own sample, which is let go here; the bytes are read between `Lock` and `Unlock`
        unsafe {
            let r = self.t.ProcessOutput(0, &mut o, &mut s);
            let sample = std::mem::ManuallyDrop::take(&mut o[0].pSample);
            drop(std::mem::ManuallyDrop::take(&mut o[0].pEvents));
            if let Err(e) = r {
                if e.code() == MF_E_TRANSFORM_STREAM_CHANGE {
                    self.t.SetOutputType(0, &self.t.GetOutputAvailableType(0, 0)?, 0)?;
                    return Ok(Ok(()));
                }
                return Err(e);
            }
            let Some(sample) = sample else { return Ok(Ok(())) };
            // the pipe has no times, only an order: with another one the movement would go forwards and back
            if let Ok(at) = sample.GetSampleTime() && at < std::mem::replace(&mut self.last, at) {
                return Err(MF_E_INVALID_TIMESTAMP.into());
            }
            let b = sample.ConvertToContiguousBuffer()?;
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            b.Lock(&mut p, None, Some(&mut n))?;
            let r = out.write_all(std::slice::from_raw_parts(p, n as usize));
            b.Unlock()?;
            self.made += u64::from(n);
            Ok(r)
        }
    }
    /// Picture number `n` of the video is what `from` has now.
    pub fn give(&mut self, from: &ID3D11Texture2D, n: u64, out: &mut impl Write) -> Result<std::io::Result<()>> {
        let t = Instant::now();
        loop {
            if let Err(e) = self.hear(out)? {
                return Ok(Err(e));
            }
            // SAFETY: calls to Media Foundation and Direct3D with objects of ours, of the same device
            unsafe {
                match if self.wants > 0 { self.pool.AllocateSample() } else { Err(MF_E_SAMPLEALLOCATOR_EMPTY.into()) } {
                    Ok(s) => {
                        let b: IMFDXGIBuffer = s.GetBufferByIndex(0)?.cast()?;
                        let mut to: Option<ID3D11Texture2D> = None;
                        b.GetResource(&ID3D11Texture2D::IID, (&raw mut to).cast())?;
                        self.c.CopySubresourceRegion(to.as_ref().ok_or(Error::from(E_FAIL))?, b.GetSubresourceIndex()?, 0, 0, 0, from, 0, None);
                        let at = |n: u64| (n * 10_000_000 / u64::from(self.fps)) as i64;
                        s.SetSampleTime(at(n))?;
                        s.SetSampleDuration(at(n + 1) - at(n))?;
                        // the length of a group is only a wish for some
                        if n.is_multiple_of(u64::from(self.fps)) && let Some(c) = &self.codec {
                            let _ = c.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &1u32.into());
                        }
                        self.t.ProcessInput(0, &s, 0)?;
                        self.wants -= 1;
                        return Ok(Ok(()));
                    }
                    Err(e) if e.code() != MF_E_SAMPLEALLOCATOR_EMPTY => return Err(e),
                    Err(e) if t.elapsed() > Duration::from_secs(4) => return Err(e),
                    Err(_) => std::thread::sleep(Duration::from_millis(1)),
                }
            }
        }
    }
    /// The video that is still inside.
    pub fn finish(&mut self, out: &mut impl Write) -> Result<std::io::Result<()>> {
        // told once: with a second time, the answer to the first would be taken for the end of its work
        if !std::mem::replace(&mut self.ending, true) {
            // SAFETY: a message without anything to point to
            unsafe {
                self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
                self.t.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
            }
        }
        let t = Instant::now();
        while !self.drained && t.elapsed() < Duration::from_secs(1) {
            if let Err(e) = self.hear(out)? {
                return Ok(Err(e));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(Ok(()))
    }
}
/// Lets the encoder go a little later: it says that it ended from inside a thread of its own, which is still on its way out. Let go at
/// once, on a busy PC with six of them (NVIDIA), it brought DarkHub down in one of every four runs of these tests.
fn keep(t: IMFTransform) {
    struct Late(IMFTransform);
    // SAFETY: an encoder of a card works from any thread; this one only lets it go
    unsafe impl Send for Late {}
    let l = Late(t);
    std::thread::spawn(move || {
        let l = l;
        std::thread::sleep(Duration::from_secs(2));
        drop(l.0);
    });
}
impl Drop for Coder {
    fn drop(&mut self) {
        // ended in the middle, the encoder of NVIDIA still has threads at work inside it, and they bring DarkHub down with it
        for _ in 0..3 {
            if self.drained || self.finish(&mut std::io::sink()).is_err() {
                break;
            }
        }
        if !self.drained {
            // a card that does not answer: a little memory is lost, not DarkHub
            std::mem::forget(self.t.clone());
            return;
        }
        // SAFETY: an encoder that is only dropped may keep its place on the card
        unsafe {
            let _ = self.t.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Ok(s) = self.t.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
        }
        keep(self.t.clone());
    }
}

/// A texture for `Coder::give`.
pub fn picture(w: u32, h: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_NV12, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, CPUAccessFlags: 0, MiscFlags: 0 }
}
