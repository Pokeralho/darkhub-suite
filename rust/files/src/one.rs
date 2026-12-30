//! One window for all: a second copy hands over what it was asked to open and ends.
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::HSTRING;

/// A copy with administrator rights does not hear one without them.
fn name() -> HSTRING {
    format!("DarkHubFiles{}", if dh_core::sys::elevated() { "Admin" } else { "" }).into()
}
static MINE: AtomicIsize = AtomicIsize::new(0);
/// Another process takes the place of this one.
pub fn give_way() {
    let h = MINE.swap(0, Relaxed);
    if h != 0 {
        let _ = unsafe { CloseHandle(HANDLE(h as _)) };
    }
}
/// True: this is the first one. False: the other one was told.
pub fn first(open: &[String]) -> bool {
    unsafe {
        if let Ok(h) = CreateMutexW(None, false, &HSTRING::from(format!("Local\\{}", name()))) {
            if GetLastError() != ERROR_ALREADY_EXISTS {
                MINE.store(h.0 as isize, Relaxed);
                return true;
            }
            let _ = CloseHandle(h); // or this one would keep the name after the other ends
        }
        // it may still be opening
        for _ in 0..60 {
            if let Ok(h) = FindWindowExW(Some(HWND_MESSAGE), None, &name(), None) {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let s: Vec<u16> = open.join("\n").encode_utf16().collect();
                let d = COPYDATASTRUCT { dwData: 1, cbData: (s.len() * 2) as u32, lpData: s.as_ptr() as *mut _ };
                let mut r = 0;
                if SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&raw const d as isize), SMTO_ABORTIFHUNG, 3000, Some(&mut r)).0 != 0 && r == 1 {
                    return false;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        true // it does not answer: better two than none
    }
}

type Tell = Box<dyn Fn(Vec<String>) + Send + Sync>;
static TELL: std::sync::OnceLock<(isize, Tell)> = std::sync::OnceLock::new();
/// Other copies are heard from now on: `window` comes to the front and `tell` gets what they were asked.
pub fn listen(window: isize, tell: impl Fn(Vec<String>) + Send + Sync + 'static) {
    unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            if m == WM_COPYDATA && let Some((window, tell)) = TELL.get() {
                let d = &*(l.0 as *const COPYDATASTRUCT);
                if d.dwData != 1 || d.cbData > 1 << 20 {
                    return LRESULT(0);
                }
                let s = if d.cbData == 0 { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(d.lpData.cast(), d.cbData as usize / 2)) };
                tell(s.split('\n').filter(|s| !s.is_empty()).map(Into::into).collect());
                let to = HWND(*window as _);
                let _ = ShowWindow(to, if IsIconic(to).as_bool() { SW_RESTORE } else { SW_SHOW });
                let _ = SetForegroundWindow(to);
                return LRESULT(1);
            }
            DefWindowProcW(h, m, w, l)
        }
    }
    if TELL.set((window, Box::new(tell))).is_err() {
        return;
    }
    std::thread::spawn(|| unsafe {
        let n = name();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(heard), lpszClassName: windows::core::PCWSTR(n.as_ptr()), ..Default::default() });
        if CreateWindowExW(Default::default(), &n, None, Default::default(), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).is_ok() {
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).0 > 0 {
                DispatchMessageW(&m);
            }
        }
    });
}
