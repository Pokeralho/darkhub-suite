//! One window at a time, notification area icon, start with Windows, crash log.
use dh_core::i18n::I18n;
use dh_core::{autostart, proc, window};
use eframe::egui;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, IsIconic, IsWindowVisible, IDRETRY, MB_ICONINFORMATION, MB_ICONWARNING, MB_RETRYCANCEL, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MB_SETFOREGROUND, MessageBoxW, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow};
use windows::core::{HSTRING, w};

// a development build lives beside the installed copy instead of calling its window
#[cfg(not(debug_assertions))]
const NAMES: [windows::core::PCWSTR; 3] = [w!("Local\\DarkHubNative"), w!("Local\\DarkHubNative.Show"), w!("Local\\DarkHubNative.Quit")];
#[cfg(debug_assertions)]
const NAMES: [windows::core::PCWSTR; 3] = [w!("Local\\DarkHubDev"), w!("Local\\DarkHubDev.Show"), w!("Local\\DarkHubDev.Quit")];

/// The event another copy uses to call this one, while there is a window to show.
static SHOW: AtomicIsize = AtomicIsize::new(0);

/// True when this is the only copy. Otherwise brings the open one to the front.
/// `wait`: the previous copy is closing (it opens again to draw another way).
/// `link`: a package the open copy should show.
pub fn first_copy(wait: bool, link: Option<&str>) -> bool {
    // the handle is never closed on purpose: the lock lasts as long as the program
    let lock = unsafe { CreateMutexW(None, false, NAMES[0]) };
    let mine = |ms| lock.as_ref().is_ok_and(|m| [WAIT_OBJECT_0, WAIT_ABANDONED].contains(&unsafe { WaitForSingleObject(*m, ms) }));
    if !mine(if wait { 15_000 } else { 0 }) {
        // the open copy answers. Or it is closing, which takes as long as giving back what it changed for a while (`on_exit`)
        let until = std::time::Instant::now() + std::time::Duration::from_secs(13);
        loop {
            if call_open(link) {
                return false;
            }
            if mine(250) {
                break;
            }
            if std::time::Instant::now() > until {
                say(I18n::new(dh_core::settings::lang()).tx("O DarkHub já está aberto.", "DarkHub is already open."), MB_ICONINFORMATION); // by another user
                return false;
            }
        }
    }
    SHOW.store(show_event().map_or(0, |e| e.0 as isize), Relaxed); // from now on a second click has somebody to call; `tray` listens to it
    true
}
/// The window is going: from here on another copy waits for this one to end, instead of calling a window that will not come.
pub fn closing() {
    let e = SHOW.swap(0, Relaxed);
    if e != 0 {
        let _ = unsafe { SetEvent(HANDLE(e as *mut _)) }; // who listens to it wakes up and lets it go
    }
}
/// Brings the open copy to the front, with a package to show if there is a link. False when no copy answers.
pub fn call_open(link: Option<&str>) -> bool {
    unsafe {
        let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, NAMES[1]) else { return false };
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        if let Some(l) = link {
            let _ = dh_core::settings::write_atomic(&link_file(), l.as_bytes()); // without it the window just comes to the front
        }
        let ok = SetEvent(e).is_ok();
        let _ = CloseHandle(e);
        ok
    }
}

/// Opens on Drivers and installs what is missing.
pub const DRIVERS: &str = "--drivers";
/// This copy was opened by the one that is closing, and waits for it.
pub const AGAIN: &str = "--again";
/// Added by `elevate`: this copy was already asked for as administrator.
pub const ASKED: &str = "--asked";
/// Windows accepted the question and the copy that opened is not administrator (an account or a policy that does not allow it).
pub fn no_admin() {
    let t = I18n::new(dh_core::settings::lang());
    say(t.tx("O Windows não deu permissão de administrador ao DarkHub, e sem ela ele não abre.\n\nEntre com uma conta de administrador deste PC e tente de novo.", "Windows did not give DarkHub administrator rights, and it does not open without them.\n\nSign in with an administrator account of this PC and try again."), MB_ICONWARNING);
}
fn say(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("DarkHub"), style | MB_SETFOREGROUND) }
}

/// DarkHub only opens as administrator. This copy is not: Windows asks, and another one opens with the same `args`.
/// Not in the manifest, which would ask even when a copy is already open and only has to come to the front.
pub fn elevate(args: &str) {
    let Ok(exe) = std::env::current_exe() else { return };
    unsafe {
        // a second click while Windows is about to ask is not a second question
        let _asking = CreateMutexW(None, false, w!("Local\\DarkHubNative.Asking"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
        let t = I18n::new(dh_core::settings::lang());
        let args = format!("{args} {ASKED}"); // last: the link is read from the first one
        while let Err(e) = dh_core::sys::run_admin(&exe, args.trim()) {
            let refused = t.tx("O DarkHub só abre como administrador: ele cuida do sistema, dos drivers e dos sensores deste PC.\n\nClique em Repetir e depois em Sim na pergunta do Windows.", "DarkHub only opens as administrator: it takes care of the system, the drivers and the sensors of this PC.\n\nClick Retry and then Yes when Windows asks.");
            let failed = format!("{}\n\n{}", t.tx("O Windows não conseguiu abrir o DarkHub como administrador:", "Windows could not open DarkHub as administrator:"), e.message());
            let text = if e.code() == windows::Win32::Foundation::ERROR_CANCELLED.to_hresult() { refused } else { &failed };
            if say(text, MB_RETRYCANCEL | MB_ICONWARNING) != IDRETRY {
                return;
            }
        }
    }
}

/// At logon the task may come before the taskbar, and an icon added then is lost.
pub fn wait_for_taskbar() {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    for _ in 0..600 {
        if unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Another copy asked for this window, maybe with a link.
pub static LINK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Where every account of the PC can write: the open copy may run as another one. What is in it is only taken as the
/// name of a package.
fn link_file() -> std::path::PathBuf {
    std::env::var_os("ProgramData").map_or_else(std::env::temp_dir, Into::into).join("DarkHub-open-link.txt")
}
/// What the other copy has just left. One that nobody took (this program was closing) does not wait for the next click.
fn read_link(f: &std::path::Path) -> Option<String> {
    let age = std::fs::metadata(f).and_then(|m| m.modified()).ok()?.elapsed();
    if age.is_ok_and(|a| a.as_secs() > 60) { None } else { std::fs::read_to_string(f).ok() }
}
/// The package another copy was asked to open, once.
pub fn take_link() -> Option<String> {
    let id = read_link(&link_file())?;
    let _ = std::fs::remove_file(link_file());
    is_package(&id).then_some(id)
}
/// What the menus of the desktop ask, in the place of a package: `page.<tool>`, `flip.<tool>` or a game to open
/// (`desk_model::files::ORDER`). Only from the line of a program of this PC, never from a link.
pub fn is_order(id: &str) -> bool {
    is_package(id) && ["page.", "flip.", "play."].iter().any(|k| id.starts_with(k))
}
pub fn order(args: &[String]) -> Option<String> {
    args.get(1).filter(|o| args[0] == "--desk" && is_order(o)).cloned()
}
/// The orders that have nothing to show: the window stays as it is.
pub static ORDERS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(vec![]);
pub fn quiet(id: &str) -> bool {
    is_order(id) && !id.starts_with("page.")
}
/// The package of a `darkhub://` link. Any site may open one, so only this exact form is understood.
pub fn package(url: &str) -> Option<String> {
    let rest = url.get(..14).filter(|p| p.eq_ignore_ascii_case("darkhub://hub/")).map(|_| &url[14..])?;
    let id = rest.strip_prefix("install").map(|r| r.trim_start_matches('/'))?.strip_prefix("?id=")?;
    let id = id.split('&').next()?;
    (is_package(id) && !is_order(id)).then(|| id.to_string())
}
fn is_package(id: &str) -> bool {
    // author.name, as the catalogue makes them
    let part = |p: &str, max| (2..=max).contains(&p.len()) && !p.starts_with('-') && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    id.split_once('.').is_some_and(|(a, n)| part(a, 39) && part(n, 63))
}

#[derive(Clone, Copy)]
pub struct Window(isize);

/// `front` hides `own` whole. Its shadow border counts as part of a window, so only what covers a whole screen is sure.
fn hides(front: [i32; 4], screen: [i32; 4], own: [i32; 4]) -> bool {
    let holds = |a: [i32; 4], b: [i32; 4]| a[0] <= b[0] && a[1] <= b[1] && a[2] >= b[2] && a[3] >= b[3];
    holds(front, screen) && holds(screen, own)
}
impl Window {
    pub fn of(cc: &eframe::CreationContext) -> Option<Self> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        match cc.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(Self(h.hwnd.get())),
            _ => None,
        }
    }
    pub fn handle(self) -> isize {
        self.0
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
    /// The window in front, of another program, hides all of this one: a game in full screen. Nothing needs to be drawn.
    pub fn covered(self) -> bool {
        use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
        use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, WS_EX_LAYERED};
        unsafe {
            let (own, front) = (HWND(self.0 as *mut _), GetForegroundWindow());
            let mut pid = 0;
            GetWindowThreadProcessId(front, Some(&mut pid));
            // a layered window can be seen through
            if front.is_invalid() || pid == std::process::id() || !IsWindowVisible(front).as_bool() || IsIconic(front).as_bool() || GetWindowLongW(front, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0 != 0 {
                return false;
            }
            let (mut a, mut b, mut m) = (Default::default(), Default::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
            let known = GetWindowRect(own, &mut a).is_ok() && GetWindowRect(front, &mut b).is_ok() && GetMonitorInfoW(MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST), &mut m).as_bool();
            let r = |r: windows::Win32::Foundation::RECT| [r.left, r.top, r.right, r.bottom];
            known && hides(r(b), r(m.rcMonitor), r(a))
        }
    }
    pub fn place(self) -> Option<([i32; 4], bool)> {
        window::place(self.0)
    }
    pub fn put(self, at: [i32; 4]) -> bool {
        window::put(self.0, at)
    }
    pub fn hide(self) {
        unsafe {
            let _ = ShowWindow(HWND(self.0 as *mut _), SW_HIDE);
        }
    }
}

static DROPPED: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(vec![]);
/// Files let go on the page of a section go to the tool that was chosen for them: it gets them as if they had been let go on it.
pub fn drop_again(files: Vec<std::path::PathBuf>) {
    DROPPED.lock().unwrap_or_else(|e| e.into_inner()).extend(files);
}
/// Files let go over the window since the last call.
pub fn dropped() -> Vec<egui::DroppedFileHandle> {
    #[derive(Debug)]
    struct File(std::path::PathBuf);
    impl egui::DroppedFile for File {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }
    let mut l = DROPPED.lock().unwrap_or_else(|e| e.into_inner());
    l.drain(..).map(|p| std::sync::Arc::new(File(p)) as _).collect()
}
/// What Windows tells a window and winit does not pass on.
/// Files dragged from Explorer: the usual way (OLE) does not cross from the person's desktop to a window of an
/// administrator; the older message does, once the window lets it in.
/// The PC is about to restart or the person to sign out: with work in progress Windows asks them first, as closing does.
pub fn listen(w: Window, ctx: &egui::Context) {
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
    use windows::Win32::UI::Shell::{DefSubclassProc, DragAcceptFiles, DragFinish, DragQueryFileW, HDROP, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{ChangeWindowMessageFilterEx, ENDSESSION_CRITICAL, MSGFLT_ALLOW, WM_COPYDATA, WM_DROPFILES, WM_ENDSESSION, WM_QUERYENDSESSION};
    unsafe extern "system" fn on(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, ctx: usize) -> LRESULT {
        match msg {
            WM_QUERYENDSESSION if lp.0 as u32 & ENDSESSION_CRITICAL == 0 && !proc::busy().is_empty() => unsafe {
                let t = I18n::new(dh_core::settings::lang());
                let work: Vec<_> = proc::busy().iter().map(|b| t.tx(b.0, b.1)).collect();
                // Windows shows one line, and ends a hidden program that gives no reason
                let why: String = format!("{} {}", t.tx("Em andamento:", "In progress:"), work.join("; ")).chars().take(250).collect();
                let _ = ShutdownBlockReasonCreate(h, &HSTRING::from(why));
                Window(h.0 as isize).show();
                return LRESULT(0);
            },
            WM_ENDSESSION if wp.0 != 0 => {
                // nothing runs after this
                #[cfg(feature = "dh_hardware")]
                dh_hardware::ending();
                dh_core::settings::flush()
            }
            WM_ENDSESSION => _ = unsafe { ShutdownBlockReasonDestroy(h) }, // the person gave up
            _ => {}
        }
        if msg != WM_DROPFILES {
            return unsafe { DefSubclassProc(h, msg, wp, lp) };
        }
        let d = HDROP(wp.0 as *mut _);
        unsafe {
            let mut l = DROPPED.lock().unwrap_or_else(|e| e.into_inner());
            for n in 0..DragQueryFileW(d, u32::MAX, None) {
                let mut b = vec![0; DragQueryFileW(d, n, None) as usize + 1];
                let k = DragQueryFileW(d, n, Some(&mut b)) as usize;
                l.push(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&b[..k]).into());
            }
            DragFinish(d);
            (*(ctx as *const egui::Context)).request_repaint();
        }
        LRESULT(0)
    }
    const WM_COPYGLOBALDATA: u32 = 0x49;
    let h = HWND(w.0 as *mut _);
    unsafe {
        for m in [WM_DROPFILES, WM_COPYDATA, WM_COPYGLOBALDATA] {
            let _ = ChangeWindowMessageFilterEx(h, m, MSGFLT_ALLOW, None);
        }
        // the context lives as long as the program, like the window
        let _ = SetWindowSubclass(h, Some(on), 1, Box::into_raw(Box::new(ctx.clone())) as usize);
        DragAcceptFiles(h, true);
    }
}

/// The page on screen, for the record of a stop.
pub static PAGE: std::sync::Mutex<&str> = std::sync::Mutex::new("");
/// How long the last frame took DarkHub itself before the graphics card, in ms: a stop longer than that was the PC or the
/// card, busy with something else.
pub static DRAWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn slow_log() -> std::path::PathBuf {
    dh_core::settings::data_dir().join("slow.log")
}
/// Asks the window twice a second if it is there, and writes down when it takes long to answer: what the person feels as
/// a frozen app, with the page that did it. Settings shows how many there were.
///
/// The same thread sees when another window hides this one, which then draws nothing until it is back.
pub fn watch_stops(w: Window, ctx: egui::Context) {
    use windows::Win32::UI::WindowsAndMessaging::{SMTO_NORMAL, SendMessageTimeoutW, WM_NULL};
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let h = HWND(w.0 as *mut _);
            let covered = w.covered();
            if eframe::COVERED.swap(covered, Relaxed) && !covered {
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            if covered || !w.visible() || unsafe { IsIconic(h) }.as_bool() {
                continue;
            }
            let t = std::time::Instant::now();
            let r = unsafe { SendMessageTimeoutW(h, WM_NULL, Default::default(), Default::default(), SMTO_NORMAL, 30_000, None) };
            let ms = t.elapsed().as_millis();
            // over a minute the PC was asleep
            if ms > 250 && ms < 60_000 {
                let page = *PAGE.lock().unwrap_or_else(|e| e.into_inner());
                let front = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } == h;
                add_line(&slow_log(), &format!("{page} {ms} ms{}, drawing {} ms{}", if r.0 == 0 { "+" } else { "" }, DRAWN.load(Relaxed), if front { "" } else { ", behind another window" }));
            }
        }
    });
}
/// The same record says what made DarkHub take long to close.
pub fn slow_close(what: &str, from: std::time::Instant) {
    let ms = from.elapsed().as_millis();
    if ms > 1500 {
        add_line(&slow_log(), &format!("closing {what} {ms} ms"));
    }
}
/// `exit` lets every library say goodbye, and one that is stuck would keep the program.
pub fn end_now() {
    use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), 0) };
}
/// One line with its time; a file that grew too much starts again.
fn add_line(f: &std::path::Path, line: &str) {
    use std::io::Write;
    let big = std::fs::metadata(f).is_ok_and(|m| m.len() > 256 * 1024);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).append(!big).truncate(big).open(f) {
        let _ = writeln!(f, "[{}] {} {line}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), env!("CARGO_PKG_VERSION"));
    }
}

pub struct Tray {
    icon: TrayIcon,
    open: MenuItem,
    switches: Vec<(&'static str, CheckMenuItem)>,
    quit: MenuItem,
}
/// What a page keeps working that is worth turning on and off without the window.
const SWITCHES: [&str; 5] = ["realtime", "overlay", "darkpacer", "ultra-latency", "clips"];
/// The ones clicked in the menu near the clock.
pub static FLIPPED: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(vec![]);
impl Tray {
    /// Did Windows take the icon? One that is there can be changed. It does not, for a while, when Explorer is too busy;
    /// the icon asks again by itself when the taskbar is made again.
    pub fn there(&self) -> bool {
        self.icon.set_tooltip(Some("DarkHub")).is_ok()
    }
    /// The mark follows what really is, also when it was not possible.
    pub fn follow(&self, now: impl Fn(&str) -> Option<bool>) {
        for (id, item) in &self.switches {
            if let Some(on) = now(id).filter(|on| *on != item.is_checked()) {
                item.set_checked(on);
            }
        }
    }
    pub fn texts(&self, t: &I18n) {
        self.open.set_text(t.tx("Abrir DarkHub", "Open DarkHub"));
        for (id, item) in &self.switches {
            item.set_text(dh_core::nav::name(t, id));
        }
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
        let e = CreateEventW(Some(&a), false, false, NAMES[1]);
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(d.0)));
        e
    }
}

/// Icon with Open and Quit; also answers a second copy asking for the window.
/// `hidden`: at the start of the PC, with no window yet, so there is time to wait for the taskbar.
pub fn tray(ctx: &egui::Context, w: Window, t: &I18n, hidden: bool) -> Option<Tray> {
    // the installer asks this copy to close, which gives back what is temporary and asks about work in progress
    if let Ok(e) = unsafe { CreateEventW(None, false, false, NAMES[2]) } {
        let (e, ctx) = (e.0 as isize, ctx.clone());
        std::thread::spawn(move || {
            while unsafe { WaitForSingleObject(HANDLE(e as *mut _), INFINITE) } == WAIT_OBJECT_0 {
                dh_core::ui::quit(&ctx);
            }
        });
    }
    let e = SHOW.load(Relaxed);
    if e != 0 {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            while unsafe { WaitForSingleObject(HANDLE(e as *mut _), INFINITE) } == WAIT_OBJECT_0 && SHOW.load(Relaxed) != 0 {
                if read_link(&link_file()).is_some_and(|l| quiet(&l)) {
                    ORDERS.lock().unwrap_or_else(|e| e.into_inner()).extend(take_link());
                } else {
                    w.show();
                    LINK.store(true, Relaxed);
                }
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            let _ = unsafe { CloseHandle(HANDLE(e as *mut _)) };
        });
    }
    let img = image::load_from_memory(include_bytes!("../../../build/icon.png")).ok()?.resize(32, 32, image::imageops::FilterType::Lanczos3).into_rgba8();
    let menu = Menu::new();
    let (open, quit_item) = (MenuItem::new("", true, None), MenuItem::new("", true, None));
    let switches = SWITCHES.map(|id| (id, CheckMenuItem::new("", true, false, None)));
    let lines = [PredefinedMenuItem::separator(), PredefinedMenuItem::separator()];
    menu.append_items(&[&open, &lines[0]]).ok()?;
    for (_, item) in &switches {
        menu.append(item).ok()?;
    }
    menu.append_items(&[&lines[1], &quit_item]).ok()?;
    let (quit, ids) = (quit_item.id().clone(), switches.each_ref().map(|(id, item)| (*id, item.id().clone())));
    let c = ctx.clone();
    let shows = open.id().clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        if e.id == shows {
            w.show();
        }
        if let Some((id, _)) = ids.iter().find(|x| x.1 == e.id) {
            FLIPPED.lock().unwrap_or_else(|e| e.into_inner()).push(id);
        }
        if e.id == quit {
            dh_core::ui::quit(&c);
        }
        c.request_repaint_of(egui::ViewportId::ROOT);
    })));
    let c = ctx.clone();
    TrayIconEvent::set_event_handler(Some(move |e| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            w.show();
            c.request_repaint_of(egui::ViewportId::ROOT);
        }
    }));
    let img = Icon::from_rgba(img.into_raw(), 32, 32).ok()?;
    let icon = TrayIconBuilder::new().with_tooltip("DarkHub").with_icon(img).with_menu(Box::new(menu)).with_menu_on_left_click(false).build().ok()?;
    let tray = Tray { icon, open, switches: switches.into(), quit: quit_item };
    for _ in 0..if hidden { 10 } else { 0 } {
        if tray.there() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
        let _ = tray.icon.set_visible(false).and_then(|()| tray.icon.set_visible(true)); // asks Explorer once more
    }
    tray.texts(t);
    Some(tray)
}

/// None: DarkHub runs as another account, whose list is not the one of who is at the PC.
pub fn autostart() -> Option<bool> {
    autostart::is_on(&std::env::current_exe().ok()?)
}
pub fn set_autostart(on: bool) -> Result<(), String> {
    autostart::set(&std::env::current_exe().map_err(|e| e.to_string())?, on)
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
        add_line(&crash_log(), &i.to_string());
        old(i);
    }));
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_window_over_the_whole_screen_hides_this_one() {
        let screen = [0, 0, 1920, 1080];
        assert!(super::hides(screen, screen, [100, 100, 900, 700]) && super::hides([-8, -8, 1928, 1088], screen, screen));
        assert!(!super::hides([0, 0, 1919, 1080], screen, [100, 100, 900, 700]), "a window that leaves a line in sight");
        assert!(!super::hides(screen, screen, [1800, 100, 2600, 700]), "part of this one is on the other screen");
    }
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
    fn an_order_that_nobody_took_does_not_wait_for_the_next_click() {
        let f = std::env::temp_dir().join(format!("dh-link-{}.txt", std::process::id()));
        std::fs::write(&f, "flip.overlay").unwrap();
        assert_eq!(super::read_link(&f).as_deref(), Some("flip.overlay"));
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
        std::fs::File::options().write(true).open(&f).unwrap().set_modified(old).unwrap();
        assert_eq!(super::read_link(&f), None);
        std::fs::remove_file(f).unwrap();
    }
    #[test]
    fn only_package_links_are_understood() {
        let line = |l: &str| super::order(&l.split(' ').map(String::from).collect::<Vec<_>>());
        assert_eq!((line("--desk page.desk"), line("--desk play.xwl141-g18f --tray"), line("--desk ana.tema"), line("page.desk --desk"), line("--desk")), (Some("page.desk".into()), Some("play.xwl141-g18f".into()), None, None, None));
        assert!(super::quiet("flip.overlay") && !super::quiet("page.library") && !super::quiet("ana.tema"));
        assert_eq!(super::package("darkhub://hub/install?id=ana.tema-azul").as_deref(), Some("ana.tema-azul"));
        assert_eq!(super::package("darkhub://hub/install/?id=ana.xy&v=1").as_deref(), Some("ana.xy"));
        for bad in ["", "darkhub://", "--page", "darkhub://hub/install?id=", "darkhub://hub/install?id=a b", "darkhub://hub/install?id=a\"b", "darkhub://hub/install?id=page.desk", "darkhub://hub/install?id=play.xw0-g1", "darkhub://other/install?id=a", "https://hub/install?id=a", "ação://hub/install"] {
            assert_eq!(super::package(bad), None, "{bad}");
        }
    }
}
