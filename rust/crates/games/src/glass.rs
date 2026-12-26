//! A transparent window over everything, with a thread, messages and painting of its own. DarkHub's window never waits
//! for it, so it can stay open over a game while the app is as fluid as without it, and the other way round.
use crate::raster::{Pixel, Raster, fingerprint};
use eframe::egui::{self, CursorIcon, Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, Rect, TouchPhase, Ui, Vec2, ViewportId, pos2, vec2};
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, SetWaitableTimer, TIMER_ALL_ACCESS};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

const WAKE: u32 = WM_APP + 1;
/// Nobody sees more than this in a small window, and the game needs the processor more.
const FRAME: Duration = Duration::from_millis(16);
const CLASS: windows::core::PCWSTR = w!("DarkHubGlass");
/// How many windows with a keyboard are open: a display does not put itself over a panel.
static PANELS: AtomicUsize = AtomicUsize::new(0);

/// One of these windows, not DarkHub's own.
pub fn is_glass(w: HWND) -> bool {
    let mut b = [0; 16];
    let n = unsafe { GetClassNameW(w, &mut b) } as usize;
    // SAFETY: a literal, with its zero at the end
    b[..n] == *unsafe { CLASS.as_wide() }
}

/// Where the window is and how it behaves; `paint` changes it as it likes.
#[derive(Clone, Debug)]
pub struct Place {
    /// Top left corner, in pixels of the desktop.
    pub at: [i32; 2],
    /// In points.
    pub size: Vec2,
    /// Pixels per point: the one of the monitor it is on.
    pub scale: f32,
    /// The mouse goes to what is behind.
    pub through: bool,
    /// A panel takes the keyboard while it is open; a display never does.
    pub keys: bool,
    pub hidden: bool,
    /// Of the whole window, 0 to 1. Changing it, or the place, paints nothing again.
    pub alpha: f32,
    /// Ends the window.
    pub close: bool,
    /// Only to read: it has the keyboard.
    pub focused: bool,
}
impl Default for Place {
    fn default() -> Self {
        Self { at: [0, 0], size: vec2(1.0, 1.0), scale: 1.0, through: true, keys: false, hidden: false, alpha: 1.0, close: false, focused: false }
    }
}

pub struct Glass {
    ctx: egui::Context,
    window: Arc<AtomicIsize>,
    quit: Arc<AtomicBool>,
    cost: Arc<AtomicU32>,
    join: Option<JoinHandle<()>>,
}
impl Glass {
    /// `paint` runs in the window's own thread, and asks for its next frame as any other egui code does.
    pub fn open(name: &'static str, place: Place, paint: impl FnMut(&mut Ui, &mut Place) + Send + 'static) -> Self {
        let ctx = egui::Context::default();
        let (window, quit) = (Arc::new(AtomicIsize::new(0)), Arc::new(AtomicBool::new(false)));
        let w = window.clone();
        ctx.set_request_repaint_callback(move |i| {
            // what is asked while painting comes back with the frame; this is for the other threads
            if i.delay.is_zero() && !INPUT.with_borrow(|i| i.painting) {
                post(&w, WAKE);
            }
        });
        let cost = Arc::new(AtomicU32::new(0));
        let (c, w, q, t) = (ctx.clone(), window.clone(), quit.clone(), cost.clone());
        let join = std::thread::Builder::new().name(name.into()).spawn(move || run(name, &c, place, &w, &q, &t, paint)).ok();
        Self { ctx, window, quit, cost, join }
    }
    /// Paints again as soon as possible.
    pub fn wake(&self) {
        self.ctx.request_repaint();
    }
    /// What a frame takes to paint, in microseconds.
    pub fn cost(&self) -> u32 {
        self.cost.load(Relaxed)
    }
    /// False after it closed by itself.
    pub fn alive(&self) -> bool {
        self.join.as_ref().is_some_and(|j| !j.is_finished())
    }
    /// Where it is on the desktop, while it can be seen.
    #[cfg(test)]
    pub fn at(&self) -> Option<[i32; 4]> {
        let (w, mut r) = (HWND(self.window.load(Relaxed) as _), RECT::default());
        (unsafe { IsWindowVisible(w).as_bool() && GetWindowRect(w, &mut r).is_ok() }).then_some([r.left, r.top, r.right, r.bottom])
    }
}
impl Drop for Glass {
    fn drop(&mut self) {
        self.quit.store(true, Relaxed);
        post(&self.window, WAKE);
        // its own button may drop it, and a thread cannot wait for itself
        if let Some(j) = self.join.take().filter(|j| j.thread().id() != std::thread::current().id()) {
            let _ = j.join();
        }
    }
}
fn post(w: &AtomicIsize, m: u32) {
    let h = w.load(Relaxed);
    if h != 0 {
        let _ = unsafe { PostMessageW(Some(HWND(h as _)), m, WPARAM(0), LPARAM(0)) };
    }
}

/// What the window heard since the last frame. Borrowed only for a moment: Windows calls `heard` from inside other calls.
#[derive(Default)]
struct Input {
    events: Vec<Event>,
    scale: f32,
    inside: bool,
    focused: bool,
    keys: bool,
    cursor: CursorIcon,
    wake: bool,
    close: bool,
    painting: bool,
}
thread_local!(static INPUT: RefCell<Input> = RefCell::default());

fn modifiers() -> Modifiers {
    let on = |k: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(k.0)) } < 0;
    let ctrl = on(VK_CONTROL);
    Modifiers { alt: on(VK_MENU), ctrl, shift: on(VK_SHIFT), mac_cmd: false, command: ctrl }
}
fn key(k: u32) -> Option<Key> {
    Some(match VIRTUAL_KEY(k as u16) {
        VK_ESCAPE => Key::Escape,
        VK_TAB => Key::Tab,
        VK_RETURN => Key::Enter,
        VK_SPACE => Key::Space,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_LEFT => Key::ArrowLeft,
        VK_RIGHT => Key::ArrowRight,
        VK_UP => Key::ArrowUp,
        VK_DOWN => Key::ArrowDown,
        _ => return char::from_u32(k).filter(char::is_ascii_alphanumeric).and_then(|c| Key::from_name(&c.to_string())),
    })
}

unsafe extern "system" fn heard(w: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let put = |e: Event| INPUT.with_borrow_mut(|i| i.events.push(e));
    let at = || {
        let k = INPUT.with_borrow(|i| i.scale).max(0.1);
        pos2(f32::from(lp.0 as i16), f32::from((lp.0 >> 16) as i16)) / k
    };
    match m {
        WM_MOUSEMOVE => {
            if !INPUT.with_borrow_mut(|i| std::mem::replace(&mut i.inside, true)) {
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: w, dwHoverTime: 0 };
                let _ = unsafe { TrackMouseEvent(&mut t) };
            }
            put(Event::PointerMoved(at()));
        }
        WM_MOUSELEAVE => {
            INPUT.with_borrow_mut(|i| i.inside = false);
            put(Event::PointerGone);
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP => {
            let pressed = matches!(m, WM_LBUTTONDOWN | WM_RBUTTONDOWN);
            // a drag that leaves the window still belongs to it
            if pressed {
                unsafe { SetCapture(w) };
            } else {
                let _ = unsafe { ReleaseCapture() };
            }
            let button = if matches!(m, WM_LBUTTONDOWN | WM_LBUTTONUP) { PointerButton::Primary } else { PointerButton::Secondary };
            put(Event::PointerButton { pos: at(), button, pressed, modifiers: modifiers() });
        }
        WM_MOUSEWHEEL => {
            let lines = f32::from((wp.0 >> 16) as i16) / 120.0;
            put(Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0.0, lines), phase: TouchPhase::Move, source: MouseWheelSource::Wheel, modifiers: modifiers() });
        }
        WM_KEYDOWN | WM_KEYUP => {
            if let Some(key) = key(wp.0 as u32) {
                put(Event::Key { key, physical_key: None, pressed: m == WM_KEYDOWN, repeat: m == WM_KEYDOWN && lp.0 & (1 << 30) != 0, modifiers: modifiers() });
            }
        }
        WM_CHAR => {
            if let Some(c) = char::from_u32(wp.0 as u32).filter(|c| !c.is_control()) {
                put(Event::Text(c.into()));
            }
        }
        WM_SETCURSOR if lp.0 & 0xFFFF == HTCLIENT as isize => {
            let c = match INPUT.with_borrow(|i| i.cursor) {
                CursorIcon::PointingHand => IDC_HAND,
                CursorIcon::Text => IDC_IBEAM,
                CursorIcon::Grab | CursorIcon::Grabbing | CursorIcon::Move => IDC_SIZEALL,
                CursorIcon::ResizeHorizontal => IDC_SIZEWE,
                CursorIcon::NotAllowed => IDC_NO,
                _ => IDC_ARROW,
            };
            unsafe { SetCursor(LoadCursorW(None, c).ok()) };
            return LRESULT(1);
        }
        // a click on a display does not take the game out of the front
        WM_MOUSEACTIVATE => return LRESULT(if INPUT.with_borrow(|i| i.keys) { MA_ACTIVATE } else { MA_NOACTIVATE } as isize),
        WM_SETFOCUS | WM_KILLFOCUS => {
            INPUT.with_borrow_mut(|i| i.focused = m == WM_SETFOCUS);
            put(Event::WindowFocused(m == WM_SETFOCUS));
            if m == WM_SETFOCUS {
                // a game keeps the mouse inside its window
                let _ = unsafe { ClipCursor(None) };
            }
        }
        WM_DISPLAYCHANGE | WAKE => INPUT.with_borrow_mut(|i| i.wake = true),
        WM_CLOSE => INPUT.with_borrow_mut(|i| i.close = true),
        _ => return unsafe { DefWindowProcW(w, m, wp, lp) },
    }
    LRESULT(0)
}

/// The picture Windows shows as the window.
struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    pixels: *mut Pixel,
    size: [usize; 2],
}
impl Surface {
    fn new(size: [usize; 2]) -> Option<Self> {
        let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: size[0] as i32, biHeight: -(size[1] as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let b = CreateDIBSection(Some(dc), &BITMAPINFO { bmiHeader: head, ..Default::default() }, DIB_RGB_COLORS, &mut bits, None, 0);
            let Some(bitmap) = b.ok().filter(|_| !bits.is_null()) else {
                let _ = DeleteDC(dc);
                return None;
            };
            Some(Self { dc, bitmap, before: SelectObject(dc, bitmap.into()), pixels: bits.cast(), size })
        }
    }
    fn pixels(&mut self) -> &mut [Pixel] {
        // SAFETY: the bitmap has exactly this many 32-bit pixels and lives as long as `self`
        unsafe { std::slice::from_raw_parts_mut(self.pixels, self.size[0] * self.size[1]) }
    }
    fn show(&self, w: HWND, at: [i32; 2], alpha: u8) {
        let (p, s) = (POINT { x: at[0], y: at[1] }, SIZE { cx: self.size[0] as i32, cy: self.size[1] as i32 });
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = unsafe { UpdateLayeredWindow(w, None, Some(&p), Some(&s), Some(self.dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA) };
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.before);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

fn style(p: &Place) -> WINDOW_EX_STYLE {
    let mut s = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
    if p.through {
        s |= WS_EX_TRANSPARENT;
    }
    if !p.keys {
        s |= WS_EX_NOACTIVATE;
    }
    s
}
fn create(name: &str, p: &Place) -> Option<HWND> {
    unsafe {
        let me = GetModuleHandleW(None).ok()?;
        // the second window finds the class already there
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(heard), hInstance: me.into(), lpszClassName: CLASS, ..Default::default() });
        CreateWindowExW(style(p), CLASS, &HSTRING::from(name), WS_POPUP, p.at[0], p.at[1], 1, 1, None, None, Some(me.into()), None).ok()
    }
}

/// The window and what hangs on it. Gone also when painting panics: nothing of DarkHub may stay over the screen.
struct Open<'a> {
    w: HWND,
    out: &'a AtomicIsize,
    timer: Option<HANDLE>,
    keys: bool,
    /// Who had the keyboard before.
    before: HWND,
}
impl Drop for Open<'_> {
    fn drop(&mut self) {
        self.out.store(0, Relaxed);
        unsafe {
            if self.keys {
                PANELS.fetch_sub(1, Relaxed);
                // the keyboard goes back to the game
                if GetForegroundWindow() == self.w {
                    let _ = SetForegroundWindow(self.before);
                }
            }
            let _ = DestroyWindow(self.w);
            if let Some(t) = self.timer {
                let _ = CloseHandle(t);
            }
        }
    }
}

fn run(name: &str, ctx: &egui::Context, mut place: Place, out: &AtomicIsize, quit: &AtomicBool, cost: &AtomicU32, mut paint: impl FnMut(&mut Ui, &mut Place)) {
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    egui_extras::install_image_loaders(ctx);
    dh_core::theme::install(ctx);
    dh_core::motion::set(ctx, dh_core::motion::of_windows());
    let before = unsafe { GetForegroundWindow() };
    let Some(w) = create(name, &place) else { return };
    // ordinary waits are rounded to 16 ms, twice the time of a frame here
    let timer = unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0) }.ok();
    let keys = place.keys;
    let _open = Open { w, out, timer, keys, before };
    if keys {
        PANELS.fetch_add(1, Relaxed);
    }
    out.store(w.0 as isize, Relaxed);
    let start = Instant::now();
    let (mut raster, mut surface) = (Raster::default(), None::<Surface>);
    let (mut last, mut next) = (start, start);
    let (mut shown, mut styled, mut passes, mut above) = (false, style(&place), 0, start);
    let (mut picture, mut put, mut tries) = (0, ([0; 2], 0), 0);
    while !quit.load(Relaxed) && !place.close {
        let wait = next.saturating_duration_since(Instant::now()).min(Duration::from_secs(1));
        unsafe {
            let due = -(wait.as_nanos() as i64 / 100).max(1);
            match timer.filter(|t| SetWaitableTimer(*t, &due, 0, None, None, false).is_ok()) {
                Some(t) => MsgWaitForMultipleObjectsEx(Some(&[t]), 1100, QS_ALLINPUT, MWMO_INPUTAVAILABLE),
                None => MsgWaitForMultipleObjectsEx(None, wait.as_millis() as u32, QS_ALLINPUT, MWMO_INPUTAVAILABLE),
            };
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            // a game that puts itself over everything does it once: this comes back a second later
            if shown && above.elapsed() > Duration::from_secs(1) {
                above = Instant::now();
                if keys || PANELS.load(Relaxed) == 0 {
                    let _ = SetWindowPos(w, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOSENDCHANGING);
                }
                // Windows may refuse the keyboard the first time
                if keys && tries < 2 && !INPUT.with_borrow(|i| i.focused) {
                    tries += 1;
                    let _ = SetForegroundWindow(w);
                }
            }
        }
        let asked = INPUT.with_borrow_mut(|i| {
            place.close |= i.close;
            std::mem::take(&mut i.wake) || !i.events.is_empty()
        });
        if asked {
            next = next.min(last + FRAME);
        }
        if Instant::now() < next || place.close {
            continue;
        }
        last = Instant::now();
        let mut raw = egui::RawInput { time: Some(start.elapsed().as_secs_f64()), ..Default::default() };
        INPUT.with_borrow_mut(|i| {
            i.scale = place.scale;
            i.keys = keys;
            i.painting = true;
            place.focused = i.focused;
            raw.events = std::mem::take(&mut i.events);
            raw.focused = i.focused || i.inside;
        });
        // room to grow: the content says how big the window is, not the other way round
        raw.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(4000.0, 4000.0)));
        raw.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(place.scale);
        let ready = passes > 0; // the fonts only exist from the second pass on
        let mut o = ctx.run_ui(raw, |ui| if ready { paint(ui, &mut place) });
        passes += 1;
        INPUT.with_borrow_mut(|i| {
            i.painting = false;
            i.cursor = o.platform_output.cursor_icon;
        });
        let delay = o.viewport_output.get(&ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        next = if ready { last.checked_add(delay.max(FRAME)).unwrap_or(last + Duration::from_secs(3600)) } else { last };
        if !ready || place.hidden {
            raster.textures(&mut o.textures_delta);
            if std::mem::take(&mut shown) {
                let _ = unsafe { ShowWindow(w, SW_HIDE) };
            }
            continue;
        }
        let k = o.pixels_per_point;
        let size = [place.size.x, place.size.y].map(|v| ((v * k).ceil() as usize).clamp(1, 8192));
        let shapes = ctx.tessellate(std::mem::take(&mut o.shapes), k);
        let now = fingerprint(size, k, &shapes);
        let new = now != picture || !o.textures_delta.is_empty() || surface.is_none();
        if new {
            if surface.as_ref().is_none_or(|s| s.size != size) {
                surface = Surface::new(size);
            }
            let Some(s) = &mut surface else {
                o.textures_delta.clear();
                return;
            };
            raster.paint(s.pixels(), size, k, &shapes, &mut o.textures_delta);
            picture = now;
        }
        let want = style(&place);
        if want != styled {
            styled = want;
            unsafe { SetWindowLongPtrW(w, GWL_EXSTYLE, want.0 as isize) };
        }
        let to = (place.at, (place.alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
        if new || !shown || to != put {
            put = to;
            surface.iter().for_each(|s| s.show(w, to.0, to.1));
        }
        if !std::mem::replace(&mut shown, true) {
            above = Instant::now();
            unsafe {
                let _ = ShowWindow(w, SW_SHOWNOACTIVATE);
                if keys {
                    let _ = SetForegroundWindow(w);
                }
            }
        }
        if new {
            let (took, was) = (last.elapsed().as_micros().min(1_000_000) as u32, cost.load(Relaxed));
            // close to the quickest ones: in the others Windows gave the processor to somebody else meanwhile, usually the game
            cost.store(if was == 0 || took < was { took } else { was + (took - was).div_ceil(64) }, Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    /// A window outside of every monitor, so nobody sees it.
    #[test]
    fn has_a_life_of_its_own() {
        let log = Arc::new(Mutex::new((0u32, 0u32, String::new(), Place::default())));
        let l = log.clone();
        let place = Place { at: [-9000, -9000], size: vec2(200.0, 100.0), through: false, ..Default::default() };
        let g = Glass::open("DarkHub test", place, move |ui, p| {
            let mut l = l.lock().unwrap();
            l.0 += 1;
            if ui.put(Rect::from_min_size(Pos2::ZERO, vec2(80.0, 40.0)), egui::Button::new("ok")).clicked() {
                l.1 += 1;
            }
            for e in ui.input(|i| i.events.clone()) {
                if let Event::Text(t) = e {
                    l.2 += &t;
                }
            }
            p.close = l.2 == "fim";
            l.3 = p.clone();
        });
        let wait = |ok: &dyn Fn() -> bool| {
            let t = Instant::now();
            while !ok() && t.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(ok(), "{:?}", log.lock().unwrap());
        };
        wait(&|| log.lock().unwrap().0 > 0);
        std::thread::sleep(Duration::from_millis(300));
        let still = log.lock().unwrap().0;
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(log.lock().unwrap().0, still, "with nothing new, nothing is painted");
        g.wake();
        wait(&|| log.lock().unwrap().0 > still);
        // the mouse and the keyboard, as Windows sends them
        let w = HWND(g.window.load(Relaxed) as _);
        let send = |m, wp: usize, lp: isize| unsafe { PostMessageW(Some(w), m, WPARAM(wp), LPARAM(lp)).unwrap() };
        let on = (20 << 16) | 30;
        send(WM_MOUSEMOVE, 0, on);
        std::thread::sleep(Duration::from_millis(60));
        send(WM_LBUTTONDOWN, 1, on);
        std::thread::sleep(Duration::from_millis(60));
        send(WM_LBUTTONUP, 0, on);
        wait(&|| log.lock().unwrap().1 == 1);
        assert!(g.alive() && unsafe { IsWindowVisible(w) }.as_bool());
        for c in "fim".chars() {
            send(WM_CHAR, c as usize, 0);
        }
        wait(&|| !g.alive());
        assert!(!unsafe { IsWindow(Some(w)) }.as_bool());
        // dropped while open
        let g = Glass::open("DarkHub test", Place { at: [-9000, -9000], ..Default::default() }, |_, _| {});
        let t = Instant::now();
        drop(g);
        assert!(t.elapsed() < Duration::from_secs(3));
    }
    fn until(ok: impl Fn() -> bool) -> bool {
        let t = Instant::now();
        while !ok() && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        ok()
    }
    /// It never takes the keyboard from the game, lets clicks through, and one with nothing to show is not there.
    #[test]
    fn a_display_does_not_disturb() {
        let front = unsafe { GetForegroundWindow() };
        let hide = Arc::new(AtomicBool::new(true));
        let h = hide.clone();
        let g = Glass::open("DarkHub test", Place { at: [-9000, -9000], size: vec2(40.0, 20.0), ..Default::default() }, move |ui, p| {
            p.hidden = h.load(Relaxed);
            p.alpha = 0.5;
            ui.painter().rect_filled(Rect::from_min_size(Pos2::ZERO, p.size), 0, egui::Color32::WHITE);
        });
        assert!(until(|| g.window.load(Relaxed) != 0));
        let w = HWND(g.window.load(Relaxed) as _);
        std::thread::sleep(Duration::from_millis(400));
        assert!(!unsafe { IsWindowVisible(w) }.as_bool() && g.cost() == 0, "hidden: no window and no painting");
        hide.store(false, Relaxed);
        g.wake();
        assert!(until(|| unsafe { IsWindowVisible(w) }.as_bool()));
        let s = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(w, GWL_EXSTYLE) } as u32);
        assert!(s.contains(WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW), "{s:?}");
        assert!(is_glass(w) && !is_glass(front));
        // the user may change windows while this runs, so only this one is certain
        assert_ne!(unsafe { GetForegroundWindow() }, w);
        assert!(until(|| g.cost() > 0));
        hide.store(true, Relaxed);
        g.wake();
        assert!(until(|| !unsafe { IsWindowVisible(w) }.as_bool()));
    }
    /// A close button may own the window it is in; a panic in the content leaves nothing on the screen.
    #[test]
    fn ends_from_inside_and_after_a_panic() {
        let own: Arc<Mutex<Option<Glass>>> = Arc::default();
        let (o, done) = (own.clone(), Arc::new(AtomicBool::new(false)));
        let d = done.clone();
        let place = Place { at: [-9000, -9000], ..Default::default() };
        let g = Glass::open("DarkHub test", place.clone(), move |_, _| {
            let me = o.lock().unwrap().take();
            if me.is_some() {
                drop(me);
                d.store(true, Relaxed);
            }
        });
        let w = g.window.clone();
        *own.lock().unwrap() = Some(g);
        assert!(until(|| {
            if let Some(g) = own.lock().unwrap().as_ref() {
                g.wake();
            }
            done.load(Relaxed)
        }));
        assert!(until(|| w.load(Relaxed) == 0));
        let g = Glass::open("DarkHub test", place, |_, _| panic!("the content of a window failed, as the test wants"));
        assert!(until(|| !g.alive()) && g.window.load(Relaxed) == 0);
    }
    /// The colours that reach the screen: what is behind stays, and the same picture is not painted twice.
    #[test]
    fn the_same_picture_has_the_same_number() {
        let ctx = egui::Context::default();
        let draw = |x: f32| {
            let mut o = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.painter().rect_filled(Rect::from_min_size(pos2(x, 1.0), vec2(9.0, 9.0)), 0, egui::Color32::RED);
            });
            o.textures_delta.clear();
            fingerprint([20, 20], 1.0, &ctx.tessellate(o.shapes, 1.0))
        };
        assert!(draw(1.0) == draw(1.0) && draw(1.0) != draw(2.0));
    }
}
