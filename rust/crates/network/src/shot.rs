//! Pictures of the screen in its real pixels: whole monitors or an area drawn by the user over the frozen screen.
use crate::{Say, say};
use image::RgbaImage;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, SetCapture, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, w};

fn win(e: windows::core::Error) -> Say {
    e.message().into()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    /// Name and position: Windows renumbers monitors when they reconnect.
    pub key: String,
    pub name: String,
    pub primary: bool,
    pub at: RECT,
}

/// Real pixels, also when this thread was started by something that scales.
fn real_pixels() {
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub fn displays() -> Vec<Display> {
    real_pixels();
    let mut out: Vec<Display> = dh_core::sys::screens().into_iter().map(|s| Display { key: s.key, name: s.name, primary: s.primary, at: RECT { left: s.at[0], top: s.at[1], right: s.at[2], bottom: s.at[3] } }).collect();
    out.sort_by_key(|d| (d.at.left, d.at.top));
    out
}

/// What a capture covers: `cursor`, `primary`, `all`, or a monitor. One that left falls back to the one under the mouse.
fn cover(mode: &str, all: &[Display], mouse: POINT) -> Option<RECT> {
    let under = || all.iter().find(|d| (d.at.left..d.at.right).contains(&mouse.x) && (d.at.top..d.at.bottom).contains(&mouse.y));
    let primary = || all.iter().find(|d| d.primary).or(all.first());
    match mode {
        "all" => all.iter().map(|d| d.at).reduce(|a, b| RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }),
        "primary" => primary().map(|d| d.at),
        "cursor" => under().or(primary()).map(|d| d.at),
        key => {
            let name = key.rsplit_once('@').map_or(key, |k| k.0);
            all.iter().find(|d| d.key == key).or(all.iter().find(|d| d.name == name)).or(under()).or(primary()).map(|d| d.at)
        }
    }
}

/// The mode of `take` for the window in use.
pub const WINDOW: &str = "window";
/// Where the window in use is, without its shadow, on the monitors. None: the desktop itself is in front.
fn front(all: &[Display]) -> Option<RECT> {
    let (mut r, mut on) = (RECT::default(), RECT::default());
    unsafe {
        let h = GetForegroundWindow();
        let mut name = [0u16; 32];
        let n = GetClassNameW(h, &mut name) as usize;
        if h.is_invalid() || ["Progman", "WorkerW"].contains(&String::from_utf16_lossy(&name[..n]).as_str()) {
            return None;
        }
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32).is_err() {
            GetWindowRect(h, &mut r).ok()?;
        }
        let all = cover("all", all, POINT::default())?;
        IntersectRect(&mut on, &r, &all).as_bool().then_some(on)
    }
}

/// A picture in memory that GDI can draw. BGRA, top row first.
struct Dib {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    w: i32,
    h: i32,
}
impl Dib {
    fn new(w: i32, h: i32) -> Result<Self, Say> {
        let i = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        unsafe {
            let dc = CreateCompatibleDC(None);
            match CreateDIBSection(Some(dc), &i, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bmp) => Ok(Self { dc, bmp, old: SelectObject(dc, bmp.into()), bits: bits.cast(), w, h }),
                Err(e) => {
                    _ = DeleteDC(dc);
                    Err(win(e))
                }
            }
        }
    }
    fn bytes(&mut self) -> &mut [u8] {
        unsafe {
            _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.w as usize * self.h as usize * 4)
        }
    }
    fn cut(&mut self, r: RECT) -> RgbaImage {
        let w = self.w as usize;
        let b = self.bytes();
        RgbaImage::from_fn((r.right - r.left) as u32, (r.bottom - r.top) as u32, |x, y| {
            let i = ((r.top as usize + y as usize) * w + r.left as usize + x as usize) * 4;
            image::Rgba([b[i + 2], b[i + 1], b[i], 255])
        })
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            _ = DeleteObject(self.bmp.into());
            _ = DeleteDC(self.dc);
        }
    }
}

/// A game has the whole screen for itself: GDI sees black or an old picture, and any window over it would take the game out of there.
pub fn exclusive() -> bool {
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}
/// What the card sends to the monitor that has all of `r`, also when a game owns it.
fn sent(r: RECT) -> windows::core::Result<Dib> {
    let no = || windows::core::Error::from(DXGI_ERROR_UNSUPPORTED);
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1()?;
        let (card, out, at) = (0..).map_while(|n| f.EnumAdapters1(n).ok()).flat_map(|a| (0..).map_while(move |n| Some((a.clone(), a.EnumOutputs(n).ok()?)))).find_map(|(a, o)| {
            let d = o.GetDesc().ok()?;
            let at = d.DesktopCoordinates;
            // shortcut: a turned monitor comes lying down and is left to GDI, turn it here if games are played on one
            let straight = [DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED].contains(&d.Rotation);
            (straight && at.left <= r.left && at.top <= r.top && at.right >= r.right && at.bottom >= r.bottom).then_some((a, o, at))
        }).ok_or_else(no)?;
        let (mut d, mut c) = (None, None);
        D3D11CreateDevice(&card, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d), None, Some(&mut c))?;
        let (d, c) = (d.ok_or_else(no)?, c.ok_or_else(no)?);
        // the first asks for the colours of a normal screen, also of one with HDR
        let dup = out.cast::<IDXGIOutput5>().and_then(|o| o.DuplicateOutput1(&d, 0, &[DXGI_FORMAT_B8G8R8A8_UNORM])).or_else(|_| out.cast::<IDXGIOutput1>()?.DuplicateOutput(&d))?;
        let until = std::time::Instant::now() + std::time::Duration::from_millis(700);
        loop {
            let (mut i, mut p) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            dup.AcquireNextFrame(200, &mut i, &mut p).or_else(|e| if e.code() == DXGI_ERROR_WAIT_TIMEOUT && std::time::Instant::now() < until { Ok(()) } else { Err(e) })?;
            let Some(p) = p else { continue };
            // before the first one that was really drawn it is empty
            if i.LastPresentTime == 0 && std::time::Instant::now() < until {
                dup.ReleaseFrame()?;
                continue;
            }
            let (t, mut how) = (p.cast::<ID3D11Texture2D>()?, D3D11_TEXTURE2D_DESC::default());
            t.GetDesc(&mut how);
            let (x, y) = ((r.left - at.left) as usize, (r.top - at.top) as usize);
            let mut o = Dib::new(r.right - r.left, r.bottom - r.top).map_err(|_| no())?;
            let (w, h) = (o.w as usize, o.h as usize);
            if how.Format != DXGI_FORMAT_B8G8R8A8_UNORM || (how.Width as usize) < x + w || (how.Height as usize) < y + h {
                return Err(no()); // a game in another resolution
            }
            how = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0, ..how };
            let mut ours = None;
            d.CreateTexture2D(&how, None, Some(&mut ours))?;
            let (ours, mut m) = (ours.ok_or_else(no)?, D3D11_MAPPED_SUBRESOURCE::default());
            c.CopyResource(&ours, &t);
            c.Map(&ours, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            for (n, line) in o.bytes().chunks_exact_mut(w * 4).enumerate() {
                line.copy_from_slice(std::slice::from_raw_parts(m.pData.cast::<u8>().add((y + n) * m.RowPitch as usize + x * 4), w * 4));
            }
            c.Unmap(&ours, 0);
            return Ok(o);
        }
    }
}
fn grab(r: RECT) -> Result<Dib, Say> {
    let of_a_game = exclusive();
    if of_a_game && let Ok(d) = sent(r) {
        return Ok(d);
    }
    let mut d = copied(r)?;
    if !of_a_game && d.bytes().chunks_exact(4).all(|p| p[..3] == [0; 3]) && let Ok(s) = sent(r) {
        d = s;
    }
    Ok(d)
}
fn copied(r: RECT) -> Result<Dib, Say> {
    let d = Dib::new(r.right - r.left, r.bottom - r.top)?;
    unsafe {
        let s = GetDC(None);
        let ok = BitBlt(d.dc, 0, 0, d.w, d.h, Some(s), r.left, r.top, SRCCOPY | CAPTUREBLT);
        ReleaseDC(None, s);
        ok.map_err(win)?;
    }
    Ok(d)
}
fn whole(d: &Dib) -> RECT {
    RECT { left: 0, top: 0, right: d.w, bottom: d.h }
}

/// A window of DarkHub that is not in the picture: what is behind it shows. It never disappears from the screen itself.
struct Unseen(HWND);
impl Unseen {
    fn new(window: isize) -> Option<Self> {
        let h = HWND(window as _);
        unsafe {
            if window == 0 || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return None;
            }
            SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE).ok()?;
        }
        std::thread::sleep(std::time::Duration::from_millis(60)); // until Windows has drawn the desktop again
        Some(Self(h))
    }
}
impl Drop for Unseen {
    fn drop(&mut self) {
        _ = unsafe { SetWindowDisplayAffinity(self.0, WDA_NONE) }; // it may have been closed meanwhile
    }
}

/// Takes the picture. `Ok(None)`: the user gave up choosing the area. `without`: a window to leave out, or 0.
pub fn take(mode: &str, area: bool, without: isize) -> Result<Option<RgbaImage>, Say> {
    real_pixels();
    let mut mouse = POINT::default();
    unsafe { _ = GetCursorPos(&mut mouse) };
    let all = displays();
    let r = if mode == WINDOW { front(&all).or_else(|| cover("cursor", &all, mouse)) } else { cover(mode, &all, mouse) }.ok_or_else(|| say!("O Windows não informou nenhum monitor.", "Windows reported no monitor."))?;
    let mut d = {
        let _out = Unseen::new(without);
        grab(r)?
    };
    if !area {
        let all = whole(&d);
        return Ok(Some(d.cut(all)));
    }
    let (r, _, mut d) = pick(d, r)?;
    Ok(r.map(|r| d.cut(r)))
}

/// Nothing came: what is on the screen does not let itself be copied.
pub fn black(i: &RgbaImage) -> bool {
    i.pixels().all(|p| p.0[..3] == [0; 3])
}

/// The colour of the pixel the user clicks, and where it is on the desktop.
pub fn color() -> Result<Option<([u8; 3], i32, i32)>, Say> {
    real_pixels();
    let at = cover("all", &displays(), POINT::default()).ok_or_else(|| say!("O Windows não informou nenhum monitor.", "Windows reported no monitor."))?;
    let (r, m, mut d) = pick(grab(at)?, at)?;
    let (x, y) = (m.x.clamp(0, d.w - 1), m.y.clamp(0, d.h - 1));
    Ok(r.map(|_| {
        let p = d.cut(RECT { left: x, top: y, right: x + 1, bottom: y + 1 }).get_pixel(0, 0).0;
        ([p[0], p[1], p[2]], at.left + x, at.top + y)
    }))
}

/// The corners in any order, inside the picture. `None` for a click without a drag.
fn area(a: POINT, b: POINT, w: i32, h: i32) -> Option<RECT> {
    let r = RECT { left: a.x.min(b.x).clamp(0, w), top: a.y.min(b.y).clamp(0, h), right: a.x.max(b.x).clamp(0, w), bottom: a.y.max(b.y).clamp(0, h) };
    (r.right - r.left >= 3 && r.bottom - r.top >= 3).then_some(r)
}

struct Picker {
    bright: Dib,
    dim: Dib,
    back: Dib,
    from: Option<POINT>,
    mouse: POINT,
    picked: Option<RECT>,
    /// Pixels of the loupe window; grows with the text size of the screen.
    font: HFONT,
    since: std::time::Instant,
}

const CELLS: i32 = 15;
const CELL: i32 = 11;

/// Everything into `back`: dark screen, the area, its size, and a loupe that shows single pixels.
fn paint(p: &Picker) {
    let (w, h, dc) = (p.back.w, p.back.h, p.back.dc);
    unsafe {
        _ = BitBlt(dc, 0, 0, w, h, Some(p.dim.dc), 0, 0, SRCCOPY);
        SelectObject(dc, p.font.into());
        SetTextColor(dc, COLORREF(0x00d0_e5ef));
        SetBkColor(dc, COLORREF(0x0009_0a0b));
        SetBkMode(dc, OPAQUE);
        let cream = CreateSolidBrush(COLORREF(0x00d0_e5ef));
        let label = |x: i32, y: i32, s: &str| {
            let u: Vec<u16> = s.encode_utf16().collect();
            _ = TextOutW(dc, x, y, &u);
        };
        let sel = p.from.and_then(|a| area(a, p.mouse, w, h));
        if let Some(r) = sel {
            _ = BitBlt(dc, r.left, r.top, r.right - r.left, r.bottom - r.top, Some(p.bright.dc), r.left, r.top, SRCCOPY);
            FrameRect(dc, &r, cream);
            label(r.left + 4, if r.top > 26 { r.top - 24 } else { r.top + 6 }, &format!(" {} x {} ", r.right - r.left, r.bottom - r.top));
        }
        let (side, m) = (CELLS * CELL, p.mouse);
        let x = if m.x + 24 + side > w { m.x - 24 - side } else { m.x + 24 };
        let y = if m.y + 48 + side > h { m.y - 48 - side } else { m.y + 24 };
        let half = CELLS / 2;
        _ = PatBlt(dc, x, y, side, side, BLACKNESS);
        // only what is inside the picture
        let (l, t) = ((m.x - half).max(0), (m.y - half).max(0));
        let (r, b) = ((m.x + half + 1).min(w), (m.y + half + 1).min(h));
        SetStretchBltMode(dc, COLORONCOLOR);
        _ = StretchBlt(dc, x + (l - m.x + half) * CELL, y + (t - m.y + half) * CELL, (r - l) * CELL, (b - t) * CELL, Some(p.bright.dc), l, t, r - l, b - t, SRCCOPY);
        FrameRect(dc, &RECT { left: x - 1, top: y - 1, right: x + side + 1, bottom: y + side + 1 }, cream);
        FrameRect(dc, &RECT { left: x + half * CELL, top: y + half * CELL, right: x + (half + 1) * CELL, bottom: y + (half + 1) * CELL }, cream);
        label(x, y + side + 3, &format!(" x {}  y {} ", m.x, m.y));
        _ = DeleteObject(cream.into());
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let s = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Picker;
        if s.is_null() {
            return DefWindowProcW(h, m, wp, l);
        }
        let s = &mut *s;
        let at = POINT { x: i32::from(l.0 as i16), y: i32::from((l.0 >> 16) as i16) };
        match m {
            WM_LBUTTONDOWN => {
                (s.from, s.mouse) = (Some(at), at);
                SetCapture(h);
            }
            WM_MOUSEMOVE => {
                s.mouse = at;
                _ = InvalidateRect(Some(h), None, false);
            }
            WM_LBUTTONUP => {
                _ = ReleaseCapture();
                if let Some(a) = s.from.take() {
                    // a click without a drag is the whole screen
                    s.picked = area(a, at, s.bright.w, s.bright.h).or(Some(whole(&s.bright)));
                    PostQuitMessage(0);
                }
            }
            WM_KEYDOWN if wp.0 == usize::from(VK_RETURN.0) => {
                s.picked = Some(whole(&s.bright));
                PostQuitMessage(0);
            }
            WM_KEYDOWN if wp.0 == usize::from(VK_ESCAPE.0) => PostQuitMessage(0),
            WM_RBUTTONUP | WM_CLOSE => PostQuitMessage(0),
            // Windows may refuse the keyboard to a window opened by a hotkey: Esc is asked for here.
            // Forgotten on the screen, it gives the screen back.
            WM_TIMER => {
                if GetAsyncKeyState(i32::from(VK_ESCAPE.0)) < 0 || s.since.elapsed().as_secs() >= 120 {
                    PostQuitMessage(0);
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                paint(s);
                let mut p = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut p);
                _ = BitBlt(dc, 0, 0, s.back.w, s.back.h, Some(s.back.dc), 0, 0, SRCCOPY);
                _ = EndPaint(h, &p);
            }
            _ => return DefWindowProcW(h, m, wp, l),
        }
        LRESULT(0)
    }
}

fn picker(bright: Dib) -> Result<Picker, Say> {
    let mut dim = Dib::new(bright.w, bright.h)?;
    unsafe { BitBlt(dim.dc, 0, 0, dim.w, dim.h, Some(bright.dc), 0, 0, SRCCOPY) }.map_err(win)?;
    dim.bytes().iter_mut().for_each(|b| *b = (u16::from(*b) * 11 / 20) as u8);
    let font = unsafe { CreateFontW(-15, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI")) };
    Ok(Picker { back: Dib::new(bright.w, bright.h)?, bright, dim, from: None, mouse: POINT::default(), picked: None, font, since: std::time::Instant::now() })
}

/// Blocks until an area is drawn; `None` when the user gives up with Esc or the right button.
fn pick(bright: Dib, at: RECT) -> Result<(Option<RECT>, POINT, Dib), Say> {
    let mut s = picker(bright)?;
    unsafe {
        _ = GetCursorPos(&mut s.mouse);
        s.mouse = POINT { x: s.mouse.x - at.left, y: s.mouse.y - at.top };
        let me = GetModuleHandleW(None).map_err(win)?.into();
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: me, hCursor: LoadCursorW(None, IDC_CROSS).map_err(win)?, lpszClassName: w!("DarkHubShotArea"), ..Default::default() };
        RegisterClassW(&class); // a second time fails harmlessly: it is the same class
        let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("DarkHubShotArea"), w!("DarkHub"), WS_POPUP, at.left, at.top, s.bright.w, s.bright.h, None, None, Some(me), None).map_err(win)?;
        _ = ShowWindow(h, SW_SHOW);
        // asked by a key while another program is in front, Windows refuses it, and Esc would not be heard: who typed last may
        if !SetForegroundWindow(h).as_bool() || GetForegroundWindow() != h {
            crate::print::nobody();
            _ = SetForegroundWindow(h);
        }
        SetWindowLongPtrW(h, GWLP_USERDATA, &raw mut s as isize);
        _ = InvalidateRect(Some(h), None, false);
        SetTimer(Some(h), 1, 50, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        SetWindowLongPtrW(h, GWLP_USERDATA, 0);
        _ = DestroyWindow(h);
        _ = DeleteObject(s.font.into());
    }
    Ok((s.picked, s.mouse, s.bright))
}

/// How much to enlarge a small area: viewers stretch it with blur, whole factors keep each pixel a sharp square.
pub fn factor(w: u32, h: u32, mode: &str) -> u32 {
    let long = w.max(h).max(1);
    match mode {
        "2" | "3" | "4" => mode.parse().expect("a digit"),
        "auto" if long < 1200 => (1600 / long).clamp(2, 4),
        _ => 1,
    }
}
pub fn enlarge(i: RgbaImage, n: u32, smooth: bool) -> RgbaImage {
    use image::imageops::{FilterType, resize, unsharpen};
    if n <= 1 {
        return i;
    }
    let (w, h) = (i.width() * n, i.height() * n);
    if smooth { unsharpen(&resize(&i, w, h, FilterType::Lanczos3), 0.6, 2) } else { resize(&i, w, h, FilterType::Nearest) }
}

/// Saves as PNG with the date in the name, never over another file.
pub fn save(dir: &Path, i: &RgbaImage) -> Result<PathBuf, Say> {
    std::fs::create_dir_all(dir)?;
    let base = chrono::Local::now().format("DarkHub_%Y-%m-%d_%H-%M-%S").to_string();
    let png = png(i)?;
    for n in 1.. {
        let f = dir.join(if n == 1 { format!("{base}.png") } else { format!("{base} ({n}).png") });
        match std::fs::File::create_new(&f) {
            Ok(mut o) => {
                if let Err(e) = std::io::Write::write_all(&mut o, &png) {
                    drop(o);
                    _ = std::fs::remove_file(&f); // half a picture is no use to anybody
                    return Err(e.into());
                }
                return Ok(f);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    unreachable!("numbers do not end")
}
fn png(i: &RgbaImage) -> Result<Vec<u8>, Say> {
    let mut b = std::io::Cursor::new(vec![]);
    i.write_to(&mut b, image::ImageFormat::Png).map_err(|e| Say::from(e.to_string()))?;
    Ok(b.into_inner())
}

/// The format every program understands: header and rows from the bottom up.
fn dib(i: &RgbaImage) -> Vec<u8> {
    let (w, h) = i.dimensions();
    let mut b = vec![];
    for v in [40, w, h, 32 << 16 | 1, 0, w * h * 4, 0, 0, 0, 0] {
        b.extend(v.to_le_bytes());
    }
    for y in (0..h).rev() {
        (0..w).for_each(|x| {
            let p = i.get_pixel(x, y).0;
            b.extend([p[2], p[1], p[0], 255]);
        });
    }
    b
}

/// Puts a picture, a text or both in the clipboard: image programs paste the picture, text fields the link.
/// Tells the number Windows gives to this content, to know later if it is still there.
pub fn clipboard(i: Option<&RgbaImage>, s: Option<&str>) -> Result<u32, Say> {
    let mut all: Vec<(u32, Vec<u8>)> = vec![];
    if let Some(i) = i {
        all.push((unsafe { RegisterClipboardFormatW(w!("PNG")) }, png(i)?));
        all.push((8, dib(i))); // CF_DIB
    }
    if let Some(s) = s {
        all.push((13, s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())); // CF_UNICODETEXT
    }
    unsafe {
        let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).map_err(win)?;
        let r = (|| {
            let mut tries = 0;
            // another program may be reading it right now
            while let Err(e) = OpenClipboard(Some(h)) {
                tries += 1;
                if tries > 20 {
                    return Err(win(e));
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            let put = || -> windows::core::Result<()> {
                EmptyClipboard()?;
                for (f, b) in &all {
                    let g = GlobalAlloc(GMEM_MOVEABLE, b.len())?;
                    let p = GlobalLock(g);
                    std::ptr::copy_nonoverlapping(b.as_ptr(), p.cast(), b.len());
                    _ = GlobalUnlock(g);
                    SetClipboardData(*f, Some(HANDLE(g.0)))?; // Windows owns the memory from here
                }
                Ok(())
            };
            let r = put();
            _ = CloseClipboard();
            r.map_err(win)
        })();
        _ = DestroyWindow(h);
        r.map(|()| GetClipboardSequenceNumber())
    }
}
pub fn clipboard_now() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// A camera shutter: a burst of noise for each curtain. Made here, no sound file is shipped.
fn shutter_wav() -> Vec<u8> {
    const RATE: u32 = 44_100;
    let n = RATE * 12 / 100;
    let mut seed = 0x2545_f491_u32;
    let mut low = 0.0f32;
    let pcm: Vec<u8> = (0..n)
        .flat_map(|i| {
            let x = i as f32 / n as f32;
            let env = if x < 0.35 { (-x / 0.06).exp() } else { 0.55 * (-(x - 0.35) / 0.08).exp() };
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
            low += 0.45 * (noise - low); // softer than plain noise
            ((low * env * 0.5 * f32::from(i16::MAX)) as i16).to_le_bytes()
        })
        .collect();
    let mut b = b"RIFF".to_vec();
    b.extend((36 + pcm.len() as u32).to_le_bytes());
    b.extend(b"WAVEfmt ");
    [16, 1 << 16 | 1, RATE, RATE * 2, 16 << 16 | 2].iter().for_each(|v: &u32| b.extend(v.to_le_bytes()));
    b.extend(b"data");
    b.extend((pcm.len() as u32).to_le_bytes());
    b.extend(pcm);
    b
}
pub fn shutter() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT};
    let b = shutter_wav();
    // blocks this thread until it ends, so the memory stays valid
    unsafe { _ = PlaySoundW(PCWSTR(b.as_ptr().cast()), None, SND_MEMORY | SND_NODEFAULT) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitors_and_areas() {
        let d = |n: &str, l, t, r, b, primary| Display { key: format!("{n}@{l},{t}"), name: n.into(), primary, at: RECT { left: l, top: t, right: r, bottom: b } };
        let all = [d("A", 0, 0, 2560, 1440, true), d("B", -1920, 200, 0, 1280, false)];
        let c = |m, x, y| cover(m, &all, POINT { x, y }).unwrap();
        assert_eq!(c("cursor", -5, 300), all[1].at);
        assert_eq!(c("cursor", 9999, 0), all[0].at);
        assert_eq!(c("B@-1920,200", 0, 0), all[1].at);
        assert_eq!(c("B@1,1", 0, 0), all[1].at, "moved in the settings");
        assert_eq!(c("gone@0,0", -5, 300), all[1].at);
        assert_eq!(c("all", 0, 0), RECT { left: -1920, top: 0, right: 2560, bottom: 1440 });
        assert!(cover("all", &[], POINT::default()).is_none());
        let p = |x, y| POINT { x, y };
        assert_eq!(area(p(50, 40), p(-9, 10), 100, 100), Some(RECT { left: 0, top: 10, right: 50, bottom: 40 }));
        assert_eq!(area(p(5, 5), p(6, 60), 100, 100), None);
        assert_eq!([factor(200, 100, "auto"), factor(700, 90, "auto"), factor(1300, 9, "auto"), factor(9, 9, "off"), factor(9, 9, "3")], [4, 2, 1, 1, 3]);
    }

    /// Only reads the screen: no window is opened, nothing is sent, the picture stays in memory.
    #[test]
    fn real_screen_and_drawing() {
        let all = displays();
        assert!(all.iter().filter(|d| d.primary).count() == 1, "{all:?}");
        let i = take("primary", false, 0).unwrap().unwrap();
        let at = all.iter().find(|d| d.primary).unwrap().at;
        assert_eq!(i.dimensions(), ((at.right - at.left) as u32, (at.bottom - at.top) as u32));

        // the drawing of the selection, over a made-up screen
        let mut b = Dib::new(800, 500).unwrap();
        b.bytes().chunks_exact_mut(4).enumerate().for_each(|(i, p)| p.copy_from_slice(&[(i % 800 / 4) as u8, (i / 800 / 2) as u8, 160, 0]));
        let mut s = picker(b).unwrap();
        (s.from, s.mouse) = (Some(POINT { x: 300, y: 300 }), POINT { x: 100, y: 120 });
        paint(&s);
        let all = whole(&s.back);
        let i = s.back.cut(all);
        assert_eq!(i.get_pixel(295, 130).0[0], 160, "inside is bright");
        assert_eq!(i.get_pixel(700, 450).0[0], 88, "outside is dark");
        if let Some(d) = std::env::var_os("DH_PICTURES") {
            i.save(PathBuf::from(d).join("share-area.png")).unwrap();
        }
    }

    #[test]
    #[ignore = "opens a window: only in the test VM"]
    fn vm_a_window_stays_out_of_the_picture() {
        dh_core::sys::only_in_vm();
        real_pixels();
        unsafe {
            // the white of a static control, over everything
            let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("STATIC"), PCWSTR::null(), WS_POPUP | WS_VISIBLE, 0, 0, 200, 200, None, None, None, None).unwrap();
            let look = |without: isize| {
                let mut m = MSG::default();
                for _ in 0..20 {
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                *take("primary", false, without).unwrap().unwrap().get_pixel(100, 100)
            };
            let (with, without, again) = (look(0), look(h.0 as isize), look(0));
            println!("{with:?} {without:?} {again:?}");
            assert!(with != without && with == again);
            _ = DestroyWindow(h);
        }
    }

    #[test]
    #[ignore = "takes the whole screen: only in the test VM"]
    fn vm_a_game_that_owns_the_screen() {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        use windows::Win32::Graphics::Dxgi::Common::*;
        dh_core::sys::only_in_vm();
        real_pixels();
        unsafe {
            let at = displays().iter().find(|d| d.primary).unwrap().at;
            let seen = sent(at).map(|mut d| d.cut(at));
            println!("the card gives: {:?}", seen.as_ref().map(|i| (i.dimensions(), black(i))));
            let h = CreateWindowExW(WS_EX_TOPMOST, w!("STATIC"), w!("game"), WS_POPUP | WS_VISIBLE, 0, 0, at.right, at.bottom, None, None, None, None).unwrap();
            crate::print::nobody();
            _ = SetForegroundWindow(h);
            let how = DXGI_SWAP_CHAIN_DESC {
                BufferDesc: DXGI_MODE_DESC { Width: at.right as u32, Height: at.bottom as u32, Format: DXGI_FORMAT_R8G8B8A8_UNORM, ..Default::default() },
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 1, OutputWindow: h, Windowed: true.into(), ..Default::default()
            };
            let (mut s, mut d, mut c) = (None, None, None);
            let make = |kind, s: *mut _, d: *mut _, c: *mut _| D3D11CreateDeviceAndSwapChain(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_FLAG(0), None, D3D11_SDK_VERSION, Some(&how), Some(s), Some(d), None, Some(c));
            make(D3D_DRIVER_TYPE_HARDWARE, &mut s, &mut d, &mut c).unwrap();
            let (s, d, c): (IDXGISwapChain, ID3D11Device, ID3D11DeviceContext) = (s.unwrap(), d.unwrap(), c.unwrap());
            println!("whole: {:?}", s.SetFullscreenState(true, None));
            let play = |n: usize| for _ in 0..n {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); }
                let (b, mut v): (ID3D11Texture2D, _) = (s.GetBuffer(0).unwrap(), None);
                d.CreateRenderTargetView(&b, None, Some(&mut v)).unwrap();
                c.ClearRenderTargetView(v.as_ref().unwrap(), &[1.0, 0.0, 1.0, 1.0]);
                _ = s.Present(1, DXGI_PRESENT(0));
            };
            play(90);
            let mine = || { let mut on = Default::default(); s.GetFullscreenState(Some(&mut on), None).unwrap(); on.as_bool() };
            let was = (mine(), exclusive());
            let one = std::thread::spawn(|| take(WINDOW, false, 0).unwrap().unwrap());
            while !one.is_finished() { play(1) }
            let i = one.join().unwrap();
            let old = copied(at).map(|mut d| *d.cut(at).get_pixel(200, 200));
            let now = mine();
            _ = s.SetFullscreenState(false, None);
            _ = DestroyWindow(h);
            println!("alone {was:?} after {now} picture {:?} {:?} the old way {old:?}", i.dimensions(), i.get_pixel(200, 200));
            assert_eq!(i.get_pixel(200, 200).0[..3], [255, 0, 255]);
            assert_eq!(was.0, now, "the game stays where it was");
        }
    }

    #[test]
    fn files_formats_and_sound() {
        let i = RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8, y as u8, 9, 255]));
        assert!(!black(&i) && black(&RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 255]))));
        let b = dib(&i);
        assert_eq!((b.len(), &b[40..44]), (40 + 24, &[9, 1, 0, 255][..]), "the last row comes first");
        assert_eq!(enlarge(i.clone(), 2, false).get_pixel(5, 3), i.get_pixel(2, 1));
        assert_eq!(enlarge(i.clone(), 3, true).dimensions(), (9, 6));
        let dir = std::env::temp_dir().join(format!("dh-shot-{}", std::process::id()));
        let (a, c) = (save(&dir, &i).unwrap(), save(&dir, &i).unwrap());
        assert!(a != c && image::open(&a).unwrap().to_rgba8() == i);
        std::fs::remove_dir_all(dir).unwrap();
        let w = shutter_wav();
        assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize, w.len() - 8);
    }
}
