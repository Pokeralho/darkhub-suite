//! The Windows key, for our menu and our explorer. DarkHub includes this file too (`crates/desk/src/keys.rs`): with a window of an
//! administrator in front, Windows only lets another administrator hear the keys.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What we press ourselves carries this, and is not taken for the person.
pub const OURS: usize = 0xDA2C;
/// Run, the clipboard, the desktop, the settings and the menu of the system. A game may tell Windows to keep its shortcuts quiet while it
/// is in front: with the whole screen taken, these are pressed again once it is not (`apps::press`).
const PANELS: &[u8] = b"RVDIX";
/// Which of the ones in `on` this key is.
fn whose(key: u32) -> Option<usize> {
    if key == u32::from(b'E') { Some(1) } else { PANELS.iter().any(|p| u32::from(*p) == key).then_some(2) }
}
/// The Windows key pressed alone opens our menu. Windows opens its own only when no other key was pressed in between: right
/// before its end goes one that does not exist. With E it opens our explorer (`folders`). No key is written down or looked at
/// beyond these. `on`: the menu, the explorer, and `PANELS`. `mine`: asked at the key, whether it is for who asks here. `tell` comes
/// with 0 for the menu, 1 for the explorer and the key itself for a panel, and must return at once.
pub fn watch(on: [Arc<AtomicBool>; 3], mine: fn() -> bool, tell: impl Fn(usize) + Send + 'static) {
    use std::cell::Cell;
    type On = ([Arc<AtomicBool>; 3], fn() -> bool, Box<dyn Fn(usize)>);
    thread_local! {
        static HELD: Cell<bool> = const { Cell::new(false) };
        static ALONE: Cell<bool> = const { Cell::new(false) };
        static TAKEN: Cell<u32> = const { Cell::new(0) };
        static ON: std::cell::OnceCell<On> = const { std::cell::OnceCell::new() };
        static SINCE: Cell<u32> = const { Cell::new(0) };
    }
    unsafe extern "system" fn heard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
        if code >= 0 {
            let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
            let on = |n: usize| ON.with(|o| o.get().is_some_and(|o| o.0[n].load(Relaxed) && o.1()));
            let tell = |what| ON.with(|o| _ = o.get().map(|o| o.2(what)));
            if k.dwExtraInfo != OURS {
                let up = w.0 as u32 == WM_KEYUP || w.0 as u32 == WM_SYSKEYUP;
                if [u32::from(VK_LWIN.0), u32::from(VK_RWIN.0)].contains(&k.vkCode) {
                    if up {
                        if HELD.replace(false) && ALONE.get() && on(0) && send(Some(VIRTUAL_KEY(k.vkCode as u16))) {
                            tell(0);
                            return LRESULT(1); // ours takes the place of this one
                        }
                    } else if !HELD.replace(true) || k.time.wrapping_sub(SINCE.replace(k.time)) > 1200 {
                        SINCE.set(k.time);
                        // held keys repeat; one after a long time is a new one, whose end the lock screen kept
                        // with Ctrl, Alt or Shift it is a shortcut of something else
                        ALONE.set([VK_CONTROL, VK_MENU, VK_SHIFT].iter().all(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } >= 0));
                    }
                } else if TAKEN.get() == k.vkCode || !up && HELD.get() && ALONE.get() && whose(k.vkCode).is_some_and(on) && send(None) {
                    // the key that does not exist went in its place: to Windows, its own was not pressed alone
                    ALONE.set(false);
                    if TAKEN.replace(if up { 0 } else { k.vkCode }) != k.vkCode && !up {
                        tell(if whose(k.vkCode) == Some(1) { 1 } else { k.vkCode as usize }); // once, however long it is held
                    }
                    return LRESULT(1);
                } else if !up {
                    ALONE.set(false);
                }
            }
        }
        unsafe { CallNextHookEx(None, code, w, l) }
    }
    /// The key that does not exist, and the end of the Windows key: in this order, whatever comes after. False: not sent.
    fn send(win: Option<VIRTUAL_KEY>) -> bool {
        let one = |k, up: bool, wide: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwExtraInfo: OURS, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() } | if wide { KEYEVENTF_EXTENDEDKEY } else { Default::default() }, ..Default::default() } } };
        let none = VIRTUAL_KEY(0xE8);
        let mut all = vec![one(none, false, false), one(none, true, false)];
        all.extend(win.map(|w| one(w, true, true)));
        unsafe { SendInput(&all, size_of::<INPUT>() as i32) == all.len() as u32 }
    }
    std::thread::spawn(move || unsafe {
        // every key of the PC waits for the answer
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        ON.with(|o| _ = o.set((on.clone(), mine, Box::new(tell))));
        let on = || on.iter().any(|o| o.load(Relaxed));
        loop {
            if !on() {
                std::thread::sleep(Duration::from_millis(300));
                continue;
            }
            let Ok(h) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(heard), None, 0) else { return };
            (HELD.set(false), ALONE.set(false), TAKEN.set(0));
            let born = Instant::now();
            // Windows forgets the ones that were late once, and does not say it
            while on() && (born.elapsed() < Duration::from_secs(30) || HELD.get() || TAKEN.get() != 0) {
                MsgWaitForMultipleObjectsEx(None, 1000, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {}
            }
            let _ = UnhookWindowsHookEx(h);
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_key_has_who_wants_it() {
        assert_eq!([b'E', b'R', b'V', b'L', b'G'].map(|k| super::whose(k.into())), [Some(1), Some(2), Some(2), None, None]);
    }
}
