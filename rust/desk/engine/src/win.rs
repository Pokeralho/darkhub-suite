//! Windows of Windows: the monitors, the place behind the icons, who covers what, and how the PC is.
use crate::R;
use desk_model::rules::{self, Behind, Cover, Rect, Seen, Shape};
use std::collections::HashMap;
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// What is put in it ends when the last one who holds it does.
pub fn group() -> R<HANDLE> {
    unsafe {
        let j = CreateJobObjectW(None, None)?;
        let mut i = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        i.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(j, JobObjectExtendedLimitInformation, (&raw const i).cast(), size_of_val(&i) as u32)?;
        Ok(j)
    }
}
pub fn build() -> u32 {
    // the version Windows tells everybody is the one of the manifest; this one is of the system itself
    windows::core::link!("ntdll.dll" "system" fn RtlGetVersion(v: *mut OSVERSIONINFOW) -> i32);
    let mut v = OSVERSIONINFOW { dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
    unsafe { RtlGetVersion(&mut v) };
    v.dwBuildNumber
}
pub fn class_of(h: HWND) -> String {
    let mut b = [0; 128];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}
pub fn find(parent: Option<HWND>, after: Option<HWND>, class: PCWSTR) -> Option<HWND> {
    unsafe { FindWindowExW(parent, after, class, None) }.ok().filter(|h| !h.is_invalid())
}
/// Registers the class and creates a window of it.
pub fn window(class: PCWSTR, ex: WINDOW_EX_STYLE, style: WINDOW_STYLE, [x, y, w, h]: [i32; 4], heard: WNDPROC) -> R<HWND> {
    unsafe {
        let me = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: heard, hInstance: me.into(), lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
        Ok(CreateWindowExW(ex, class, w!("DarkHub Desk"), style, x, y, w, h, None, None, Some(me.into()), None)?)
    }
}
/// Hears the messages that are waiting. False: the program was asked to end.
pub fn pump() -> bool {
    let mut m = MSG::default();
    while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
        if m.message == WM_QUIT {
            return false;
        }
        unsafe {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub at: Rect,
    /// Without the taskbar.
    pub work: Rect,
    pub main: bool,
    /// The same one each time it is plugged in the same place. 0: Windows did not say.
    pub id: u64,
}
impl Monitor {
    /// As `Place` and the sections write it.
    pub fn name(&self) -> String {
        if self.id == 0 { String::new() } else { format!("{:016x}", self.id) }
    }
    pub fn size(&self) -> [u32; 2] {
        [(self.at[2] - self.at[0]).max(1) as u32, (self.at[3] - self.at[1]).max(1) as u32]
    }
}
fn rect(r: RECT) -> Rect {
    [r.left, r.top, r.right, r.bottom]
}
/// From the path that Windows gives to what is plugged there: the model and the connector. Asked once for each: this is looked
/// at every second, and another monitor in the same place has another handle.
fn id_of(h: HMONITOR, device: &[u16; 32]) -> u64 {
    thread_local!(static KNOWN: std::cell::RefCell<Vec<(isize, u64)>> = const { std::cell::RefCell::new(vec![]) });
    KNOWN.with_borrow_mut(|l| {
        if let Some(x) = l.iter().find(|x| x.0 == h.0 as isize) {
            return x.1;
        }
        let mut d = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        // 1: the path of the device, and not its name in the registry
        let id = if unsafe { EnumDisplayDevicesW(PCWSTR(device.as_ptr()), 0, &mut d, 1) }.as_bool() {
            let of = d.DeviceID.iter().take_while(|c| **c != 0);
            // FNV-1a: the same number in every version
            of.fold(0xcbf2_9ce4_8422_2325, |n: u64, c| (n ^ u64::from(*c)).wrapping_mul(0x0100_0000_01b3)).max(1)
        } else {
            0
        };
        if l.len() > 32 {
            l.clear();
        }
        l.push((h.0 as isize, id));
        id
    })
}
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        let mut x = MONITORINFOEXW::default();
        x.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(h, (&raw mut x).cast()) }.as_bool() {
            let i = x.monitorInfo;
            unsafe { (*(l.0 as *mut Vec<Monitor>)).push(Monitor { at: rect(i.rcMonitor), work: rect(i.rcWork), main: i.dwFlags & MONITORINFOF_PRIMARY != 0, id: id_of(h, &x.szDevice) }) };
        }
        true.into()
    }
    let mut all: Vec<Monitor> = vec![];
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut all as isize)) };
    all
}

/// Where the desktop keeps a place for a picture.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub parent: HWND,
    /// The icons, when they are in the same parent: the picture goes right under them.
    icons: Option<HWND>,
    /// What Windows paints its own picture in.
    worker: Option<HWND>,
    /// Only the new desktop asks for it. A layered child needs a manifest of Windows 8 or later, and costs one more copy.
    pub layered: bool,
}
pub fn place() -> R<Place> {
    let desk = find(None, None, w!("Progman")).ok_or("no desktop")?;
    unsafe { SendMessageTimeoutW(desk, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, None) };
    // it is ready at once, or a moment later
    let mut last = Err("no known place behind the icons".into());
    for _ in 0..25 {
        last = place_in(desk);
        if last.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    last
}
fn place_in(desk: HWND) -> R<Place> {
    let raised = unsafe { GetWindowLongPtrW(desk, GWL_EXSTYLE) } as u32 & WS_EX_NOREDIRECTIONBITMAP.0 != 0;
    let icons = find(Some(desk), None, w!("SHELLDLL_DefView"));
    // the classic one: icons in a window of their own, and the next WorkerW after it is behind them
    let (mut top, mut after) = (None, None);
    while let Some(h) = find(None, top, PCWSTR::null()) {
        top = Some(h);
        if find(Some(h), None, w!("SHELLDLL_DefView")).is_some() {
            after = find(None, Some(h), w!("WorkerW"));
            break;
        }
    }
    match rules::behind(Shape { raised, icons_in_desk: icons.is_some(), worker_after_icons: after.is_some() }) {
        Behind::UnderIcons => Ok(Place { parent: desk, icons, worker: find(Some(desk), None, w!("WorkerW")), layered: true }),
        Behind::InWorker => Ok(Place { parent: after.expect("the rule asks for it"), icons: None, worker: None, layered: false }),
        Behind::Still => Err("no known place behind the icons".into()),
    }
}
impl Place {
    /// To another monitor of the same size, or to the new place of its own.
    pub fn carry(&self, me: HWND, m: &Monitor) {
        let mut p = [POINT { x: m.at[0], y: m.at[1] }];
        unsafe {
            MapWindowPoints(None, Some(self.parent), &mut p);
            let _ = SetWindowPos(me, None, p[0].x, p[0].y, 0, 0, SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER);
        }
    }
    /// A window over one monitor, behind the icons, that no click and no key reaches.
    pub fn put(&self, m: &Monitor) -> R<HWND> {
        unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if m == WM_ERASEBKGND { LRESULT(1) } else { unsafe { DefWindowProcW(h, m, w, l) } }
        }
        let [w, h] = m.size().map(|x| x as i32);
        let layered = if self.layered { WS_EX_LAYERED } else { Default::default() };
        let me = window(w!("DarkHubDeskScene"), layered | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, WS_POPUP, [m.at[0], m.at[1], w, h], Some(heard))?;
        unsafe {
            if self.layered {
                SetLayeredWindowAttributes(me, COLORREF(0), 255, LWA_ALPHA)?;
            }
            SetWindowLongPtrW(me, GWL_STYLE, (WS_CHILD.0 | WS_CLIPSIBLINGS.0) as isize);
            SetParent(me, Some(self.parent))?;
            // the desktop of all the monitors may begin at a negative place
            let mut p = [POINT { x: m.at[0], y: m.at[1] }];
            MapWindowPoints(None, Some(self.parent), &mut p);
            SetWindowPos(me, self.icons, p[0].x, p[0].y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
        }
        self.uncover(me);
        Ok(me)
    }
    /// The picture of Windows goes under all of ours, one for each monitor, and not only under the last one.
    fn uncover(&self, me: HWND) -> bool {
        let Some(w) = self.worker.filter(|w| above(*w, me)) else { return true };
        let _ = unsafe { SetWindowPos(w, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE) };
        !above(w, me)
    }
    /// Is the window still where it was put? The desktop may be made again, and then nobody sees it.
    pub fn holds(&self, me: HWND) -> bool {
        let there = unsafe { IsWindow(Some(me)).as_bool() && IsWindowVisible(me).as_bool() && GetAncestor(me, GA_PARENT) == self.parent && self.icons.is_none_or(|i| IsWindow(Some(i)).as_bool()) };
        // Windows puts its own picture in front when that picture changes
        there && self.uncover(me)
    }
    /// The old picture is in the WorkerW of the classic desktop, and nobody else tells it to paint again.
    pub fn left(&self) {
        if !self.layered {
            let _ = unsafe { RedrawWindow(Some(self.parent), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN) };
        }
    }
}

/// Is `a` over `b`, among windows of the same parent?
pub fn above(a: HWND, b: HWND) -> bool {
    let next = |h| unsafe { GetWindow(h, GW_HWNDPREV) }.ok().filter(|h| !h.is_invalid());
    std::iter::successors(next(b), |h| next(*h)).any(|h| h == a)
}

/// The window of the desktop with its icons.
pub fn desk() -> Option<HWND> {
    let next = |class, h: Option<HWND>| find(None, h, class);
    let first = next(w!("Progman"), None).filter(|h| find(Some(*h), None, w!("SHELLDLL_DefView")).is_some());
    first.or_else(|| std::iter::successors(next(w!("WorkerW"), None), |h| next(w!("WorkerW"), Some(*h))).find(|h| is_desktop(*h))).or_else(|| next(w!("Progman"), None))
}
/// Are there windows behind the desktop? Only with Win+D: its place is at the end of all.
pub fn raised(desk: HWND) -> bool {
    let next = |h| unsafe { GetWindow(h, GW_HWNDNEXT) }.ok().filter(|h| !h.is_invalid());
    std::iter::successors(next(desk), |h| next(*h)).any(|h| {
        let mut r = RECT::default();
        unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && GetWindowRect(h, &mut r).is_ok() && r.right - r.left >= 48 && r.bottom - r.top >= 48 && !is_desktop(h) && !["WorkerW", "Progman"].contains(&class_of(h).as_str()) }
    })
}
/// Is a window that the person can see behind this one, which belongs to the desktop? Windows that change places for nothing make
/// Windows tell the program under the mouse that the mouse moved, and the pointer that hid while typing comes back.
pub fn buried(h: HWND, skip: &[HWND]) -> bool {
    let next = |h| unsafe { GetWindow(h, GW_HWNDNEXT) }.ok().filter(|h| !h.is_invalid());
    std::iter::successors(next(h), |h| next(*h)).take_while(|h| !is_desktop(*h)).any(|h| {
        let mut r = RECT::default();
        !skip.contains(&h) && unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && GetWindowRect(h, &mut r).is_ok() } && r.right - r.left >= 48 && r.bottom - r.top >= 48
    })
}
/// The window right in front of it, when that is not one of those always in front.
pub fn over_it(h: HWND) -> Option<HWND> {
    unsafe { GetWindow(h, GW_HWNDPREV) }.ok().filter(|p| !p.is_invalid() && unsafe { GetWindowLongPtrW(*p, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 == 0)
}
/// Is it the desktop itself, with its icons? With Win+D it comes in front of the windows, and those that cannot be minimized
/// (many games) stay as they were behind it.
pub fn is_desktop(h: HWND) -> bool {
    match class_of(h).as_str() {
        "Progman" => true,
        "WorkerW" => find(Some(h), None, w!("SHELLDLL_DefView")).is_some(),
        _ => false,
    }
}
/// The windows between the person and the desktop, from the front to the back.
fn over() -> Vec<(Seen, HWND)> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return true.into();
            }
            let mut r = RECT::default();
            // asked before anything that costs more
            if GetWindowRect(h, &mut r).is_err() || r.right - r.left < 48 || r.bottom - r.top < 48 {
                return true.into();
            }
            let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
            // what lets clicks pass is a layer over the screen, not a window
            if ex.contains(WS_EX_TRANSPARENT) {
                return true.into();
            }
            if is_desktop(h) {
                return false.into();
            }
            if !cloaked(h) && !["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow", "DarkHubDeskPane"].contains(&class_of(h).as_str()) {
                let mut of = 0;
                GetWindowThreadProcessId(h, Some(&mut of));
                let loose = (ex & (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE)).0 != 0 && h != GetForegroundWindow();
                (*(l.0 as *mut Vec<(Seen, HWND)>)).push((Seen { at: rect(r), of, loose }, h));
            }
        }
        true.into()
    }
    let mut all: Vec<(Seen, HWND)> = vec![];
    // stopping at the desktop is told as an error
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
    all
}
/// No window of a program is in front of the desktop; menus and layers do not count.
pub fn clear() -> bool {
    !over().iter().any(|(s, h)| !s.loose && class_of(*h) != "#32768")
}
/// There, but not seen: in another desktop, or asleep.
pub fn cloaked(h: HWND) -> bool {
    let mut c = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut c).cast(), 4) };
    c != 0
}
/// A layer that Windows or a program puts over everything for a moment: Alt+Tab, Win+Tab, the capture of the screen. What is
/// under it stays as it is, or the bars would leave and come back each time. `whole`: it has a whole monitor.
pub fn passing(h: HWND, whole: bool) -> bool {
    let class = class_of(h);
    rules::switching(&class) || whole && unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0 && rules::passing(&class, &program(h).unwrap_or_default())
}
/// Who covers each monitor, and the window that has all of it.
pub fn holders(monitors: &[Monitor]) -> Vec<(Cover, Option<HWND>)> {
    let mut t = over();
    t.retain(|(_, h)| !passing(*h, fills(*h, monitors.iter().copied())));
    let l: Vec<Seen> = t.iter().map(|x| x.0).collect();
    monitors.iter().map(|m| rules::cover(m.at, m.work, &l)).map(|(c, n)| (c, n.map(|n| t[n].1))).collect()
}
pub fn covers(monitors: &[Monitor]) -> Vec<Cover> {
    holders(monitors).into_iter().map(|x| x.0).collect()
}
/// Does this window have a whole monitor?
pub fn fills(h: HWND, monitors: impl IntoIterator<Item = Monitor>) -> bool {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r) }.is_ok() && monitors.into_iter().any(|m| rules::cover(m.at, m.at, &[Seen { at: rect(r), ..Default::default() }]).0 == Cover::Full)
}
pub fn program(h: HWND) -> Option<String> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    program_of(pid)
}
/// Is this process still there?
pub fn alive(pid: u32) -> bool {
    program_of(pid).is_some()
}
pub fn program_of(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut b, mut n) = ([0u16; 1024], 1024);
        let r = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        r.ok()?;
        Some(String::from_utf16_lossy(&b[..n as usize]))
    }
}

/// The program in front has the screen only for itself: it says so to Windows.
pub fn exclusive() -> bool {
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}
/// Finds out whether a game is on a monitor. It only looks at windows: no game is opened, read or touched.
#[derive(Default)]
pub struct Games(HashMap<String, (bool, Instant)>);
impl Games {
    pub fn playing(&mut self, monitors: &[Monitor]) -> bool {
        // a game that owns the whole screen says so to Windows itself, and only while it is in front
        if !is_desktop(unsafe { GetForegroundWindow() }) && exclusive() {
            return true;
        }
        holders(monitors).into_iter().filter_map(|x| x.1).filter_map(program).any(|exe| {
            if self.0.len() > 500 {
                self.0.clear();
            }
            // Windows writes a new game down some time after it opened: a no is asked again
            if let Some((is, at)) = self.0.get(&exe) && (*is || at.elapsed().as_secs() < 30) {
                return *is;
            }
            let is = !rules::never_a_game(&exe) && (rules::in_game_folder(&exe) || known_to_windows(&exe));
            self.0.insert(exe, (is, Instant::now()));
            is
        })
    }
}
/// The list that the Game Bar keeps of the games it saw on this PC.
fn known_to_windows(exe: &str) -> bool {
    let Ok(k) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey(r"System\GameConfigStore\Children") else { return false };
    k.enum_keys().flatten().any(|n| k.open_subkey(n).and_then(|g| g.get_value::<String, _>("MatchedExeFullPath")).is_ok_and(|p| p.eq_ignore_ascii_case(exe)))
}

pub fn on_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.ACLineStatus == 0
}
pub fn high_contrast() -> bool {
    let mut h = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, h.cbSize, Some((&raw mut h).cast()), Default::default()) }.is_ok() && h.dwFlags.contains(HCF_HIGHCONTRASTON)
}
pub fn remote() -> bool {
    unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
}
pub fn no_animations() -> bool {
    let mut on = BOOL(1);
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), Default::default()) }.is_ok() && !on.as_bool()
}
/// The same as `dh_core::sys::only_in_vm`, which is not known here.
#[cfg(test)]
pub fn only_in_vm() {
    assert!(std::path::Path::new(r"C:\dh\vm-ok").exists(), "this test changes Windows and only runs in the test VM");
}
/// 0..12, with minutes, as the shader wants it.
pub fn hour() -> f32 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    f32::from(t.wHour % 12) + f32::from(t.wMinute) / 60.0 + f32::from(t.wSecond) / 3600.0
}
/// Slower and cooler cores for this program, or the ones Windows would choose.
pub fn light(on: bool) {
    let s = PROCESS_POWER_THROTTLING_STATE { Version: 1, ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED, StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 } };
    let _ = unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw const s).cast(), size_of_val(&s) as u32) };
}
/// What is in memory only because it was needed once goes back to Windows, until it is needed again.
pub fn trim() {
    let _ = unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
}
/// Since when nobody touches the mouse or the keyboard.
pub fn idle() -> std::time::Duration {
    let mut l = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetLastInputInfo(&mut l) };
    std::time::Duration::from_millis(u64::from(unsafe { windows::Win32::System::SystemInformation::GetTickCount() }.wrapping_sub(l.dwTime)))
}
/// Processor time of this program so far, in seconds, and memory only of it, in MB.
pub fn used() -> (f64, f64) {
    use windows::Win32::System::ProcessStatus::*;
    let (mut a, mut b, mut k, mut u) = Default::default();
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of_val(&m) as u32;
    unsafe {
        let _ = GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u);
        let _ = GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut m).cast::<PROCESS_MEMORY_COUNTERS>(), size);
    }
    let s = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32 | u64::from(f.dwLowDateTime)) as f64 / 1e7;
    (s(k) + s(u), m.PrivateUsage as f64 / 1048576.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Two monitors, in a desktop of windows that are never shown.
    #[test]
    fn no_monitor_is_left_under_the_picture_of_windows() {
        unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let make = |c| window(c, Default::default(), WS_POPUP, [0, 0, 100, 100], Some(heard)).unwrap();
        let (desk, icons, worker) = (make(w!("DeskTestDesk")), make(w!("DeskTestIcons")), make(w!("DeskTestWorker")));
        for h in [worker, icons] {
            unsafe {
                SetWindowLongPtrW(h, GWL_STYLE, WS_CHILD.0 as isize);
                SetParent(h, Some(desk)).unwrap();
                SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE).unwrap();
            }
        }
        let p = Place { parent: desk, icons: Some(icons), worker: Some(worker), layered: true };
        let m = |x| Monitor { at: [x, 0, x + 50, 50], work: [x, 0, x + 50, 50], main: x == 0, id: 0 };
        let all = [p.put(&m(0)).unwrap(), p.put(&m(50)).unwrap(), p.put(&m(100)).unwrap()];
        assert!(all.iter().all(|h| above(icons, *h) && !above(worker, *h)));
        // Windows changed its picture
        unsafe { SetWindowPos(worker, Some(icons), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE).unwrap() };
        assert!(all.iter().all(|h| above(worker, *h)) && all.iter().all(|h| p.uncover(*h)) && all.iter().all(|h| !above(worker, *h) && above(icons, *h)));
        unsafe { DestroyWindow(desk).unwrap() };
    }
}
