//! The keys that Windows uses for its own pictures of the screen, taken by DarkHub while the user wants it so. Nothing in Windows is
//! changed: with DarkHub closed the keys do what they always did.
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// An area drawn over the frozen screen.
    Region,
    Screen,
    /// The window in use.
    Window,
}

const S: u16 = b'S' as u16;
/// A key that does not exist: with it Windows sees that Win or Alt was not pressed alone, and opens no menu.
const NOBODY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
const OURS: usize = 0x4448_5053;
pub fn nobody() {
    let key = |f| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: NOBODY, dwFlags: f, dwExtraInfo: OURS, ..Default::default() } } };
    unsafe { SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32) };
}

/// What a key asks for, with Ctrl, Alt, Shift and Win held or not. `mine`: the hotkeys of the user for the area and for the
/// screen, which go before the ones of Windows.
fn way(key: u16, [ctrl, alt, shift, win]: [bool; 4], mine: &[String; 2]) -> Option<Way> {
    let name = match key {
        k if k == VK_SNAPSHOT.0 => "PrintScreen",
        S => "S",
        _ => return None,
    };
    let held = [(ctrl, "Ctrl+"), (alt, "Alt+"), (shift, "Shift+"), (win, "Win+")];
    let all = held.iter().filter(|h| h.0).map(|h| h.1).collect::<String>() + name;
    if let Some(n) = mine.iter().position(|m| *m == all) {
        return Some(if n == 0 { Way::Region } else { Way::Screen });
    }
    match (name, ctrl, alt, shift, win) {
        ("S", false, false, true, true) => Some(Way::Region),
        ("S", ..) => None,
        (_, _, true, _, false) => Some(Way::Window),
        (_, _, false, _, true) | (_, true, false, _, false) => Some(Way::Screen),
        (_, false, false, _, false) => Some(Way::Region),
        _ => None,
    }
}

/// Until when the keys are left alone: a hotkey is being recorded.
static QUIET: AtomicU64 = AtomicU64::new(0);
pub fn quiet(ms: u64) {
    QUIET.store(unsafe { GetTickCount64() } + ms, Relaxed);
}

struct Here {
    on: Arc<AtomicBool>,
    mine: [String; 2],
    take: Box<dyn Fn(Way)>,
}
thread_local! {
    static HERE: RefCell<Option<Here>> = const { RefCell::new(None) };
    /// The key that was kept from Windows and is still down.
    static DOWN: Cell<u16> = const { Cell::new(0) };
}
/// Whether this key is kept from Windows.
fn mine(k: u16, up: bool) -> bool {
    if DOWN.get() == k {
        if up {
            DOWN.set(0);
        }
        return true; // it repeats while it is held
    }
    if up || k != VK_SNAPSHOT.0 && k != S || QUIET.load(Relaxed) > unsafe { GetTickCount64() } {
        return false;
    }
    HERE.with_borrow(|h| {
        let Some(h) = h.as_ref().filter(|h| h.on.load(Relaxed)) else { return false };
        let held = [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN].map(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0);
        let Some(w) = way(k, [held[0], held[1], held[2], held[3] || held[4]], &h.mine) else { return false };
        DOWN.set(k);
        if held[1] || held[3] || held[4] {
            nobody();
        }
        (h.take)(w);
        true
    })
}
unsafe extern "system" fn heard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = unsafe { &*(l.0 as *const KBDLLHOOKSTRUCT) };
        if k.dwExtraInfo != OURS && mine(k.vkCode as u16, matches!(w.0 as u32, WM_KEYUP | WM_SYSKEYUP)) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, w, l) }
}

/// The keys are ours while this lives.
pub struct Print(Arc<AtomicBool>);
impl Print {
    /// `take` must return at once: every key of the PC waits for it.
    pub fn new(mine: [String; 2], take: impl Fn(Way) + Send + 'static) -> Self {
        let on = Arc::new(AtomicBool::new(true));
        let me = on.clone();
        std::thread::spawn(move || unsafe {
            // on a busy PC a late answer leaves the key to Windows
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            HERE.set(Some(Here { on: me.clone(), mine, take: Box::new(take) }));
            while me.load(Relaxed) {
                let Ok(h) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(heard), None, 0) else {
                    me.store(false, Relaxed);
                    return;
                };
                // Windows forgets a hook that was late once, and does not say it
                let born = Instant::now();
                while me.load(Relaxed) && (born.elapsed() < Duration::from_secs(30) || DOWN.get() != 0 && born.elapsed() < Duration::from_secs(60)) {
                    MsgWaitForMultipleObjectsEx(None, 1000, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {}
                }
                _ = UnhookWindowsHookEx(h);
                DOWN.set(0);
            }
        });
        Self(on)
    }
    pub fn alive(&self) -> bool {
        self.0.load(Relaxed)
    }
}
impl Drop for Print {
    fn drop(&mut self) {
        self.0.store(false, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_keys_of_windows_and_the_ones_of_the_user() {
        let none = [String::new(), String::new()];
        let p = VK_SNAPSHOT.0;
        let (ctrl, alt, shift, win) = (0, 1, 2, 3);
        let held = |l: &[usize]| std::array::from_fn(|n| l.contains(&n));
        for (k, l, want) in [
            (p, &[][..], Some(Way::Region)),
            (p, &[win], Some(Way::Screen)),
            (p, &[ctrl], Some(Way::Screen)),
            (p, &[alt], Some(Way::Window)),
            (p, &[win, alt], None), // the one of the Xbox bar
            (S, &[win, shift], Some(Way::Region)),
            (S, &[win], None),
            (S, &[ctrl, shift], None),
            (S, &[ctrl, win, shift], None),
            (S, &[], None),
            (b'A'.into(), &[win, shift], None),
        ] {
            assert_eq!(way(k, held(l), &none), want, "{k:#x} {l:?}");
        }
        // PrintScreen chosen by the user for the whole screen stays so
        let own = ["Ctrl+PrintScreen".to_string(), "PrintScreen".to_string()];
        assert_eq!((way(p, held(&[]), &own), way(p, held(&[ctrl]), &own), way(p, held(&[win]), &own)), (Some(Way::Screen), Some(Way::Region), Some(Way::Screen)));
    }
}
