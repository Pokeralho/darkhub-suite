//! Small Windows helpers.
use crate::{i18n::I18n, settings};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use windows::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR};

/// COM stays on while the program lives. When the last thread of a group leaves COM, Windows unloads the libraries that group was using,
/// and the `windows` crate goes on keeping pointers into them: asking again for something of Windows closed the program (seen in OCR).
pub fn keep_com() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() };
    });
}

/// Before anything else. A program of the person can write variables that make others load its code, and DarkHub is
/// administrator: it does not obey them, nor does what it starts, which inherits them from here.
pub fn only_our_code() {
    use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, SetDefaultDllDirectories};
    for (k, _) in std::env::vars_os() {
        let n = k.to_string_lossy().to_uppercase();
        let loads = ["COR_", "CORECLR_", "WEBVIEW2_"].iter().any(|p| n.starts_with(p)) || ["GLUTIN_WGL_OPENGL_DLL", "DOTNET_STARTUP_HOOKS", "PERL5OPT", "PERL5LIB"].contains(&&*n);
        if loads {
            unsafe { std::env::remove_var(k) }; // no other thread exists yet
        }
    }
    // libraries come from the program folder and System32, never from the current folder or PATH
    let _ = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) };
}

/// Running as administrator? Always so in the installed app; a development build may not be.
pub fn elevated() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

/// Does DarkHub open with Windows, and the change of it, for the pages that only work with DarkHub open. The app sets it; both
/// take a moment, so never in `show`.
pub static AUTOSTART: std::sync::OnceLock<(fn() -> Option<bool>, fn(bool) -> Result<(), String>)> = std::sync::OnceLock::new();

static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// The main window (HWND), for the windows of Windows that open over it. Zero before there is one.
pub fn window() -> isize {
    WINDOW.load(Relaxed)
}
pub fn set_window(h: isize) {
    WINDOW.store(h, Relaxed);
}

fn shell(verb: &str, file: &str, args: &str) -> windows::core::Result<()> {
    let r = unsafe { ShellExecuteW(None, &HSTRING::from(verb), &HSTRING::from(file), &HSTRING::from(args), PCWSTR::null(), SW_SHOWNORMAL) };
    if r.0 as usize > 32 { Ok(()) } else { Err(windows::core::Error::from_thread()) }
}

/// Starts a program as administrator: Windows asks. `ERROR_CANCELLED` when the person says no.
pub fn run_admin(exe: &Path, args: &str) -> windows::core::Result<()> {
    shell("runas", &exe.display().to_string(), args)
}

/// Opens for the person. DarkHub is administrator and their browser, editor or folder must not be: the desktop opens it.
/// Explorer may be busy, or the folder on a network that sleeps, and the window does not wait for that: true says that it
/// was asked, and a notification says when it did not open. `file`: only when it is still there.
fn open(what: &str, args: &str, file: bool) -> bool {
    let (what, args) = (what.to_string(), args.to_string());
    std::thread::spawn(move || {
        if let Err(why) = open_now(&what, &args, file) {
            notify("DarkHub", &format!("{}: {what}\n{why}", I18n::new(settings::lang()).tx("Não abriu", "Did not open")), true);
        }
    });
    true
}
fn open_now(what: &str, args: &str, file: bool) -> Result<(), String> {
    if file && !Path::new(what).exists() {
        return Err(I18n::new(settings::lang()).tx("Não está mais lá.", "It is no longer there.").into());
    }
    if elevated() { crate::user::open(what, args, None) } else { shell("open", what, args) }.map_err(|e| e.message())
}
/// A file, or an address that the caller checked, and the answer of Windows: only for work on its own thread that goes on
/// according to it.
pub fn open_and_wait(what: &str) -> bool {
    open_now(what, "", false).is_ok()
}

/// Opens a web page in the browser. Anything that is not http(s) is refused.
pub fn open_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && open(url, "", false)
}

/// Hands an address of another program (magnet:, steam:) to Windows. The caller checked it.
pub fn open_address(url: &str) -> bool {
    open(url, "", false)
}

/// Opens a page of Windows Settings or Windows Security. Any other address is refused.
pub fn open_settings(uri: &str) -> bool {
    (uri.starts_with("ms-settings:") || uri.starts_with("windowsdefender:")) && open(uri, "", false)
}

/// A Windows notification: an icon in the tray for as long as the message lasts.
pub fn notify(title: &str, body: &str, warn: bool) {
    use windows::Win32::UI::{Shell::*, WindowsAndMessaging::*};
    use windows::core::w;
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || unsafe {
        let Ok(hwnd) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) else { return }; // not in the way of messages to all windows, which it would never answer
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
/// thread. The page cannot do it: egui does not draw a minimized window, so nothing there would run to restore it.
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
    open(&p.display().to_string(), "", true)
}

/// Opens a folder where DarkHub puts things. It is made now when nothing went there yet.
pub fn open_folder(p: &Path) {
    let p = p.to_path_buf();
    std::thread::spawn(move || {
        let _ = std::fs::create_dir_all(&p);
        open_path(&p)
    });
}

/// Opens Explorer with the file selected.
pub fn show_in_folder(path: &Path) {
    open("explorer.exe", &format!("/select,\"{}\"", path.display()), false);
}

/// Windows 11. Where the number cannot be read it counts as the older one.
pub fn eleven() -> bool {
    let nt = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    nt.and_then(|k| k.get_value::<String, _>("CurrentBuildNumber")).ok().and_then(|b| b.parse::<u32>().ok()).unwrap_or(0) >= 22000
}

/// DarkOS, the owner's Windows. Its features hide or explain themselves elsewhere.
pub fn is_darkos() -> bool {
    std::env::var_os("ProgramData").is_some_and(|d| darkos_in(&Path::new(&d).join("DarkOS")))
}
/// Its module or its record: one that lost the module (an antivirus, a cleaner) is still a DarkOS, and DarkHub brings its own copy.
fn darkos_in(root: &Path) -> bool {
    [r"bin\DarkOS.Recovery.psm1", r"Recovery\manifest.json", r"Recovery\manifest.json.bak"].iter().any(|f| root.join(f).is_file())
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

/// A program from PATH. A folder there may be writable by anyone: start it only with `proc::for_user`.
pub fn on_path(exe: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).filter(|p| p.is_absolute()).map(|p| p.join(exe)).find(|p| p.is_file())
}

/// A monitor, in the real pixels of the desktop.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// Name and position: Windows renumbers monitors when they reconnect.
    pub key: String,
    /// What is written on it, "Monitor" when Windows does not know.
    pub name: String,
    pub primary: bool,
    /// Left, top, right, bottom.
    pub at: [i32; 4],
    /// Without the taskbar.
    pub work: [i32; 4],
    pub hz: u32,
    /// 1.0 at 100 %.
    pub scale: f32,
    /// HMONITOR.
    pub id: isize,
}
pub fn screens() -> Vec<Screen> {
    use windows::Win32::Devices::Display::*;
    use windows::Win32::Foundation::{LPARAM, RECT};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::HiDpi::*;
    use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> windows::core::BOOL {
        unsafe { (*(l.0 as *mut Vec<HMONITOR>)).push(h) };
        true.into()
    }
    let text = |u: &[u16]| String::from_utf16_lossy(&u[..u.iter().position(|c| *c == 0).unwrap_or(u.len())]);
    // the name of the maker, by the name that Windows gives (\\.\DISPLAY1)
    let mut names = vec![];
    let mut all: Vec<HMONITOR> = vec![];
    unsafe {
        let before = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let (mut np, mut nm) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_ok() {
            let (mut p, mut m) = (vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize], vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize]);
            if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, p.as_mut_ptr(), &mut nm, m.as_mut_ptr(), None).is_ok() {
                for p in p.iter().take(np as usize) {
                    let mut s = DISPLAYCONFIG_SOURCE_DEVICE_NAME { header: DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32, adapterId: p.sourceInfo.adapterId, id: p.sourceInfo.id }, ..Default::default() };
                    let mut t = DISPLAYCONFIG_TARGET_DEVICE_NAME { header: DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32, adapterId: p.targetInfo.adapterId, id: p.targetInfo.id }, ..Default::default() };
                    if DisplayConfigGetDeviceInfo(&mut s.header) == 0 && DisplayConfigGetDeviceInfo(&mut t.header) == 0 {
                        names.push((text(&s.viewGdiDeviceName), text(&t.monitorFriendlyDeviceName)));
                    }
                }
            }
        }
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut all as isize));
        let r = |r: RECT| [r.left, r.top, r.right, r.bottom];
        let l = all.into_iter().filter_map(|h| {
            let mut i = MONITORINFOEXW::default();
            i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            GetMonitorInfoW(h, (&raw mut i).cast()).as_bool().then(|| {
                let dev = text(&i.szDevice);
                let name = names.iter().find(|n| n.0 == dev && !n.1.is_empty()).map_or("Monitor".into(), |n| n.1.replace('@', " "));
                let at = r(i.monitorInfo.rcMonitor);
                let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
                let hz = if EnumDisplaySettingsW(&HSTRING::from(&dev), ENUM_CURRENT_SETTINGS, &mut mode).as_bool() { mode.dmDisplayFrequency } else { 0 };
                let (mut x, mut y) = (96, 96);
                let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut x, &mut y);
                Screen { key: format!("{name}@{},{}", at[0], at[1]), name, primary: i.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0, at, work: r(i.monitorInfo.rcWork), hz, scale: x as f32 / 96.0, id: h.0 as isize }
            })
        }).collect();
        SetThreadDpiAwarenessContext(before);
        l
    }
}

/// How the PC is being used: work in the background waits for a good moment.
#[derive(Clone, Copy, Debug)]
pub struct Use {
    pub full_screen: bool,
    pub battery: bool,
    /// Without keyboard or mouse (ms).
    pub idle: i64,
}
pub fn in_use() -> Use {
    use windows::Win32::System::{Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS}, SystemInformation::GetTickCount};
    use windows::Win32::UI::{Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO}, Shell::{QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState}};
    unsafe {
        let mut p = SYSTEM_POWER_STATUS::default();
        let mut l = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        Use {
            full_screen: SHQueryUserNotificationState().is_ok_and(|s| [QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, QUNS_PRESENTATION_MODE].contains(&s)),
            battery: GetSystemPowerStatus(&mut p).is_ok() && p.ACLineStatus == 0,
            idle: if GetLastInputInfo(&mut l).as_bool() { i64::from(GetTickCount().wrapping_sub(l.dwTime)) } else { 0 },
        }
    }
}

/// `%ProgramData%\DarkHub-<name>`, where only administrators can write: for programs and libraries that DarkHub downloads
/// and then starts or hands to a game. One that somebody else made, or left open to others, is refused.
pub fn admin_dir(name: &str) -> Result<PathBuf, String> {
    let root = std::env::var_os("ProgramData").map_or(PathBuf::from(r"C:\ProgramData"), PathBuf::from);
    let dir = root.join(format!("DarkHub-{name}"));
    let made = make_admin_dir(&dir);
    if admin_only(&dir) { Ok(dir) } else { Err(made.err().unwrap_or_else(|| format!("{}: {}", dir.display(), I18n::new(settings::lang()).tx("outra pessoa pode escrever nela", "somebody else can write in it")))) }
}
/// The same folder when it is there and can be trusted, without making it: for who only reads.
pub fn known_admin_dir(name: &str) -> Option<PathBuf> {
    let root = std::env::var_os("ProgramData").map_or(PathBuf::from(r"C:\ProgramData"), PathBuf::from);
    Some(root.join(format!("DarkHub-{name}"))).filter(|d| admin_only(d))
}
const ADMIN_ONLY: &str = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;BU)";
fn make_admin_dir(dir: &Path) -> Result<(), String> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::{Authorization::*, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(ADMIN_ONLY), SDDL_REVISION_1, &mut sd, None).map_err(|e| e.to_string())?;
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let r = windows::Win32::Storage::FileSystem::CreateDirectoryW(&HSTRING::from(dir), Some(&sa));
        LocalFree(Some(HLOCAL(sd.0)));
        r.map_err(|e| format!("{}: {e}", dir.display()))
    }
}
/// A real folder of the administrators, with exactly the rights above.
fn admin_only(dir: &Path) -> bool {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::{Authorization::*, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
    if !std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return false;
    }
    let what = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    unsafe {
        let (mut sd, mut text) = (PSECURITY_DESCRIPTOR::default(), windows::core::PWSTR::null());
        if GetNamedSecurityInfoW(&HSTRING::from(dir), SE_FILE_OBJECT, what, None, None, None, None, &mut sd).is_err() {
            return false;
        }
        let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, what, &mut text, None).is_ok();
        let same = ok && text.to_string().is_ok_and(|s| s == ADMIN_ONLY);
        LocalFree(Some(HLOCAL(text.0.cast())));
        LocalFree(Some(HLOCAL(sd.0)));
        same
    }
}

/// Can only Windows and the administrators change this file, or what is in this folder? A link or no answer counts as no. For what
/// another installer left in `ProgramData`; the folders of ours have `admin_dir`.
pub fn only_admins_change(p: &Path) -> bool {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::{Authorization::*, *};
    // write, append, delete, change permissions or owner, generic write and all
    const CHANGES: u32 = 0x500D_0156;
    if !std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() || m.is_file()) {
        return false;
    }
    let trusted = |s: PSID| unsafe {
        let mut text = windows::core::PWSTR::null();
        let ok = ConvertSidToStringSidW(s, &mut text).is_ok();
        // SYSTEM, Administrators and the installer of Windows
        let yes = ok && text.to_string().is_ok_and(|s| ["S-1-5-18", "S-1-5-32-544", "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"].contains(&&*s));
        LocalFree(Some(HLOCAL(text.0.cast())));
        yes
    };
    unsafe {
        let (mut sd, mut owner, mut acl) = (PSECURITY_DESCRIPTOR::default(), PSID::default(), std::ptr::null_mut::<ACL>());
        if GetNamedSecurityInfoW(&HSTRING::from(p), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION, Some(&mut owner), None, Some(&mut acl), None, &mut sd).is_err() {
            return false;
        }
        // without a list everybody may do everything
        let yes = !acl.is_null() && !owner.is_invalid() && trusted(owner) && (0..u32::from((*acl).AceCount)).all(|n| {
            let mut a = std::ptr::null_mut();
            if GetAce(acl, n, &mut a).is_err() {
                return false;
            }
            let h = &*a.cast::<ACE_HEADER>();
            match h.AceType {
                1 => true,
                _ if u32::from(h.AceFlags) & INHERIT_ONLY_ACE.0 != 0 => true, // only for what is inside, and that is asked too
                0 => {
                    let a = a.cast::<ACCESS_ALLOWED_ACE>();
                    (*a).Mask & CHANGES == 0 || trusted(PSID((&raw mut (*a).SidStart).cast()))
                }
                _ => false,
            }
        });
        LocalFree(Some(HLOCAL(sd.0)));
        yes
    }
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
    fn a_darkos_without_its_module_is_still_darkos() {
        let d = std::env::temp_dir().join(format!("dh-darkos-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Recovery")).unwrap();
        assert!(!darkos_in(&d));
        std::fs::write(d.join(r"Recovery\manifest.json.bak"), "{}").unwrap();
        assert!(darkos_in(&d));
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn an_ordinary_folder_is_not_for_administrators_only() {
        assert!(!admin_only(&std::env::temp_dir()) && !admin_only(Path::new(r"C:\dh-does-not-exist")));
        // of the person, open for anybody to add files, not there; and one of Windows
        for p in [std::env::temp_dir(), std::env::var_os("ProgramData").unwrap().into(), r"C:\dh-does-not-exist".into()] {
            assert!(!only_admins_change(&p), "{}", p.display());
        }
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        assert!(only_admins_change(&windows.join("System32")) && only_admins_change(&windows.join(r"System32\kernel32.dll")));
    }
    #[test]
    #[ignore = "changes Windows: only in the VM"]
    fn vm_admin_dir_is_made_kept_and_refused() {
        only_in_vm();
        let d = admin_dir("test").unwrap();
        assert_eq!(admin_dir("test").unwrap(), d);
        std::fs::write(d.join("x"), "1").unwrap();
        std::fs::remove_dir_all(&d).unwrap();
        std::fs::create_dir(&d).unwrap(); // as another program would leave it
        assert!(admin_dir("test").is_err());
        std::fs::remove_dir(d).unwrap();
    }
    #[test]
    fn screens_are_told_apart() {
        let l = screens();
        assert_eq!(l.iter().filter(|s| s.primary).count(), usize::from(!l.is_empty()));
        assert!(l.iter().all(|s| s.at[2] > s.at[0] && s.work[3] <= s.at[3] && s.scale >= 1.0 && !s.key.is_empty()), "{l:?}");
        let keys: std::collections::HashSet<_> = l.iter().map(|s| &s.key).collect();
        assert_eq!(keys.len(), l.len());
    }
    #[test]
    fn only_web_links_open() {
        assert!(!open_url("file:///c:/windows/system32/calc.exe") && !open_url("calc.exe"));
        assert!(bundled("electron/services/DarkHub.SysOps.exe").is_some());
    }
}
