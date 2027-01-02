//! The Windows key, for our menu and our explorer, and Alt+Tab (`switch`). DarkHub includes this file too (`crates/desk/src/keys.rs`): with a window of an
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
/// Alt+Tab, told as these. They are not the number of any key.
pub const NEXT: usize = 0x100;
pub const BACK: usize = 0x101;
pub const LEFT: usize = 0x102;
pub const RIGHT: usize = 0x103;
pub const UP: usize = 0x104;
pub const DOWN: usize = 0x105;
pub const SHUT: usize = 0x106;
pub const GO: usize = 0x107;
pub const AWAY: usize = 0x108;
/// What a key does while Alt is held after Alt+Tab.
fn turn(key: u32, shift: bool) -> Option<usize> {
    Some(match VIRTUAL_KEY(key as u16) {
        VK_TAB if shift => BACK,
        VK_TAB => NEXT,
        VK_LEFT => LEFT,
        VK_RIGHT => RIGHT,
        VK_UP => UP,
        VK_DOWN => DOWN,
        VK_DELETE => SHUT,
        VK_RETURN | VK_SPACE => GO,
        VK_ESCAPE => AWAY,
        _ => return None,
    })
}
/// Which of the ones in `on` this key is.
fn whose(key: u32) -> Option<usize> {
    if key == u32::from(b'E') { Some(1) } else { PANELS.iter().any(|p| u32::from(*p) == key).then_some(2) }
}
/// The Windows key pressed alone opens our menu. Windows opens its own only when no other key was pressed in between: right
/// before its end goes one that does not exist. With E it opens our explorer (`folders`). No key is written down or looked at
/// beyond these. `on`: the menu, the explorer, `PANELS` and Alt+Tab. `mine`: asked at the key, whether it is for who asks here. `tell` comes
/// with 0 for the menu, 1 for the explorer and the key itself for a panel, or what `turn` says, and must return at once.
pub fn watch(on: [Arc<AtomicBool>; 4], mine: fn() -> bool, tell: impl Fn(usize) + Send + 'static) {
    use std::cell::Cell;
    type On = ([Arc<AtomicBool>; 4], fn() -> bool, Box<dyn Fn(usize)>);
    thread_local! {
        static HELD: Cell<bool> = const { Cell::new(false) };
        static ALONE: Cell<bool> = const { Cell::new(false) };
        static TAKEN: Cell<u32> = const { Cell::new(0) };
        /// Alt+Tab was pressed and Alt is still held.
        static OPEN: Cell<bool> = const { Cell::new(false) };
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
                let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0;
                let key = VIRTUAL_KEY(k.vkCode as u16);
                if OPEN.get() {
                    if up && [VK_LMENU, VK_RMENU, VK_MENU].contains(&key) {
                        OPEN.set(false);
                        // ours takes the place of this one: what comes after it in the line may put a window in front
                        let sent = send(Some(key));
                        tell(GO);
                        if sent {
                            return LRESULT(1);
                        }
                    } else if !up && ![VK_LMENU, VK_RMENU, VK_MENU, VK_LSHIFT, VK_RSHIFT, VK_SHIFT].contains(&key) {
                        // nothing goes to the window under the panel, and what was held before it is still let go there
                        if let Some(what) = turn(k.vkCode, down(VK_SHIFT)) {
                            OPEN.set(![GO, AWAY].contains(&what));
                            tell(what);
                        }
                        return LRESULT(1);
                    }
                } else if key == VK_TAB && !up && k.flags.contains(LLKHF_ALTDOWN) && !HELD.get() && !down(VK_CONTROL) && on(3) && send(None) {
                    OPEN.set(true);
                    tell(if down(VK_SHIFT) { BACK } else { NEXT });
                    return LRESULT(1);
                }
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
    /// The key that does not exist, and the end of the Windows key or of Alt: in this order, whatever comes after. False: not sent.
    fn send(held: Option<VIRTUAL_KEY>) -> bool {
        let one = |k, up: bool, wide: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwExtraInfo: OURS, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() } | if wide { KEYEVENTF_EXTENDEDKEY } else { Default::default() }, ..Default::default() } } };
        let none = VIRTUAL_KEY(0xE8);
        let mut all = vec![one(none, false, false), one(none, true, false)];
        all.extend(held.map(|k| one(k, true, k != VK_LMENU)));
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
            (HELD.set(false), ALONE.set(false), TAKEN.set(0), OPEN.set(false));
            let born = Instant::now();
            // Windows forgets the ones that were late once, and does not say it
            while OPEN.get() || on() && (born.elapsed() < Duration::from_secs(30) || HELD.get() || TAKEN.get() != 0) {
                // the end of Alt may be heard by nobody: a question of an administrator, the lock screen
                if OPEN.get() && GetAsyncKeyState(i32::from(VK_MENU.0)) >= 0 {
                    OPEN.set(false);
                    ON.with(|o| _ = o.get().map(|o| o.2(AWAY)));
                }
                MsgWaitForMultipleObjectsEx(None, if OPEN.get() { 250 } else { 1000 }, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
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
        assert_eq!([(9, false), (9, true), (27, false), (46, false), (65, false)].map(|(k, s)| super::turn(k, s)), [Some(super::NEXT), Some(super::BACK), Some(super::AWAY), Some(super::SHUT), None]);
    }
}
