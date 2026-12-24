//! The user draws a rectangle over a still picture of all the monitors.
use image::RgbaImage;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, w};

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
    fn new(w: i32, h: i32) -> Result<Self, Error> {
        let i = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bmp = match CreateDIBSection(Some(dc), &i, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(b) => b,
                Err(e) => {
                    let _ = DeleteDC(dc);
                    return Err(e);
                }
            };
            Ok(Self { dc, bmp, old: SelectObject(dc, bmp.into()), bits: bits.cast(), w, h })
        }
    }
    fn bytes(&mut self) -> &mut [u8] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.w as usize * self.h as usize * 4)
        }
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Left, top, width and height of all the monitors together, in real pixels.
fn screens() -> (i32, i32, i32, i32) {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN))
    }
}
fn grab((x, y, w, h): (i32, i32, i32, i32)) -> Result<Dib, Error> {
    let d = Dib::new(w, h)?;
    unsafe {
        let s = GetDC(None);
        let r = BitBlt(d.dc, 0, 0, w, h, Some(s), x, y, SRCCOPY | CAPTUREBLT);
        ReleaseDC(None, s);
        r?;
    }
    Ok(d)
}
/// The corners in any order, inside the picture. `None` for a click without a drag.
fn area(a: POINT, b: POINT, w: i32, h: i32) -> Option<RECT> {
    let r = RECT { left: a.x.min(b.x).clamp(0, w), top: a.y.min(b.y).clamp(0, h), right: a.x.max(b.x).clamp(0, w), bottom: a.y.max(b.y).clamp(0, h) };
    (r.right - r.left > 4 && r.bottom - r.top > 4).then_some(r)
}
fn cut(d: &mut Dib, r: RECT) -> RgbaImage {
    let w = d.w as usize;
    let b = d.bytes();
    RgbaImage::from_fn((r.right - r.left) as u32, (r.bottom - r.top) as u32, |x, y| {
        let i = ((r.top as usize + y as usize) * w + r.left as usize + x as usize) * 4;
        image::Rgba([b[i + 2], b[i + 1], b[i], 255])
    })
}

struct State {
    bright: Dib,
    dim: Dib,
    back: Dib,
    from: Option<POINT>,
    to: POINT,
    picked: Option<RECT>,
}
unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let s = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut State;
        if s.is_null() {
            return DefWindowProcW(h, m, wp, l);
        }
        let s = &mut *s;
        let at = POINT { x: i32::from(l.0 as i16), y: i32::from((l.0 >> 16) as i16) };
        match m {
            WM_LBUTTONDOWN => {
                (s.from, s.to) = (Some(at), at);
                SetCapture(h);
            }
            WM_MOUSEMOVE if s.from.is_some() => {
                s.to = at;
                let _ = InvalidateRect(Some(h), None, false);
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                if let Some(a) = s.from.take() {
                    s.picked = area(a, at, s.bright.w, s.bright.h);
                }
                if s.picked.is_some() {
                    PostQuitMessage(0);
                } else {
                    let _ = InvalidateRect(Some(h), None, false);
                }
            }
            WM_RBUTTONUP | WM_CLOSE => PostQuitMessage(0),
            WM_KEYDOWN if wp.0 == usize::from(VK_ESCAPE.0) => PostQuitMessage(0),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let (w, high) = (s.back.w, s.back.h);
                let _ = BitBlt(s.back.dc, 0, 0, w, high, Some(s.dim.dc), 0, 0, SRCCOPY);
                if let Some(r) = s.from.and_then(|a| area(a, s.to, w, high)) {
                    let _ = BitBlt(s.back.dc, r.left, r.top, r.right - r.left, r.bottom - r.top, Some(s.bright.dc), r.left, r.top, SRCCOPY);
                    let b = CreateSolidBrush(COLORREF(0x00ff_ffff));
                    FrameRect(s.back.dc, &r, b);
                    let _ = DeleteObject(b.into());
                }
                let mut p = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut p);
                let _ = BitBlt(dc, 0, 0, w, high, Some(s.back.dc), 0, 0, SRCCOPY);
                let _ = EndPaint(h, &p);
            }
            _ => return DefWindowProcW(h, m, wp, l),
        }
        LRESULT(0)
    }
}

/// White text at the top left of the main screen.
fn write(d: &Dib, x: i32, y: i32, text: &str) {
    let text: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        let font = CreateFontW(26, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let old = SelectObject(d.dc, font.into());
        SetBkMode(d.dc, TRANSPARENT);
        SetTextColor(d.dc, COLORREF(0x00ff_ffff));
        let _ = TextOutW(d.dc, x, y, &text);
        SelectObject(d.dc, old);
        let _ = DeleteObject(font.into());
    }
}

/// Blocks until a rectangle is drawn; `None` when the user gives up with Esc or the right button.
pub fn pick(help: &str) -> Result<Option<RgbaImage>, String> {
    let e = |e: Error| e.message();
    let all = screens();
    let bright = grab(all).map_err(e)?;
    let mut dim = grab(all).map_err(e)?;
    for b in dim.bytes() {
        *b = (u16::from(*b) * 9 / 20) as u8;
    }
    write(&dim, 40 - all.0, 40 - all.1, help);
    let mut s = State { back: Dib::new(all.2, all.3).map_err(e)?, bright, dim, from: None, to: POINT::default(), picked: None };
    unsafe {
        let me = GetModuleHandleW(None).map_err(e)?.into();
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: me, hCursor: LoadCursorW(None, IDC_CROSS).map_err(e)?, lpszClassName: w!("DarkHubRegion"), ..Default::default() };
        RegisterClassW(&class); // a second time fails harmlessly: it is the same class
        let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, w!("DarkHubRegion"), w!("DarkHub"), WS_POPUP, all.0, all.1, all.2, all.3, None, None, Some(me), None).map_err(e)?;
        SetWindowLongPtrW(h, GWLP_USERDATA, &raw mut s as isize);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        SetWindowLongPtrW(h, GWLP_USERDATA, 0);
        let _ = DestroyWindow(h);
    }
    Ok(s.picked.map(|r| cut(&mut s.bright, r)))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Only reads the screen: no window is opened.
    #[test]
    fn selection_and_pixels() {
        let p = |x, y| POINT { x, y };
        assert_eq!(area(p(50, 40), p(-9, 10), 100, 100), Some(RECT { left: 0, top: 10, right: 50, bottom: 40 }));
        assert_eq!(area(p(5, 5), p(6, 60), 100, 100), None);
        let mut d = Dib::new(4, 3).unwrap();
        d.bytes()[(4 + 2) * 4..][..4].copy_from_slice(&[1, 2, 3, 0]);
        let i = cut(&mut d, RECT { left: 2, top: 1, right: 4, bottom: 3 });
        assert_eq!((i.dimensions(), i.get_pixel(0, 0).0), ((2, 2), [3, 2, 1, 255]));
        let mut d = Dib::new(200, 60).unwrap();
        write(&d, 10, 10, "Esc");
        assert!(d.bytes().contains(&255));
        let s = screens();
        if s.2 > 0 {
            assert!(grab(s).is_ok_and(|d| (d.w, d.h) == (s.2, s.3)));
        }
    }
}
