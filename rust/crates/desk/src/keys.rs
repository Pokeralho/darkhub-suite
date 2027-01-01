//! The Windows key while a window of an administrator is in front, this one being the first of them: Windows does not let the desktop
//! hear it there. DarkHub is an administrator, hears it, and tells the desktop.
use desk_model::files::{KEYS, SHELL, START};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, FindWindowW, GetForegroundWindow, GetPropW, GetWindowThreadProcessId, PostMessageW, WM_APP};
use windows::core::HSTRING;

#[path = "../../../desk/engine/src/shell/key.rs"]
mod key;

fn shell() -> Option<HWND> {
    unsafe { FindWindowW(&HSTRING::from(SHELL), None) }.ok().filter(|h| !h.is_invalid())
}
fn admin(h: HWND) -> bool {
    let (mut pid, mut e, mut n, mut t) = (0, TOKEN_ELEVATION::default(), 0, HANDLE::default());
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let opened = OpenProcessToken(p, TOKEN_QUERY, &mut t).is_ok();
        let _ = CloseHandle(p);
        if !opened {
            return false;
        }
        let r = GetTokenInformation(t, TokenElevation, Some((&raw mut e).cast()), size_of_val(&e) as u32, &mut n);
        let _ = CloseHandle(t);
        r.is_ok() && e.TokenIsElevated != 0
    }
}
pub fn listen() {
    static ONE: std::sync::Once = std::sync::Once::new();
    ONE.call_once(|| {
        let on: [std::sync::Arc<std::sync::atomic::AtomicBool>; 2] = Default::default();
        key::watch(on.clone(), || admin(unsafe { GetForegroundWindow() }), |n| {
            let Some(h) = shell() else { return };
            let mut pid = 0;
            unsafe {
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid); // the menu comes to the front to hear what is typed
                let _ = PostMessageW(Some(h), WM_APP + START, WPARAM(n), LPARAM(0));
            }
        });
        // the desktop says which of the keys it wants, and with a game in front none: then nothing listens here either
        std::thread::spawn(move || loop {
            let want = shell().map_or(0, |h| unsafe { GetPropW(h, &HSTRING::from(KEYS)) }.0 as usize);
            on.iter().enumerate().for_each(|(n, o)| o.store(want >> n & 1 != 0, Relaxed));
            std::thread::sleep(Duration::from_millis(300));
        });
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_window_that_is_not_there_is_of_no_administrator() {
        assert!(!super::admin(Default::default()));
    }
}
