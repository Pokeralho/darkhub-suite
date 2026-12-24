//! A dark sheet over every screen that takes the clicks: picks points for the auto clicker and a colour for DevTools.
//! Plain Win32: one window can cover monitors with different scales, which the app's own windows cannot.
use std::cell::RefCell;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_BACK, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

pub type Points = Vec<(i32, i32)>;

#[derive(Default)]
struct State {
    points: Points,
    many: bool,
    max: usize,
    first: usize,
    help: Vec<u16>,
    accepted: bool,
}
thread_local!(static S: RefCell<State> = RefCell::default());

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if matches!(m, WM_CREATE | WM_LBUTTONDOWN | WM_KEYDOWN) {
        // SAFETY: the timer of our own window; setting it again starts it over.
        unsafe { SetTimer(Some(h), 1, 300_000, None) };
    }
    let end = |ok: bool| {
        S.with_borrow_mut(|s| s.accepted = ok);
        // SAFETY: our own window, on its thread.
        let _ = unsafe { DestroyWindow(h) };
    };
    // SAFETY: called by Windows on the thread that created the window; every handle used here is ours.
    unsafe {
        match m {
            WM_LBUTTONDOWN => {
                let mut p = POINT::default();
                if GetCursorPos(&mut p).is_ok() {
                    let full = S.with_borrow_mut(|s| { s.points.push((p.x, p.y)); !s.many || s.points.len() >= s.max });
                    if full {
                        end(true);
                    } else {
                        let _ = InvalidateRect(Some(h), None, true);
                    }
                }
            }
            WM_KEYDOWN => match wp.0 as u16 {
                k if k == VK_ESCAPE.0 => end(false),
                k if k == VK_RETURN.0 => end(true),
                k if k == VK_BACK.0 => {
                    S.with_borrow_mut(|s| s.points.pop());
                    let _ = InvalidateRect(Some(h), None, true);
                }
                _ => {}
            },
            WM_TIMER => end(S.with_borrow(|s| s.many && !s.points.is_empty())), // forgotten open: what was picked is kept
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(0x00ff_ffff));
                let font = CreateFontW(26, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
                let old = SelectObject(dc, font.into());
                let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
                let pen = CreatePen(PS_SOLID, 3, COLORREF(0x00ff_ffff));
                let old_pen = SelectObject(dc, pen.into());
                S.with_borrow(|s| {
                    let mut o = POINT { x: 40, y: 40 }; // the primary screen starts at 0,0
                    let _ = ScreenToClient(h, &mut o);
                    let _ = TextOutW(dc, o.x, o.y, &s.help);
                    for (i, (x, y)) in s.points.iter().enumerate() {
                        let mut p = POINT { x: *x, y: *y };
                        let _ = ScreenToClient(h, &mut p);
                        let _ = Ellipse(dc, p.x - 9, p.y - 9, p.x + 9, p.y + 9);
                        let n: Vec<u16> = (s.first + i + 1).to_string().encode_utf16().collect();
                        let _ = TextOutW(dc, p.x + 14, p.y - 14, &n);
                    }
                });
                SelectObject(dc, old_pen);
                SelectObject(dc, brush);
                SelectObject(dc, old);
                let _ = DeleteObject(pen.into());
                let _ = DeleteObject(font.into());
                let _ = EndPaint(h, &ps);
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, wp, lp),
        }
    }
    LRESULT(0)
}

/// Blocks its thread until the user ends. None: cancelled. Err: the sheet could not open. `first`: how many points exist already, for the numbers.
fn sheet(alpha: u8, many: bool, max: usize, first: usize, help: &str) -> windows::core::Result<Option<Points>> {
    S.set(State { many, max, first, help: help.encode_utf16().collect(), ..Default::default() });
    // SAFETY: class, window and loop live on this thread; the window is gone when the loop ends.
    unsafe {
        let hi = GetModuleHandleW(None)?;
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), hCursor: LoadCursorW(None, IDC_CROSS)?, hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), lpszClassName: w!("DarkHubPick"), ..Default::default() };
        RegisterClassW(&class); // fails when it exists already, which is fine
        let [x, y, cx, cy] = [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN].map(|m| GetSystemMetrics(m));
        let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW, w!("DarkHubPick"), w!("DarkHub"), WS_POPUP, x, y, cx, cy, None, None, Some(hi.into()), None)?;
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), alpha, LWA_ALPHA);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
        let _ = SetFocus(Some(h));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            DispatchMessageW(&m);
        }
    }
    Ok(S.with_borrow_mut(|s| s.accepted.then(|| std::mem::take(&mut s.points))))
}

pub fn points(max: usize, first: usize, help: &str) -> Result<Option<Points>, String> {
    let _aside = dh_core::sys::Aside::new();
    sheet(150, true, max, first, help).map_err(|e| e.message())
}

/// The colour of a pixel of the screen: red, green, blue. None: cancelled. Err: the pixel could not be read.
pub fn color() -> Result<Option<[u8; 3]>, ()> {
    let _aside = dh_core::sys::Aside::new(); // until the pixel is read
    let Some((x, y)) = sheet(1, false, 1, 0, "").map_err(drop)?.and_then(|p| p.first().copied()) else { return Ok(None) };
    std::thread::sleep(std::time::Duration::from_millis(60)); // Windows needs a frame to take the sheet away
    // SAFETY: the DC of the screen is given back right after.
    let c = unsafe {
        let dc = GetDC(None);
        let c = GetPixel(dc, x, y);
        ReleaseDC(None, dc);
        c.0
    };
    if c == u32::MAX { Err(()) } else { Ok(Some([c as u8, (c >> 8) as u8, (c >> 16) as u8])) }
}
