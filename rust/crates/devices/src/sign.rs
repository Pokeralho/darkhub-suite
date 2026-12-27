//! A small sign over the program in front, for a second and a half: the microphone was closed or opened by the shortcut.
//! Plain Win32, on its own thread: DarkHub may be hidden, and nothing is taken from the game (no focus, no click).
use dh_core::i18n::Lang;
use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

/// The one on the screen: the next one takes its place.
static SHOWN: AtomicIsize = AtomicIsize::new(0);
thread_local!(static WHAT: Cell<(Option<bool>, bool, i32)> = const { Cell::new((None, true, 96)) });

fn words(muted: Option<bool>, pt: bool) -> &'static str {
    match (muted, pt) {
        (Some(true), true) => "Microfone mudo",
        (Some(false), true) => "Microfone aberto",
        (None, true) => "O microfone não mudou",
        (Some(true), false) => "Microphone muted",
        (Some(false), false) => "Microphone open",
        (None, false) => "The microphone did not change",
    }
}
/// `muted` None: nothing changed.
pub fn show(lang: Lang, muted: Option<bool>) {
    std::thread::spawn(move || unsafe {
        WHAT.set((muted, matches!(lang, Lang::Pt), 96));
        let _ = open();
    });
}

/// # Safety
/// On a thread with nothing else: the window lives and ends in it.
unsafe fn open() -> windows::core::Result<()> {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // on the screen of the program in front
        let mon = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut i);
        let (mut dpi, mut y) = (96, 96);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut y);
        let dpi = dpi as i32;
        WHAT.set((WHAT.get().0, WHAT.get().1, dpi));
        let (w, h) = (270 * dpi / 96, 54 * dpi / 96);
        let hi = GetModuleHandleW(None)?;
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: w!("DarkHubSign"), ..Default::default() };
        RegisterClassW(&class); // fails when it exists already, which is fine
        let floats = WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        let r = i.rcMonitor;
        let hwnd = CreateWindowExW(floats, w!("DarkHubSign"), w!("DarkHub"), WS_POPUP, (r.left + r.right - w) / 2, r.top + 46 * dpi / 96, w, h, None, None, Some(hi.into()), None)?;
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 238, LWA_ALPHA);
        SetWindowRgn(hwnd, Some(CreateRoundRectRgn(0, 0, w + 1, h + 1, h, h)), false); // the window keeps the region
        let before = SHOWN.swap(hwnd.0 as isize, Relaxed);
        if before != 0 {
            let _ = PostMessageW(Some(HWND(before as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(Some(hwnd), 1, 1500, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            DispatchMessageW(&m);
        }
        let _ = SHOWN.compare_exchange(hwnd.0 as isize, 0, Relaxed, Relaxed);
    }
    Ok(())
}
unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: called by Windows on the thread that created the window; every handle used here is ours.
    unsafe {
        match m {
            WM_TIMER | WM_CLOSE => _ = DestroyWindow(h),
            WM_DESTROY => PostQuitMessage(0),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let mut r = RECT::default();
                let _ = GetClientRect(h, &mut r);
                paint(dc, r);
                let _ = EndPaint(h, &ps);
            }
            _ => return DefWindowProcW(h, m, wp, lp),
        }
    }
    LRESULT(0)
}
unsafe fn paint(dc: HDC, r: RECT) {
    let (muted, pt, dpi) = WHAT.get();
    let px = |v: i32| v * dpi / 96;
    let red = COLORREF(0x004a_42e0);
    let white = COLORREF(0x00f0_eeee);
    unsafe {
        let back = CreateSolidBrush(COLORREF(0x0016_1212));
        FillRect(dc, &r, back);
        let _ = DeleteObject(back.into());
        let ink = if muted == Some(true) { red } else { white };
        let (brush, pen) = (CreateSolidBrush(ink), CreatePen(PS_SOLID, px(2).max(1), ink));
        let (b, p) = (SelectObject(dc, brush.into()), SelectObject(dc, pen.into()));
        // the microphone
        let (x, y) = (px(32), r.bottom / 2);
        let _ = RoundRect(dc, x - px(5), y - px(14), x + px(5), y + px(4), px(10), px(10));
        let _ = Arc(dc, x - px(10), y - px(11), x + px(10), y + px(9), x - px(10), y - px(1), x + px(10), y - px(1));
        let line = |a: (i32, i32), b: (i32, i32)| {
            let _ = MoveToEx(dc, a.0, a.1, None::<*mut POINT>);
            let _ = LineTo(dc, b.0, b.1);
        };
        line((x, y + px(9)), (x, y + px(14)));
        line((x - px(6), y + px(14)), (x + px(6), y + px(14)));
        if muted == Some(true) {
            line((x - px(12), y - px(13)), (x + px(12), y + px(13)));
        }
        SelectObject(dc, b);
        SelectObject(dc, p);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
        let font = CreateFontW(-px(16), 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, white);
        let mut t: Vec<u16> = words(muted, pt).encode_utf16().collect();
        let mut at = RECT { left: px(58), right: r.right - px(16), ..r };
        DrawTextW(dc, &mut t, &mut at, DT_SINGLELINE | DT_VCENTER | DT_LEFT | DT_END_ELLIPSIS);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
}
