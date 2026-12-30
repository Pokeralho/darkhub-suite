//! What the keyboard and the mouse send, before Windows makes text and a pointer of it: every report with its own time. It only
//! listens, and only while DarkHub is the window in use (that is how Windows gives raw input without `RIDEV_INPUTSINK`): the clicks
//! and the keys arrive where they would. Of the keyboard only which keys were pressed and how many times is kept, never the order.
use crate::rate::Rate;
use eframe::egui::{Context, ViewportId};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

/// Released and pressed again in less than this is not a finger: the contact is worn.
pub const AGAIN: f64 = 0.035;
/// Two clicks from press to press.
const CLICKS: f64 = 0.050;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Press {
    pub down: bool,
    pub count: u32,
    /// Presses that a finger did not make, and the shortest time of one.
    pub faults: u32,
    pub least: Option<f64>,
    /// When it went down and up the last time.
    on: Option<f64>,
    off: Option<f64>,
    pub fault_at: Option<f64>,
}
impl Press {
    /// `click`: two of them closer than a hand can are a fault too. A key held down repeats, and that is one press.
    pub fn set(&mut self, down: bool, at: f64, click: bool) {
        if down == self.down {
            return;
        }
        self.down = down;
        if !down {
            self.off = Some(at);
            return;
        }
        self.count += 1;
        let gap = self.off.map(|o| at - o).filter(|g| *g < AGAIN).or_else(|| self.on.filter(|_| click).map(|o| at - o).filter(|g| *g < CLICKS));
        if let Some(g) = gap {
            self.faults += 1;
            self.least = Some(self.least.map_or(g, |l| l.min(g)));
            self.fault_at = Some(at);
        }
        self.on = Some(at);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Keys {
    /// By the code of the place on the keyboard, whatever is written on it.
    pub all: HashMap<u16, Press>,
    /// The most at the same time.
    pub most: usize,
}
impl Keys {
    pub fn set(&mut self, code: u16, down: bool, at: f64) {
        self.all.entry(code).or_default().set(down, at, false);
        self.most = self.most.max(self.held());
    }
    pub fn held(&self) -> usize {
        self.all.values().filter(|k| k.down).count()
    }
    pub fn faults(&self) -> u32 {
        self.all.values().map(|k| k.faults).sum()
    }
    /// Another window took the keyboard: the way up of what was held never comes.
    pub fn lost(&mut self) {
        self.all.values_mut().for_each(|k| k.down = false);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Mouse {
    /// Left, right, middle, back, forward.
    pub buttons: [Press; 5],
    /// Notches up and down, and the ones that went the other way in the middle of a turn.
    pub wheel: [u32; 2],
    pub jumps: u32,
    /// What is still short of a notch: fine wheels and touchpads send one in many pieces.
    part: i32,
    /// Way and time of the last notches.
    turn: Option<(bool, f64, u32)>,
    pub last_turn: Option<(bool, f64)>,
    pub rate: Rate,
    /// The rate over time, for the chart; a gap where the mouse stood still.
    pub line: VecDeque<(f64, Option<f32>)>,
}
impl Mouse {
    pub fn moved(&mut self, at: f64) {
        self.rate.tick(at);
        let last = self.line.back().map(|l| l.0);
        if last.is_some_and(|l| at - l > 0.5) {
            self.line.push_back((at, None));
        }
        if last.is_none_or(|l| at - l > 0.1) && let Some(r) = self.rate.now() {
            self.line.push_back((at, Some(r)));
        }
        while self.line.front().is_some_and(|f| at - f.0 > 14.0) {
            self.line.pop_front();
        }
    }
    pub fn wheel(&mut self, by: i16, at: f64) {
        let up = by > 0;
        if (self.part > 0) != up {
            self.part = 0;
        }
        self.part += i32::from(by);
        let whole = self.part.unsigned_abs() / 120;
        self.part %= 120;
        if whole == 0 {
            return;
        }
        self.wheel[usize::from(!up)] += whole;
        self.last_turn = Some((up, at));
        self.turn = Some(match self.turn {
            Some((way, t, n)) if at - t < 0.25 => {
                if way == up {
                    (way, at, n + 1)
                } else if n >= 3 && at - t < 0.08 {
                    self.jumps += 1;
                    (way, at, n) // the turn goes on
                } else {
                    (up, at, 1)
                }
            }
            _ => (up, at, 1),
        });
    }
}

#[derive(Debug, Default)]
pub struct Seen {
    pub keys: Keys,
    pub mouse: Mouse,
}
/// Listens while it lives.
pub struct Listener {
    seen: Arc<Mutex<Seen>>,
    born: Instant,
    thread: Option<(u32, std::thread::JoinHandle<()>)>,
}
fn lock(m: &Mutex<Seen>) -> MutexGuard<'_, Seen> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

const MOUSE: u16 = 2;
const KEYBOARD: u16 = 6;
fn device(usage: u16, flags: RAWINPUTDEVICE_FLAGS, target: HWND) -> RAWINPUTDEVICE {
    RAWINPUTDEVICE { usUsagePage: 1, usUsage: usage, dwFlags: flags, hwndTarget: target }
}
/// A program has one listener for each kind of device, and winit already put its own: it gets its place back.
fn before() -> Vec<RAWINPUTDEVICE> {
    let each = size_of::<RAWINPUTDEVICE>() as u32;
    let mut n = 0;
    unsafe {
        GetRegisteredRawInputDevices(None, &mut n, each);
        let mut l = vec![RAWINPUTDEVICE::default(); n as usize];
        if l.is_empty() || GetRegisteredRawInputDevices(Some(l.as_mut_ptr()), &mut n, each) == u32::MAX {
            return vec![];
        }
        l.retain(|d| d.usUsagePage == 1 && [MOUSE, KEYBOARD].contains(&d.usUsage));
        l
    }
}

/// Place on the keyboard: the code, 0x100 when it comes with E0, 0x200 with E1 (only Pause). None: a report that no key sent.
pub fn place(code: u16, flags: u16, vkey: u16) -> Option<u16> {
    let extra = if flags & 4 != 0 { 0x200 } else if flags & 2 != 0 { 0x100 } else { 0 };
    // 0xFF: the invented Shift around the arrows, and the second half of Pause
    (code != 0 && vkey != 0xFF).then_some(code & 0x7F | extra)
}

impl Listener {
    pub fn new(ctx: &Context, keyboard: bool) -> Result<Self, String> {
        let (seen, born) = (Arc::new(Mutex::new(Seen::default())), Instant::now());
        let (s, ctx) = (seen.clone(), ctx.clone());
        let (tx, rx) = mpsc::channel();
        let join = std::thread::spawn(move || unsafe {
            let mut msg = MSG::default();
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE); // creates the queue, so the end message is never lost
            let each = size_of::<RAWINPUTDEVICE>() as u32;
            let was = before();
            let h = match CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) {
                Ok(h) => h,
                Err(e) => {
                    let _ = tx.send(Err(e.message()));
                    return;
                }
            };
            let usage = if keyboard { KEYBOARD } else { MOUSE };
            if let Err(e) = RegisterRawInputDevices(&[device(usage, RAWINPUTDEVICE_FLAGS(0), h)], each) {
                let _ = DestroyWindow(h);
                let _ = tx.send(Err(e.message()));
                return;
            }
            let _ = tx.send(Ok(GetCurrentThreadId()));
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                if msg.message == WM_INPUT {
                    let at = born.elapsed().as_secs_f64();
                    if let Some(r) = input(HRAWINPUT(msg.lParam.0 as _)) {
                        take(&mut lock(&s), &r, at);
                        ctx.request_repaint_after_for(Duration::from_millis(16), ViewportId::ROOT);
                    }
                }
                DispatchMessageW(&msg);
            }
            let _ = RegisterRawInputDevices(&[device(usage, RIDEV_REMOVE, HWND::default())], each);
            let mine: Vec<_> = was.into_iter().filter(|d| d.usUsage == usage).collect();
            if !mine.is_empty() {
                let _ = RegisterRawInputDevices(&mine, each);
            }
            let _ = DestroyWindow(h);
        });
        let thread = rx.recv().unwrap_or_else(|_| Err("--".into()))?;
        Ok(Self { seen, born, thread: Some((thread, join)) })
    }
    pub fn now(&self) -> f64 {
        self.born.elapsed().as_secs_f64()
    }
    pub fn with<R>(&self, f: impl FnOnce(&mut Seen) -> R) -> R {
        f(&mut lock(&self.seen))
    }
    /// With nothing behind, to try the drawing.
    #[cfg(any(test, debug_assertions))]
    pub fn deaf(seen: Seen) -> Self {
        Self { seen: Arc::new(Mutex::new(seen)), born: Instant::now(), thread: None }
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        if let Some((id, join)) = self.thread.take() {
            let _ = unsafe { PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)) };
            let _ = join.join(); // it only gives the place back: nothing there waits
        }
    }
}

fn input(h: HRAWINPUT) -> Option<RAWINPUT> {
    let mut r = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    // SAFETY: keyboards and mice always fit in the structure.
    let n = unsafe { GetRawInputData(h, RID_INPUT, Some((&raw mut r).cast()), &mut size, size_of::<RAWINPUTHEADER>() as u32) };
    // without a device it was made by a program: the auto clicker, for one
    (n != u32::MAX && !r.header.hDevice.is_invalid()).then_some(r)
}
fn take(s: &mut Seen, r: &RAWINPUT, at: f64) {
    // SAFETY: the kind says which part of the union was filled.
    unsafe {
        if r.header.dwType == RIM_TYPEKEYBOARD.0 {
            let k = r.data.keyboard;
            if let Some(p) = place(k.MakeCode, k.Flags, k.VKey) {
                s.keys.set(p, k.Flags & 1 == 0, at);
            }
        } else if r.header.dwType == RIM_TYPEMOUSE.0 {
            let m = r.data.mouse;
            let b = m.Anonymous.Anonymous;
            if m.lLastX != 0 || m.lLastY != 0 {
                s.mouse.moved(at);
            }
            for i in 0..5 {
                for (down, bit) in [(true, 1u16 << (i * 2)), (false, 2u16 << (i * 2))] {
                    if b.usButtonFlags & bit != 0 {
                        s.mouse.buttons[i].set(down, at, true);
                    }
                }
            }
            if b.usButtonFlags & RI_MOUSE_WHEEL as u16 != 0 {
                s.mouse.wheel(b.usButtonData as i16, at);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fine_wheel_counts_whole_notches() {
        let mut m = Mouse::default();
        (0..24).for_each(|n| m.wheel(15, f64::from(n) * 0.01));
        assert_eq!((m.wheel, m.jumps), ([3, 0], 0));
        m.wheel(-240, 2.0);
        m.wheel(-60, 2.1);
        m.wheel(60, 2.2);
        m.wheel(0, 2.3);
        assert_eq!(m.wheel, [3, 2], "half a notch and back is nothing");
    }
    #[test]
    fn a_worn_contact_is_told_from_a_fast_hand() {
        let mut k = Keys::default();
        // a held key repeats and is one press; a fast double tap is two
        for (down, at) in [(true, 0.0), (true, 0.5), (true, 0.53), (false, 0.6), (true, 0.68), (false, 0.74)] {
            k.set(0x1E, down, at);
        }
        assert_eq!((k.all[&0x1E].count, k.faults(), k.most), (2, 0, 1));
        for (down, at) in [(true, 2.0), (false, 2.08), (true, 2.088), (false, 2.1)] {
            k.set(0x1E, down, at);
        }
        let a = k.all[&0x1E];
        assert_eq!((a.count, a.faults, a.down), (4, 1, false));
        assert!((a.least.unwrap() - 0.008).abs() < 1e-6);
        // six at once, and what was held when another window came
        for c in 2..8 {
            k.set(c, true, 3.0);
        }
        assert_eq!((k.held(), k.most), (6, 6));
        k.lost();
        assert_eq!((k.held(), k.most), (0, 6));
        // the mouse: 45 ms from press to press is no hand, although it was up for long enough
        let mut b = Press::default();
        for (down, at) in [(true, 0.0), (false, 0.005), (true, 0.045), (false, 0.1), (true, 0.22)] {
            b.set(down, at, true);
        }
        assert_eq!((b.count, b.faults), (3, 1));
    }
    #[test]
    fn places_of_the_keyboard() {
        assert_eq!([place(0x1C, 0, 13), place(0x1C, 2, 13), place(0x1C, 3, 13), place(0x1D, 4, 19)], [Some(0x1C), Some(0x11C), Some(0x11C), Some(0x21D)]);
        assert_eq!((place(0x2A, 2, 0xFF), place(0x45, 0, 0xFF), place(0, 0, 65)), (None, None, None));
    }
    #[test]
    fn a_wheel_that_jumps_back() {
        let mut m = Mouse::default();
        for n in 0..5 {
            m.wheel(120, f64::from(n) * 0.04);
        }
        m.wheel(-120, 0.18);
        m.wheel(120, 0.2);
        assert_eq!((m.wheel, m.jumps), ([6, 1], 1));
        // to go back on purpose takes a moment
        m.wheel(-120, 0.6);
        m.wheel(-120, 0.64);
        assert_eq!((m.wheel, m.jumps), ([6, 3], 1));
    }
    /// It takes the place of another listener and gives it back.
    #[test]
    fn the_listener_before_comes_back() {
        assert!(before().is_empty());
        let l = Listener::new(&Context::default(), true).unwrap();
        assert_eq!(before().len(), 1);
        drop(l);
        assert!(before().is_empty());
    }
    /// For 25 seconds with a window of its own in front: keys and mouse of the virtual machine must be moved from outside
    /// (`sendkey`, `mouse_move`, `mouse_button` in QEMU), because what a program sends is not counted.
    #[test]
    #[ignore]
    fn vm_real_keys_and_mouse_are_heard() {
        dh_core::sys::only_in_vm();
        for keyboard in [true, false] {
            let l = Listener::new(&Context::default(), keyboard).unwrap();
            // SAFETY: a window of this thread, gone at the end.
            unsafe {
                let h = CreateWindowExW(WS_EX_TOPMOST, w!("STATIC"), w!("DarkHub"), WS_POPUP | WS_VISIBLE, 200, 200, 600, 400, None, None, None, None).unwrap();
                let _ = SetForegroundWindow(h);
                println!("{}: now", if keyboard { "keys" } else { "mouse" });
                let mut m = MSG::default();
                while l.now() < 12.0 {
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                let _ = DestroyWindow(h);
            }
            l.with(|s| {
                println!("keys {:?} most {}, mouse {:?} wheel {:?} best {:?}", s.keys.all.len(), s.keys.most, s.mouse.buttons.map(|b| b.count), s.mouse.wheel, s.mouse.rate.best);
                assert!(if keyboard { !s.keys.all.is_empty() } else { s.mouse.buttons[0].count > 0 || s.mouse.rate.best.is_some() });
            });
        }
    }
}
