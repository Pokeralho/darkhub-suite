//! One shortcut that works with any program in front.
use eframe::egui::Key;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// "Ctrl+Shift+F9" as modifiers and key code. Only F1 to F24 may stand alone: any other key is for writing.
pub fn parse(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut m = HOT_KEY_MODIFIERS(0);
    let mut key = None;
    for p in s.split('+') {
        match p {
            "Ctrl" => m |= MOD_CONTROL,
            "Shift" => m |= MOD_SHIFT,
            "Alt" => m |= MOD_ALT,
            _ if key.is_some() => return None,
            p => {
                let f = p.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n));
                let c = p.as_bytes();
                key = Some(match f {
                    Some(n) => 0x6F + n,
                    None if c.len() == 1 && (c[0].is_ascii_uppercase() || c[0].is_ascii_digit()) => u32::from(c[0]),
                    None => return None,
                });
            }
        }
    }
    let k = key?;
    ((0x70..=0x87).contains(&k) || m.0 & (MOD_CONTROL.0 | MOD_ALT.0) != 0).then_some((m, k))
}
/// What was pressed, as it is written. None: it cannot be a shortcut.
pub fn written(m: eframe::egui::Modifiers, k: Key) -> Option<String> {
    let held = [(m.ctrl, "Ctrl"), (m.shift, "Shift"), (m.alt, "Alt")].into_iter().filter(|x| x.0).map(|x| x.1);
    let s = held.chain([k.name()]).collect::<Vec<_>>().join("+");
    parse(&s).map(|_| s)
}

/// Given back when dropped.
pub struct Hotkey {
    thread: u32,
    join: Option<std::thread::JoinHandle<()>>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum No {
    Invalid,
    /// Another program has it.
    Taken,
}
impl Hotkey {
    pub fn new(keys: &str, mut pressed: impl FnMut() + Send + 'static) -> Result<Self, No> {
        let (m, k) = parse(keys).ok_or(No::Invalid)?;
        let (tx, rx) = std::sync::mpsc::channel();
        let join = std::thread::spawn(move || unsafe {
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE); // creates the queue, so the end message is never lost
            let ok = RegisterHotKey(None, 1, m | MOD_NOREPEAT, k).is_ok();
            let _ = tx.send(ok.then(|| GetCurrentThreadId()));
            if !ok {
                return;
            }
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                if msg.message == WM_HOTKEY {
                    pressed();
                }
            }
            let _ = UnregisterHotKey(None, 1);
        });
        match rx.recv().ok().flatten() {
            Some(thread) => Ok(Self { thread, join: Some(join) }),
            None => Err(No::Taken),
        }
    }
}
impl Drop for Hotkey {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Modifiers;
    #[test]
    fn what_may_be_a_shortcut() {
        assert_eq!(parse("Ctrl+Shift+M"), Some((MOD_CONTROL | MOD_SHIFT, 0x4D)));
        assert_eq!(parse("F24"), Some((HOT_KEY_MODIFIERS(0), 0x87)));
        for bad in ["M", "Shift+M", "Ctrl", "Ctrl+M+N", "Ctrl+F25", "Ctrl+Space", "", "F0"] {
            assert!(parse(bad).is_none(), "{bad}");
        }
        assert_eq!(written(Modifiers::CTRL, Key::Num7).as_deref(), Some("Ctrl+7"));
        assert_eq!(written(Modifiers::NONE, Key::F8).as_deref(), Some("F8"));
        assert_eq!((written(Modifiers::SHIFT, Key::A), written(Modifiers::CTRL, Key::Space)), (None, None));
    }
}
