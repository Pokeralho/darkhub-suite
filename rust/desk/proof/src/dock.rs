//! Windows.UI.Composition: Windows moves the pieces by itself, and this program only says where they go.
use crate::*;
use std::time::{Duration, Instant};
use windows::System::DispatcherQueueController;
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Composition::*;
use windows::Win32::System::WinRT::*;
use windows_numerics::{Vector2, Vector3};

unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}
fn round(c: &Compositor, size: Vector2, r: f32) -> Result<CompositionGeometricClip> {
    let g = c.CreateRoundedRectangleGeometry()?;
    g.SetSize(size)?;
    g.SetCornerRadius(Vector2 { X: r, Y: r })?;
    c.CreateGeometricClipWithGeometry(&g)
}

pub fn run(secs: f64) -> Result<()> {
    say!("windows {}", build());
    let _queue: DispatcherQueueController = unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    let c = Compositor::new()?;
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let (w, h, n) = (680i32, 130i32, 10);
    let me = window(w!("DarkHubDeskDock"), WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP, [(sw - w) / 2, sh - h - 60, w, h], Some(heard))?;
    let target: DesktopWindowTarget = unsafe { c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(me, true)? };
    let root = c.CreateContainerVisual()?;
    target.SetRoot(&root)?;

    let panel = c.CreateSpriteVisual()?;
    let size = Vector2 { X: w as f32, Y: 70.0 };
    panel.SetSize(size)?;
    panel.SetOffset(Vector3 { X: 0.0, Y: h as f32 - 70.0, Z: 0.0 })?;
    panel.SetBrush(&c.CreateColorBrushWithColor(Color { A: 215, R: 15, G: 14, B: 12 })?)?;
    panel.SetClip(&round(&c, size, 20.0)?)?;
    root.Children()?.InsertAtTop(&panel)?;

    // the letters are drawn once, with Direct2D, on a surface that Windows keeps
    let (d3, _) = crate::wall::device()?;
    let d2: ID2D1Device = unsafe { D2D1CreateDevice(&d3.cast::<IDXGIDevice>()?, None)? };
    let graphics: CompositionGraphicsDevice = unsafe { c.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2)? };
    let write: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
    let font = unsafe { write.CreateTextFormat(w!("Segoe UI"), None, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 22.0, w!("pt-BR"))? };
    unsafe {
        font.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
        font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    }
    let mut icons = vec![];
    for i in 0..n {
        let s = graphics.CreateDrawingSurface(windows::Foundation::Size { Width: 48.0, Height: 48.0 }, windows::Graphics::DirectX::DirectXPixelFormat::B8G8R8A8UIntNormalized, windows::Graphics::DirectX::DirectXAlphaMode::Premultiplied)?;
        unsafe {
            let on = s.cast::<ICompositionDrawingSurfaceInterop>()?;
            let mut at = POINT::default();
            let dc: ID2D1DeviceContext = on.BeginDraw(None, &mut at)?;
            dc.Clear(Some(&D2D1_COLOR_F { r: 0.13, g: 0.125, b: 0.115, a: 1.0 }));
            dc.SetTransform(&windows_numerics::Matrix3x2::translation(at.x as f32, at.y as f32));
            let ink = dc.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.94, g: 0.91, b: 0.84, a: 1.0 }, None)?;
            let text: Vec<u16> = ["{}", "Ção", "R", "S", "#", "&", "@", "D", "K", "Z"][i].encode_utf16().collect();
            dc.DrawText(&text, &font, &D2D_RECT_F { left: 0.0, top: 0.0, right: 48.0, bottom: 48.0 }, &ink, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            on.EndDraw()?;
        }
        let v = c.CreateSpriteVisual()?;
        let size = Vector2 { X: 48.0, Y: 48.0 };
        v.SetSize(size)?;
        v.SetCenterPoint(Vector3 { X: 24.0, Y: 48.0, Z: 0.0 })?;
        v.SetOffset(Vector3 { X: 36.0 + i as f32 * 62.0, Y: h as f32 - 59.0, Z: 0.0 })?;
        v.SetBrush(&c.CreateSurfaceBrushWithSurface(&s)?)?;
        v.SetClip(&round(&c, size, 11.0)?)?;
        root.Children()?.InsertAtTop(&v)?;
        icons.push(v);
    }
    let _ = unsafe { ShowWindow(me, SW_SHOWNOACTIVATE) };
    say!("dock on the screen, {:.0} MB", memory());

    // the mouse goes along the dock: 8 times a second every icon gets a new place to spring to
    let spring = c.CreateSpringScalarAnimation()?;
    spring.SetDampingRatio(0.82)?;
    spring.SetPeriod(windows::Foundation::TimeSpan { Duration: 600_000 })?;
    let wave = |name: &str, secs: f64, moves: bool| -> Result<()> {
        let (from, busy, mut step) = (Instant::now(), cpu(), 0u32);
        while from.elapsed().as_secs_f64() < secs && pump() {
            if moves {
                let x = (step % 40) as f32 / 40.0 * n as f32;
                for (i, v) in icons.iter().enumerate() {
                    let s = 1.0 + 0.4 * (-((i as f32 - x) / 1.3).powi(2)).exp();
                    spring.SetFinalValue(&windows::Foundation::PropertyValue::CreateSingle(s)?.cast::<windows::Foundation::IReference<f32>>()?)?;
                    v.StartAnimation(h!("Scale.X"), &spring)?;
                    v.StartAnimation(h!("Scale.Y"), &spring)?;
                }
            }
            step += 1;
            std::thread::sleep(Duration::from_millis(125));
        }
        let t = from.elapsed().as_secs_f64();
        say!("{name}: cpu {:.2}% of one core, {:.0} MB", (cpu() - busy) / t * 100.0, memory());
        Ok(())
    };
    wave("still", secs / 3.0, false)?;
    wave("springs", secs, true)?;
    unsafe { DestroyWindow(me) }
}
