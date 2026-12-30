//! Direct3D 11: the card, the shader of a theme (WGSL, translated here to HLSL) and pictures read back from it.
use crate::R;
use desk_model::rules::{Rect, UNIFORM};
use std::path::Path;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::*;

pub struct Gpu {
    pub d: ID3D11Device,
    pub c: ID3D11DeviceContext,
    /// There is no card in use: the processor draws.
    pub soft: bool,
    /// Can decode video.
    pub video: bool,
    /// Both sides of a triangle: the ones of WGSL turn the other way.
    sides: ID3D11RasterizerState,
}
impl Gpu {
    /// The graphics card, or the one Windows paints with the processor where there is none (virtual machine).
    pub fn new(video: bool) -> R<Self> {
        let mut last = None;
        let plain = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        let tries = [(D3D_DRIVER_TYPE_HARDWARE, plain | D3D11_CREATE_DEVICE_VIDEO_SUPPORT), (D3D_DRIVER_TYPE_HARDWARE, plain), (D3D_DRIVER_TYPE_WARP, plain)];
        for (kind, flags) in tries.into_iter().skip(usize::from(!video)) {
            let (mut d, mut c) = (None, None);
            match unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), flags, Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]), D3D11_SDK_VERSION, Some(&mut d), None, Some(&mut c)) } {
                Ok(()) => return Self::with(d.ok_or("no device")?, c.ok_or("no device")?, kind == D3D_DRIVER_TYPE_HARDWARE, flags != plain),
                Err(e) => last = Some(e),
            }
        }
        Err(last.map_or_else(|| "no device".into(), Into::into))
    }
    fn with(d: ID3D11Device, c: ID3D11DeviceContext, hardware: bool, video: bool) -> R<Self> {
        unsafe {
            let dxgi: IDXGIDevice = d.cast()?;
            let _ = dxgi.SetGPUThreadPriority(-7); // whatever else wants the card goes first
            let a = dxgi.GetAdapter()?.GetDesc()?;
            // the basic driver of Windows says it is hardware
            let soft = !hardware || a.VendorId == 0x1414;
            if video {
                // the decoder works on its own threads
                let _ = d.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            }
            let mut sides = None;
            d.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, ScissorEnable: true.into(), DepthClipEnable: true.into(), ..Default::default() }, Some(&mut sides))?;
            Ok(Self { d, c, soft, video, sides: sides.ok_or("no state")? })
        }
    }
    pub fn view(&self, t: &ID3D11Texture2D) -> R<ID3D11RenderTargetView> {
        let mut v = None;
        unsafe { self.d.CreateRenderTargetView(t, None, Some(&mut v))? };
        Ok(v.ok_or("no view")?)
    }
    pub fn texture(&self, [w, h]: [u32; 2], format: DXGI_FORMAT, usage: D3D11_USAGE, bind: D3D11_BIND_FLAG, cpu: D3D11_CPU_ACCESS_FLAG) -> R<ID3D11Texture2D> {
        let mut t = None;
        let desc = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: usage, BindFlags: bind.0 as u32, CPUAccessFlags: cpu.0 as u32, MiscFlags: 0 };
        unsafe { self.d.CreateTexture2D(&desc, None, Some(&mut t))? };
        Ok(t.ok_or("no texture")?)
    }
    /// A canvas nobody sees.
    pub fn canvas(&self, size: [u32; 2]) -> R<ID3D11Texture2D> {
        self.texture(size, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET, Default::default())
    }
    /// One that the processor can read.
    pub fn copy(&self, size: [u32; 2]) -> R<ID3D11Texture2D> {
        self.texture(size, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_STAGING, D3D11_BIND_FLAG(0), D3D11_CPU_ACCESS_READ)
    }
    /// The lines of a `copy`, one after the other: blue, green, red and one more.
    pub fn lines(&self, t: &ID3D11Texture2D, [w, h]: [u32; 2], mut each: impl FnMut(&[u8]) -> std::io::Result<()>) -> R<()> {
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.c.Map(t, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let mut done = Ok(());
            let all = std::slice::from_raw_parts(m.pData.cast::<u8>(), m.RowPitch as usize * h as usize);
            if m.RowPitch == w * 4 {
                done = each(all);
            } else {
                for line in all.chunks_exact(m.RowPitch as usize) {
                    done = done.and_then(|()| each(&line[..w as usize * 4]));
                }
            }
            self.c.Unmap(t, 0);
            Ok(done?)
        }
    }
    pub fn read(&self, t: &ID3D11Texture2D, size: [u32; 2]) -> R<Vec<u8>> {
        let copy = self.copy(size)?;
        unsafe { self.c.CopyResource(&copy, t) };
        let mut all = Vec::with_capacity(size[0] as usize * size[1] as usize * 4);
        self.lines(&copy, size, |l| {
            all.extend_from_slice(l);
            Ok(())
        })?;
        Ok(all)
    }
    /// One triangle over the whole of `to`, or over a part of it.
    fn cover(&self, p: &Program, to: &ID3D11RenderTargetView, [w, h]: [u32; 2], part: Option<Rect>) {
        let [left, top, right, bottom] = part.unwrap_or([0, 0, w as i32, h as i32]);
        unsafe {
            self.c.OMSetRenderTargets(Some(&[Some(to.clone())]), None);
            self.c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }]));
            self.c.RSSetScissorRects(Some(&[RECT { left, top, right, bottom }]));
            self.c.RSSetState(&self.sides);
            self.c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.c.VSSetShader(&p.vs, None);
            self.c.PSSetShader(&p.ps, None);
            self.c.PSSetConstantBuffers(0, Some(&[Some(p.numbers.clone())]));
            self.c.Draw(3, 0);
            self.c.OMSetRenderTargets(None, None); // the next frame may read or show it
        }
    }
}

/// Two shaders and the numbers they read.
pub struct Program {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    numbers: ID3D11Buffer,
}
impl Program {
    pub fn new(g: &Gpu, hlsl: &str) -> R<Self> {
        Self::made(g, &compile(hlsl)?)
    }
    fn made(g: &Gpu, [v, p]: &[Vec<u8>; 2]) -> R<Self> {
        let (mut vs, mut ps, mut numbers) = (None, None, None);
        unsafe {
            g.d.CreateVertexShader(v, None, Some(&mut vs))?;
            g.d.CreatePixelShader(p, None, Some(&mut ps))?;
            g.d.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: (UNIFORM * 4) as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(&mut numbers))?;
        }
        Ok(Self { vs: vs.ok_or("no shader")?, ps: ps.ok_or("no shader")?, numbers: numbers.ok_or("no buffer")? })
    }
    /// The one of a theme.
    pub fn wgsl(g: &Gpu, source: &str) -> R<Self> {
        Self::new(g, &hlsl(source)?)
    }
    /// The same, kept as the card takes it in a file whose name is the key of the theme: the start does not compile again.
    pub fn kept(g: &Gpu, source: &str, file: &Path) -> R<Self> {
        let read = |b: Vec<u8>| {
            let n = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize;
            Some([b.get(4..4 + n)?.to_vec(), b.get(4 + n..)?.to_vec()])
        };
        // the runtime of Direct3D checks what is in it, and a file cut in half is only compiled again
        if let Some(p) = std::fs::read(file).ok().and_then(read).and_then(|c| Self::made(g, &c).ok()) {
            return Ok(p);
        }
        let c = compile(&hlsl(source)?)?;
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, [&(c[0].len() as u32).to_le_bytes()[..], &c[0], &c[1]].concat());
        Self::made(g, &c)
    }
    pub fn draw(&self, g: &Gpu, to: &ID3D11RenderTargetView, size: [u32; 2], numbers: &[f32; UNIFORM]) {
        self.draw_part(g, to, size, numbers, None);
    }
    pub fn draw_part(&self, g: &Gpu, to: &ID3D11RenderTargetView, size: [u32; 2], numbers: &[f32; UNIFORM], part: Option<Rect>) {
        unsafe { g.c.UpdateSubresource(&self.numbers, 0, None, numbers.as_ptr().cast(), 0, 0) };
        g.cover(self, to, size, part);
    }
}

/// Both halves of a drawing, as the card takes them.
fn compile(hlsl: &str) -> R<[Vec<u8>; 2]> {
    let code = |entry: PCSTR, target: PCSTR| unsafe {
        let (mut b, mut e) = (None, None);
        let r = D3DCompile(hlsl.as_ptr().cast(), hlsl.len(), None, None, None, entry, target, D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut b, Some(&mut e));
        let text = |b: ID3DBlob| std::slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize()).to_vec();
        match (r, b) {
            (Ok(()), Some(b)) => Ok(text(b)),
            (r, _) => Err(crate::Fail(e.map_or_else(|| format!("shader: {r:?}"), |e| String::from_utf8_lossy(&text(e)).trim_end_matches('\0').trim().into()))),
        }
    };
    Ok([code(s!("vs"), s!("vs_5_0"))?, code(s!("fs"), s!("ps_5_0"))?])
}

/// Checks the shader of a stranger and translates it. It may read our numbers and nothing else.
pub fn hlsl(source: &str) -> R<String> {
    use naga::{AddressSpace, back::hlsl as out, valid};
    if source.len() > 200_000 {
        return Err("the shader is too long".into());
    }
    let m = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
    for (_, v) in m.global_variables.iter() {
        match v.space {
            AddressSpace::Private => {}
            AddressSpace::Uniform if m.types[v.ty].inner.size(m.to_ctx()) as usize == UNIFORM * 4 => {}
            _ => return Err(format!("the shader may only read `struct Desk`: {}", v.name.as_deref().unwrap_or("?")).into()),
        }
    }
    for (name, stage) in [("vs", naga::ShaderStage::Vertex), ("fs", naga::ShaderStage::Fragment)] {
        if !m.entry_points.iter().any(|e| e.name == name && e.stage == stage) {
            return Err(format!("the shader has no {name}()").into());
        }
    }
    let info = valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::empty()).validate(&m).map_err(|e| e.emit_to_string(source))?;
    let mut text = String::new();
    // loops that never end are cut by naga itself
    let o = out::Options { shader_model: out::ShaderModel::V5_0, fake_missing_bindings: true, force_loop_bounding: true, ..Default::default() };
    out::Writer::new(&mut text, &o, &Default::default()).write(&m, &info, None).map_err(|e| e.to_string())?;
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    const ECLIPSE: &str = include_str!("../../themes/pokeralho.eclipse/eclipse.wgsl");
    #[test]
    fn the_shader_of_a_stranger_reads_only_our_numbers() {
        assert!(hlsl(ECLIPSE).is_ok());
        let e = |s: &str| hlsl(s).err().unwrap().0;
        assert!(e("fn").contains("error"));
        assert!(e("@group(0) @binding(0) var t: texture_2d<f32>;").contains("Desk"));
        assert!(e("@group(0) @binding(0) var<storage, read_write> t: array<u32>;").contains("Desk"));
        assert!(e("struct A { a: vec4f } @group(0) @binding(0) var<uniform> t: A;").contains("Desk"));
        assert!(e("@fragment fn fs() -> @location(0) vec4f { return vec4f(1.0); }").contains("vs()"));
    }
    /// On the card of this PC, on no screen.
    #[test]
    fn a_kept_shader_is_the_same_and_a_broken_one_is_made_again() {
        let g = Gpu::new(false).unwrap();
        let f = std::env::temp_dir().join(format!("desk-shader-{}.bin", std::process::id()));
        for n in 0..3 {
            assert!(Program::kept(&g, ECLIPSE, &f).is_ok());
            let b = std::fs::read(&f).unwrap();
            assert!(b.len() > 500);
            if n == 1 {
                std::fs::write(&f, &b[..b.len() / 2]).unwrap();
            }
        }
        std::fs::remove_file(f).unwrap();
    }
    /// `cargo test memory_of -- --ignored --nocapture`, with DESK_FLAG=1 for one thread of the driver.
    #[test]
    #[ignore = "measures"]
    fn memory_of_the_parts() {
        let say = |w: &str| println!("{w}: {:.0} MB", crate::win::used().1);
        say("nothing");
        let g = Gpu::new(false).unwrap();
        say("card");
        let t = desk_model::theme::Theme::read(include_str!("../../themes/pokeralho.eclipse/darkhub-theme.json")).unwrap();
        let size = [1920, 1080];
        let to = g.canvas(size).unwrap();
        let p = Program::wgsl(&g, ECLIPSE).unwrap();
        for _ in 0..50 {
            p.draw(&g, &g.view(&to).unwrap(), size, &desk_model::rules::uniform(&t, size, desk_model::rules::MARK));
            unsafe { g.c.Flush() };
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        say("drawing");
        drop((p, to, g));
        let k = crate::shell::kit::Kit::new(&t).unwrap();
        say("letters");
        drop(k);
    }
    #[test]
    fn eclipse_is_drawn() {
        let g = Gpu::new(false).unwrap();
        let t = desk_model::theme::Theme::read(include_str!("../../themes/pokeralho.eclipse/darkhub-theme.json")).unwrap();
        let size = [640, 360];
        let to = g.canvas(size).unwrap();
        Program::wgsl(&g, ECLIPSE).unwrap().draw(&g, &g.view(&to).unwrap(), size, &desk_model::rules::uniform(&t, size, desk_model::rules::MARK));
        let px = g.read(&to, size).unwrap();
        let at = |x: usize, y: usize| px[(y * 640 + x) * 4 + 2];
        let bright = px.chunks_exact(4).filter(|p| p[2] > 200).count();
        // dark at the edge, the ring is there, and small
        assert!(at(3, 3) < 20 && (300..4000).contains(&bright), "{} {bright}", at(3, 3));
    }
}
