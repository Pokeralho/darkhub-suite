//! Grabs a monitor with as little as possible taken from a game. Windows 11 has a way made for it (`Graph`), which only gives the pictures
//! that are asked for; the desktop duplication (`Screen`) makes Windows copy every frame of the game, and is for where the first cannot
//! be. The card turns the picture into the colours and the size of the video and encodes it (`coder`); only a card that cannot
//! brings the picture to the memory of the PC, for an encoder of ffmpeg.
use crate::capture::{self, Plan, Source};
use crate::coder::{self, Coder};
use crate::{R, Say, say};
use std::fs::File;
use std::io::Write;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, HMODULE, LPARAM, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Graphics::Capture::{Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::core::{BOOL, Interface, PCSTR, s};

type W<T> = windows::core::Result<T>;

const SHADER: &str = "
cbuffer C : register(b0) { float2 whole; float2 part; float4 at; };
Texture2D<float4> screen : register(t0); Texture2D<float4> mouse : register(t1); SamplerState smooth_ : register(s0);
struct V { float4 p : SV_Position; float2 u : TEXCOORD; };
V vs(uint i : SV_VertexID) { V o; o.u = float2((i << 1) & 2, i & 2); o.p = float4(o.u * float2(2, -2) + float2(-1, 1), 0, 1); return o; }
float3 see(float2 u) {
  float2 p = u * part; float3 c = screen.SampleLevel(smooth_, p / whole, 0).rgb; float2 q = p - at.xy;
  if (at.z > 0 && all(q >= 0) && all(q < at.zw)) { float4 k = mouse.Load(int3(q, 0)); c = saturate(k.rgb + c * k.a); }
  return c;
}
static const float3 Y = float3(0.2126, 0.7152, 0.0722);
float luma(V v) : SV_Target { return (16 + 219 * dot(see(v.u), Y)) / 255; }
float2 chroma(V v) : SV_Target { float3 c = see(v.u); float y = dot(c, Y); return (128 + 224 * float2((c.b - y) / 1.8556, (c.r - y) / 1.5748)) / 255; }
";

fn compile(name: PCSTR, kind: PCSTR) -> W<Vec<u8>> {
    let mut b = None;
    // SAFETY: the text is ours, and the result is copied while it lives
    unsafe {
        D3DCompile(SHADER.as_ptr().cast(), SHADER.len(), None, None, None, name, kind, 0, 0, &mut b, None)?;
        let b = b.expect("it did not fail");
        Ok(std::slice::from_raw_parts(b.GetBufferPointer().cast(), b.GetBufferSize()).to_vec())
    }
}

/// The mouse as the shader wants it: what is added, and by how much the picture behind is multiplied before (-1 turns it around).
fn pointer(kind: u32, (w, h, pitch): (u32, u32, u32), b: &[u8]) -> (u32, u32, Vec<[f32; 4]>) {
    let (w, h, pitch) = (w as usize, h as usize, pitch as usize);
    let get = |n: usize| b.get(n).copied().unwrap_or(0);
    let mono = kind == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 as u32;
    let h = if mono { h / 2 } else { h };
    let dots = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| {
        if mono {
            let bit = |y: usize| get(y * pitch + x / 8) >> (7 - x % 8) & 1 == 1;
            return match (bit(y), bit(y + h)) {
                (false, white) => [f32::from(u8::from(white)); 3].into_iter().chain([0.0]).collect::<Vec<_>>().try_into().expect("four"),
                (true, false) => [0.0, 0.0, 0.0, 1.0],
                (true, true) => [1.0, 1.0, 1.0, -1.0],
            };
        }
        let n = y * pitch + x * 4;
        let [b, g, r, a] = [0, 1, 2, 3].map(|k| f32::from(get(n + k)) / 255.0);
        match kind == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 as u32 {
            false => [r * a, g * a, b * a, 1.0 - a],
            true if a < 0.5 => [r, g, b, 0.0],
            true => [r, g, b, 1.0 - 2.0 * r.max(g).max(b)],
        }
    }).collect();
    (w as u32, h as u32, dots)
}

/// Draws the picture of the screen as one of the video.
struct Press {
    d: ID3D11Device,
    c: ID3D11DeviceContext,
    /// Light, and colour at half the size.
    planes: [Plane; 2],
    to: To,
    numbers: ID3D11Buffer,
    mouse: Option<(ID3D11ShaderResourceView, [f32; 2])>,
}
struct Plane {
    shader: ID3D11PixelShader,
    size: (u32, u32),
    view: ID3D11RenderTargetView,
}
enum To {
    /// For the encoder of the card.
    Card(ID3D11Texture2D),
    /// To be read by the processor: on the card, here, and the bytes of a line.
    Memory([(ID3D11Texture2D, ID3D11Texture2D, usize); 2]),
}
fn texture(d: &ID3D11Device, (w, h): (u32, u32), format: DXGI_FORMAT, usage: D3D11_USAGE, bind: u32, cpu: u32, first: Option<&D3D11_SUBRESOURCE_DATA>) -> W<ID3D11Texture2D> {
    let t = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: usage, BindFlags: bind, CPUAccessFlags: cpu, MiscFlags: 0 };
    let mut o = None;
    // SAFETY: `first`, when there is one, points to as much as the size says
    unsafe { d.CreateTexture2D(&t, first.map(|f| f as *const _), Some(&mut o))? };
    Ok(o.expect("it did not fail"))
}
impl Press {
    fn new(card: &IDXGIAdapter1, (w, h): (u32, u32), memory: bool) -> W<Self> {
        let (mut d, mut c) = (None, None);
        // SAFETY: calls to Direct3D with memory of ours that lives through them
        unsafe {
            let flags = if memory { D3D11_CREATE_DEVICE_BGRA_SUPPORT } else { D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT };
            D3D11CreateDevice(card, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut d), None, Some(&mut c))?;
            let (d, c) = (d.expect("it did not fail"), c.expect("it did not fail"));
            _ = c.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true); // encoders have threads of their own
            // a tenth of a millisecond each time: with the card full of a game, waiting behind it would lose pictures
            _ = d.cast::<IDXGIDevice>()?.SetGPUThreadPriority(7);
            let kinds = [(s!("luma"), (w, h), DXGI_FORMAT_R8_UNORM, 1), (s!("chroma"), (w / 2, h / 2), DXGI_FORMAT_R8G8_UNORM, 2)];
            let plane = |(name, size, format, _): (PCSTR, (u32, u32), DXGI_FORMAT, usize), t: &ID3D11Texture2D| {
                let (mut shader, mut view) = (None, None);
                d.CreatePixelShader(&compile(name, s!("ps_5_0"))?, None, Some(&mut shader))?;
                let v = D3D11_RENDER_TARGET_VIEW_DESC { Format: format, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, ..Default::default() };
                d.CreateRenderTargetView(t, Some(&v), Some(&mut view))?;
                W::Ok(Plane { shader: shader.expect("it did not fail"), size, view: view.expect("it did not fail") })
            };
            let (to, planes) = if memory {
                let pair = |(_, size, format, each): (PCSTR, (u32, u32), DXGI_FORMAT, usize)| {
                    let on_card = texture(&d, size, format, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0 as u32, 0, None)?;
                    W::Ok((on_card, texture(&d, size, format, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, None)?, size.0 as usize * each))
                };
                let t = [pair(kinds[0])?, pair(kinds[1])?];
                let p = [plane(kinds[0], &t[0].0)?, plane(kinds[1], &t[1].0)?];
                (To::Memory(t), p)
            } else {
                let mut t = None;
                d.CreateTexture2D(&coder::picture(w, h), None, Some(&mut t))?;
                let t = t.expect("it did not fail");
                let p = [plane(kinds[0], &t)?, plane(kinds[1], &t)?];
                (To::Card(t), p)
            };
            let (mut vs, mut smooth, mut numbers) = (None, None, None);
            d.CreateVertexShader(&compile(s!("vs"), s!("vs_5_0"))?, None, Some(&mut vs))?;
            let edge = D3D11_TEXTURE_ADDRESS_CLAMP;
            d.CreateSamplerState(&D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: edge, AddressV: edge, AddressW: edge, MaxLOD: f32::MAX, ..Default::default() }, Some(&mut smooth))?;
            d.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: 32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(&mut numbers))?;
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(vs.as_ref(), None);
            c.PSSetSamplers(0, Some(&[smooth]));
            c.PSSetConstantBuffers(0, Some(std::slice::from_ref(&numbers)));
            Ok(Self { d, c, planes, to, numbers: numbers.expect("it did not fail"), mouse: None })
        }
    }
    fn shape(&self, i: &DXGI_OUTDUPL_POINTER_SHAPE_INFO, b: &[u8]) -> W<(ID3D11ShaderResourceView, [f32; 2])> {
        let (w, h, dots) = pointer(i.Type, (i.Width, i.Height, i.Pitch), b);
        let first = D3D11_SUBRESOURCE_DATA { pSysMem: dots.as_ptr().cast(), SysMemPitch: w * 16, SysMemSlicePitch: 0 };
        let t = texture(&self.d, (w, h), DXGI_FORMAT_R32G32B32A32_FLOAT, D3D11_USAGE_IMMUTABLE, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, Some(&first))?;
        Ok((self.view(&t)?, [w as f32, h as f32]))
    }
    fn view(&self, t: &ID3D11Texture2D) -> W<ID3D11ShaderResourceView> {
        let mut v = None;
        // SAFETY: a texture of this device
        unsafe { self.d.CreateShaderResourceView(t, None, Some(&mut v))? };
        Ok(v.expect("it did not fail"))
    }
    /// `part`: how much of the picture is used, from the corner. `mouse`: where it is, when it can be seen.
    fn draw(&self, picture: &ID3D11Texture2D, part: (u32, u32), mouse: Option<(i32, i32)>) -> W<()> {
        let mut t = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: calls to Direct3D with memory of ours that lives through them
        unsafe {
            picture.GetDesc(&mut t);
            let shape = self.mouse.as_ref().filter(|_| mouse.is_some());
            let ((x, y), [w, h]) = (mouse.unwrap_or_default(), shape.map_or([0.0; 2], |s| s.1));
            let n = [t.Width as f32, t.Height as f32, part.0 as f32, part.1 as f32, x as f32, y as f32, w, h];
            self.c.UpdateSubresource(&self.numbers, 0, None, n.as_ptr().cast(), 0, 0);
            self.c.PSSetShaderResources(0, Some(&[Some(self.view(picture)?), shape.map(|s| s.0.clone())]));
            for p in &self.planes {
                self.c.OMSetRenderTargets(Some(&[Some(p.view.clone())]), None);
                self.c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: p.size.0 as f32, Height: p.size.1 as f32, MaxDepth: 1.0, ..Default::default() }]));
                self.c.PSSetShader(&p.shader, None);
                self.c.Draw(3, 0);
            }
            self.c.OMSetRenderTargets(None, None);
            if let To::Memory(l) = &self.to {
                for (on_card, here, _) in l {
                    self.c.CopyResource(here, on_card);
                }
            }
            // the picture belongs to Windows: nothing here may go on holding it
            self.c.PSSetShaderResources(0, Some(&[None, None]));
            self.c.Flush();
        }
        Ok(())
    }
    /// What was drawn last, as NV12.
    fn read(&self, to: &mut Vec<u8>) -> W<()> {
        to.clear();
        let To::Memory(l) = &self.to else { return Ok(()) };
        for ((_, here, line), p) in l.iter().zip(&self.planes) {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            // SAFETY: between `Map` and `Unmap` there are `RowPitch` bytes for each line, and a line is not longer than that
            unsafe {
                self.c.Map(here, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
                for y in 0..p.size.1 as usize {
                    to.extend_from_slice(std::slice::from_raw_parts(m.pData.cast::<u8>().add(y * m.RowPitch as usize), *line));
                }
                self.c.Unmap(here, 0);
            }
        }
        Ok(())
    }
}

/// `Windows.Graphics.Capture` of a monitor.
struct Graph {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    began: Instant,
    seen: bool,
}
impl Graph {
    fn new(d: &ID3D11Device, out: &IDXGIOutput, fps: u32) -> W<Self> {
        use windows::Graphics::DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat};
        use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
        use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
        use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
        // SAFETY: calls to Windows with objects that live here; the thread is only of this work, and stays as it was made
        unsafe {
            _ = RoInitialize(RO_INIT_MULTITHREADED);
            let item: GraphicsCaptureItem = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(out.GetDesc()?.Monitor)?;
            let device: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&d.cast::<IDXGIDevice>()?)?.cast()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, item.Size()?)?;
            let session = pool.CreateCaptureSession(&item)?;
            // Windows 10 cannot: a yellow line would stay around the screen
            session.SetIsBorderRequired(false)?;
            // half a picture of the video: Windows only gives one when the screen changes, and with more the movement would jump. Before the
            // update 24H2 it does not exist
            _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { Duration: 5_000_000 / i64::from(fps) });
            session.StartCapture()?;
            Ok(Self { pool, session, began: Instant::now(), seen: false })
        }
    }
    /// Draws the last picture, which already has the mouse. `false`: nothing changed.
    fn next(&mut self, p: &Press, part: (u32, u32)) -> R<bool> {
        use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
        let bad = |e: windows::core::Error| format!("graphics capture: {}", e.message());
        // one each time, not the newest: two may come together and then none, and the movement would jump
        let Some(f) = waiting(&self.pool).map_err(bad)? else { return Ok(false) };
        let size = f.ContentSize().map_err(bad)?;
        if (size.Width as u32 & !1, size.Height as u32 & !1) != part {
            return Err(say!("O tamanho da tela mudou.", "The size of the screen changed."));
        }
        // SAFETY: the texture is alive while `f` is
        let t: ID3D11Texture2D = unsafe { f.Surface().and_then(|s| s.cast::<IDirect3DDxgiInterfaceAccess>()).and_then(|s| s.GetInterface()) }.map_err(bad)?;
        p.draw(&t, part, None).map_err(bad)?;
        self.seen = true;
        Ok(true)
    }
}
/// The next picture, if there is one. An empty hand is not an error; a pool that ended is.
fn waiting(p: &Direct3D11CaptureFramePool) -> W<Option<Direct3D11CaptureFrame>> {
    match p.TryGetNextFrame() {
        Ok(f) => Ok(Some(f)),
        Err(e) if e.code().is_ok() => Ok(None),
        Err(e) => Err(e),
    }
}
impl Drop for Graph {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// The desktop duplication of a monitor.
struct Screen {
    out: IDXGIOutput,
    dup: Option<IDXGIOutputDuplication>,
    /// The picture of Windows is with us.
    held: bool,
    /// There was a picture since it began.
    seen: bool,
    /// Since when Windows does not give any, and the last time that it was asked.
    lost: Option<Instant>,
    asked: Instant,
    mouse: Option<(i32, i32)>,
    /// Pictures, without the ones in which only the mouse moved.
    pictures: u32,
}
impl Screen {
    fn new(d: &ID3D11Device, out: IDXGIOutput) -> W<Self> {
        // SAFETY: a question to DXGI
        let turn = unsafe { out.GetDesc()? }.Rotation;
        if ![DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED].contains(&turn) {
            return Err(DXGI_ERROR_UNSUPPORTED.into()); // it would come lying down
        }
        let mut s = Self { out, dup: None, held: false, seen: false, lost: None, asked: Instant::now(), mouse: None, pictures: 0 };
        s.ask(d)?;
        Ok(s)
    }
    fn ask(&mut self, d: &ID3D11Device) -> W<()> {
        self.asked = Instant::now();
        // SAFETY: calls to DXGI with objects that live here
        unsafe {
            let new = self.out.cast::<IDXGIOutput5>().and_then(|o| o.DuplicateOutput1(d, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM]));
            self.dup = Some(match new {
                Ok(d) => d,
                Err(_) => self.out.cast::<IDXGIOutput1>()?.DuplicateOutput(d)?,
            });
        }
        (self.held, self.seen) = (false, false);
        Ok(())
    }
    /// Draws what changed. `false`: nothing did.
    fn next(&mut self, p: &mut Press, part: (u32, u32), patience: Duration) -> R<bool> {
        let bad = |e: windows::core::Error| format!("desktop duplication: {}", e.message()).into();
        let Some(dup) = self.dup.clone() else {
            if self.asked.elapsed() > Duration::from_millis(100) && let Err(e) = self.ask(&p.d) && self.lost.is_some_and(|t| t.elapsed() > LOST) {
                return Err(bad(e));
            }
            return Ok(false);
        };
        let r = self.take(&dup, p, part, patience);
        match r {
            Ok(Some(size)) if (size.0 & !1, size.1 & !1) != part => Err(say!("O tamanho da tela mudou.", "The size of the screen changed.")),
            Ok(Some(_)) => {
                self.lost = None;
                Ok(true)
            }
            Ok(None) => Ok(false),
            // a game going in or out of full screen, another resolution or the question of an administrator
            Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST || e.code() == DXGI_ERROR_INVALID_CALL => {
                (self.dup, self.held) = (None, false);
                if self.lost.get_or_insert_with(Instant::now).elapsed() > LOST {
                    return Err(bad(e));
                }
                Ok(false)
            }
            Err(e) => Err(bad(e)),
        }
    }
    fn take(&mut self, dup: &IDXGIOutputDuplication, p: &mut Press, part: (u32, u32), patience: Duration) -> W<Option<(u32, u32)>> {
        let (mut i, mut picture) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
        // SAFETY: calls to DXGI; the buffer has the size that is told
        unsafe {
            // only now: from here to the next line Windows copies what changed
            if std::mem::take(&mut self.held) {
                dup.ReleaseFrame()?;
            }
            match dup.AcquireNextFrame(patience.as_millis() as u32, &mut i, &mut picture) {
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
                r => r?,
            }
            self.held = true;
            if i.PointerShapeBufferSize > 0 {
                let mut b = vec![0u8; i.PointerShapeBufferSize as usize];
                let (mut n, mut shape) = (0, DXGI_OUTDUPL_POINTER_SHAPE_INFO::default());
                dup.GetFramePointerShape(b.len() as u32, b.as_mut_ptr().cast(), &mut n, &mut shape)?;
                // without its drawing the video goes on without the mouse
                p.mouse = p.shape(&shape, &b).ok();
            }
            if i.LastMouseUpdateTime != 0 {
                self.mouse = i.PointerPosition.Visible.as_bool().then_some((i.PointerPosition.Position.x, i.PointerPosition.Position.y));
            }
            self.seen |= i.LastPresentTime != 0;
            self.pictures += u32::from(i.LastPresentTime != 0);
            let Some(t) = picture.filter(|_| self.seen) else { return Ok(None) };
            let t: ID3D11Texture2D = t.cast()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            t.GetDesc(&mut d);
            if (d.Width & !1, d.Height & !1) == part {
                p.draw(&t, part, self.mouse)?;
            }
            Ok(Some((d.Width, d.Height)))
        }
    }
}
/// How long Windows may take to give the screen back before the capture begins again from nothing.
const LOST: Duration = Duration::from_secs(3);

enum Eye {
    Graph(Graph, IDXGIOutput),
    Screen(Screen),
    /// White for a tenth of every second, and noise that moves: for the tests.
    #[cfg(test)]
    Painted(ID3D11Texture2D, bool),
}

/// The thread that gives pictures to an ffmpeg, through a pipe with a name that nobody can guess.
pub struct Feed {
    pub pipe: String,
    /// The number of the first picture: it is of the moment `first / fps`.
    pub first: u64,
    pub stop: Arc<AtomicBool>,
    /// How many different ones Windows gave: a screen that stopped gives none.
    pub pictures: Arc<AtomicU32>,
    thread: JoinHandle<R<()>>,
}
impl Feed {
    /// `zero`: as in `Plan::args`.
    pub fn start(plan: &Plan, zero: i64) -> R<Self> {
        use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_OUTBOUND};
        use windows::Win32::System::Pipes::*;
        use windows::core::HSTRING;
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|e| e.to_string())?;
        let pipe = format!(r"\\.\pipe\darkhub-{}", id.map(|b| format!("{b:02x}")).concat());
        // SAFETY: the handle is new, and `File` closes it. Others can only read it, once, and not from another PC
        let out = unsafe {
            let h = CreateNamedPipeW(&HSTRING::from(&pipe), PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1, 1 << 20, 0, 0, None);
            if h.is_invalid() {
                return Err(std::io::Error::last_os_error().into());
            }
            File::from_raw_handle(h.0)
        };
        let (began, stop, plan) = (Instant::now(), Arc::new(AtomicBool::new(false)), plan.clone());
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as i64) - zero;
        let fps = u64::from(plan.fps);
        let first = (now.max(0) as u64 * fps).div_ceil(1_000_000);
        let when = move |n: u64| began + Duration::from_micros(((first + n) * 1_000_000 / fps).saturating_sub(now.max(0) as u64));
        let pictures = Arc::<AtomicU32>::default();
        let (s, n) = (stop.clone(), pictures.clone());
        let thread = std::thread::spawn(move || feed(&plan, first, out, &s, &n, when));
        Ok(Self { pipe, first, stop, pictures, thread })
    }
    /// After its ffmpeg ended.
    pub fn end(self) -> R<()> {
        // an encoder that is only late has said so by then
        self.wait(Duration::from_secs(9)).unwrap_or_else(|| {
            capture::CODER_OFF.store(true, Relaxed);
            Err("the driver of the graphics card did not answer".to_string().into())
        })
    }
    /// `None`: a driver has it and does not give it back. It stays there, alone, and the next capture goes another way.
    fn wait(self, patience: Duration) -> Option<R<()>> {
        self.stop.store(true, Relaxed);
        let _ = File::open(&self.pipe); // it may be waiting for an ffmpeg that never came
        let t = Instant::now();
        while !self.thread.is_finished() {
            if t.elapsed() > patience {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Some(self.thread.join().unwrap_or_else(|_| Err("the capture died".to_string().into())))
    }
}

type Opened = (IDXGIAdapter1, Press, Option<Coder>);
fn open(plan: &Plan, card: u32) -> W<Opened> {
    // SAFETY: only questions to DXGI
    let (a, luid) = unsafe {
        let a = CreateDXGIFactory1::<IDXGIFactory1>()?.EnumAdapters1(card)?;
        let luid = a.GetDesc1()?.AdapterLuid;
        (a, luid)
    };
    let p = Press::new(&a, plan.out(), !plan.way.card)?;
    let c = plan.way.card.then(|| Coder::new(&p.d, luid, plan.out(), plan.fps, plan.rate(), plan.way.hevc())).transpose()?;
    Ok((a, p, c))
}
/// Does the encoder of the card make a video of this size here? Tried with nothing on the picture.
pub fn works(plan: &Plan, card: u32) -> bool {
    let (tell, heard) = std::sync::mpsc::channel();
    let plan = plan.clone();
    // a driver that never answers does not hold DarkHub
    std::thread::spawn(move || {
        let go = || -> W<bool> {
            let (_, p, c) = open(&plan, card)?;
            let (To::Card(t), Some(mut c)) = (&p.to, c) else { return Ok(false) };
            let mut all = vec![];
            for n in 0..u64::from(plan.fps) / 6 {
                _ = c.give(t, n, &mut all)?;
            }
            _ = c.finish(&mut all)?;
            Ok(all.starts_with(&[0, 0, 0, 1]) || all.starts_with(&[0, 0, 1]))
        };
        let _ = tell.send(go().unwrap_or(false));
    });
    heard.recv_timeout(Duration::from_secs(10)).unwrap_or(false)
}

/// What a capture that could not keep up says.
pub fn slow() -> Say {
    say!("O PC não deu conta de gravar nesta qualidade.", "The PC could not keep up with this quality.")
}
/// Is the video falling behind what it shows? A disk that stopped for a moment is made up for; an encoder that is always slower than the
/// video would be a minute late after some minutes, with the sound already gone.
#[derive(Default)]
struct Pace(Option<(Instant, Duration)>);
impl Pace {
    fn lost(&mut self, now: Instant, late: Duration) -> bool {
        match self.0 {
            _ if late < Duration::from_secs(3) => self.0 = None,
            Some((t, was)) if now - t >= Duration::from_secs(2) => {
                self.0 = Some((now, late));
                return late >= was;
            }
            Some(_) => {}
            None => self.0 = Some((now, late)),
        }
        false
    }
}
/// An encoder that worked for a while and then failed may only have lost the card: the PC slept or the driver began again.
fn is_broken(worked: Duration) -> bool {
    worked < Duration::from_secs(60)
}
/// In the list of now: `GetMonitorInfoW` also answers for a number that was of another monitor.
fn is_there(m: HMONITOR) -> bool {
    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        // SAFETY: `l` is the pair below, which lives through the call. Finding it ends the list
        unsafe {
            let p = &mut *(l.0 as *mut (HMONITOR, bool));
            p.1 |= p.0 == h;
            (!p.1).into()
        }
    }
    let mut p = (m, false);
    // SAFETY: as above
    unsafe { _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut p as isize)) };
    p.1
}

#[cfg_attr(not(test), allow(unused_variables))] // `first`: the drawing of a test shows its moment
fn feed(plan: &Plan, first: u64, mut out: File, stop: &AtomicBool, pictures: &AtomicU32, when: impl Fn(u64) -> Instant) -> R<()> {
    use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
    let part = (plan.w, plan.h);
    let words = |e: windows::core::Error| format!("Direct3D: {}", e.message());
    let began = Instant::now();
    let tired = |e: windows::core::Error| {
        capture::CODER_OFF.fetch_or(is_broken(began.elapsed()), Relaxed);
        format!("encoder: {}", e.message())
    };
    let monitor;
    let (mut press, mut code, mut eye) = match plan.source {
        Source::Card { card, out: n, dup } => {
            // SAFETY: it changes only this thread; Windows asks for it to give pictures of a screen with HDR
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            let (a, p, c) = open(plan, card).map_err(words)?;
            // SAFETY: a question to DXGI
            let out = unsafe { a.EnumOutputs(n) }.map_err(words)?;
            // SAFETY: as above
            monitor = Some(unsafe { out.GetDesc() }.map_err(words)?.Monitor);
            let graph = if dup { None } else { Graph::new(&p.d, &out, plan.fps).ok() };
            let eye = match graph {
                Some(g) => Eye::Graph(g, out),
                None => Eye::Screen(Screen::new(&p.d, out).map_err(words)?),
            };
            (p, c, eye)
        }
        #[cfg(test)]
        Source::Drawn { card: Some(card), still, .. } => {
            monitor = None;
            let (_, p, c) = open(plan, card).map_err(words)?;
            let t = texture(&p.d, part, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, None).map_err(words)?;
            (p, c, Eye::Painted(t, still))
        }
        _ => return Err("nothing to grab".to_string().into()),
    };
    // SAFETY: the handle lives as long as `out`. An error is ffmpeg having arrived before: if not, writing says so
    unsafe { _ = windows::Win32::System::Pipes::ConnectNamedPipe(HANDLE(out.as_raw_handle()), None) };
    let half = Duration::from_micros(500_000 / u64::from(plan.fps));
    let (mut next, mut written, mut last, mut drawn, mut ready) = (0, 0, vec![], false, false);
    let (mut pace, mut asked) = (Pace::default(), Instant::now());
    while !stop.load(Relaxed) {
        // of these nobody tells: there would only be no more pictures, and the last one would stay for ever
        if asked.elapsed() > Duration::from_secs(1) {
            asked = Instant::now();
            if monitor.is_some_and(|m| !is_there(m)) {
                return Err(say!("O monitor foi desligado.", "The monitor was turned off."));
            }
            // SAFETY: a question to Direct3D
            unsafe { press.d.GetDeviceRemovedReason() }.map_err(words)?;
        }
        std::thread::sleep(when(next).saturating_duration_since(Instant::now()));
        let mut due = next;
        while when(due + 1) <= Instant::now() {
            due += 1;
        }
        // until the moment of this picture the one before is repeated, for the sound to stay with it
        // shortcut: an encoder that is always slower than the video falls behind, and then it begins again from now; only a pipe with the
        // time of each picture would let some be skipped
        let mut late = |n: u64| { let now = Instant::now(); pace.lost(now, now.saturating_duration_since(when(n))) };
        if let Some(c) = &mut code {
            let To::Card(t) = &press.to else { unreachable!("it was made for the card") };
            if c.hear(&mut out).map_err(tired)?.is_err() {
                return Ok(()); // ffmpeg ended, and says why
            }
            while ready && written < due && !stop.load(Relaxed) {
                if c.give(t, written, &mut out).map_err(tired)?.is_err() {
                    return Ok(());
                }
                written += 1;
                if late(written) {
                    return Err(slow());
                }
            }
        } else {
            // it had all this time to be drawn, so nobody waits for the card
            if std::mem::take(&mut drawn) {
                press.read(&mut last).map_err(words)?;
            }
            while ready && written < due && !stop.load(Relaxed) {
                if out.write_all(&last).is_err() {
                    return Ok(());
                }
                written += 1;
                if late(written) {
                    return Err(slow());
                }
            }
        }
        drawn = match &mut eye {
            Eye::Graph(g, o) => {
                let new = g.next(&press, part)?;
                pictures.fetch_add(u32::from(new), Relaxed);
                if !g.seen && g.began.elapsed() > LOST {
                    let o = o.clone();
                    eye = Eye::Screen(Screen::new(&press.d, o).map_err(words)?);
                }
                new
            }
            Eye::Screen(s) => {
                let was = s.pictures;
                let new = s.next(&mut press, part, half)?;
                pictures.fetch_add(s.pictures - was, Relaxed);
                new
            }
            #[cfg(test)]
            Eye::Painted(t, still) => {
                // as Windows does: of a screen that stands still there is only the first picture
                let new = !*still || !ready;
                if new {
                    paint(&press, t, part, (!*still).then_some(first + due), plan.fps);
                    press.draw(t, part, None).map_err(words)?;
                    pictures.fetch_add(1, Relaxed);
                }
                new
            }
        };
        ready |= drawn;
        next = due + 1;
    }
    if let Some(c) = &mut code {
        let _ = c.finish(&mut out).map_err(words)?;
    }
    Ok(())
}
#[cfg(test)]
fn paint(p: &Press, t: &ID3D11Texture2D, (w, h): (u32, u32), n: Option<u64>, fps: u32) {
    let white = n.is_some_and(|n| n % u64::from(fps) < u64::from(fps) / 10);
    let mut x = n.unwrap_or(1) as u32 * 7919 + 1;
    let b: Vec<u32> = (0..w * h).map(|_| {
        x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        if white { u32::MAX } else { x >> 9 & 0x3F_3F3F }
    }).collect();
    // SAFETY: as many points as the texture has
    unsafe { p.c.UpdateSubresource(t, 0, None, b.as_ptr().cast(), w * 4, 0) };
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Encoders opened and let go again and again, one ended in good order and three in the middle of the work.
    #[test]
    #[ignore = "a minute with half the processor"]
    fn an_encoder_is_let_go_in_peace() {
        let Some(t) = capture::targets().into_iter().find(|t| t.card.is_some()) else { return };
        let mut plan = capture::plan(&t, false, false, 60, 0, 1);
        (plan.w, plan.h) = (640, 360);
        if !plan.way.card {
            return;
        }
        let (end, times) = (Instant::now() + Duration::from_secs(60), AtomicU32::new(0));
        std::thread::scope(|s| {
            for _ in 0..std::thread::available_parallelism().map_or(4, |n| std::env::var("DH_BURN").ok().and_then(|v| v.parse().ok()).unwrap_or(n.get() / 2)) {
                s.spawn(|| while Instant::now() < end { std::hint::spin_loop() });
            }
            for k in 0..4 {
                let (plan, times) = (&plan, &times);
                s.spawn(move || while Instant::now() < end {
                    let Ok((_, p, Some(mut c))) = open(plan, t.card.unwrap().0) else { continue };
                    let (To::Card(to), mut all) = (&p.to, vec![]) else { unreachable!() };
                    for n in 0..4 {
                        c.give(to, n, &mut all).unwrap().unwrap();
                    }
                    if k == 0 {
                        c.finish(&mut all).unwrap().unwrap();
                    }
                    drop((c, p));
                    times.fetch_add(1, Relaxed);
                });
            }
        });
        println!("{} encoders", times.load(Relaxed));
    }
    /// An encoder that gives the pictures in another order is refused: here it is asked for, as one that ignores what it is told would do.
    #[test]
    fn pictures_in_another_order_are_refused() {
        let Some(t) = capture::targets().into_iter().find(|t| t.card.is_some()) else { return };
        let mut plan = capture::plan(&t, false, false, 60, 0, 1);
        (plan.w, plan.h) = (640, 360);
        if !plan.way.card {
            return;
        }
        // SAFETY: only questions to DXGI
        let a = unsafe { CreateDXGIFactory1::<IDXGIFactory1>().unwrap().EnumAdapters1(t.card.unwrap().0).unwrap() };
        let go = |b: u32| -> W<()> {
            let p = Press::new(&a, plan.out(), false)?;
            // SAFETY: as above
            let mut c = Coder::with(&p.d, unsafe { a.GetDesc1()? }.AdapterLuid, plan.out(), 60, plan.rate(), plan.way.hevc(), b)?;
            let To::Card(to) = &p.to else { unreachable!() };
            let t = texture(&p.d, plan.out(), DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, None)?;
            let mut all = vec![];
            for n in 0..40 {
                paint(&p, &t, plan.out(), Some(n), 60);
                p.draw(&t, plan.out(), None)?;
                _ = c.give(to, n, &mut all)?;
            }
            c.finish(&mut all).map(|_| ())
        };
        go(0).unwrap();
        match go(2) {
            Err(e) => assert_eq!(e.code(), windows::Win32::Media::MediaFoundation::MF_E_INVALID_TIMESTAMP),
            Ok(()) => println!("this card does not change the order even when it is asked to"),
        }
    }
    /// A driver that never comes back holds neither the capture nor the end of DarkHub.
    #[test]
    fn a_driver_that_never_returns() {
        let feed = |t: u64| Feed { pipe: String::new(), first: 0, stop: Arc::default(), pictures: Arc::default(), thread: std::thread::spawn(move || { std::thread::sleep(Duration::from_secs(t)); Err(slow()) }) };
        let t = Instant::now();
        assert!(feed(30).wait(Duration::from_millis(200)).is_none() && t.elapsed() < Duration::from_secs(3));
        assert_eq!(feed(0).wait(Duration::from_secs(5)), Some(Err(slow())), "one that ended says why");
    }
    /// The colours of BT.709 in limited range, the size and the mouse, on the card of this PC. Nothing of the screen is read.
    #[test]
    fn colours_size_and_mouse() {
        // SAFETY: only questions to DXGI
        let Ok(a) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>().and_then(|f| f.EnumAdapters1(0)) }) else { return };
        let mut p = Press::new(&a, (32, 16), true).unwrap();
        let t = stripes(&p.d, 65, 32);
        // a mouse of eight points: black, white, nothing, turned around
        let (and, xor) = (0b0000_1111, 0b0011_0011);
        let i = DXGI_OUTDUPL_POINTER_SHAPE_INFO { Type: DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 as u32, Width: 8, Height: 4, Pitch: 1, ..Default::default() };
        p.mouse = Some(p.shape(&i, &[and, and, xor, xor]).unwrap());
        let mut o = vec![];
        for mouse in [None, Some((48, 0))] {
            p.draw(&t, (64, 32), mouse).unwrap();
            p.read(&mut o).unwrap();
            assert_eq!(o.len(), 32 * 16 * 3 / 2);
            let at = |x: usize| (o[32 * 9 + x], o[32 * 16 + 32 * 5 + x / 2 * 2], o[32 * 16 + 32 * 5 + x / 2 * 2 + 1]);
            for (x, want) in [(4, (63, 102, 240)), (12, (173, 42, 26)), (20, (32, 240, 118)), (28, (235, 128, 128))] {
                let got = at(x);
                assert!([(got.0, want.0), (got.1, want.1), (got.2, want.2)].iter().all(|(a, b): &(u8, u8)| a.abs_diff(*b) <= 1), "{x}: {got:?} {want:?}");
            }
            assert_eq!(o[24..28], if mouse.is_some() { [16, 235, 235, 16] } else { [235; 4] }, "{mouse:?}");
        }
    }
    /// Red, green, blue and white. A point more than four equal parts belongs to the last.
    fn stripes(d: &ID3D11Device, w: u32, h: u32) -> ID3D11Texture2D {
        let c = [0xFF_0000u32, 0x00_FF00, 0x00_00FF, 0xFF_FFFF];
        let b: Vec<u32> = (0..h).flat_map(|_| (0..w).map(|x| c[(x / (w / 4)).min(3) as usize])).collect();
        let first = D3D11_SUBRESOURCE_DATA { pSysMem: b.as_ptr().cast(), SysMemPitch: w * 4, SysMemSlicePitch: 0 };
        texture(d, (w, h), DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, Some(&first)).unwrap()
    }
    /// The same through the encoder of the card and back, where there is one.
    #[test]
    fn the_card_keeps_the_colours() {
        let Some(t) = capture::targets().into_iter().find(|t| t.card.is_some()) else { return };
        let mut plan = capture::plan(&t, false, false, 60, 0, 1);
        (plan.w, plan.h) = (1280, 720);
        if !plan.way.card {
            return;
        }
        let (_, p, c) = open(&plan, t.card.unwrap().0).unwrap();
        let To::Card(to) = &p.to else { panic!("it was made for the card") };
        let (mut c, mut all) = (c.unwrap(), vec![]);
        p.draw(&stripes(&p.d, 1280, 720), (1280, 720), None).unwrap();
        for n in 0..150 {
            c.give(to, n, &mut all).unwrap().unwrap();
        }
        c.finish(&mut all).unwrap().unwrap();
        let f = std::env::temp_dir().join(format!("darkhub-colours-{}.h264", std::process::id()));
        std::fs::write(&f, &all).unwrap();
        let mut c = crate::ff::command().unwrap();
        c.args(["-loglevel", "info", "-nostdin", "-i"]).arg(&f).args(["-vf", "showinfo,select=eq(n\\,149)", "-pix_fmt", "yuv420p", "-f", "rawvideo", "-"]);
        let o = crate::ff::run(c, Duration::from_secs(60), &AtomicBool::new(false), |_| {}).unwrap();
        std::fs::remove_file(f).unwrap();
        assert_eq!(o.stderr.lines().filter(|l| l.contains(" n:")).count(), 150, "every picture that was given");
        let keys: Vec<usize> = o.stderr.lines().filter(|l| l.contains(" n:")).enumerate().filter(|l| l.1.contains("iskey:1") || l.1.contains("type:I")).map(|l| l.0).collect();
        assert_eq!(keys, [0, 60, 120], "one whole picture a second");
        let v = &o.stdout;
        for (x, want) in [(160, (63, 102, 240)), (480, (173, 42, 26)), (800, (32, 240, 118)), (1120, (235, 128, 128))] {
            let c = 1280 * 720 + 640 * 180 + x / 2;
            let got = (v[1280 * 360 + x], v[c], v[c + 640 * 360]);
            assert!([(got.0, want.0), (got.1, want.1), (got.2, want.2)].iter().all(|(a, b): &(u8, u8)| a.abs_diff(*b) <= 3), "{x}: {got:?} {want:?}");
        }
        assert!(o.stderr.contains("yuv420p(tv, bt709"), "the player is told how to read them");
    }
    /// What cannot be written as fast as it is shown: it says so instead of falling behind without end.
    #[test]
    fn it_does_not_fall_behind_for_ever() {
        use std::io::Read;
        let Some(t) = capture::targets().into_iter().find(|t| t.card.is_some()) else { return };
        let plan = Plan { source: Source::Drawn { card: Some(t.card.unwrap().0), seconds: None, still: true }, way: capture::software(), w: 640, h: 360, fps: 60, lines: None, quality: 1 };
        let zero = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as i64;
        let f = Feed::start(&plan, zero).unwrap();
        let mut from = File::open(&f.pipe).unwrap();
        let (began, mut one, mut n) = (Instant::now(), vec![0; 640 * 360 * 3 / 2], 0);
        // an encoder that makes twenty pictures a second
        while from.read_exact(&mut one).is_ok() && began.elapsed() < Duration::from_secs(12) {
            n += 1;
            std::thread::sleep(Duration::from_millis(50));
        }
        let t = began.elapsed().as_secs_f64();
        drop(from);
        assert!(f.end().is_err_and(|e| e == slow()) && t < 8.0, "{n} pictures in {t:.1} s");
    }
    /// How near the video is to what was given: `DH_CLIP_NV12` with 1920x1080 at 60 in NV12, `DH_CLIP_OUT` where the videos go.
    #[test]
    #[ignore = "measures, with a video of the person who runs it"]
    fn quality_of_the_card() {
        use std::io::Read;
        let Some(t) = capture::targets().into_iter().find(|t| t.card.is_some()) else { return };
        let mut plan = capture::plan(&t, false, false, 60, 0, 1);
        (plan.w, plan.h) = (1920, 1080);
        let from = std::env::var("DH_CLIP_NV12").unwrap();
        for q in 0..3 {
            plan.quality = q;
            let (_, p, c) = open(&plan, t.card.unwrap().0).unwrap();
            let (mut c, mut all, mut one) = (c.unwrap(), vec![], vec![0u8; 1920 * 1080 * 3 / 2]);
            let size = D3D11_TEXTURE2D_DESC { BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..coder::picture(1920, 1080) };
            let mut to = None;
            // SAFETY: a new texture of this device
            unsafe { p.d.CreateTexture2D(&size, None, Some(&mut to)).unwrap() };
            let to = to.unwrap();
            let mut f = File::open(&from).unwrap();
            let (began, mut n, mut inside) = (Instant::now(), 0, Duration::ZERO);
            while f.read_exact(&mut one).is_ok() {
                // SAFETY: a whole picture in NV12
                unsafe { p.c.UpdateSubresource(&to, 0, None, one.as_ptr().cast(), 1920, 0) };
                let t = Instant::now();
                c.give(&to, n, &mut all).unwrap().unwrap();
                inside += t.elapsed();
                n += 1;
            }
            c.finish(&mut all).unwrap().unwrap();
            println!("quality {q}: {n} pictures in {:.1} s ({:.1} ms each in the encoder), {:.1} of {:.1} Mbit/s", began.elapsed().as_secs_f64(), inside.as_secs_f64() * 1000.0 / n as f64, all.len() as f64 * 8.0 * 60.0 / n as f64 / 1e6, plan.rate() as f64 / 1e6);
            std::fs::write(format!("{}/card-{q}.h264", std::env::var("DH_CLIP_OUT").unwrap()), &all).unwrap();
        }
    }
    /// Nothing is captured here: a place for pictures that never gets one, and then one that ended.
    #[test]
    fn no_picture_is_not_the_end_of_them() {
        use windows::Graphics::DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat};
        use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
        dh_core::sys::keep_com();
        // SAFETY: only questions to DXGI
        let Ok(a) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>().and_then(|f| f.EnumAdapters1(0)) }) else { return };
        let p = Press::new(&a, (32, 16), true).unwrap();
        // SAFETY: a device that lives until the end
        let d: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&p.d.cast::<IDXGIDevice>().unwrap()) }.unwrap().cast().unwrap();
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&d, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, windows::Graphics::SizeInt32 { Width: 32, Height: 16 }).unwrap();
        assert!(waiting(&pool).unwrap().is_none());
        pool.Close().unwrap();
        assert!(waiting(&pool).is_err(), "it would be a still picture for ever");
    }
    #[test]
    fn what_went_wrong() {
        assert!(!is_there(HMONITOR(0x7FFF_0001 as _)), "a monitor that was unplugged");
        assert!(dh_core::sys::screens().iter().all(|s| is_there(HMONITOR(s.id as _))));
        // broken from the start, and an encoder that lost the card after hours of work
        assert!(is_broken(Duration::from_secs(2)) && !is_broken(Duration::from_secs(9000)));
        let (t, s) = (Instant::now(), |n| Duration::from_millis(n));
        let mut p = Pace::default();
        // the disk stopped for five seconds and what waited is written in one
        assert!(![(5000, 5000), (5500, 2500), (6000, 0), (9000, 3100), (11500, 3000)].into_iter().any(|(at, late)| p.lost(t + s(at), s(late))));
        let mut p = Pace::default();
        assert!([(4500, 3000), (5000, 3300), (6500, 4300)].into_iter().any(|(at, late)| p.lost(t + s(at), s(late))));
    }
    #[test]
    fn the_other_mice() {
        let (kind, size) = (DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR.0 as u32, (2, 1, 8));
        assert_eq!(pointer(kind, size, &[255, 0, 0, 255, 9, 9, 9, 0]).2, [[0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
        let kind = DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 as u32;
        assert_eq!(pointer(kind, (3, 1, 12), &[0, 255, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255]).2, [[0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, -1.0]]);
        assert_eq!(pointer(kind, (4, 4, 16), &[1]).2.len(), 16, "fewer bytes than it said");
    }
}
