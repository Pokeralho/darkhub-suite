//! One window at a time, notification area icon, start with Windows, crash log.
use dh_core::i18n::I18n;
use dh_core::proc;
use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::{HWND, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, GetWindowPlacement, IsIconic, IsWindowVisible, IsZoomed, MB_ICONINFORMATION, MessageBoxW, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWMINIMIZED, SetForegroundWindow, SetWindowPlacement, ShowWindow, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED};
use windows::core::w;

/// True when this is the only copy. Otherwise brings the open one to the front.
/// `wait`: the previous copy is closing (reopening as administrator).
/// `link`: a package the open copy should show.
pub fn first_copy(wait: bool, link: Option<&str>) -> bool {
    unsafe {
        // the handle is never closed on purpose: the lock lasts as long as the program
        if let Ok(m) = CreateMutexW(None, false, w!("Local\\DarkHubNative")) {
            let r = WaitForSingleObject(m, if wait { 15_000 } else { 0 });
            if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
                return true;
            }
        }
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        if let Some(l) = link {
            let _ = dh_core::settings::write_atomic(&link_file(), l.as_bytes()); // without it the window just comes to the front
        }
        if OpenEventW(EVENT_MODIFY_STATE, false, w!("Local\\DarkHubNative.Show")).and_then(|e| SetEvent(e)).is_err() {
            let _ = std::fs::remove_file(link_file());
            // the open copy is still starting, or belongs to another user
            MessageBoxW(None, w!("O DarkHub já está aberto. / DarkHub is already open."), w!("DarkHub"), MB_ICONINFORMATION);
        }
        false
    }
}

/// Another copy asked for this window, maybe with a link.
pub static LINK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn link_file() -> std::path::PathBuf {
    dh_core::settings::data_dir().join("open-link.txt")
}
/// The package another copy was asked to open, once.
pub fn take_link() -> Option<String> {
    let id = std::fs::read_to_string(link_file()).ok()?;
    let _ = std::fs::remove_file(link_file());
    is_package(&id).then_some(id)
}
/// The package of a `darkhub://` link. Any site may open one, so only this exact form is understood.
pub fn package(url: &str) -> Option<String> {
    let rest = url.get(..14).filter(|p| p.eq_ignore_ascii_case("darkhub://hub/")).map(|_| &url[14..])?;
    let id = rest.strip_prefix("install").map(|r| r.trim_start_matches('/'))?.strip_prefix("?id=")?;
    let id = id.split('&').next()?;
    is_package(id).then(|| id.to_string())
}
fn is_package(id: &str) -> bool {
    // author.name, as the catalogue makes them
    let part = |p: &str, max| (2..=max).contains(&p.len()) && !p.starts_with('-') && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    id.split_once('.').is_some_and(|(a, n)| part(a, 39) && part(n, 63))
}

#[derive(Clone, Copy)]
pub struct Window(isize);

impl Window {
    pub fn of(cc: &eframe::CreationContext) -> Option<Self> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match cc.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(Self(h.hwnd.get())),
            _ => None,
        }
    }
    pub fn show(self) {
        let h = HWND(self.0 as *mut _);
        unsafe {
            let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(h);
        }
    }
    pub fn visible(self) -> bool {
        unsafe { IsWindowVisible(HWND(self.0 as *mut _)).as_bool() }
    }
    /// Where it is when not maximised, and whether it is.
    pub fn place(self) -> Option<([i32; 4], bool)> {
        let h = HWND(self.0 as *mut _);
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        unsafe { GetWindowPlacement(h, &mut p) }.ok()?;
        let r = p.rcNormalPosition;
        // a minimised window remembers if it comes back maximised
        let max = unsafe { IsZoomed(h) }.as_bool() || p.showCmd == SW_SHOWMINIMIZED.0 as u32 && p.flags.contains(WPF_RESTORETOMAXIMIZED);
        Some(([r.left, r.top, r.right, r.bottom], max))
    }
    /// Before it shows. Windows brings it back to a screen when the one it was on is gone.
    pub fn put(self, [left, top, right, bottom]: [i32; 4]) -> bool {
        // eframe makes the window again smaller than this; a file edited by hand must not give one that cannot be found
        if right.saturating_sub(left) < 400 || bottom.saturating_sub(top) < 300 {
            return false;
        }
        let p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, showCmd: SW_HIDE.0 as u32, rcNormalPosition: windows::Win32::Foundation::RECT { left, top, right, bottom }, ..Default::default() };
        unsafe { SetWindowPlacement(HWND(self.0 as *mut _), &p) }.is_ok()
    }
    pub fn hide(self) {
        unsafe {
            let _ = ShowWindow(HWND(self.0 as *mut _), SW_HIDE);
        }
    }
}

/// On a small screen the window starts between the top and the taskbar, which would cover the end of the menu.
pub fn fit(ctx: &egui::Context) {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let (mut r, want) = (windows::Win32::Foundation::RECT::default(), egui::Vec2::from(crate::SIZE));
    let Some(px) = ctx.native_pixels_per_point().filter(|_| unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut r).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok()) else { return };
    let room = egui::vec2((r.right - r.left) as f32, (r.bottom - r.top) as f32) / px;
    if want.x > room.x || want.y > room.y {
        let size = want.min(room);
        let at = egui::pos2(r.left as f32, r.top as f32) / px + (room - size) / 2.0;
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(at));
    }
}

pub struct Tray {
    _icon: TrayIcon,
    open: MenuItem,
    quit: MenuItem,
}
impl Tray {
    pub fn texts(&self, t: &I18n) {
        self.open.set_text(t.tx("Abrir DarkHub", "Open DarkHub"));
        self.quit.set_text(t.tx("Sair", "Quit"));
    }
}

/// The event a second copy uses to ask for the window. Any program of the person at this PC may: when this copy runs as
/// administrator the default would only let administrators in, and the shortcut would seem to do nothing.
fn show_event() -> windows::core::Result<windows::Win32::Foundation::HANDLE> {
    use windows::Win32::Security::{Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1}, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    let mut d = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(w!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)(A;;0x100002;;;IU)S:(ML;;NW;;;ME)"), SDDL_REVISION_1, &mut d, None)?;
        let a = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: d.0, bInheritHandle: false.into() };
        let e = CreateEventW(Some(&a), false, false, w!("Local\\DarkHubNative.Show"));
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(d.0)));
        e
    }
}

/// Icon with Open and Quit; also answers a second copy asking for the window.
pub fn tray(ctx: &egui::Context, w: Window, t: &I18n) -> Option<Tray> {
    // the installer asks this copy to close, which gives back what is temporary and asks about work in progress
    if let Ok(e) = unsafe { CreateEventW(None, false, false, w!("Local\\DarkHubNative.Quit")) } {
        let (e, ctx) = (e.0 as isize, ctx.clone());
        std::thread::spawn(move || {
            while unsafe { WaitForSingleObject(windows::Win32::Foundation::HANDLE(e as *mut _), INFINITE) } == WAIT_OBJECT_0 {
                w.show(); // a hidden window gets no frames, and closing needs one
                dh_core::ui::quit(&ctx);
                ctx.request_repaint();
            }
        });
    }
    if let Ok(e) = show_event() {
        let (e, ctx) = (e.0 as isize, ctx.clone());
        std::thread::spawn(move || {
            while unsafe { WaitForSingleObject(windows::Win32::Foundation::HANDLE(e as *mut _), INFINITE) } == WAIT_OBJECT_0 {
                w.show();
                LINK.store(true, std::sync::atomic::Ordering::Relaxed);
                ctx.request_repaint();
            }
        });
    }
    let img = image::load_from_memory(include_bytes!("../../../build/icon.png")).ok()?.resize(32, 32, image::imageops::FilterType::Lanczos3).into_rgba8();
    let menu = Menu::new();
    let (open, quit_item) = (MenuItem::new("", true, None), MenuItem::new("", true, None));
    menu.append_items(&[&open, &quit_item]).ok()?;
    let quit = quit_item.id().clone();
    let c = ctx.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        w.show(); // a hidden window gets no frames, and closing needs one
        if e.id == quit {
            dh_core::ui::quit(&c);
        }
        c.request_repaint();
    })));
    let c = ctx.clone();
    TrayIconEvent::set_event_handler(Some(move |e| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            w.show();
            c.request_repaint();
        }
    }));
    let icon = TrayIconBuilder::new().with_tooltip("DarkHub").with_icon(Icon::from_rgba(img.into_raw(), 32, 32).ok()?).with_menu(Box::new(menu)).with_menu_on_left_click(false).build().ok()?;
    let tray = Tray { _icon: icon, open, quit: quit_item };
    tray.texts(t);
    Some(tray)
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// What the Task Manager writes when the user turns a program off there.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE: &str = "DarkHub Native";
/// The installer removes it by this name.
const TASK: &str = "DarkHub Autostart";

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Autostart {
    pub on: bool,
    /// By a task that opens it as administrator with no question.
    pub admin: bool,
}

fn run_line() -> std::io::Result<String> {
    Ok(format!("\"{}\" --tray", std::env::current_exe()?.display()))
}
fn schtasks() -> std::process::Command {
    proc::hidden(std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\schtasks.exe"))
}
/// The first byte is even when on, and there is nothing when the user never touched it.
fn approved(bytes: Option<&[u8]>) -> bool {
    bytes.and_then(|b| b.first()).is_none_or(|b| b % 2 == 0)
}
/// In the list of the user, and not turned off in Windows.
pub fn in_run_list() -> bool {
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    hkcu.open_subkey(RUN).and_then(|k| k.get_value::<String, _>(VALUE)).is_ok_and(|v| run_line().is_ok_and(|l| l == v))
        && approved(hkcu.open_subkey(APPROVED).and_then(|k| k.get_raw_value(VALUE)).ok().as_ref().map(|v| &*v.bytes))
}
/// Takes a moment: asks the Task Scheduler.
pub fn autostart() -> Autostart {
    let mut c = schtasks();
    c.args(["/Query", "/XML", "/TN", TASK]);
    let admin = proc::output(c, std::time::Duration::from_secs(20)).is_ok_and(|x| x.contains("<Task") && !x.contains("<Enabled>false</Enabled>"));
    Autostart { on: admin || in_run_list(), admin }
}
/// Only a program that nobody but administrators can replace may start as administrator with no question.
pub fn may_start_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    dh_core::sys::elevated() && std::env::var_os("ProgramFiles").is_some_and(|p| exe.starts_with(p))
}
pub fn set_autostart(want: Autostart) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let limit = std::time::Duration::from_secs(60);
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let run = hkcu.create_subkey(RUN).map_err(e)?.0;
    let now = autostart();
    if want.on && want.admin {
        if !may_start_as_admin() {
            return Err("--".into());
        }
        // the defaults of a task would stop it on battery and after three days, and give it a low priority
        let exe = std::env::current_exe().map_err(e)?.display().to_string();
        proc::ps(&format!("$ErrorActionPreference='Stop';$u=[Security.Principal.WindowsIdentity]::GetCurrent().Name;Register-ScheduledTask -Force -TaskName {} -Action (New-ScheduledTaskAction -Execute {} -Argument '--tray') -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $u) -Principal (New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Highest) -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4)|Out-Null", proc::ps_quote(TASK), proc::ps_quote(&exe)), limit)?;
    } else {
        if now.admin {
            let mut c = schtasks();
            c.args(["/Delete", "/F", "/TN", TASK]);
            proc::output(c, limit)?;
        }
        if want.on {
            run.set_value(VALUE, &run_line().map_err(e)?).map_err(e)?;
            if let Ok(k) = hkcu.open_subkey_with_flags(APPROVED, winreg::enums::KEY_SET_VALUE) {
                let _ = k.delete_value(VALUE); // not there: never turned off
            }
            return Ok(());
        }
    }
    match run.delete_value(VALUE) {
        Err(x) if x.kind() != std::io::ErrorKind::NotFound => Err(e(x)),
        _ => Ok(()),
    }
}

/// Electron's `config.json`, on the first start of this edition.
pub fn old_settings(s: &mut dh_core::settings::Settings) {
    let old = std::fs::read(dh_core::settings::electron_dir().join("config.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()).unwrap_or_default();
    if let Some(on) = old["app"]["closeToTray"].as_bool() {
        s.close_to_tray = on;
    }
    if let Some(l) = old_language(&dh_core::settings::electron_dir().join(r"Local Storage\leveldb")) {
        s.language = l;
    }
}

/// The language was in the browser storage of the page: the last one written in its log is the current one.
fn old_language(dir: &std::path::Path) -> Option<String> {
    let mut files: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "log" || x == "ldb")).collect();
    files.sort(); // the names are numbers of the same width, in order of age
    files.iter().rev().find_map(|f| {
        let b = std::fs::read(f).ok()?;
        const KEY: &[u8] = b"darkhub.lang";
        let at = b.windows(KEY.len()).rposition(|w| w == KEY)? + KEY.len();
        let near = &b[at..b.len().min(at + 16)];
        ["pt-BR", "en-US"].into_iter().find(|l| near.windows(5).any(|w| w == l.as_bytes())).map(String::from)
    })
}

pub fn crash_log() -> std::path::PathBuf {
    dh_core::settings::data_dir().join("crash.log")
}
/// When something last failed, in seconds; 0 for never.
pub fn last_crash() -> u64 {
    std::fs::metadata(crash_log()).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}
/// A crash leaves a trace: `crash.log` in the data folder, kept small.
pub fn log_crashes() {
    let old = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        use std::io::Write;
        let f = crash_log();
        let big = std::fs::metadata(&f).is_ok_and(|m| m.len() > 256 * 1024);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).append(!big).truncate(big).open(f) {
            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let _ = writeln!(f, "[{at}] {} {i}", env!("CARGO_PKG_VERSION"));
        }
        old(i);
    }));
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_last_language_of_the_electron_edition() {
        let d = std::env::temp_dir().join(format!("dh-lang-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("000003.log"), b"x\x01darkhub.lang\x06\x01pt-BR..\x01darkhub.lang\x06\x01en-US\x00").unwrap();
        std::fs::write(d.join("000005.log"), b"nothing here").unwrap();
        assert_eq!(super::old_language(&d).as_deref(), Some("en-US"));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn turned_off_in_the_task_manager() {
        assert!(super::approved(None) && super::approved(Some(&[])) && super::approved(Some(&[2, 0, 0])) && super::approved(Some(&[6])));
        assert!(!super::approved(Some(&[3, 0, 0, 0, 1])) && !super::approved(Some(&[7])));
    }
    #[test]
    fn only_package_links_are_understood() {
        assert_eq!(super::package("darkhub://hub/install?id=ana.tema-azul").as_deref(), Some("ana.tema-azul"));
        assert_eq!(super::package("darkhub://hub/install/?id=ana.xy&v=1").as_deref(), Some("ana.xy"));
        for bad in ["", "darkhub://", "--page", "darkhub://hub/install?id=", "darkhub://hub/install?id=a b", "darkhub://hub/install?id=a\"b", "darkhub://other/install?id=a", "https://hub/install?id=a", "ação://hub/install"] {
            assert_eq!(super::package(bad), None, "{bad}");
        }
    }
}
