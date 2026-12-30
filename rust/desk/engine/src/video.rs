//! A video that repeats for ever, without sound: decoded by the card when it can, by the processor when not.
use crate::R;
use crate::draw::{Gpu, Program};
use desk_model::rules::{UNIFORM, fill};
use std::collections::VecDeque;
use std::path::Path;
use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::*;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Frames decoded before their time: they hide the jump back to the beginning.
const AHEAD: usize = 3;

pub struct Video {
    reader: IMFSourceReader,
    next: VecDeque<(f64, IMFSample)>,
    /// Seconds of all the times it already played.
    past: f64,
    /// Seconds of the last frame read, in this time, and how long a frame stays.
    last: f64,
    frame: f64,
    /// Width and height that are seen: the decoder makes the ones that fit its blocks.
    pub size: [u32; 2],
    full: [u32; 2],
    planes: Option<([ID3D11ShaderResourceView; 2], [ID3D11Texture2D; 2])>,
    program: Program,
    numbers: [f32; UNIFORM],
}
impl Video {
    pub fn open(g: &Gpu, file: &Path, smooth: bool) -> R<Self> {
        for d in [windows::core::w!("mfplat.dll"), windows::core::w!("mfreadwrite.dll")] {
            unsafe { LoadLibraryExW(d, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(|_| "this Windows has no Media Feature Pack")?;
        }
        // the card first; what it refuses may still be decoded by the processor
        if g.video && let Ok(v) = Self::with(g, file, smooth, true) {
            return Ok(v);
        }
        Self::with(g, file, smooth, false)
    }
    fn with(g: &Gpu, file: &Path, smooth: bool, card: bool) -> R<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            let mut a = None;
            MFCreateAttributes(&mut a, 3)?;
            let a = a.ok_or("no attributes")?;
            if card {
                let (mut token, mut m) = (0, None);
                MFCreateDXGIDeviceManager(&mut token, &mut m)?;
                let m = m.ok_or("no manager")?;
                m.ResetDevice(&g.d, token)?;
                a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &m)?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                a.SetUINT32(&MF_LOW_LATENCY, 1)?;
            }
            let reader = MFCreateSourceReaderFromURL(&HSTRING::from(file), &a)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            let want = MFCreateMediaType()?;
            want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            reader.SetCurrentMediaType(VIDEO, None, &want)?;
            let mut v = Self { reader, next: VecDeque::new(), past: 0.0, last: 0.0, frame: 1.0 / 30.0, size: [0; 2], full: [0; 2], planes: None, program: Program::new(g, SHADER)?, numbers: [0.0; UNIFORM] };
            v.numbers[6] = f32::from(u8::from(smooth));
            v.shape()?;
            v.read()?;
            v.show(g, 0.0)?;
            Ok(v)
        }
    }
    /// How the frames are, now that the decoder said it.
    fn shape(&mut self) -> R<()> {
        unsafe {
            let t = self.reader.GetCurrentMediaType(VIDEO)?;
            let two = |k: &GUID| t.GetUINT64(k).ok().map(|v| [(v >> 32) as u32, v as u32]);
            self.full = two(&MF_MT_FRAME_SIZE).filter(|s| s[0] > 0 && s[1] > 0 && s[0] <= 8192 && s[1] <= 8192).ok_or("a video without a size")?;
            if let Some([n, d]) = two(&MF_MT_FRAME_RATE).filter(|f| f[0] > 0 && f[1] > 0) {
                self.frame = f64::from(d) / f64::from(n);
            }
            let mut seen = MFVideoArea::default();
            let b = std::slice::from_raw_parts_mut((&raw mut seen).cast::<u8>(), size_of::<MFVideoArea>());
            self.size = match t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, b, None) {
                Ok(()) if seen.Area.cx > 0 && seen.Area.cy > 0 => [(seen.Area.cx as u32).min(self.full[0]), (seen.Area.cy as u32).min(self.full[1])],
                _ => self.full,
            };
            let hd = t.GetUINT32(&MF_MT_YUV_MATRIX).map_or(self.size[1] >= 720, |m| m != MFVideoTransferMatrix_BT601.0 as u32);
            let whole = t.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).is_ok_and(|r| r == MFNominalRange_0_255.0 as u32);
            self.numbers[8..12].copy_from_slice(&if hd { [1.5748, 0.1873, 0.4681, 1.8556] } else { [1.402, 0.3441, 0.7141, 1.772] });
            self.numbers[12..15].copy_from_slice(&if whole { [0.0, 1.0, 1.0] } else { [16.0 / 255.0, 255.0 / 219.0, 255.0 / 224.0] });
        }
        Ok(())
    }
    /// One more frame, from the beginning after the last one.
    fn read(&mut self) -> R<()> {
        let mut starts = 0;
        for _ in 0..200 {
            let (mut flags, mut at, mut s) = (0, 0, None);
            unsafe { self.reader.ReadSample(VIDEO, 0, None, Some(&mut flags), Some(&mut at), Some(&mut s))? };
            let has = |f: MF_SOURCE_READER_FLAG| flags & f.0 as u32 != 0;
            if has(MF_SOURCE_READERF_ERROR) {
                return Err("the video broke".into());
            }
            if has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
                self.shape()?;
                self.planes = None;
            }
            if let Some(s) = s {
                self.last = at as f64 / 1e7;
                self.next.push_back((self.past + self.last, s));
                return Ok(());
            }
            if has(MF_SOURCE_READERF_ENDOFSTREAM) {
                starts += 1;
                if starts > 1 {
                    return Err("the video has no pictures".into());
                }
                self.past += self.last + self.frame;
                let zero: windows::Win32::System::Com::StructuredStorage::PROPVARIANT = 0i64.into();
                unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &zero)? };
            }
        }
        Err("the video has no pictures".into())
    }
    /// Gets the frame of this moment ready. False: it is still the same one.
    pub fn show(&mut self, g: &Gpu, now: f64) -> R<bool> {
        // after a pause it goes on from where it was, and does not run after the time that passed
        if self.next.front().is_some_and(|f| now - f.0 > 1.0) {
            self.past += now - self.next[0].0;
            let first = self.next[0].0;
            self.next.iter_mut().for_each(|f| f.0 += now - first);
        }
        let mut due = None;
        while self.next.front().is_some_and(|f| f.0 <= now) {
            due = self.next.pop_front();
        }
        while self.next.len() < AHEAD {
            self.read()?;
        }
        if let Some((_, s)) = &due {
            self.take(g, s)?;
        }
        Ok(due.is_some())
    }
    fn take(&mut self, g: &Gpu, s: &IMFSample) -> R<()> {
        unsafe {
            let b = s.GetBufferByIndex(0)?;
            if let Ok(d) = b.cast::<IMFDXGIBuffer>() {
                let mut t = None;
                d.GetResource(&ID3D11Texture2D::IID, &mut t as *mut _ as *mut _)?;
                let t: ID3D11Texture2D = t.ok_or("no texture")?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                t.GetDesc(&mut desc);
                self.full = [desc.Width, desc.Height];
                if self.planes.is_none() {
                    let to = g.texture(self.full, DXGI_FORMAT_NV12, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE, Default::default())?;
                    self.planes = Some(([see(g, &to, DXGI_FORMAT_R8_UNORM)?, see(g, &to, DXGI_FORMAT_R8G8_UNORM)?], [to.clone(), to]));
                }
                let (_, [to, _]) = self.planes.as_ref().expect("just made");
                g.c.CopySubresourceRegion(to, 0, 0, 0, 0, &t, d.GetSubresourceIndex()?, None);
                return Ok(());
            }
            let [w, h] = self.full;
            if self.planes.is_none() {
                let make = |size, f| -> R<_> {
                    let t = g.texture(size, f, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE, Default::default())?;
                    Ok((see(g, &t, f)?, t))
                };
                let (y, c) = (make([w, h], DXGI_FORMAT_R8_UNORM)?, make([w.div_ceil(2), h.div_ceil(2)], DXGI_FORMAT_R8G8_UNORM)?);
                self.planes = Some(([y.0, c.0], [y.1, c.1]));
            }
            let (_, [y, c]) = self.planes.as_ref().expect("just made");
            let put = |at: *const u8, pitch: usize| {
                g.c.UpdateSubresource(y, 0, None, at.cast(), pitch as u32, 0);
                g.c.UpdateSubresource(c, 0, None, at.add(pitch * h as usize).cast(), pitch as u32, 0);
            };
            if let Ok(two) = b.cast::<IMF2DBuffer>() {
                let (mut at, mut pitch) = (std::ptr::null_mut(), 0);
                two.Lock2D(&mut at, &mut pitch)?;
                if pitch > 0 {
                    put(at, pitch as usize);
                }
                two.Unlock2D()?;
            } else {
                let (mut at, mut n) = (std::ptr::null_mut(), 0);
                b.Lock(&mut at, None, Some(&mut n))?;
                let enough = n as usize >= (w * h) as usize * 3 / 2;
                if enough {
                    put(at, w as usize);
                }
                b.Unlock()?;
                if !enough {
                    return Err("a frame came cut".into());
                }
            }
            Ok(())
        }
    }
    /// The frame that is ready, over all of `to`.
    pub fn draw(&mut self, g: &Gpu, to: &ID3D11RenderTargetView, size: [u32; 2]) {
        let Some((views, _)) = &self.planes else { return };
        let [w, h] = fill(self.size, size);
        let part = |n: usize| self.size[n] as f32 / self.full[n] as f32;
        self.numbers[..6].copy_from_slice(&[w * part(0), h * part(1), (1.0 - w) / 2.0 * part(0), (1.0 - h) / 2.0 * part(1), size[0] as f32, size[1] as f32]);
        unsafe { g.c.PSSetShaderResources(0, Some(&[Some(views[0].clone()), Some(views[1].clone())])) };
        self.program.draw(g, to, size, &self.numbers);
        unsafe { g.c.PSSetShaderResources(0, Some(&[None, None])) };
    }
}
fn see(g: &Gpu, t: &ID3D11Texture2D, format: DXGI_FORMAT) -> R<ID3D11ShaderResourceView> {
    let mut v = None;
    let desc = D3D11_SHADER_RESOURCE_VIEW_DESC { Format: format, ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D, Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 } } };
    unsafe { g.d.CreateShaderResourceView(t, Some(&desc), Some(&mut v))? };
    Ok(v.ok_or("no view")?)
}

/// Brightness and colour to red, green and blue. `smooth`: a dark drawing that went through a video of 8 bits comes back in
/// steps; where the points around are nearly the same the mean of them is taken, and a noise of half a step hides the rest.
const SHADER: &str = r"
Texture2D<float> Y : register(t0);
Texture2D<float2> C : register(t1);
cbuffer Numbers : register(b0) { float2 part; float2 from; float2 size; float smooth; float pad; float4 k; float4 range; float4 rest[2]; }
float4 vs(uint i : SV_VertexID) : SV_Position { return float4(float(int(i & 1) * 4 - 1), float(int(i >> 1) * 4 - 1), 0, 1); }
SamplerState S; // none is given: the one of Direct3D, smooth and clamped
float hash(float2 p) { return frac(sin(dot(p, float2(12.9898, 78.233))) * 43758.5453); }
float3 at(float2 uv) {
    float y = (Y.SampleLevel(S, uv, 0) - range.x) * range.y;
    float2 c = (C.SampleLevel(S, uv, 0) - 128.0 / 255.0) * range.z;
    return float3(y + k.x * c.y, y - k.y * c.x - k.z * c.y, y + k.w * c.x);
}
float4 fs(float4 p : SV_Position) : SV_Target {
    float2 uv = from + p.xy / size * part;
    float3 c = at(uv);
    if (smooth > 0.5) {
        float n = hash(floor(p.xy));
        float2 d; sincos(n * 6.2831853, d.y, d.x);
        d *= (4.0 + 14.0 * frac(n * 57.31)) / size * part;
        float2 e = float2(-d.y, d.x);
        float3 a = at(uv + d), b = at(uv - d), f = at(uv + e), g = at(uv - e);
        float3 far = max(max(abs(a - c), abs(b - c)), max(abs(f - c), abs(g - c)));
        c = lerp(c, (a + b + f + g) / 4.0, step(far, 2.6 / 255.0));
        c += (hash(floor(p.xy) + 7.0) - 0.5) / 255.0;
    }
    return float4(c, 1);
}
";
