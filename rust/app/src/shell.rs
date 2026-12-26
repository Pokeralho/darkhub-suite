//! One window at a time, notification area icon, start with Windows, crash log.
use dh_core::i18n::I18n;
use dh_core::proc;
use eframe::egui;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, RECT, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, GetWindowPlacement, IsIconic, IsWindowVisible, IDRETRY, IsZoomed, MB_ICONINFORMATION, MB_ICONWARNING, MB_RETRYCANCEL, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MB_SETFOREGROUND, MessageBoxW, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWMINIMIZED, SetForegroundWindow, SetWindowPlacement, ShowWindow, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED};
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
    /// Before it shows. All of it is on a screen: the one it was on may be gone, or be smaller now.
    pub fn put(self, [left, top, right, bottom]: [i32; 4]) -> bool {
        use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect};
        use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
        // eframe makes the window again smaller than this; a file edited by hand must not give one that cannot be found
        if right.saturating_sub(left) < 400 || bottom.saturating_sub(top) < 300 {
            return false;
        }
        let h = HWND(self.0 as *mut _);
        let mut r = RECT { left, top, right, bottom };
        unsafe {
            let m = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
            let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(m, &mut i).as_bool() {
                // a placement counts from the corner of what is free on the screen
                let (all, free) = (i.rcMonitor, i.rcWork);
                r = inside(r, RECT { left: all.left, top: all.top, right: all.left + free.right - free.left, bottom: all.top + free.bottom - free.top });
            }
            // when the window goes to a screen of another scale, winit multiplies its size by the difference
            let (mut x, mut y) = (0, 0);
            if GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok() && x > 0 {
                let here = GetDpiForWindow(h) as i32;
                r.right = r.left + (r.right - r.left) * here / x as i32;
                r.bottom = r.top + (r.bottom - r.top) * here / x as i32;
            }
        }
        let p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, showCmd: SW_HIDE.0 as u32, rcNormalPosition: r, ..Default::default() };
        unsafe { SetWindowPlacement(h, &p) }.is_ok()
    }
    pub fn hide(self) {
        unsafe {
            let _ = ShowWindow(HWND(self.0 as *mut _), SW_HIDE);
        }
    }
}

/// The same rectangle, moved and cut to be all on `room`.
fn inside(r: RECT, room: RECT) -> RECT {
    let (w, h) = ((r.right - r.left).min(room.right - room.left), (r.bottom - r.top).min(room.bottom - room.top));
    let (left, top) = (r.left.clamp(room.left, room.right - w), r.top.clamp(room.top, room.bottom - h));
    RECT { left, top, right: left + w, bottom: top + h }
}

/// On a small screen the window starts between the top and the taskbar, which would cover the end of the menu.
pub fn fit(ctx: &egui::Context) {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let (mut r, want) = (RECT::default(), egui::Vec2::from(crate::SIZE));
    let Some(px) = ctx.native_pixels_per_point().filter(|_| unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut r).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok()) else { return };
    let room = egui::vec2((r.right - r.left) as f32, (r.bottom - r.top) as f32) / px;
    if want.x > room.x || want.y > room.y {
        let size = want.min(room);
        let at = egui::pos2(r.left as f32, r.top as f32) / px + (room - size) / 2.0;
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(at));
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
            WM_ENDSESSION if wp.0 != 0 => dh_core::settings::flush(), // nothing runs after this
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
pub fn slow_log() -> std::path::PathBuf {
    dh_core::settings::data_dir().join("slow.log")
}
/// Asks the window twice a second if it is there, and writes down when it takes long to answer: what the person feels as
/// a frozen app, with the page that did it. Settings shows how many there were.
pub fn watch_stops(w: Window) {
    use windows::Win32::UI::WindowsAndMessaging::{SMTO_NORMAL, SendMessageTimeoutW, WM_NULL};
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let h = HWND(w.0 as *mut _);
            if !w.visible() || unsafe { IsIconic(h) }.as_bool() {
                continue;
            }
            let t = std::time::Instant::now();
            let r = unsafe { SendMessageTimeoutW(h, WM_NULL, Default::default(), Default::default(), SMTO_NORMAL, 30_000, None) };
            let ms = t.elapsed().as_millis();
            // over a minute the PC was asleep
            if ms > 250 && ms < 60_000 {
                let page = *PAGE.lock().unwrap_or_else(|e| e.into_inner());
                add_line(&slow_log(), &format!("{page} {ms} ms{}", if r.0 == 0 { "+" } else { "" }));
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
    overlay: CheckMenuItem,
    quit: MenuItem,
}
/// The overlay was clicked in the menu near the clock.
pub static OVERLAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
impl Tray {
    /// Did Windows take the icon? One that is there can be changed. It does not, for a while, when Explorer is too busy;
    /// the icon asks again by itself when the taskbar is made again.
    pub fn there(&self) -> bool {
        self.icon.set_tooltip(Some("DarkHub")).is_ok()
    }
    /// The mark follows what really is, also when it was not possible.
    pub fn overlay(&self, on: bool) {
        if self.overlay.is_checked() != on {
            self.overlay.set_checked(on);
        }
    }
    pub fn texts(&self, t: &I18n) {
        self.open.set_text(t.tx("Abrir DarkHub", "Open DarkHub"));
        self.overlay.set_text(t.tx("Overlay nos jogos", "Overlay in games"));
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
                w.show();
                LINK.store(true, Relaxed);
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            let _ = unsafe { CloseHandle(HANDLE(e as *mut _)) };
        });
    }
    let img = image::load_from_memory(include_bytes!("../../../build/icon.png")).ok()?.resize(32, 32, image::imageops::FilterType::Lanczos3).into_rgba8();
    let menu = Menu::new();
    let (open, overlay, quit_item) = (MenuItem::new("", true, None), CheckMenuItem::new("", true, false, None), MenuItem::new("", true, None));
    menu.append_items(&[&open, &overlay, &quit_item]).ok()?;
    let (quit, over) = (quit_item.id().clone(), overlay.id().clone());
    let c = ctx.clone();
    let shows = open.id().clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
        if e.id == shows {
            w.show();
        }
        if e.id == over {
            OVERLAY.store(true, Relaxed);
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
    let tray = Tray { icon, open, overlay, quit: quit_item };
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

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// What the Task Manager writes when the user turns a program off there.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE: &str = "DarkHub Native";
/// One for each account of the PC: `DarkHub Autostart S-1-5-21-...`. The installer removes the ones that begin like this.
/// The first alpha had a single one, with only these words.
const TASK: &str = "DarkHub Autostart";
fn my_task() -> Option<String> {
    Some(format!("{TASK} {}", dh_core::user::me()?))
}
/// Where Windows keeps a task, in lowercase. Asking the Task Scheduler for the same takes a good part of a second.
fn task(name: &str) -> Option<String> {
    let file = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\Tasks").join(name);
    let b = std::fs::read(file).ok()?;
    Some(String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).to_lowercase())
}
/// The task of the first alpha, when it is of this account. Windows writes who it is by number or by name.
fn old_task() -> Option<String> {
    let var = |n| std::env::var(n).unwrap_or_default();
    let who = [dh_core::user::me()?, format!(r"{}\{}", var("USERDOMAIN"), var("USERNAME"))];
    task(TASK).filter(|x| is_of(x, &who))
}
fn is_of(task: &str, who: &[String]) -> bool {
    who.iter().any(|w| task.contains(&format!("<userid>{}</userid>", w.to_lowercase())))
}
fn is_on(task: &str) -> bool {
    !task.contains("<enabled>false</enabled>")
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
fn in_run_list() -> bool {
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    hkcu.open_subkey(RUN).and_then(|k| k.get_value::<String, _>(VALUE)).is_ok_and(|v| run_line().is_ok_and(|l| l == v))
        && approved(hkcu.open_subkey(APPROVED).and_then(|k| k.get_raw_value(VALUE)).ok().as_ref().map(|v| &*v.bytes))
}
/// The task that opens it as administrator with no question.
fn in_tasks() -> bool {
    [my_task().and_then(|n| task(&n)), old_task()].iter().flatten().any(|x| is_on(x))
}
/// None: DarkHub runs as another account, whose list is not the one of who is at the PC.
pub fn autostart() -> Option<bool> {
    dh_core::user::is_at_desktop().then(|| in_run_list() || in_tasks())
}
/// From the list of the user, where Windows would ask at every start of the PC, to the task that does not ask.
/// The installer and the previous versions write the list.
pub fn move_autostart() {
    std::thread::spawn(|| {
        if may_start_as_admin() && (in_run_list() || old_task().is_some_and(|x| is_on(&x)) || other_copy_in_tasks()) {
            let _ = set_autostart(true); // the page of settings says how it is
        }
    });
}
/// The task is on and opens a copy that is not this one: the program moved to another folder.
fn other_copy_in_tasks() -> bool {
    let (Some(x), Ok(exe)) = (my_task().and_then(|n| task(&n)), std::env::current_exe()) else { return false };
    is_on(&x) && !x.contains(&format!("<command>{}</command>", exe.display().to_string().to_lowercase()))
}
/// Only a program that nobody but administrators can replace may start as administrator with no question.
fn may_start_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    // the folder may come in any case from a shortcut or a link
    let low = |p: &std::path::Path| std::path::PathBuf::from(p.to_string_lossy().to_lowercase());
    dh_core::sys::elevated() && std::env::var_os("ProgramFiles").is_some_and(|p| low(&exe).starts_with(low(p.as_ref())))
}
pub fn set_autostart(on: bool) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let limit = std::time::Duration::from_secs(60);
    let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let run = hkcu.create_subkey(RUN).map_err(e)?.0;
    let name = my_task().ok_or("SID")?;
    let forget = |name: &str| {
        let mut c = schtasks();
        c.args(["/Delete", "/F", "/TN", name]);
        proc::output(c, limit)
    };
    if on && may_start_as_admin() {
        // the defaults of a task would stop it on battery and after three days, and give it a low priority
        let exe = std::env::current_exe().map_err(e)?.display().to_string();
        proc::ps(&format!("$ErrorActionPreference='Stop';$u=[Security.Principal.WindowsIdentity]::GetCurrent().Name;Register-ScheduledTask -Force -TaskName {} -Action (New-ScheduledTaskAction -Execute {} -Argument '--tray') -Trigger (New-ScheduledTaskTrigger -AtLogOn -User $u) -Principal (New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Highest) -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -Priority 4)|Out-Null", proc::ps_quote(&name), proc::ps_quote(&exe)), limit)?;
    } else if task(&name).is_some() {
        forget(&name)?;
    }
    if old_task().is_some() {
        forget(TASK)?;
    }
    if !(on && may_start_as_admin()) {
        if on {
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
        add_line(&crash_log(), &i.to_string());
        old(i);
    }));
}

#[cfg(test)]
mod tests {
    #[test]
    fn whose_task_it_is() {
        let who = ["S-1-5-21-9-8-7-1000".to_string(), r"PC\Ana".into()];
        assert!(super::is_of("<principal><userid>s-1-5-21-9-8-7-1000</userid>", &who) && super::is_of(r"<userid>pc\ana</userid>", &who));
        assert!(!super::is_of(r"<userid>pc\anabel</userid>", &who) && !super::is_of("<userid>s-1-5-21-9-8-7-10001</userid>", &who));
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
    fn the_window_comes_back_all_on_a_screen() {
        let r = |left, top, right, bottom| windows::Win32::Foundation::RECT { left, top, right, bottom };
        let room = r(0, 0, 1920, 1032);
        for (was, is) in [(r(100, 50, 1100, 750), r(100, 50, 1100, 750)), (r(200, 100, 2249, 1330), room), (r(1500, 900, 2500, 1600), r(920, 332, 1920, 1032)), (r(-500, -90, 500, 610), r(0, 0, 1000, 700))] {
            assert_eq!(super::inside(was, room), is);
        }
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
