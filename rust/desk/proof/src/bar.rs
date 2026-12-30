//! Our bar in the place of the one of Windows, and the way back whatever happens to us.
use crate::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;

const HIGH: i32 = 32;
const BAR: PCWSTR = w!("DarkHubDeskBar");
const TRAY: PCWSTR = w!("Shell_TrayWnd");

fn owed() -> PathBuf {
    std::env::temp_dir().join("darkhub-desk-proof-owed.txt")
}
/// The bars of Windows, never ours, which may have the same class.
fn theirs() -> Vec<HWND> {
    let mut l = vec![];
    for class in [TRAY, w!("Shell_SecondaryTrayWnd")] {
        let mut last = None;
        while let Some(h) = find(None, last, class) {
            last = Some(h);
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
            // ours has no children, and the one of Explorer always does
            if pid != std::process::id() && find(Some(h), None, PCWSTR::null()).is_some() {
                l.push(h);
            }
        }
    }
    l
}
fn state() -> u32 {
    let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut d) as u32 }
}
fn set_state(s: u32) {
    let Some(h) = theirs().first().copied() else { return };
    let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: h, lParam: LPARAM(s as isize), ..Default::default() };
    unsafe { SHAppBarMessage(ABM_SETSTATE, &mut d) };
}
fn show(on: bool) {
    for h in theirs() {
        let _ = unsafe { ShowWindow(h, if on { SW_SHOWNA } else { SW_HIDE }) };
    }
}
fn area() -> [i32; 4] {
    let mut r = RECT::default();
    let _ = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut r).cast()), Default::default()) };
    [r.left, r.top, r.right, r.bottom]
}
pub fn check() -> Result<()> {
    let l: Vec<String> = theirs().iter().map(|h| format!("{} visible={}", class_of(*h), unsafe { IsWindowVisible(*h) }.as_bool())).collect();
    say!("check: [{}] state={} area={:?} owed={} ours={:?}", l.join(", "), state(), area(), owed().exists(), find(None, None, BAR).map(|h| {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(h, &mut r) };
        ([r.left, r.top, r.right, r.bottom], unsafe { IsWindowVisible(h) }.as_bool())
    }));
    Ok(())
}
/// What we owe Windows goes back, once. The next start does it too, for when nobody else was alive to.
pub fn restore() -> Result<()> {
    let Ok(was) = std::fs::read_to_string(owed()) else {
        say!("restore: nothing owed");
        return Ok(());
    };
    set_state(was.trim().parse().unwrap_or(ABS_ALWAYSONTOP));
    show(true);
    let _ = std::fs::remove_file(owed());
    say!("restore: given back, state {}", was.trim());
    Ok(())
}
/// Another process: waits for the one with the bar to end, in any way.
pub fn guard(pid: u32) -> Result<()> {
    unsafe {
        let p = OpenProcess(PROCESS_SYNCHRONIZE, false, pid)?;
        WaitForSingleObject(p, INFINITE);
    }
    say!("guard: {pid} ended, owed={}", owed().exists());
    restore()
}

#[derive(Default)]
struct Seen {
    icons: BTreeMap<(u32, u32), String>,
    ever: std::collections::BTreeSet<String>,
    kinds: BTreeMap<usize, u32>,
    refused: u32,
    explorer_again: bool,
}
thread_local!(static SEEN: RefCell<Seen> = RefCell::default());

/// What Shell_NotifyIcon sends: the same layout for programs of 32 and 64 bits.
fn icon_of(b: &[u8]) -> Option<(u32, (u32, u32), String)> {
    let at = |n: usize| Some(u32::from_le_bytes(b.get(n..n + 4)?.try_into().ok()?));
    if at(0)? != 0x3475_3423 {
        return None;
    }
    let (what, owner, id, flags) = (at(4)?, at(12)?, at(16)?, at(20)?);
    let tip: Vec<u16> = b.get(32..32 + 256)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    Some((what, (owner, id), if flags & NIF_TIP.0 != 0 { String::from_utf16_lossy(&tip) } else { String::new() }))
}
unsafe extern "system" fn tray(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_COPYDATA => {
            let c = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
            let b = unsafe { std::slice::from_raw_parts(c.lpData.cast::<u8>(), c.cbData as usize) };
            // Windows hears everything first: its answer is the one the program gets
            let r = theirs().first().map_or(LRESULT(0), |t| unsafe { SendMessageW(*t, m, Some(w), Some(l)) });
            SEEN.with_borrow_mut(|s| {
                *s.kinds.entry(c.dwData).or_default() += 1;
                if c.dwData == 1 && let Some((what, id, tip)) = icon_of(b) {
                    if what == NIM_DELETE.0 {
                        s.icons.remove(&id);
                    } else {
                        let e = s.icons.entry(id).or_default();
                        if !tip.is_empty() {
                            s.ever.insert(tip.clone());
                            *e = tip;
                        }
                    }
                    s.refused += (r.0 == 0) as u32;
                }
            });
            r
        }
        WM_TIMER => {
            // FindWindow gives the first one from the top
            let _ = unsafe { SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
            LRESULT(0)
        }
        _ if m >= WM_USER => theirs().first().map_or(LRESULT(0), |t| unsafe { SendMessageW(*t, m, Some(w), Some(l)) }),
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}

unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) } {
        SEEN.with_borrow_mut(|s| s.explorer_again = true);
    }
    if m == WM_CLOSE {
        unsafe { PostQuitMessage(0) };
        return LRESULT(0);
    }
    if m == WM_PAINT {
        use windows::Win32::Graphics::Gdi::*;
        unsafe {
            let mut p = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut p);
            let ink = CreateSolidBrush(COLORREF(0x0059_31C8));
            FillRect(dc, &p.rcPaint, ink);
            let _ = DeleteObject(ink.into());
            let _ = EndPaint(h, &p);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(h, m, w, l) }
}
fn reserve(h: HWND) -> Result<()> {
    let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: h, uCallbackMessage: WM_USER + 1, uEdge: ABE_TOP, ..Default::default() };
    unsafe {
        // an Explorer that started again may know us only by half
        SHAppBarMessage(ABM_REMOVE, &mut d);
        let new = SHAppBarMessage(ABM_NEW, &mut d);
        d.rc = RECT { left: 0, top: 0, right: GetSystemMetrics(SM_CXSCREEN), bottom: HIGH };
        SHAppBarMessage(ABM_QUERYPOS, &mut d);
        d.rc.bottom = d.rc.top + HIGH;
        SHAppBarMessage(ABM_SETPOS, &mut d);
        say!("bar: registered={new} at {:?}", [d.rc.left, d.rc.top, d.rc.right, d.rc.bottom]);
        SetWindowPos(h, Some(HWND_TOPMOST), d.rc.left, d.rc.top, d.rc.right - d.rc.left, HIGH, SWP_NOACTIVATE | SWP_SHOWWINDOW)
    }
}
fn take() {
    set_state(ABS_AUTOHIDE | ABS_ALWAYSONTOP);
    show(false);
}

pub fn run(secs: f64, with_tray: bool) -> Result<()> {
    say!("windows {} pid {}", build(), std::process::id());
    restore()?;
    check()?;
    let was = state();
    // first the debt on the disk and the guard, only then the change
    std::fs::write(owed(), was.to_string()).map_err(|e| Error::new(E_FAIL, e.to_string()))?;
    use std::os::windows::process::CommandExt;
    let log = std::fs::File::create(std::env::temp_dir().join("darkhub-desk-guard.log")).unwrap();
    let g = std::process::Command::new(std::env::current_exe().unwrap()).args(["guard", &std::process::id().to_string()]).stdout(log).creation_flags(0x0000_0008 | 0x0100_0000).spawn();
    let g = g.or_else(|_| {
        // a job that does not let go of its children
        let log = std::fs::File::create(std::env::temp_dir().join("darkhub-desk-guard.log")).unwrap();
        std::process::Command::new(std::env::current_exe().unwrap()).args(["guard", &std::process::id().to_string()]).stdout(log).creation_flags(0x0000_0008).spawn()
    });
    say!("guard: {:?}", g.map(|c| c.id()));
    let me = window(BAR, WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, WS_POPUP, [0, 0, 10, HIGH], Some(heard))?;
    let from = Instant::now();
    take();
    say!("windows bar hidden after {:?}", from.elapsed());
    if with_tray {
        unsafe {
            let t = window(TRAY, WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP, [0, 0, 0, 0], Some(tray))?;
            ChangeWindowMessageFilterEx(t, WM_COPYDATA, MSGFLT_ALLOW, None)?;
            SetTimer(Some(t), 1, 100, None);
            let _ = SetWindowPos(t, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            say!("tray: a program that looks for the taskbar finds ours={}", find(None, None, TRAY) == Some(t));
        }
    }
    reserve(me)?;
    std::thread::sleep(Duration::from_millis(500));
    check()?;
    if with_tray {
        // programs put their icons again
        unsafe { SendNotifyMessageW(HWND_BROADCAST, RegisterWindowMessageW(w!("TaskbarCreated")), WPARAM(0), LPARAM(0))? };
        pump();
        SEEN.with_borrow_mut(|s| s.explorer_again = false); // it was us
    }
    let (from, mut back, mut again) = (Instant::now(), 0u32, 0u32);
    while from.elapsed().as_secs_f64() < secs && pump() {
        if SEEN.with_borrow_mut(|s| std::mem::take(&mut s.explorer_again)) {
            say!("Explorer started again at {:.1} s", from.elapsed().as_secs_f32());
            std::thread::sleep(Duration::from_millis(500));
            take();
            reserve(me)?;
        }
        if theirs().iter().any(|h| unsafe { IsWindowVisible(*h) }.as_bool()) {
            back += 1;
            take();
        }
        // Windows may forget the place when its own bar is still moving away
        if area()[1] != HIGH && from.elapsed().as_millis() as u32 / 1000 > again {
            again += 1;
            reserve(me)?;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    say!("place asked again {again} times, area now {:?}", area());
    SEEN.with_borrow(|s| say!("tray: {} icons {:?}, messages by kind {:?}, refused by Windows {}", s.icons.len(), s.ever, s.kinds, s.refused));
    say!("windows bar came back by itself {back} times");
    let mut d = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: me, ..Default::default() };
    unsafe { SHAppBarMessage(ABM_REMOVE, &mut d) };
    restore()?;
    check()
}

/// A program like any other, with an icon near the clock.
pub fn icon(secs: f64) -> Result<()> {
    let me = window(w!("DarkHubDeskIcon"), WS_EX_TOOLWINDOW, WS_POPUP, [0, 0, 1, 1], Some(heard))?;
    let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: me, uID: 7, uFlags: NIF_ICON | NIF_TIP | NIF_MESSAGE, uCallbackMessage: WM_USER + 7, hIcon: unsafe { LoadIconW(None, IDI_SHIELD)? }, ..Default::default() };
    for (i, c) in "Prova do Desk".encode_utf16().enumerate() {
        d.szTip[i] = c;
    }
    say!("icon: added={}", unsafe { Shell_NotifyIconW(NIM_ADD, &d) }.as_bool());
    let from = Instant::now();
    while from.elapsed().as_secs_f64() < secs && pump() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let r = unsafe { Shell_NotifyIconGetRect(&NOTIFYICONIDENTIFIER { cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: me, uID: 7, ..Default::default() }) };
    say!("icon: Windows knows where it is={} removed={}", r.is_ok(), unsafe { Shell_NotifyIconW(NIM_DELETE, &d) }.as_bool());
    Ok(())
}

/// Not documented: what makes the taskbar of Windows 10 transparent from outside.
pub fn clear(secs: f64) -> Result<()> {
    #[repr(C)]
    struct Accent([u32; 4]);
    #[repr(C)]
    struct Data(u32, *mut Accent, usize);
    windows::core::link!("user32.dll" "system" fn FindWindowW(c: PCWSTR, t: PCWSTR) -> HWND);
    type Set = unsafe extern "system" fn(HWND, *mut Data) -> BOOL;
    let set: Set = unsafe { std::mem::transmute(windows::Win32::System::LibraryLoader::GetProcAddress(GetModuleHandleW(w!("user32.dll"))?, s!("SetWindowCompositionAttribute")).ok_or_else(|| Error::new(E_FAIL, "no such function"))?) };
    say!("windows {}", build());
    let (from, mut ok) = (Instant::now(), false);
    while from.elapsed().as_secs_f64() < secs {
        for h in theirs() {
            // 2: a colour with transparency; Windows puts its own back when it feels like it
            let mut a = Accent([2, 2, 0x0100_0000, 0]);
            ok = unsafe { set(h, &mut Data(19, &mut a, size_of::<Accent>())) }.as_bool();
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    say!("clear: accepted={ok}");
    for h in theirs() {
        let mut a = Accent([0; 4]);
        unsafe {
            let _ = set(h, &mut Data(19, &mut a, size_of::<Accent>()));
            SendMessageW(h, WM_THEMECHANGED, None, None);
        }
    }
    let _ = unsafe { FindWindowW(TRAY, PCWSTR::null()) };
    Ok(())
}

/// Dresses the window of another program. What this Windows does not have answers with an error.
pub fn dress(title: &str) -> Result<()> {
    let h = unsafe { FindWindowW(None, &HSTRING::from(title))? };
    say!("windows {} window {}", build(), class_of(h));
    use crate::win::Dress::*;
    let here = version()[2];
    for (name, a, v, what) in [("dark title", DWMWA_USE_IMMERSIVE_DARK_MODE, 1u32, DarkTitle), ("corners", DWMWA_WINDOW_CORNER_PREFERENCE, 1, Corners), ("border", DWMWA_BORDER_COLOR, 0x00D6E8F0, Border), ("title", DWMWA_CAPTION_COLOR, 0x000C0E0F, TitleColour), ("title text", DWMWA_TEXT_COLOR, 0x00D6E8F0, TitleColour), ("backdrop", DWMWA_SYSTEMBACKDROP_TYPE, 1, Backdrop)] {
        if here < what.since() {
            say!("{name}: not in this Windows (since {})", what.since());
            continue;
        }
        let r = unsafe { DwmSetWindowAttribute(h, a, (&raw const v).cast(), 4) };
        say!("{name}: {}", r.map_or_else(|e| format!("{:#010x}", e.code().0), |_| "ok".into()));
    }
    Ok(())
}
