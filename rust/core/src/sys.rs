//! Small Windows helpers.
use std::path::{Path, PathBuf};
use windows::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR};

/// Running as administrator? Programs found through the user's PATH are not started then: that folder may be writable by anyone.
pub fn elevated() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

fn shell(verb: &str, file: &str, args: &str) -> bool {
    let r = unsafe { ShellExecuteW(None, &HSTRING::from(verb), &HSTRING::from(file), &HSTRING::from(args), PCWSTR::null(), SW_SHOWNORMAL) };
    r.0 as usize > 32
}

/// Opens the app again as administrator on `page` (Windows asks first). True: this copy should close.
pub fn relaunch_admin(page: &str) -> bool {
    std::env::current_exe().is_ok_and(|e| shell("runas", &e.display().to_string(), &format!("--page {page}")))
}

/// Starts a program as administrator. False when the user says no.
pub fn run_admin(exe: &Path, args: &str) -> bool {
    shell("runas", &exe.display().to_string(), args)
}

/// Opens a web page in the browser. Anything that is not http(s) is refused.
pub fn open_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && shell("open", url, "")
}

/// Opens a page of Windows Settings or Windows Security. Any other address is refused.
pub fn open_settings(uri: &str) -> bool {
    (uri.starts_with("ms-settings:") || uri.starts_with("windowsdefender:")) && shell("open", uri, "")
}

/// A Windows notification: an icon in the tray for as long as the message lasts.
pub fn notify(title: &str, body: &str, warn: bool) {
    use windows::Win32::UI::{Shell::*, WindowsAndMessaging::*};
    use windows::core::w;
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || unsafe {
        let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, None, None, None, None) else { return };
        let (kind, icon, seconds) = if warn { (NIIF_WARNING, IDI_WARNING, 15) } else { (NIIF_INFO | NIIF_NOSOUND, IDI_INFORMATION, 8) };
        let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 7, uFlags: NIF_ICON | NIF_INFO | NIF_TIP, dwInfoFlags: kind, ..Default::default() };
        d.hIcon = LoadIconW(None, icon).unwrap_or_default();
        // cut before the last place, which must stay zero
        let copy = |to: &mut [u16], s: &str| {
            let n = to.len() - 1;
            to[..n].iter_mut().zip(s.encode_utf16()).for_each(|(a, b)| *a = b)
        };
        copy(&mut d.szTip, "DarkHub");
        copy(&mut d.szInfoTitle, &title);
        copy(&mut d.szInfo, &body);
        if Shell_NotifyIconW(NIM_ADD, &d).as_bool() {
            std::thread::sleep(std::time::Duration::from_secs(seconds));
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
        }
        let _ = DestroyWindow(hwnd);
    });
}

/// DarkHub out of the way while the user picks something on the screen; it comes back when this value goes, on any
/// thread. The page cannot do it: egui does not draw a minimised window, so nothing there would run to restore it.
pub struct Aside(Vec<isize>);
impl Aside {
    pub fn new() -> Self {
        use windows::Win32::Foundation::{HWND, LPARAM};
        use windows::Win32::UI::WindowsAndMessaging::*;
        use windows::core::BOOL;
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            unsafe {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                // tool windows are overlays, which stay
                let tool = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
                if pid == std::process::id() && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && !tool {
                    (*(l.0 as *mut Vec<isize>)).push(h.0 as isize);
                }
            }
            true.into()
        }
        let mut v: Vec<isize> = vec![];
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&raw mut v as isize));
            for h in &v {
                let _ = ShowWindow(HWND(*h as *mut _), SW_HIDE);
            }
        }
        if !v.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(350)); // until it has left the screen
        }
        Self(v)
    }
}
impl Default for Aside {
    fn default() -> Self {
        Self::new()
    }
}
impl Drop for Aside {
    fn drop(&mut self) {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::{SW_SHOW, SetForegroundWindow, ShowWindow}};
        // the topmost was listed first: it comes back last
        for h in self.0.iter().rev() {
            unsafe {
                let _ = ShowWindow(HWND(*h as *mut _), SW_SHOW);
                let _ = SetForegroundWindow(HWND(*h as *mut _));
            }
        }
    }
}

/// Opens a file or folder with its program.
pub fn open_path(p: &Path) -> bool {
    p.exists() && shell("open", &p.display().to_string(), "")
}

/// Opens Explorer with the file selected.
pub fn show_in_folder(path: &Path) {
    use std::os::windows::process::CommandExt;
    // explorer parses this argument itself: the quotes must reach it as they are
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

/// DarkOS, the owner's Windows. Its features hide or explain themselves elsewhere.
pub fn is_darkos() -> bool {
    std::env::var_os("ProgramData").is_some_and(|d| Path::new(&d).join(r"DarkOS\bin\DarkOS.Recovery.psm1").is_file())
}

/// A program or file that ships with the app, by its path in the repository (`electron/services/X.exe`, `node_modules/...`).
/// Installed: `<exe>\resources\<path>`. In development: the repository above the exe.
pub fn bundled(rel: &str) -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let installed = me.parent()?.join("resources").join(rel);
    if installed.exists() {
        return Some(installed);
    }
    // folders further up only count in a cargo build: above an installed app, others may be able to write
    let target = me.ancestors().find(|p| p.file_name().is_some_and(|n| n == "target"))?;
    Some(target.parent()?.parent()?.join(rel)).filter(|p| p.exists())
}

/// First line of the ignored `vm_*` tests, which change Windows for real: `--ignored` on somebody's PC must do nothing.
#[doc(hidden)]
pub fn only_in_vm() {
    assert!(Path::new(r"C:\dh\vm-ok").exists(), "this test changes Windows and only runs in the test VM");
}

/// A program from PATH; never when elevated.
pub fn on_path(exe: &str) -> Option<PathBuf> {
    if elevated() {
        return None;
    }
    std::env::split_paths(&std::env::var_os("PATH")?).filter(|p| p.is_absolute()).map(|p| p.join(exe)).find(|p| p.is_file())
}

/// Encrypts for this Windows user only (DPAPI).
pub fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
    dpapi(data, true)
}
pub fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    dpapi(data, false)
}
fn dpapi(data: &[u8], lock: bool) -> Result<Vec<u8>, String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Cryptography::*;
    let i = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr().cast_mut() };
    let mut o = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let done = if lock { CryptProtectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o) } else { CryptUnprotectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o) };
        done.map_err(|e| e.to_string())?;
        let v = std::slice::from_raw_parts(o.pbData, o.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(o.pbData.cast())));
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secrets_round_trip() {
        let c = protect(b"segredo").unwrap();
        assert!(!c.windows(7).any(|w| w == b"segredo"));
        assert_eq!(unprotect(&c).unwrap(), b"segredo");
        assert!(unprotect(b"junk").is_err());
    }
    #[test]
    fn only_web_links_open() {
        assert!(!open_url("file:///c:/windows/system32/calc.exe") && !open_url("calc.exe"));
        assert!(bundled("electron/services/DarkHub.SysOps.exe").is_some());
    }
}
