//! Controllers: Xbox ones (and all that pass for one) through XInput, the ones of PlayStation through their own reports.
//! A thread of its own reads them as fast as they answer while the page is on screen, and measures what it reads.
use crate::rate::Rate;
use eframe::egui::{Context, Vec2, ViewportId, vec2};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::XboxController::*;
use windows::Win32::UI::Input::*;
use windows::core::HSTRING;

/// Parts that are pressed, the same for every maker.
pub mod key {
    pub const DOWN: u32 = 1; // the lower one of the four: A, or the cross
    pub const RIGHT: u32 = 2;
    pub const LEFT: u32 = 4;
    pub const UP: u32 = 8;
    pub const LB: u32 = 16;
    pub const RB: u32 = 32;
    pub const BACK: u32 = 64;
    pub const START: u32 = 128;
    pub const LS: u32 = 256;
    pub const RS: u32 = 512;
    pub const PAD_UP: u32 = 1024;
    pub const PAD_DOWN: u32 = 2048;
    pub const PAD_LEFT: u32 = 4096;
    pub const PAD_RIGHT: u32 = 8192;
    pub const HOME: u32 = 16384;
    pub const TOUCH: u32 = 32768;
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Now {
    pub keys: u32,
    /// -1 to 1, up is positive.
    pub sticks: [Vec2; 2],
    /// 0 to 1.
    pub triggers: [f32; 2],
}

/// What a stick does when nobody touches it, and how round its edge is.
#[derive(Clone, Debug, Default)]
pub struct Stick {
    /// Time and place, the last second.
    still: VecDeque<(f64, Vec2)>,
    /// How far from the middle it stopped, the worst time.
    pub rest: Option<f32>,
    /// Where it is resting now.
    pub at_rest: Option<Vec2>,
    /// The furthest it went in each direction.
    pub edge: Vec<f32>,
    /// The last places, for the trail.
    pub trail: VecDeque<(f64, Vec2)>,
}
pub const SECTORS: usize = 72;
impl Stick {
    pub fn feed(&mut self, at: f64, v: Vec2) {
        let far = v.length();
        if far > 0.5 {
            self.edge.resize(SECTORS, 0.0);
            let a = v.y.atan2(v.x).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
            let s = &mut self.edge[((a * SECTORS as f32) as usize).min(SECTORS - 1)];
            *s = s.max(far);
        }
        if self.trail.back().is_none_or(|l| (l.1 - v).length() > 0.004) {
            self.trail.push_back((at, v));
        }
        while self.trail.front().is_some_and(|f| at - f.0 > 0.45) {
            self.trail.pop_front();
        }
        // 125 readings a second are enough to say that nobody moves it
        if self.still.back().is_some_and(|l| at - l.0 < 0.008) {
            return;
        }
        self.still.push_back((at, v));
        while self.still.front().is_some_and(|f| at - f.0 > 1.0) {
            self.still.pop_front();
        }
        self.at_rest = None;
        let (a, b) = self.still.iter().fold((Vec2::INFINITY, -Vec2::INFINITY), |(a, b), s| (a.min(s.1), b.max(s.1)));
        let long = self.still.front().is_some_and(|f| at - f.0 > 0.85);
        let mid = (a + b) / 2.0;
        // a thumb that holds it trembles more than this or goes further
        if long && (b - a).max_elem() < 0.035 && mid.length() < 0.4 {
            self.at_rest = Some(mid);
            let worst = self.still.iter().map(|s| s.1.length()).fold(0.0, f32::max);
            self.rest = Some(self.rest.unwrap_or(0.0).max(worst));
        }
    }
    /// How much of the turn was seen, 0 to 1.
    pub fn turned(&self) -> f32 {
        self.edge.iter().filter(|e| **e > 0.0).count() as f32 / SECTORS as f32
    }
    /// How far the edge is from a circle, on average. Known after a whole turn.
    pub fn error(&self) -> Option<f32> {
        (self.turned() >= 0.95).then(|| {
            let l: Vec<f32> = self.edge.iter().copied().filter(|e| *e > 0.0).map(|e| (e - 1.0).abs()).collect();
            l.iter().sum::<f32>() / l.len() as f32
        })
    }
    /// The dead zone that hides what it does at rest, in percent.
    pub fn zone(&self) -> Option<u32> {
        self.rest.map(|r| ((r + 0.01) * 100.0).ceil() as u32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Xbox,
    PlayStation,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Id {
    Slot(u32),
    Device(String),
}
#[derive(Clone, Debug)]
pub struct Pad {
    pub id: Id,
    pub kind: Kind,
    pub name: String,
    pub now: Now,
    pub sticks: [Stick; 2],
    /// Every part that was pressed since it was plugged in.
    pub seen: u32,
    /// How far each trigger went.
    pub pulled: [f32; 2],
    /// 0 to 1, and charging.
    pub battery: Option<(f32, bool)>,
    pub rate: Rate,
}
impl Pad {
    fn new(id: Id, kind: Kind, name: String) -> Self {
        Self { id, kind, name, now: Now::default(), sticks: Default::default(), seen: 0, pulled: [0.0; 2], battery: None, rate: Rate::default() }
    }
    pub fn feed(&mut self, at: f64, n: Now) {
        self.now = n;
        self.seen |= n.keys;
        for i in 0..2 {
            self.sticks[i].feed(at, n.sticks[i]);
            self.pulled[i] = self.pulled[i].max(n.triggers[i]);
        }
    }
    /// The measures start again.
    pub fn clear(&mut self) {
        (self.seen, self.pulled, self.sticks, self.rate) = (0, [0.0; 2], Default::default(), Rate::default());
    }
}

fn xbox(g: &XINPUT_GAMEPAD) -> Now {
    use key::*;
    let map = [(XINPUT_GAMEPAD_A, DOWN), (XINPUT_GAMEPAD_B, RIGHT), (XINPUT_GAMEPAD_X, LEFT), (XINPUT_GAMEPAD_Y, UP), (XINPUT_GAMEPAD_LEFT_SHOULDER, LB), (XINPUT_GAMEPAD_RIGHT_SHOULDER, RB), (XINPUT_GAMEPAD_BACK, BACK), (XINPUT_GAMEPAD_START, START), (XINPUT_GAMEPAD_LEFT_THUMB, LS), (XINPUT_GAMEPAD_RIGHT_THUMB, RS), (XINPUT_GAMEPAD_DPAD_UP, PAD_UP), (XINPUT_GAMEPAD_DPAD_DOWN, PAD_DOWN), (XINPUT_GAMEPAD_DPAD_LEFT, PAD_LEFT), (XINPUT_GAMEPAD_DPAD_RIGHT, PAD_RIGHT)];
    let axis = |v: i16| f32::from(v.max(-32767)) / 32767.0;
    Now {
        keys: map.iter().filter(|m| g.wButtons.contains(m.0)).fold(0, |a, m| a | m.1),
        sticks: [vec2(axis(g.sThumbLX), axis(g.sThumbLY)), vec2(axis(g.sThumbRX), axis(g.sThumbRY))],
        triggers: [f32::from(g.bLeftTrigger) / 255.0, f32::from(g.bRightTrigger) / 255.0],
    }
}

/// The controllers of Sony that say what they do in a way that is known.
fn sony(product: u32) -> Option<(&'static str, bool)> {
    match product {
        0x05C4 | 0x09CC => Some(("DualShock 4", false)),
        0x0CE6 => Some(("DualSense", true)),
        0x0DF2 => Some(("DualSense Edge", true)),
        _ => None,
    }
}
/// One report of a DualShock 4 or a DualSense: what is pressed and, where it says so, the battery.
/// By cable both send number 1, of 64 bytes. By Bluetooth that same number says less, in a longer packet, until a program asks
/// for more (0x11 and 0x31).
fn report(b: &[u8], five: bool) -> Option<(Now, Option<(f32, bool)>)> {
    use key::*;
    let (d, long) = match (b.first()?, b.len()) {
        (0x01, 64) => (&b[1..], true),
        (0x01, 10..) => (&b[1..], false),
        (0x11, 40..) if !five => (&b[3..], true),
        (0x31, 60..) if five => (&b[2..], true),
        _ => return None,
    };
    let (keys, triggers) = if five && long { (7, 4) } else { (4, 7) };
    let k = d.get(keys..keys + 3)?;
    let hat = [(PAD_UP, [7, 0, 1]), (PAD_RIGHT, [1, 2, 3]), (PAD_DOWN, [3, 4, 5]), (PAD_LEFT, [5, 6, 7])];
    let bit = [(0, 5, DOWN), (0, 6, RIGHT), (0, 4, LEFT), (0, 7, UP), (1, 0, LB), (1, 1, RB), (1, 4, BACK), (1, 5, START), (1, 6, LS), (1, 7, RS), (2, 0, HOME), (2, 1, TOUCH)];
    let pressed = bit.iter().filter(|b| k[b.0] >> b.1 & 1 != 0).map(|b| b.2).chain(hat.iter().filter(|h| h.1.contains(&(k[0] & 15))).map(|h| h.0)).fold(0, |a, b| a | b);
    // 128 is the middle and the way down is the larger number
    let axis = |v: u8| ((f32::from(v) - 127.5) / 127.5).clamp(-1.0, 1.0);
    let stick = |i: usize| vec2(axis(d[i]), -axis(d[i + 1]));
    let battery = long.then(|| d.get(if five { 52 } else { 29 })).flatten().map(|s| {
        let (n, full) = (f32::from(s & 15), if five { 10.0 } else if s & 16 != 0 { 11.0 } else { 8.0 });
        ((n / full).min(1.0), if five { s >> 4 == 1 } else { s & 16 != 0 })
    });
    Some((Now { keys: pressed, sticks: [stick(0), stick(2)], triggers: [f32::from(*d.get(triggers)?) / 255.0, f32::from(*d.get(triggers + 1)?) / 255.0] }, battery))
}

#[derive(Default)]
struct Shared {
    pads: Mutex<Vec<Pad>>,
    stop: AtomicBool,
    /// Another window is in use, a game for one: nothing is read.
    pause: AtomicBool,
    /// Slot, which motor, until when.
    shake: Mutex<Option<(u32, usize, Instant)>>,
}
/// Reads while it lives.
pub struct Reader(Arc<Shared>);
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.0.stop.store(true, Relaxed);
    }
}
impl Reader {
    pub fn new(ctx: &Context) -> Self {
        let s = Arc::new(Shared::default());
        let (a, ctx) = (s.clone(), ctx.clone());
        std::thread::spawn(move || {
            std::thread::scope(|scope| {
                scope.spawn(|| slots(&a, &ctx));
                scope.spawn(|| devices(&a, &ctx));
            });
        });
        Self(s)
    }
    /// With nothing behind, to try the drawing.
    #[cfg(any(test, debug_assertions))]
    pub fn deaf(pads: Vec<Pad>) -> Self {
        Self(Arc::new(Shared { pads: Mutex::new(pads), ..Default::default() }))
    }
    pub fn pause(&self, on: bool) {
        self.0.pause.store(on, Relaxed);
    }
    pub fn pads(&self) -> Vec<Pad> {
        lock(&self.0.pads).clone()
    }
    pub fn clear(&self) {
        lock(&self.0.pads).iter_mut().for_each(Pad::clear);
    }
    /// The left motor is the heavy one.
    pub fn shake(&self, slot: u32, motor: usize) {
        *lock(&self.0.shake) = Some((slot, motor, Instant::now() + Duration::from_millis(700)));
    }
    pub fn shaking(&self) -> Option<usize> {
        lock(&self.0.shake).filter(|s| s.2 > Instant::now()).map(|s| s.1)
    }
}

/// Sixty pictures a second show all that a controller does.
fn wake(ctx: &Context) {
    ctx.request_repaint_after_for(Duration::from_millis(16), ViewportId::ROOT);
}
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn slots(s: &Shared, ctx: &Context) {
    let born = Instant::now();
    // the usual sleep of Windows is 15 ms; a controller answers every 1 to 8
    let timer = unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0) }.ok().map(Handle);
    let mut there = [false; 4];
    let mut packet = [0u32; 4];
    // asking an empty place takes long
    let (mut look, mut power) = (Instant::now(), Instant::now());
    let mut shaken: Option<(u32, usize)> = None;
    while !s.stop.load(Relaxed) {
        if s.pause.load(Relaxed) {
            rest(&mut shaken, s, ctx);
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let now = Instant::now();
        let all = now >= look;
        if all {
            look = now + Duration::from_secs(2);
        }
        let charge = now >= power;
        if charge {
            power = now + Duration::from_secs(20);
        }
        for i in 0..4u32 {
            let n = i as usize;
            if !there[n] && !all {
                continue;
            }
            let mut x = XINPUT_STATE::default();
            let ok = unsafe { XInputGetState(i, &mut x) } == 0;
            if ok != there[n] {
                there[n] = ok;
                let mut p = lock(&s.pads);
                p.retain(|p| p.id != Id::Slot(i));
                if ok {
                    let mut new = Pad::new(Id::Slot(i), Kind::Xbox, "Xbox".into());
                    new.battery = battery(i);
                    p.push(new);
                }
                wake(ctx);
            }
            if ok {
                let at = born.elapsed().as_secs_f64();
                let mut p = lock(&s.pads);
                if let Some(p) = p.iter_mut().find(|p| p.id == Id::Slot(i)) {
                    if x.dwPacketNumber != packet[n] {
                        packet[n] = x.dwPacketNumber;
                        p.rate.tick(at);
                        wake(ctx);
                    }
                    // also without news: a stick at rest sends nothing
                    let had = p.sticks.each_ref().map(|s| s.at_rest.is_some());
                    p.feed(at, xbox(&x.Gamepad));
                    if had != p.sticks.each_ref().map(|s| s.at_rest.is_some()) {
                        wake(ctx);
                    }
                    if charge {
                        p.battery = battery(i);
                    }
                }
            }
        }
        let shake = *lock(&s.shake);
        match shake {
            Some((slot, motor, until)) if until > now => {
                if shaken != Some((slot, motor)) {
                    // the other motor of the same one is set together; another controller has to stop
                    if let Some((old, _)) = shaken.filter(|s| s.0 != slot) {
                        unsafe { XInputSetState(old, &XINPUT_VIBRATION::default()) };
                    }
                    // the light motor is not felt under a half
                    let v = XINPUT_VIBRATION { wLeftMotorSpeed: if motor == 0 { 45_000 } else { 0 }, wRightMotorSpeed: if motor == 1 { 55_000 } else { 0 } };
                    unsafe { XInputSetState(slot, &v) };
                    shaken = Some((slot, motor));
                }
            }
            _ => rest(&mut shaken, s, ctx),
        }
        let busy = there.contains(&true);
        match &timer {
            Some(t) if busy => unsafe {
                let due = -10_000i64; // 1 ms, in units of 100 ns
                if SetWaitableTimer(t.0, &due, 0, None, None, false).is_ok() {
                    WaitForSingleObject(t.0, 20);
                }
            },
            _ => std::thread::sleep(Duration::from_millis(if busy { 1 } else { 100 })),
        }
    }
    rest(&mut shaken, s, ctx);
}
/// The motors stop: also when the page closes in the middle.
fn rest(shaken: &mut Option<(u32, usize)>, s: &Shared, ctx: &Context) {
    if let Some((slot, _)) = shaken.take() {
        unsafe { XInputSetState(slot, &XINPUT_VIBRATION::default()) };
        *lock(&s.shake) = None;
        wake(ctx);
    }
}
fn battery(slot: u32) -> Option<(f32, bool)> {
    let mut b = XINPUT_BATTERY_INFORMATION::default();
    let ok = unsafe { XInputGetBatteryInformation(slot, BATTERY_DEVTYPE_GAMEPAD, &mut b) } == 0;
    // by cable there is nothing to say
    let told = ok && [BATTERY_TYPE_ALKALINE, BATTERY_TYPE_NIMH].contains(&b.BatteryType);
    told.then(|| (f32::from(b.BatteryLevel.0) / 3.0, false))
}

/// Looks for the controllers of Sony and reads each one on its own thread.
fn devices(s: &Shared, ctx: &Context) {
    let open: Mutex<Vec<String>> = Mutex::default();
    std::thread::scope(|scope| {
        while !s.stop.load(Relaxed) {
            for (path, name, five) in sony_list() {
                if lock(&open).contains(&path) {
                    continue;
                }
                lock(&open).push(path.clone());
                let open = &open;
                scope.spawn(move || {
                    device(s, ctx, &path, name, five);
                    lock(&s.pads).retain(|p| p.id != Id::Device(path.clone()));
                    lock(open).retain(|p| *p != path);
                    wake(ctx);
                });
            }
            for _ in 0..20 {
                if !s.stop.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    });
}
fn sony_list() -> Vec<(String, &'static str, bool)> {
    let each = size_of::<RAWINPUTDEVICELIST>() as u32;
    let mut n = 0;
    unsafe {
        GetRawInputDeviceList(None, &mut n, each);
        let mut l = vec![RAWINPUTDEVICELIST::default(); n as usize + 4];
        n = l.len() as u32;
        let got = GetRawInputDeviceList(Some(l.as_mut_ptr()), &mut n, each);
        if got == u32::MAX {
            return vec![];
        }
        l.truncate(got as usize);
        l.into_iter().filter(|d| d.dwType == RIM_TYPEHID).filter_map(|d| {
            let mut i = RID_DEVICE_INFO { cbSize: size_of::<RID_DEVICE_INFO>() as u32, ..Default::default() };
            let mut size = i.cbSize;
            if GetRawInputDeviceInfoW(Some(d.hDevice), RIDI_DEVICEINFO, Some((&raw mut i).cast()), &mut size) == u32::MAX {
                return None;
            }
            let h = i.Anonymous.hid;
            // a gamepad, not the other parts of the same device
            let (name, five) = sony(h.dwProductId).filter(|_| h.dwVendorId == 0x054C && h.usUsagePage == 1 && h.usUsage == 5)?;
            let mut len = 0;
            GetRawInputDeviceInfoW(Some(d.hDevice), RIDI_DEVICENAME, None, &mut len);
            let mut path = vec![0u16; len as usize + 1];
            len = path.len() as u32;
            let got = GetRawInputDeviceInfoW(Some(d.hDevice), RIDI_DEVICENAME, Some(path.as_mut_ptr().cast()), &mut len);
            (got != u32::MAX).then(|| (String::from_utf16_lossy(&path).trim_end_matches('\0').to_string(), name, five))
        }).collect()
    }
}
fn device(s: &Shared, ctx: &Context, path: &str, name: &str, five: bool) {
    // only read, and without taking it from the game or the program that uses it
    let Ok(h) = (unsafe { CreateFileW(&HSTRING::from(path), FILE_GENERIC_READ.0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, None) }).map(Handle) else { return };
    let Ok(done) = unsafe { CreateEventW(None, true, false, None) }.map(Handle) else { return };
    let (born, id) = (Instant::now(), Id::Device(path.into()));
    let mut b = [0u8; 1024]; // Windows refuses one that is smaller than the longest report
    while !s.stop.load(Relaxed) {
        if s.pause.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let mut o = OVERLAPPED { hEvent: done.0, ..Default::default() };
        let mut n = 0;
        // SAFETY: `b` and `o` stay in place until the read ended or was called back and waited for.
        unsafe {
            if let Err(e) = ReadFile(h.0, Some(&mut b), None, Some(&mut o)) && e.code() != windows::Win32::Foundation::ERROR_IO_PENDING.to_hresult() {
                return; // it was unplugged
            }
            let mut waited = false;
            while WaitForSingleObject(done.0, 200) != WAIT_OBJECT_0 {
                if s.stop.load(Relaxed) {
                    let _ = CancelIoEx(h.0, Some(&o));
                    waited = true;
                    break;
                }
            }
            if GetOverlappedResult(h.0, &o, &mut n, true).is_err() {
                if waited { break } else { return }
            }
        }
        let Some((now, battery)) = report(&b[..n as usize], five) else { continue };
        let at = born.elapsed().as_secs_f64();
        let mut l = lock(&s.pads);
        if !l.iter().any(|p| p.id == id) {
            l.push(Pad::new(id.clone(), Kind::PlayStation, name.into()));
        }
        let p = l.iter_mut().find(|p| p.id == id).expect("just added");
        p.rate.tick(at);
        let moved = p.now != now || p.sticks.iter().any(|s| s.rest.is_none());
        p.feed(at, now);
        p.battery = battery.or(p.battery);
        drop(l);
        // it always sends, also when nothing happens
        if moved {
            wake(ctx);
        } else {
            ctx.request_repaint_after_for(Duration::from_millis(500), ViewportId::ROOT);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn the_way_a_stick_rests_and_its_edge() {
        let mut s = Stick::default();
        let mut at = 0.0;
        let mut hold = |s: &mut Stick, v: Vec2, noise: f32, secs: f64| {
            let end = at + secs;
            while at < end {
                at += 0.004;
                s.feed(at, v + vec2((at * 91.0).sin() as f32, (at * 57.0).cos() as f32) * noise);
            }
        };
        hold(&mut s, vec2(0.05, -0.03), 0.003, 0.5);
        assert_eq!(s.rest, None, "half a second is not enough");
        hold(&mut s, vec2(0.05, -0.03), 0.003, 1.0);
        let r = s.rest.unwrap();
        assert!((0.055..0.065).contains(&r), "{r}");
        assert_eq!(s.zone(), Some(8));
        // a thumb that holds it half way is no drift, nor one that trembles
        hold(&mut s, vec2(0.7, 0.0), 0.002, 1.5);
        hold(&mut s, vec2(0.2, 0.0), 0.03, 1.5);
        assert_eq!((s.rest, s.at_rest), (Some(r), None));
        // it comes back to another place, which is worse
        hold(&mut s, vec2(-0.12, 0.0), 0.002, 1.5);
        assert_eq!(s.zone(), Some(14));
        assert!(s.at_rest.unwrap().x < -0.11);
        // the edge: a circle 4% larger than it should be
        let mut s = Stick::default();
        for n in 0..720 {
            s.feed(f64::from(n) * 0.004, 1.04 * Vec2::angled(n as f32 * 0.00873));
            assert!(n > 600 || s.error().is_none(), "{n}");
        }
        assert!((s.error().unwrap() - 0.04).abs() < 0.002 && s.turned() == 1.0);
    }
    #[test]
    fn what_the_controllers_of_sony_say() {
        use key::*;
        // DualShock 4 by cable: left stick to the left and up, cross and up on the pad, R1, L2 half way, 8 of 11 and charging
        let mut b = [0u8; 64];
        b[..10].copy_from_slice(&[1, 0, 0, 128, 128, 0x20, 0x02, 0, 128, 0]);
        b[30] = 0x18;
        let (n, p) = report(&b, false).unwrap();
        assert_eq!((n.keys, n.sticks[0]), (DOWN | PAD_UP | RB, vec2(-1.0, 1.0)));
        assert!(n.sticks[1].length() < 0.01 && (n.triggers[0] - 0.5).abs() < 0.01 && n.triggers[1] == 0.0);
        assert!((p.unwrap().0 - 8.0 / 11.0).abs() < 0.01 && p.unwrap().1);
        // the short one of Bluetooth is in the same order in both
        for five in [false, true] {
            let (n, p) = report(&[1, 128, 128, 255, 128, 0x88, 0x40, 1, 0, 255], five).unwrap();
            assert_eq!((n.keys, n.triggers, p), (UP | LS | HOME, [0.0, 1.0], None));
            assert!(n.sticks[1].x == 1.0);
        }
        // DualSense by cable
        let mut b = [0u8; 64];
        b[..11].copy_from_slice(&[1, 128, 128, 128, 255, 255, 0, 7, 0x43, 0x10, 2]);
        b[53] = 0x15;
        let (n, p) = report(&b, true).unwrap();
        assert_eq!((n.keys, n.triggers, n.sticks[1].y, p), (RIGHT | PAD_RIGHT | PAD_DOWN | BACK | TOUCH, [1.0, 0.0], -1.0, Some((0.5, true))));
        // and by Bluetooth, after one byte more
        let mut c = [0u8; 78];
        c[0] = 0x31;
        c[2..65].copy_from_slice(&b[1..]);
        assert_eq!(report(&c, true), report(&b, true));
        for bad in [&[][..], &[1], &[5; 64], &[0x11; 20], &[1, 2, 3]] {
            assert!(report(bad, false).is_none() && report(bad, true).is_none());
        }
        assert!(sony(0x0CE6).unwrap().1 && sony(0x1234).is_none());
    }
    #[test]
    fn what_xinput_says() {
        let g = XINPUT_GAMEPAD { wButtons: XINPUT_GAMEPAD_A | XINPUT_GAMEPAD_DPAD_LEFT, bLeftTrigger: 255, bRightTrigger: 0, sThumbLX: -32768, sThumbLY: 32767, sThumbRX: 0, sThumbRY: 0 };
        assert_eq!(xbox(&g), Now { keys: key::DOWN | key::PAD_LEFT, sticks: [vec2(-1.0, 1.0), Vec2::ZERO], triggers: [1.0, 0.0] });
    }
    /// Only reads. `cargo test -p dh_devices controllers_here -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn controllers_here() {
        let r = Reader::new(&Context::default());
        std::thread::sleep(Duration::from_secs(3));
        for p in r.pads() {
            println!("{:?} {} {:?} battery {:?}, rate {:?}, rest {:?}", p.kind, p.name, p.now, p.battery, p.rate.now(), p.sticks.each_ref().map(|s| s.rest));
        }
    }
}
