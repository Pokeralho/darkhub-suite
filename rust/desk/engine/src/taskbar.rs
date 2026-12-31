//! The bar of Windows, out of the way while ours is there, and back whatever happens: what is owed goes to the disk before
//! anything is hidden, and the guard, the shell, the next start and `give-back` all know how to pay it.
use crate::look::Root;
use crate::{Home, R, win};
use desk_model::files;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Owed {
    /// How the bar was: always there, or hiding by itself.
    state: Option<u32>,
    icons: bool,
}
fn file(home: &Home) -> PathBuf {
    home.dir().join("bar.json")
}

/// The bars of Windows, one for each monitor. Ours has the same class while it takes the icons near the clock.
pub fn theirs() -> Vec<HWND> {
    let mut l = vec![];
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut last = None;
        while let Some(h) = win::find(None, last, class) {
            last = Some(h);
            // the one of Explorer always has pieces inside
            if win::find(Some(h), None, PCWSTR::null()).is_some() {
                l.push(h);
            }
        }
    }
    l
}
fn data() -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() }
}
/// The guard is gone and the bar is being given back by another thread: nothing hides it any more.
pub static LEAVING: AtomicBool = AtomicBool::new(false);
/// Our window that listens in front of the bar of Windows (`shell::tray`), while it is there.
pub static EAR: AtomicIsize = AtomicIsize::new(0);
/// Held while something is asked of the bar of Windows.
pub static ASKING: Mutex<()> = Mutex::new(());
/// Held from reading what is owed to writing it down: another thread in between would write as the way of the person what is
/// ours already.
static OWING: Mutex<()> = Mutex::new(());
/// The bar was taken by this program, with how it was written down, and not given back yet: only then it is hidden.
static HELD: AtomicBool = AtomicBool::new(false);
/// Asks the bar of Windows for something. The request goes to the first window with that name and carries memory that only
/// the owner of that window can read: ours steps back for a moment.
pub fn ask(what: u32, d: &mut APPBARDATA) -> usize {
    let _one = ASKING.lock();
    let ear = Some(EAR.load(Relaxed)).filter(|h| *h != 0).map(|h| HWND(h as _));
    let put = |after| {
        if let Some(h) = ear {
            let _ = unsafe { SetWindowPos(h, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING) };
        }
    };
    put(HWND_BOTTOM);
    let r = unsafe { SHAppBarMessage(what, d) };
    put(HWND_TOPMOST);
    r
}
fn state() -> u32 {
    ask(ABM_GETSTATE, &mut data()) as u32
}
fn set_state(s: u32) {
    if let Some(h) = theirs().first() {
        ask(ABM_SETSTATE, &mut APPBARDATA { hWnd: *h, lParam: LPARAM(s as isize), ..data() });
    }
}
/// Hides it, and gives its place to the windows. Asked again each time Windows shows it.
pub fn take(home: &Home) -> R<()> {
    // before Explorer there is nobody to ask how it was
    if LEAVING.load(Relaxed) || theirs().is_empty() {
        return Ok(());
    }
    let _one = OWING.lock();
    let mut o: Owed = files::load(&file(home)).unwrap_or_default();
    if o.state.is_none() {
        o.state = Some(state());
        files::save(&file(home), &o)?;
    }
    if state() & ABS_AUTOHIDE == 0 {
        set_state(ABS_AUTOHIDE | ABS_ALWAYSONTOP);
    }
    HELD.store(true, Relaxed);
    out_of_sight();
    Ok(())
}
pub fn hide() {
    let _one = OWING.lock(); // never in the middle of giving it back
    if HELD.load(Relaxed) {
        out_of_sight();
    }
}
fn out_of_sight() {
    for h in theirs() {
        if LEAVING.load(Relaxed) {
            return;
        }
        veil(h, true);
        if unsafe { IsWindowVisible(h) }.as_bool() {
            let _ = unsafe { ShowWindow(h, SW_HIDE) };
        }
    }
}
/// Explorer shows its bar again on many occasions (Alt+Tab, a capture of the screen, the end of a full screen), and between
/// that and hiding it there is always a picture: transparent, nobody sees it in that picture.
fn veil(h: HWND, on: bool) {
    unsafe {
        let (ex, layered) = (GetWindowLongPtrW(h, GWL_EXSTYLE), WS_EX_LAYERED.0 as isize);
        if on && ex & layered == 0 {
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex | layered);
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA);
        } else if !on && ex & layered != 0 {
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
            SetWindowLongPtrW(h, GWL_EXSTYLE, ex & !layered);
        }
    }
}
fn icons() -> Option<HWND> {
    /// Asked every second: found once for each Explorer.
    static LAST: AtomicIsize = AtomicIsize::new(0);
    let last = HWND(LAST.load(Relaxed) as _);
    if !last.is_invalid() && win::class_of(last) == "SysListView32" {
        return Some(last);
    }
    let h = find_icons();
    LAST.store(h.map_or(0, |h| h.0 as isize), Relaxed);
    h
}
fn find_icons() -> Option<HWND> {
    let mut top = None;
    while let Some(h) = win::find(None, top, PCWSTR::null()) {
        top = Some(h);
        if let Some(v) = win::find(Some(h), None, w!("SHELLDLL_DefView")) {
            return win::find(Some(v), None, w!("SysListView32"));
        }
    }
    None
}
pub fn icons_seen() -> bool {
    icons().is_some_and(|h| unsafe { IsWindowVisible(h) }.as_bool())
}
/// How wide the columns of icons are, in pixels, when they are seen.
pub fn icons_wide(tall: i32) -> i32 {
    const LVM_GETITEMCOUNT: u32 = 0x1004;
    const LVM_GETITEMSPACING: u32 = 0x1033;
    let Some(h) = icons().filter(|h| unsafe { IsWindowVisible(*h) }.as_bool()) else { return 0 };
    let ask = |m| {
        let mut r = 0;
        unsafe { SendMessageTimeoutW(h, m, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 200, Some(&mut r)) };
        r as i32
    };
    let (n, s) = (ask(LVM_GETITEMCOUNT), ask(LVM_GETITEMSPACING));
    let (w, h) = (s & 0xFFFF, s >> 16);
    if n < 1 || h < 1 { 0 } else { (n + (tall / h).max(1) - 1) / (tall / h).max(1) * w }
}
/// The icons of the desktop, only out of sight: the setting of Windows stays as it is.
pub fn hide_icons(home: &Home) -> R<()> {
    let Some(h) = icons().filter(|h| unsafe { IsWindowVisible(*h) }.as_bool()) else { return Ok(()) };
    let _one = OWING.lock();
    let mut o: Owed = files::load(&file(home)).unwrap_or_default();
    if !o.icons {
        o.icons = true;
        files::save(&file(home), &o)?;
    }
    let _ = unsafe { ShowWindow(h, SW_HIDE) };
    Ok(())
}
pub fn show_icons(home: &Home) {
    let _one = OWING.lock();
    let mut o: Owed = files::load(&file(home)).unwrap_or_default();
    if std::mem::take(&mut o.icons) {
        if let Some(h) = icons() {
            let _ = unsafe { ShowWindow(h, SW_SHOWNA) };
        }
        let _ = if o == Owed::default() { std::fs::remove_file(file(home)) } else { files::save(&file(home), &o) };
    }
}
/// Explorer writes down that the bar hides by itself when we ask for it, but not that it stopped: without this the bar of the
/// person would hide by itself from the next start of Windows on.
fn settle(root: &Root, state: u32) {
    const EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\";
    let hides = state & ABS_AUTOHIDE != 0;
    let fix = |key: &str, name: &str| {
        if let Some((kind, mut b)) = root.get(key, name) && b.len() > 8 && (b[8] & 1 != 0) != hides {
            b[8] = b[8] & !1 | u8::from(hides);
            let _ = root.set(key, name, Some(&(kind, b)));
        }
    };
    fix(&format!("{EXPLORER}StuckRects3"), "Settings");
    let others = format!("{EXPLORER}MMStuckRects3");
    for name in root.names(&others) {
        fix(&others, &name);
    }
}
pub fn owes(home: &Home) -> bool {
    file(home).exists()
}
/// Until Explorer has its bar.
pub fn wait(max: Duration) -> bool {
    until(max, || !theirs().is_empty())
}
/// Waits, and still answers who asks a window of this thread if it is alive: the guard ends a shell that does not. What was
/// posted stays in the line for later.
fn until(max: Duration, there: impl Fn() -> bool) -> bool {
    let from = Instant::now();
    while !there() {
        if from.elapsed() > max {
            return false;
        }
        unsafe {
            MsgWaitForMultipleObjectsEx(None, 8, QS_SENDMESSAGE, MWMO_INPUTAVAILABLE);
            let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
        }
    }
    true
}
/// Everything of the above, as it was. When Windows itself is ending and we come back with it, the bar stays out of the
/// way: Explorer remembers that, and the next start does not show it. What is owed stays written down.
pub fn give(home: &Home) {
    if unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0 && home.config().startup {
        return;
    }
    show_icons(home);
    give_bar(home);
}
pub fn give_bar(home: &Home) {
    let _one = OWING.lock();
    HELD.store(false, Relaxed);
    let Some(s) = files::load::<Owed>(&file(home)).and_then(|o| o.state) else { return };
    set_state(s);
    for h in theirs() {
        veil(h, false);
        let _ = unsafe { ShowWindow(h, SW_SHOWNA) };
    }
    // Explorer may be starting again right now: then its bar comes by itself, and only how it was is missing
    if !theirs().is_empty() && state() == s {
        settle(&Root(String::new()), s);
        let o = Owed { state: None, ..files::load(&file(home)).unwrap_or_default() };
        let _ = if o == Owed::default() { std::fs::remove_file(file(home)) } else { files::save(&file(home), &o) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// At the start of Windows Explorer may take more than a minute, and three falls in a minute leave the PC without our bar.
    #[test]
    fn who_waits_for_explorer_still_answers_the_guard() {
        static GO: AtomicBool = AtomicBool::new(false);
        static POSTED: AtomicBool = AtomicBool::new(false);
        unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if m == WM_APP + 1 {
                POSTED.store(true, Relaxed);
            }
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || {
            let h = win::window(w!("DarkHubTestWait"), WS_EX_TOOLWINDOW, WS_POPUP, [0; 4], Some(heard)).unwrap();
            tx.send(h.0 as isize).unwrap();
            let came = until(Duration::from_secs(20), || GO.load(Relaxed));
            // what was posted in the meantime was not lost nor heard too early
            let early = POSTED.load(Relaxed);
            let mut m = MSG::default();
            let kept = unsafe { PeekMessageW(&mut m, Some(h), WM_APP + 1, WM_APP + 1, PM_REMOVE) }.as_bool();
            unsafe { DestroyWindow(h) }.unwrap();
            (came, early, kept)
        });
        let h = HWND(rx.recv().unwrap() as _);
        std::thread::sleep(Duration::from_millis(60));
        unsafe { PostMessageW(Some(h), WM_APP + 1, WPARAM(0), LPARAM(0)) }.unwrap();
        // as the guard asks
        let said = (0..5).filter(|_| unsafe { SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None) }.0 != 0).count();
        GO.store(true, Relaxed);
        assert_eq!((said, t.join().unwrap()), (5, (true, false, true)));
        assert!(!until(Duration::from_millis(30), || false));
    }
    #[test]
    #[ignore = "writes the registry: only in the VM"]
    fn vm_what_explorer_wrote_down_follows_what_was_given_back() {
        crate::win::only_in_vm();
        let base = format!(r"Software\DarkHubNativeTest{}bar", std::process::id());
        let root = Root(format!(r"{base}\"));
        let (one, all) = (r"Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3", r"Software\Microsoft\Windows\CurrentVersion\Explorer\MMStuckRects3");
        let v = |b: u8| (3, vec![48, 0, 0, 0, 254, 255, 255, 255, b, 0, 0, 0, 3]);
        root.set(one, "Settings", Some(&v(3))).unwrap();
        root.set(all, "SCREEN1", Some(&v(3))).unwrap();
        root.set(all, "SCREEN2", Some(&(3, vec![1]))).unwrap();
        settle(&root, 0);
        assert_eq!((root.get(one, "Settings"), root.get(all, "SCREEN1"), root.get(all, "SCREEN2")), (Some(v(2)), Some(v(2)), Some((3, vec![1]))));
        settle(&root, ABS_AUTOHIDE);
        assert_eq!(root.get(one, "Settings"), Some(v(3)));
        winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).delete_subkey_all(base).unwrap();
    }
}
