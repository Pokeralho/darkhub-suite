//! The small always-on-top panel (clicks pass through it) and the global shortcut. Both work while DarkHub's window is hidden,
//! so they live on a thread and a window of their own.
use crate::latency::{Order, guard, lock, parse_hotkey};
use dh_core::{history::History, sensors::Snapshot};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use windows::Win32::Foundation::{COLORREF, FILETIME, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

const W: i32 = 380;
const H: i32 = 46;
static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// The page lends the app's sensors when it is first shown; they bring the graphics card.
pub static SENSORS: OnceLock<Arc<Mutex<(Snapshot, History)>>> = OnceLock::new();

/// Reads the settings again: shortcut, panel on or off.
pub fn refresh() {
    let h = WINDOW.load(Ordering::Acquire);
    if h != 0 {
        let _ = unsafe { PostMessageW(Some(HWND(h as _)), WM_APP, WPARAM(0), LPARAM(0)) };
    }
}

/// Once, when DarkHub opens.
pub fn start() {
    std::thread::spawn(|| unsafe {
        // real pixels on every monitor
        windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module.into(), lpszClassName: w!("DarkHubLatencyWidget"), ..Default::default() };
        RegisterClassW(&class);
        let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let Ok(h) = CreateWindowExW(style, w!("DarkHubLatencyWidget"), w!("DarkHub"), WS_POPUP, 0, 0, W, H, None, None, Some(module.into()), None) else { return };
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 225, LWA_ALPHA);
        WINDOW.store(h.0 as isize, Ordering::Release);
        refresh();
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            DispatchMessageW(&m);
        }
    });
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_APP => {
                let c = lock(&guard().config).clone();
                let _ = UnregisterHotKey(Some(h), 1);
                let taken = parse_hotkey(&c.hotkey).is_some_and(|(mods, key)| RegisterHotKey(Some(h), 1, HOT_KEY_MODIFIERS(mods) | MOD_NOREPEAT, key).is_err());
                lock(&guard().state).hotkey_taken = taken;
                if c.widget {
                    place(h);
                    SetTimer(Some(h), 1, 1000, None);
                } else {
                    let _ = KillTimer(Some(h), 1);
                    let _ = ShowWindow(h, SW_HIDE);
                }
            }
            WM_HOTKEY => guard().order(Order::Toggle),
            WM_TIMER => {
                place(h);
                let _ = InvalidateRect(Some(h), None, false);
            }
            WM_PAINT => {
                let mut p = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut p);
                let mut r = RECT::default();
                let _ = GetClientRect(h, &mut r);
                draw(dc, r, &parts());
                let _ = EndPaint(h, &p);
            }
            _ => return DefWindowProcW(h, msg, wp, lp),
        }
    }
    LRESULT(0)
}

/// Top right corner of the monitor in use, above everything, without taking the focus.
unsafe fn place(h: HWND) {
    unsafe {
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY), &mut m).as_bool() {
            let _ = SetWindowPos(h, Some(HWND_TOPMOST), m.rcMonitor.right - W - 16, m.rcMonitor.top + 16, W, H, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }
}

/// Share of the processor in use since the last call.
fn cpu() -> Option<u32> {
    static LAST: Mutex<(u64, u64)> = Mutex::new((0, 0));
    let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let n = |f: FILETIME| u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime);
    let (idle, all) = (n(idle), n(kernel) + n(user)); // kernel time includes the idle one
    let old = std::mem::replace(&mut *lock(&LAST), (idle, all));
    let total = all.checked_sub(old.1).filter(|t| *t > 0 && old.1 > 0)?;
    Some((100 - (idle.saturating_sub(old.0) * 100 / total).min(100)) as u32)
}

fn parts() -> Vec<(String, COLORREF)> {
    const SOFT: COLORREF = COLORREF(0x00b8_b0b0);
    const STRONG: COLORREF = COLORREF(0x00f2_f0f0);
    const OK: COLORREF = COLORREF(0x007f_c86a);
    const BAD: COLORREF = COLORREF(0x005a_5af0);
    let s = lock(&guard().state).clone();
    let alert = s.alert.is_some_and(|a| a.elapsed().as_secs() < 8);
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let ram = unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok().then_some(m.dwMemoryLoad);
    let pct = |v: Option<u32>| v.map_or("--".into(), |v| format!("{v}%"));
    let mut out = vec![
        ("\u{25cf} ".to_string(), if s.on { OK } else { SOFT }),
        (s.ping.map_or("-- ms".into(), |p| format!("{p} ms")), if alert { BAD } else { STRONG }),
        (format!("   CPU {}   RAM {}", pct(cpu()), pct(ram)), SOFT),
    ];
    dh_core::sensors::every_second();
    let gpu = SENSORS.get().and_then(|s| lock(s).0.main_gpu().and_then(|g| g.load));
    if let Some(g) = gpu {
        out.push((format!("   GPU {g:.0}%"), SOFT));
    }
    out
}

/// Returns where the text ends.
fn draw(dc: HDC, r: RECT, parts: &[(String, COLORREF)]) -> i32 {
    unsafe {
        let back = CreateSolidBrush(COLORREF(0x0018_1416));
        FillRect(dc, &r, back);
        let _ = DeleteObject(back.into());
        let font = CreateFontW(-15, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let old = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        let mut x = r.left + 14;
        for (text, color) in parts {
            let u: Vec<u16> = text.encode_utf16().collect();
            let mut size = Default::default();
            let _ = GetTextExtentPoint32W(dc, &u, &mut size);
            SetTextColor(dc, *color);
            let _ = TextOutW(dc, x, r.top + (r.bottom - r.top - size.cy) / 2, &u);
            x += size.cx;
        }
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Paints into memory, never on the screen.
    #[test]
    fn paints_all_parts_inside() {
        let parts = [("\u{25cf} ".to_string(), COLORREF(0x007f_c86a)), ("128 ms".into(), COLORREF(0x005a_5af0)), ("   CPU 100%   RAM 100%   GPU 100%".into(), COLORREF(0x00b8_b0b0))];
        let r = RECT { left: 0, top: 0, right: W, bottom: H };
        let (mut lit, mut last) = (0, 0);
        let end;
        unsafe {
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: W, biHeight: -H, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            SelectObject(dc, bmp.into());
            end = draw(dc, r, &parts);
            let _ = GdiFlush();
            for (i, p) in std::slice::from_raw_parts(bits.cast::<u32>(), (W * H) as usize).iter().enumerate() {
                if p & 0xff00 > 0x5000 {
                    lit += 1;
                    last = last.max(i as i32 % W);
                }
            }
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bmp.into());
        }
        assert!(lit > 200 && last < W - 8 && end < W - 8, "{lit} pixels, last at {last}, text ends at {end}");
        cpu();
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(cpu().is_some_and(|c| c <= 100));
    }
}
