//! A window that covers the screen, without eframe: that one needs a graphics card.
use crate::raster::Canvas;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Ui, vec2};
use std::cell::RefCell;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

pub trait App {
    fn ui(&mut self, ui: &mut Ui);
    /// It ended: the window goes away.
    fn done(&self) -> bool;
    /// Something else needs the processor: the picture takes a fifth of it at most.
    fn works(&self) -> bool {
        false
    }
    /// How much of the window is there, 0..1: the desktop comes through it.
    fn alpha(&self) -> f32 {
        1.0
    }
}

#[derive(Default)]
struct Inbox {
    events: Vec<Event>,
    scale: f32,
    hand: bool,
    text: bool,
    dirty: bool,
}
thread_local!(static IN: RefCell<Inbox> = RefCell::default());

fn point(l: LPARAM, scale: f32) -> Pos2 {
    Pos2::new(f32::from(l.0 as i16) / scale, f32::from((l.0 >> 16) as i16) / scale)
}
fn modifiers() -> Modifiers {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0.into()) } < 0;
    let ctrl = down(VK_CONTROL);
    Modifiers { alt: down(VK_MENU), ctrl, shift: down(VK_SHIFT), mac_cmd: false, command: ctrl }
}
fn key(k: u16) -> Option<Key> {
    Some(match VIRTUAL_KEY(k) {
        VK_TAB => Key::Tab,
        VK_RETURN => Key::Enter,
        VK_SPACE => Key::Space,
        VK_ESCAPE => Key::Escape,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_LEFT => Key::ArrowLeft,
        VK_RIGHT => Key::ArrowRight,
        VK_UP => Key::ArrowUp,
        VK_DOWN => Key::ArrowDown,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_F10 => Key::F10,
        VK_A => Key::A,
        _ => return None,
    })
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let button = |button, pressed| {
        IN.with_borrow_mut(|i| i.events.push(Event::PointerButton { pos: point(l, i.scale), button, pressed, modifiers: modifiers() }));
        // a drag that leaves the window still ends
        unsafe { if pressed { SetCapture(h); } else { let _ = ReleaseCapture(); } }
        LRESULT(0)
    };
    match m {
        WM_MOUSEMOVE => {
            IN.with_borrow_mut(|i| i.events.push(Event::PointerMoved(point(l, i.scale))));
            LRESULT(0)
        }
        WM_LBUTTONDOWN => button(PointerButton::Primary, true),
        WM_LBUTTONUP => button(PointerButton::Primary, false),
        WM_MOUSEWHEEL => {
            let by = f32::from((w.0 >> 16) as i16) / WHEEL_DELTA as f32;
            IN.with_borrow_mut(|i| i.events.push(Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, by), modifiers: modifiers(), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown }));
            LRESULT(0)
        }
        WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
            let pressed = matches!(m, WM_KEYDOWN | WM_SYSKEYDOWN);
            if let Some(key) = key(w.0 as u16) {
                IN.with_borrow_mut(|i| i.events.push(Event::Key { key, physical_key: None, pressed, repeat: pressed && l.0 >> 30 & 1 == 1, modifiers: modifiers() }));
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(w.0 as u32).filter(|c| !c.is_control()) {
                IN.with_borrow_mut(|i| i.events.push(Event::Text(c.into())));
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let (hand, text) = IN.with_borrow(|i| (i.hand, i.text));
            unsafe { SetCursor(LoadCursorW(None, if hand { IDC_HAND } else if text { IDC_IBEAM } else { IDC_ARROW }).ok()) };
            LRESULT(1)
        }
        WM_PAINT => {
            unsafe { let _ = ValidateRect(Some(h), None); }
            IN.with_borrow_mut(|i| i.dirty = true);
            LRESULT(0)
        }
        // Alt+F4 in the middle of an installation leaves a PC without a system
        WM_CLOSE => LRESULT(0),
        WM_ERASEBKGND => LRESULT(1),
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

/// The picture is at most this wide; a screen of 4K gets half of it, twice as large.
const MOST: i32 = 2600;

pub fn cores() -> usize {
    std::thread::available_parallelism().map_or(2, usize::from)
}
/// Points for a screen as tall as this: the same proportions on any screen, never smaller than what can be read.
pub fn scale_for(h: usize) -> f32 {
    ((h as f32 / 860.0 * 8.0).round() / 8.0).clamp(0.875, 3.0)
}

pub fn context() -> egui::Context {
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    dh_core::theme::install(&ctx);
    dh_core::motion::set(&ctx, dh_core::motion::Level::Full);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx
}

/// One pass on `c`. Gives when the next one is due.
pub fn pass(ctx: &egui::Context, c: &mut Canvas, app: &mut dyn App, mut events: Vec<Event>, time: f64, scale: f32) -> Duration {
    events.insert(0, Event::ModifiersChanged(modifiers()));
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(c.w as f32, c.h as f32) / scale);
    let input = RawInput { screen_rect: Some(screen), time: Some(time), focused: true, max_texture_side: Some(8192), events, ..Default::default() };
    ctx.set_pixels_per_point(scale);
    let mut out = ctx.run_ui(input, |ui| app.ui(ui));
    c.load(&out.textures_delta);
    c.paint(&ctx.tessellate(out.shapes, scale), scale, cores());
    c.free(&out.textures_delta);
    out.textures_delta.clear();
    IN.with_borrow_mut(|i| {
        i.hand = matches!(out.platform_output.cursor_icon, egui::CursorIcon::PointingHand | egui::CursorIcon::ResizeHorizontal | egui::CursorIcon::Grab | egui::CursorIcon::Grabbing);
        i.text = out.platform_output.cursor_icon == egui::CursorIcon::Text;
    });
    out.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay)
}

/// Behind other windows for a moment: the command line was asked for.
pub fn step_back() {
    if let Ok(h) = unsafe { FindWindowW(CLASS, None) } {
        let _ = unsafe { SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE) };
    }
}
const CLASS: windows::core::PCWSTR = w!("DarkOSSetup");

/// What goes into one picture: nothing after a button of the mouse, which belongs to the place where the mouse was then.
pub fn next_events(all: &mut Vec<Event>) -> Vec<Event> {
    let n = all.iter().position(|e| matches!(e, Event::PointerButton { .. })).map_or(all.len(), |n| n + 1);
    all.drain(..n).collect()
}

pub fn run(app: &mut dyn App) -> windows::core::Result<()> {
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let module = GetModuleHandleW(None)?;
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: CLASS, hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), ..Default::default() };
        RegisterClassW(&class);
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let by = if sw > MOST { 2 } else { 1 };
        let mut c = Canvas::new((sw / by) as usize, (sh / by) as usize);
        let scale = scale_for(c.h);
        IN.with_borrow_mut(|i| i.scale = scale * by as f32);
        let layered = std::env::args().any(|a| a == "--welcome");
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | if layered { WS_EX_LAYERED } else { Default::default() };
        let h = CreateWindowExW(ex, CLASS, w!("DarkOS"), WS_POPUP, 0, 0, sw, sh, None, None, Some(module.into()), None)?;
        if layered {
            SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA)?;
        }
        let ctx = context();
        // work on other threads asks for a picture; the number of this window goes to them as a number
        let me = h.0 as isize;
        ctx.set_request_repaint_callback(move |i| if i.delay.is_zero() { let _ = PostMessageW(Some(HWND(me as *mut _)), WM_APP, WPARAM(0), LPARAM(0)); });
        let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: c.w as i32, biHeight: -(c.h as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let (begin, mut shown, mut alpha) = (Instant::now(), false, 255u8);
        while !app.done() {
            let at = Instant::now();
            let events = IN.with_borrow_mut(|i| { i.dirty = false; next_events(&mut i.events) });
            let next = pass(&ctx, &mut c, app, events, begin.elapsed().as_secs_f64(), scale);
            // what is under a mouse that stands still may be another thing now
            if let (mut at, true) = (POINT::default(), shown) && GetCursorPos(&mut at).is_ok() && WindowFromPoint(at) == h {
                SendMessageW(h, WM_SETCURSOR, None, None);
            }
            let dc = GetDC(Some(h));
            if by == 1 {
                SetDIBitsToDevice(dc, 0, 0, sw as u32, sh as u32, 0, 0, 0, c.h as u32, c.px.as_ptr().cast(), &info, DIB_RGB_COLORS);
            } else {
                SetStretchBltMode(dc, HALFTONE);
                StretchDIBits(dc, 0, 0, sw, sh, 0, 0, c.w as i32, c.h as i32, Some(c.px.as_ptr().cast()), &info, DIB_RGB_COLORS, SRCCOPY);
            }
            ReleaseDC(Some(h), dc);
            if !shown {
                shown = true;
                let _ = ShowWindow(h, SW_SHOW);
                let _ = SetForegroundWindow(h);
                let _ = SetFocus(Some(h));
                IN.with_borrow_mut(|i| i.dirty = true); // what was painted before it was there is gone
            }
            let a = (app.alpha().clamp(0.0, 1.0) * 255.0) as u8;
            if layered && a != alpha {
                alpha = a;
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), a, LWA_ALPHA);
            }
            let rest = if app.works() { at.elapsed() * 4 } else { Duration::ZERO };
            // no more than sixty pictures a second, and none while nothing moves
            std::thread::sleep(rest.max(Duration::from_millis(15).saturating_sub(at.elapsed())));
            let wait = if IN.with_borrow(|i| i.dirty || !i.events.is_empty()) { Duration::ZERO } else { next.saturating_sub(at.elapsed()) };
            if !wait.is_zero() {
                MsgWaitForMultipleObjects(None, false, wait.as_millis().min(1000) as u32, QS_ALLINPUT);
            }
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        DestroyWindow(h)
    }
}
