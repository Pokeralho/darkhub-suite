//! The shader of the Eclipse theme behind the icons of the desktop: WGSL -> naga -> HLSL -> Direct3D 11.
use crate::win::*;
use crate::*;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

const SHADER: &str = include_str!("../../themes/pokeralho.eclipse/eclipse.wgsl");

/// The device of the graphics card, or the one Windows paints with the processor where there is none (virtual machine).
pub fn device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut last = Ok(());
    for kind in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let (mut d, mut c, mut level) = (None, None, D3D_FEATURE_LEVEL::default());
        match unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d), Some(&mut level), Some(&mut c)) } {
            Ok(()) => {
                let d: ID3D11Device = d.unwrap();
                let who = unsafe { d.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()? };
                say!("device: {} level {:#x} warp={}", String::from_utf16_lossy(&who.Description).trim_end_matches('\0'), level.0, kind == D3D_DRIVER_TYPE_WARP);
                return Ok((d, c.unwrap()));
            }
            Err(e) => last = Err(e),
        }
    }
    last?;
    unreachable!()
}

struct Scene {
    c: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    desk: ID3D11Buffer,
    /// Both sides of a triangle: the ones of WGSL turn the other way.
    sides: ID3D11RasterizerState,
}
impl Scene {
    fn new(d: &ID3D11Device, c: &ID3D11DeviceContext) -> Result<Self> {
        let t = Instant::now();
        let m = naga::front::wgsl::parse_str(SHADER).expect("wgsl");
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty()).validate(&m).expect("valid");
        let mut hlsl = String::new();
        let o = naga::back::hlsl::Options { shader_model: naga::back::hlsl::ShaderModel::V5_0, fake_missing_bindings: true, ..Default::default() };
        naga::back::hlsl::Writer::new(&mut hlsl, &o, &Default::default()).write(&m, &info, None).expect("hlsl");
        let code = |entry: PCSTR, target: PCSTR| unsafe {
            let (mut b, mut e) = (None, None);
            D3DCompile(hlsl.as_ptr().cast(), hlsl.len(), None, None, None, entry, target, D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut b, Some(&mut e))?;
            let b: ID3DBlob = b.unwrap();
            Ok::<_, Error>(std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()).to_vec())
        };
        let (v, p) = (code(s!("vs"), s!("vs_5_0"))?, code(s!("fs"), s!("ps_5_0"))?);
        let (mut vs, mut ps, mut desk, mut sides) = (None, None, None, None);
        unsafe {
            d.CreateVertexShader(&v, None, Some(&mut vs))?;
            d.CreatePixelShader(&p, None, Some(&mut ps))?;
            d.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: 96, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(&mut desk))?;
            d.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() }, Some(&mut sides))?;
        }
        say!("shader ready in {:?}", t.elapsed());
        Ok(Self { c: c.clone(), vs: vs.unwrap(), ps: ps.unwrap(), desk: desk.unwrap(), sides: sides.unwrap() })
    }
    fn draw(&self, to: &ID3D11RenderTargetView, [w, h]: [u32; 2], time: f32, woke: f32) {
        let u: [f32; 24] = [
            w as f32, h as f32, 0.5, 0.4, time % 24.0, 24.0, 10.15, woke, 0.0, 0.0, 0.15, 1.0, //
            0.0024, 0.0021, 0.0019, 1.0, 0.871, 0.807, 0.674, 1.0, 0.716, 0.020, 0.044, 1.0,
        ];
        unsafe {
            self.c.UpdateSubresource(&self.desk, 0, None, u.as_ptr().cast(), 0, 0);
            self.c.OMSetRenderTargets(Some(&[Some(to.clone())]), None);
            self.c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }]));
            self.c.RSSetState(&self.sides);
            self.c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.c.VSSetShader(&self.vs, None);
            self.c.PSSetShader(&self.ps, None);
            self.c.PSSetConstantBuffers(0, Some(&[Some(self.desk.clone())]));
            self.c.Draw(3, 0);
        }
    }
}

/// Where the desktop keeps a place for a picture, by how its windows are and not by the version of Windows.
struct Place {
    parent: HWND,
    /// The icons, when they are in the same parent: the picture goes right under them.
    icons: Option<HWND>,
    /// What Windows paints its own picture in.
    worker: Option<HWND>,
    /// Only the new desktop asks for it. A layered child needs a manifest of Windows 8 or later, and costs one more copy.
    layered: bool,
}
fn place() -> Result<Place> {
    let desk = find(None, None, w!("Progman")).ok_or_else(|| Error::new(E_FAIL, "no desktop"))?;
    unsafe { SendMessageTimeoutW(desk, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, None) };
    std::thread::sleep(Duration::from_millis(300));
    let raised = unsafe { GetWindowLongPtrW(desk, GWL_EXSTYLE) } as u32 & WS_EX_NOREDIRECTIONBITMAP.0 != 0;
    let icons = find(Some(desk), None, w!("SHELLDLL_DefView"));
    // the classic one: icons in a window of their own, and the next WorkerW after it is behind them
    let (mut top, mut after) = (None, None);
    while let Some(h) = find(None, top, PCWSTR::null()) {
        top = Some(h);
        if find(Some(h), None, w!("SHELLDLL_DefView")).is_some() {
            after = find(None, Some(h), w!("WorkerW"));
            break;
        }
    }
    let shape = Shape { raised, icons_in_desk: icons.is_some(), worker_after_icons: after.is_some() };
    let how = behind(shape);
    say!("desktop: {shape:?} -> {how:?}");
    match how {
        Behind::UnderIcons => Ok(Place { parent: desk, icons, worker: find(Some(desk), None, w!("WorkerW")), layered: true }),
        Behind::InWorker => Ok(Place { parent: after.unwrap(), icons: None, worker: None, layered: false }),
        Behind::Still => Err(Error::new(E_FAIL, "no place behind the icons: only the still picture")),
    }
}

unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_ERASEBKGND {
        return LRESULT(1);
    }
    unsafe { DefWindowProcW(h, m, w, l) }
}

pub fn live(secs: f64, how: &str) -> Result<()> {
    say!("windows {} how={how}", build());
    let (d, c) = device()?;
    let scene = Scene::new(&d, &c)?;
    let [w, h] = unsafe { [GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)] };
    let at = place()?;
    let comp = how == "comp";
    let ex = if comp { WS_EX_NOREDIRECTIONBITMAP } else { Default::default() } | if at.layered { WS_EX_LAYERED } else { Default::default() } | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
    let me = window(w!("DarkHubDeskWall"), ex, WS_POPUP, [0, 0, w, h], Some(heard))?;
    unsafe {
        if at.layered {
            SetLayeredWindowAttributes(me, COLORREF(0), 255, LWA_ALPHA)?;
        }
        SetWindowLongPtrW(me, GWL_STYLE, (WS_CHILD.0 | WS_CLIPSIBLINGS.0) as isize);
        SetParent(me, Some(at.parent))?;
        // the desktop of all the monitors may begin at a negative place
        let mut p = [windows::Win32::Foundation::POINT { x: 0, y: 0 }];
        windows::Win32::Graphics::Gdi::MapWindowPoints(None, Some(at.parent), &mut p);
        SetWindowPos(me, at.icons, p[0].x, p[0].y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
        if let Some(worker) = at.worker {
            let _ = SetWindowPos(worker, Some(me), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
        }
    }
    let f: IDXGIFactory2 = unsafe { d.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()? };
    let desc = DXGI_SWAP_CHAIN_DESC1 { Width: w as u32, Height: h as u32, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, AlphaMode: if comp { DXGI_ALPHA_MODE_PREMULTIPLIED } else { DXGI_ALPHA_MODE_IGNORE }, ..Default::default() };
    let mut keep: Option<(IDCompositionDevice, IDCompositionTarget, IDCompositionVisual)> = None;
    let chain = unsafe {
        if comp {
            let s = f.CreateSwapChainForComposition(&d, &desc, None)?;
            let dc: IDCompositionDevice = DCompositionCreateDevice(&d.cast::<IDXGIDevice>()?)?;
            let (t, v) = (dc.CreateTargetForHwnd(me, false)?, dc.CreateVisual()?);
            v.SetContent(&s)?;
            t.SetRoot(&v)?;
            dc.Commit()?;
            keep = Some((dc, t, v));
            s
        } else {
            f.CreateSwapChainForHwnd(&d, me, &desc, None, None)?
        }
    };
    say!("on the desktop, {w}x{h}");
    let (from, busy) = (Instant::now(), cpu());
    let mut frames = 0u32;
    while from.elapsed().as_secs_f64() < secs && pump() {
        let t = from.elapsed().as_secs_f32();
        unsafe {
            let back: ID3D11Texture2D = chain.GetBuffer(0)?;
            let mut v = None;
            d.CreateRenderTargetView(&back, None, Some(&mut v))?;
            scene.draw(&v.unwrap(), [w as u32, h as u32], t, (t / 2.0).min(1.0));
            chain.Present(1, DXGI_PRESENT(0)).ok()?;
        }
        frames += 1;
        // 30 a second, as the theme asks
        let next = Duration::from_secs_f64(frames as f64 / 30.0);
        std::thread::sleep(next.saturating_sub(from.elapsed()));
    }
    let t = from.elapsed().as_secs_f64();
    unsafe {
        let parent = GetAncestor(me, GA_PARENT);
        say!("{frames} frames in {t:.1} s, cpu {:.2}% of one core, {:.0} MB, still in {} visible={}", (cpu() - busy) / t * 100.0, memory(), class_of(parent), IsWindowVisible(me).as_bool());
        drop(keep);
        DestroyWindow(me)?;
        if !at.layered {
            // the old picture is in the WorkerW, and nobody else tells it to paint again
            use windows::Win32::Graphics::Gdi::*;
            let _ = RedrawWindow(Some(at.parent), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
        }
    }
    say!("gone");
    Ok(())
}

/// The same drawing in a texture nobody sees, with the clock of the graphics card.
pub fn cost(secs: f64) -> Result<()> {
    let (d, c) = device()?;
    let scene = Scene::new(&d, &c)?;
    for size in [[1920u32, 1080u32], [2560, 1440], [3840, 2160]] {
        let (mut tex, mut view) = (None, None);
        let q = |k| -> Result<ID3D11Query> {
            let mut q = None;
            unsafe { d.CreateQuery(&D3D11_QUERY_DESC { Query: k, MiscFlags: 0 }, Some(&mut q))? };
            Ok(q.unwrap())
        };
        unsafe {
            d.CreateTexture2D(&D3D11_TEXTURE2D_DESC { Width: size[0], Height: size[1], MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..Default::default() }, None, Some(&mut tex))?;
            d.CreateRenderTargetView(tex.as_ref().unwrap(), None, Some(&mut view))?;
        }
        let (tex, view) = (tex.unwrap(), view.unwrap());
        let (dis, a, b) = (q(D3D11_QUERY_TIMESTAMP_DISJOINT)?, q(D3D11_QUERY_TIMESTAMP)?, q(D3D11_QUERY_TIMESTAMP)?);
        let (from, busy, mut frames, mut all) = (Instant::now(), cpu(), 0u32, vec![]);
        while from.elapsed().as_secs_f64() < secs {
            unsafe {
                c.Begin(&dis);
                c.End(&a);
                scene.draw(&view, size, from.elapsed().as_secs_f32(), 1.0);
                c.End(&b);
                c.End(&dis);
                c.Flush();
            }
            frames += 1;
            std::thread::sleep(Duration::from_secs_f64(frames as f64 / 30.0).saturating_sub(from.elapsed()));
            let get = |q: &ID3D11Query, p: *mut core::ffi::c_void, n| unsafe { let _ = c.GetData(q, Some(p), n, 0); };
            let (mut j, mut x, mut y) = (D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default(), 0u64, 0u64);
            get(&dis, (&raw mut j).cast(), size_of_val(&j) as u32);
            get(&a, (&raw mut x).cast(), 8);
            get(&b, (&raw mut y).cast(), 8);
            if !j.Disjoint.as_bool() && j.Frequency > 0 && y > x && x > 0 {
                all.push((y - x) as f64 / j.Frequency as f64 * 1000.0);
            }
        }
        all.sort_by(f64::total_cmp);
        // a drawing that cost nothing may be no drawing
        let mut copy = None;
        let lit = unsafe {
            let mut td = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut td);
            (td.Usage, td.BindFlags, td.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32);
            d.CreateTexture2D(&td, None, Some(&mut copy))?;
            let copy = copy.unwrap();
            c.CopyResource(&copy, &tex);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let b = std::slice::from_raw_parts(m.pData.cast::<u8>(), (m.RowPitch * size[1]) as usize);
            b.chunks_exact(4).map(|p| p[0].max(p[1]).max(p[2])).max().unwrap_or(0)
        };
        let t = from.elapsed().as_secs_f64();
        let mid = all.get(all.len() / 2).copied().unwrap_or(f64::NAN);
        say!("{}x{}: gpu {mid:.3} ms a frame (worst {:.3}), {:.2}% of the card at 30 fps, cpu {:.2}% of one core, {:.0} MB, {} samples, brightest dot {lit}", size[0], size[1], all.last().unwrap_or(&f64::NAN), mid * 30.0 / 10.0, (cpu() - busy) / t * 100.0, memory(), all.len());
    }
    Ok(())
}
