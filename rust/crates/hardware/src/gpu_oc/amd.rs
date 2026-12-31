//! AMD, through ADLX, the library that comes with the Radeon driver (github.com/GPUOpen-LibrariesAndSDKs/ADLX). It is what
//! AMD Software itself uses, so both show the same numbers, and the driver keeps them after a restart.
//!
//! Its objects are tables of functions; the numbers here are the places in them, from the C headers of the SDK. New
//! functions go to new tables, so a place never changes.
use super::{Card, Driver, amd_old, HEAT, No, Power, Tune, Volts, fan_at, library, reach};
use crate::fps::Maker;
use dh_core::settings;
use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::Duration;
use windows::core::{PCWSTR, s, w};

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Range {
    min: i32,
    max: i32,
    step: i32,
}
fn ok(r: i32) -> Result<(), No> {
    match r {
        // already on and already initialised are fine too
        0..=2 => Ok(()),
        12 => Err(No::NotThere),
        r => Err(No::Refused(format!("ADLX {r}"))),
    }
}
/// For what changes something: the driver says 13 while the change before this one is still going on.
fn patient(f: impl Fn() -> i32) -> Result<(), No> {
    for _ in 0..20 {
        match f() {
            13 => std::thread::sleep(super::BREATH),
            r => return ok(r),
        }
    }
    ok(13)
}
type Ptr = *mut c_void;

/// One object of the library, given back when it goes.
struct Com(Ptr);
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { method::<unsafe extern "system" fn(Ptr) -> i32>(self.0, 1)(self.0) };
    }
}
/// # Safety
/// `o` must be a live object, and `F` the type of the function at place `n` of its table.
unsafe fn method<F: Copy>(o: Ptr, n: usize) -> F {
    const { assert!(size_of::<F>() == size_of::<Ptr>()) };
    unsafe { std::mem::transmute_copy(&*(*o.cast::<*const Ptr>()).add(n)) }
}
/// The functions `(out) -> result`, which are most of them.
fn ask<T: Default>(o: Ptr, n: usize) -> Result<T, No> {
    let mut v = T::default();
    ok(unsafe { method::<unsafe extern "system" fn(Ptr, *mut T) -> i32>(o, n)(o, &mut v) })?;
    Ok(v)
}
fn tell(o: Ptr, n: usize, v: i32) -> Result<(), No> {
    patient(|| unsafe { method::<unsafe extern "system" fn(Ptr, i32) -> i32>(o, n)(o, v) })
}
/// Two limits in one question.
fn ranges(o: Ptr, n: usize) -> Result<(Range, Range), No> {
    let (mut a, mut b) = (Range::default(), Range::default());
    ok(unsafe { method::<unsafe extern "system" fn(Ptr, *mut Range, *mut Range) -> i32>(o, n)(o, &mut a, &mut b) })?;
    Ok((a, b))
}
/// Gives a list to the driver, from place `n`: whether it is good, and then to be used.
fn give(o: Ptr, n: usize, list: &Com) -> Result<(), No> {
    let mut wrong = -1i32;
    ok(unsafe { method::<unsafe extern "system" fn(Ptr, Ptr, *mut i32) -> i32>(o, n)(o, list.0, &mut wrong) })?;
    if wrong >= 0 {
        return Err(No::Refused(format!("ADLX, point {}", wrong + 1)));
    }
    patient(|| unsafe { method::<unsafe extern "system" fn(Ptr, Ptr) -> i32>(o, n + 1)(o, list.0) })
}
fn object(o: Ptr, n: usize) -> Result<Com, No> {
    let mut v: Ptr = std::ptr::null_mut();
    ok(unsafe { method::<unsafe extern "system" fn(Ptr, *mut Ptr) -> i32>(o, n)(o, &mut v) })?;
    if v.is_null() { Err(No::NotThere) } else { Ok(Com(v)) }
}
impl Com {
    fn also(&self, name: PCWSTR) -> Option<Com> {
        let mut v: Ptr = std::ptr::null_mut();
        let r = unsafe { method::<unsafe extern "system" fn(Ptr, PCWSTR, *mut Ptr) -> i32>(self.0, 2)(self.0, name, &mut v) };
        // not `then_some`: a `Com` of nothing would be given back to nobody
        (r == 0 && !v.is_null()).then(|| Com(v))
    }
    fn at(&self, n: usize, i: u32) -> Result<Com, No> {
        let mut v: Ptr = std::ptr::null_mut();
        ok(unsafe { method::<unsafe extern "system" fn(Ptr, u32, *mut Ptr) -> i32>(self.0, n)(self.0, i, &mut v) })?;
        if v.is_null() { Err(No::NotThere) } else { Ok(Com(v)) }
    }
    fn len(&self) -> u32 {
        unsafe { method::<unsafe extern "system" fn(Ptr) -> u32>(self.0, 3)(self.0) }
    }
    /// All the items of a list, by the place of its `At_`.
    fn items(&self) -> Vec<Com> {
        (0..self.len()).filter_map(|i| self.at(11, i).ok()).collect()
    }
    fn text(&self, n: usize) -> String {
        let mut p: *const c_char = std::ptr::null();
        let r = unsafe { method::<unsafe extern "system" fn(Ptr, *mut *const c_char) -> i32>(self.0, n)(self.0, &mut p) };
        if r != 0 || p.is_null() { String::new() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().trim().to_string() }
    }
}

struct System(Ptr);
unsafe impl Send for System {}
/// Open for as long as the app is: the library does not like to be opened again and again. One at a time in it.
fn system() -> Result<MutexGuard<'static, Option<System>>, No> {
    static ONE: Mutex<Option<System>> = Mutex::new(None);
    let mut g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let lib = library(w!("amdadlx64.dll"), "amdadlx64.dll").ok_or(No::NoDriver)?;
        unsafe {
            let of = |name| windows::Win32::System::LibraryLoader::GetProcAddress(lib, name).ok_or(No::NoDriver);
            let version = std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(*mut u64) -> i32>(of(s!("ADLXQueryFullVersion"))?);
            let init = std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(u64, *mut Ptr) -> i32>(of(s!("ADLXInitialize"))?);
            // the version that it has: only the oldest tables are asked for without a question
            let (mut v, mut sys) = (0u64, std::ptr::null_mut());
            ok(version(&mut v))?;
            ok(init(v, &mut sys)).map_err(|_| No::NoDriver)?;
            if sys.is_null() {
                return Err(No::NoDriver);
            }
            *g = Some(System(sys));
        }
    }
    Ok(g)
}

/// What each card left the factory with, for the drivers that do not say it. It is seen right after a reset and written down,
/// because the card keeps a tune for longer than DarkHub is open.
static FACTORY: LazyLock<Mutex<BTreeMap<String, Vec<(i32, i32)>>>> = LazyLock::new(|| Mutex::new(if cfg!(test) { BTreeMap::new() } else { settings::load(KEPT) }));
const KEPT: &str = "gpu-factory";
/// How far the numbers of right now can be trusted to be the ones of the factory.
#[derive(Clone, Copy, PartialEq)]
enum Seen {
    /// DarkHub has just reset it.
    Fresh,
    /// The driver says so, and it does not see what other programs change (issue 6 of ADLX).
    Factory,
    Changed,
}
fn normal(key: String, now: Vec<(i32, i32)>, seen: Seen) -> Option<Vec<(i32, i32)>> {
    let mut g = FACTORY.lock().unwrap_or_else(|e| e.into_inner());
    if seen != Seen::Fresh {
        return g.get(&key).cloned().or((seen == Seen::Factory).then_some(now));
    }
    if g.get(&key) != Some(&now) {
        g.insert(key, now.clone());
        if !cfg!(test) {
            let _ = settings::save(KEPT, &*g);
        }
    }
    Some(now)
}
impl Range {
    /// So much over the normal, on a step that the card has.
    fn at(self, normal: i32, by: i32) -> i32 {
        let v = (normal + by).clamp(self.min, self.max);
        if v == normal { v } else { self.min + (v - self.min) / self.step.max(1) * self.step.max(1) }
    }
    fn from(self, normal: i32) -> (i32, i32) {
        (self.min - normal, self.max - normal)
    }
}

/// One number that can be changed: its limits, what it is and what it left the factory with.
struct Dial {
    o: Com,
    set: usize,
    range: Range,
    now: i32,
    normal: i32,
}
impl Dial {
    /// Limits, value and the way to change it are one after the other from `n`. `said`: the factory value, from a driver that
    /// knows it.
    fn of(o: Com, n: usize, said: Option<i32>, key: String, seen: Seen) -> Option<Self> {
        let range: Range = ask(o.0, n).ok()?;
        let now: i32 = ask(o.0, n + 1).ok()?;
        let normal = said.or_else(|| normal(key, vec![(now, 0)], seen).map(|l| l[0].0))?;
        (range.min < range.max).then_some(Self { o, set: n + 2, range, now, normal })
    }
    fn put(&self, by: i32) -> Result<(), No> {
        tell(self.o.0, self.set, self.range.at(self.normal, by))
    }
}
/// The cards before the RX 5000 (RX 400, RX 500, Vega) have a list of states, each a clock and a voltage. Only the last one
/// moves, which is the one of a game; the others never pass it.
struct States {
    o: Com,
    /// Limits, list in use, empty list, check and set are one after the other from here.
    n: usize,
    clock: Range,
    volts: Range,
    now: Vec<(i32, i32)>,
    normal: Vec<(i32, i32)>,
}
impl States {
    fn of(o: Com, n: usize, key: String, seen: Seen) -> Option<Self> {
        let (clock, volts) = ranges(o.0, n).ok()?;
        let now: Vec<(i32, i32)> = object(o.0, n + 1).ok()?.items().iter().map(|s| Some((ask::<i32>(s.0, 3).ok()?, ask::<i32>(s.0, 5).ok()?))).collect::<Option<_>>()?;
        let normal = normal(key, now.clone(), seen).filter(|l| l.len() == now.len() && !l.is_empty())?;
        (clock.min < clock.max).then_some(Self { o, n, clock, volts, now, normal })
    }
    fn top(l: &[(i32, i32)]) -> (i32, i32) {
        l.last().copied().unwrap_or_default()
    }
    fn put(&self, clock: i32, volts: i32) -> Result<(), No> {
        let was = Self::top(&self.normal);
        let top = (self.clock.at(was.0, clock), if volts == 0 { was.1 } else { self.volts.at(was.1, volts) });
        let list = object(self.o.0, self.n + 2)?;
        let items = list.items();
        if items.len() != self.normal.len() {
            return Err(No::NotThere);
        }
        for (i, (s, l)) in items.iter().zip(&self.normal).enumerate() {
            let (clock, volts) = if i + 1 == items.len() { top } else { (l.0.min(top.0), l.1.min(top.1)) };
            tell(s.0, 4, clock)?;
            tell(s.0, 6, volts)?;
        }
        give(self.o.0, self.n + 3, &list)
    }
}
/// A clock and, in some, its voltage: the new cards have one number for each, the old ones states.
#[derive(Default)]
struct Clock {
    clock: Option<Dial>,
    volts: Option<Dial>,
    old: Option<States>,
}
impl Clock {
    /// What it is now over the normal, and from where to where it goes.
    fn clock(&self) -> Option<(i32, (i32, i32))> {
        let old = || self.old.as_ref().map(|s| (States::top(&s.now).0 - States::top(&s.normal).0, s.clock.from(States::top(&s.normal).0)));
        self.clock.as_ref().map(|d| (d.now - d.normal, d.range.from(d.normal))).or_else(old)
    }
    fn volts(&self) -> Option<(i32, Volts)> {
        let of = |r: Range, now: i32, normal: i32| (now - normal, Volts { min: r.min - normal, max: r.max - normal, step: r.step.max(1), unit: "mV" });
        let old = || self.old.as_ref().filter(|s| s.volts.min < s.volts.max).map(|s| of(s.volts, States::top(&s.now).1, States::top(&s.normal).1));
        self.volts.as_ref().map(|d| of(d.range, d.now, d.normal)).or_else(old)
    }
    fn put(&self, clock: i32, volts: i32) -> Result<(), No> {
        if let Some(s) = self.old.as_ref().filter(|_| clock != 0 || volts != 0) {
            return s.put(clock, volts);
        }
        for (by, d) in [(volts, &self.volts), (clock, &self.clock)] {
            if by != 0 {
                d.as_ref().ok_or(No::NotThere)?.put(by)?;
            }
        }
        Ok(())
    }
}
/// A copy of the same object, for a second dial on it.
fn again(o: &Com) -> Com {
    unsafe { method::<unsafe extern "system" fn(Ptr) -> i32>(o.0, 0)(o.0) };
    Com(o.0)
}

struct Gpu {
    services: Com,
    gpu: Com,
    uuid: String,
}
impl Gpu {
    fn yes(&self, n: usize) -> bool {
        let mut b = 0u8;
        let r = unsafe { method::<unsafe extern "system" fn(Ptr, Ptr, *mut u8) -> i32>(self.services.0, n)(self.services.0, self.gpu.0, &mut b) };
        r == 0 && b != 0
    }
    /// One of the four manual tunings. `has`: the place that says whether the card has it; `get`: the one that gives it.
    fn tuning(&self, has: usize, get: usize) -> Option<Com> {
        if !self.yes(has) {
            return None;
        }
        let mut v: Ptr = std::ptr::null_mut();
        let r = unsafe { method::<unsafe extern "system" fn(Ptr, Ptr, *mut Ptr) -> i32>(self.services.0, get)(self.services.0, self.gpu.0, &mut v) };
        (r == 0 && !v.is_null()).then(|| Com(v))
    }
    fn seen(&self) -> Seen {
        if self.yes(4) { Seen::Factory } else { Seen::Changed }
    }
    /// Everything as it left the factory. The driver may still be at it when it answers.
    fn reset(&self) -> Result<Seen, No> {
        patient(|| unsafe { method::<unsafe extern "system" fn(Ptr, Ptr) -> i32>(self.services.0, 5)(self.services.0, self.gpu.0) })?;
        for _ in 0..40 {
            if self.seen() == Seen::Factory {
                return Ok(Seen::Fresh);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(Seen::Changed)
    }
    fn key(&self, what: &str) -> String {
        format!("{} {what}", self.uuid)
    }
    fn core(&self, seen: Seen) -> Clock {
        let Some(o) = self.tuning(8, 14) else { return Clock::default() };
        if let Some(o) = o.also(w!("IADLXManualGraphicsTuning2")) {
            let more = o.also(w!("IADLXManualGraphicsTuning2_1"));
            let said = |n| more.as_ref().and_then(|m| ask::<i32>(m.0, n).ok());
            return Clock { clock: Dial::of(again(&o), 6, said(13), self.key("core"), seen), volts: Dial::of(o, 9, said(14), self.key("volts"), seen), old: None };
        }
        Clock { old: o.also(w!("IADLXManualGraphicsTuning1")).and_then(|o| States::of(o, 3, self.key("states"), seen)), ..Default::default() }
    }
    fn memory(&self, seen: Seen) -> Clock {
        let Some(o) = self.tuning(9, 15) else { return Clock::default() };
        if let Some(o) = o.also(w!("IADLXManualVRAMTuning2")) {
            let said = o.also(w!("IADLXManualVRAMTuning2_1")).and_then(|m| ask::<i32>(m.0, 10).ok());
            return Clock { clock: Dial::of(o, 7, said, self.key("memory"), seen), ..Default::default() };
        }
        Clock { old: o.also(w!("IADLXManualVRAMTuning1")).and_then(|o| States::of(o, 7, self.key("memory states"), seen)), ..Default::default() }
    }
    fn power(&self, seen: Seen) -> Option<Dial> {
        let o = self.tuning(11, 17)?.also(w!("IADLXManualPowerTuning"))?;
        let said = o.also(w!("IADLXManualPowerTuning1")).and_then(|m| ask::<i32>(m.0, 10).ok());
        // a power with less and more on each side of zero is counted from the normal
        let said = said.or_else(|| ask::<Range>(o.0, 3).ok().filter(|r| r.min < 0 && r.max >= 0).map(|_| 0));
        Dial::of(o, 3, said, self.key("power"), seen)
    }
    fn fan(&self) -> Option<Fan> {
        let o = self.tuning(10, 16)?.also(w!("IADLXManualFanTuning"))?;
        let (speed, heat) = ranges(o.0, 3).ok()?;
        (speed.min < speed.max && heat.min <= heat.max).then_some(Fan { o, speed, heat })
    }
    /// The curve of the person: only when the one of the factory is known and is another. Taken for one of the person, the
    /// factory curve would be written back as a manual one, and the fans would never stop again.
    fn curve(&self, fan: Option<&Fan>, seen: Seen) -> Option<[u8; 5]> {
        let now = fan?.now()?;
        let pairs: Vec<(i32, i32)> = HEAT.into_iter().zip(now).map(|(h, s)| (h.into(), s.into())).collect();
        normal(self.key("fan"), pairs.clone(), seen).filter(|n| *n != pairs).map(|_| now)
    }
    fn card(&self, seen: Seen) -> Card {
        let (core, memory) = (self.core(seen), self.memory(seen));
        let power = self.power(seen);
        let fan = self.fan();
        // "+15 %" of its own program is 115 % here, beside the watts of the others
        let whole = |p: &Dial| if p.normal == 0 { 100 } else { 0 };
        Card {
            uuid: self.uuid.clone(),
            name: self.gpu.text(7),
            maker: Maker::Amd,
            now: Tune {
                core: core.clock().map_or(0, |c| c.0),
                memory: memory.clock().map_or(0, |c| c.0),
                volts: core.volts().map_or(0, |v| v.0),
                power: power.as_ref().filter(|p| p.now != p.normal).map(|p| (p.now + whole(p)).max(0) as u32),
                cap: None,
                fan: self.curve(fan.as_ref(), seen),
            },
            core: core.clock().map(|c| c.1),
            memory: memory.clock().map(|c| c.1),
            memory_unit: "MHz",
            power: power.as_ref().map(|p| Power { min: (p.range.min + whole(p)).max(0) as u32, normal: (p.normal + whole(p)).max(0) as u32, max: (p.range.max + whole(p)).max(0) as u32, unit: "%" }),
            volts: core.volts().map(|v| v.1),
            fan: fan.as_ref().map(|f| (f.speed.min.clamp(0, 100) as u8, f.speed.max.clamp(0, 100) as u8)),
            own_fan: false,
            keeps: true,
            top: 0,
            points: vec![],
        }
    }
    /// Whether the card is with `t`: a driver may take a number and not keep it.
    fn holds(&self, t: Tune) -> bool {
        (0..10).any(|n| {
            std::thread::sleep(Duration::from_millis(if n == 0 { 0 } else { 100 }));
            let now = self.card(Seen::Changed).now;
            // a step of the card is less than ten
            [(t.core, now.core), (t.memory, now.memory), (t.volts, now.volts)].iter().all(|(a, b)| (a - b).abs() < 10) && t.power.is_some() == now.power.is_some() && t.power.zip(now.power).is_none_or(|(a, b)| a.abs_diff(b) < 3)
        })
    }
    fn put(&self, t: Tune) -> Result<(), No> {
        // from the factory every time: what is not changed here is normal, whatever another program left. It also turns off the
        // tuning of one click, with which nothing else is taken
        let seen = self.reset()?;
        // read before anything changes, and written down as the normal ones
        let dials = (self.core(seen), self.memory(seen), self.power(seen));
        self.curve(self.fan().as_ref(), seen);
        if t.is_normal() && seen == Seen::Fresh {
            return Ok(());
        }
        let r = self.change(t, dials).and_then(|()| if self.holds(t) { Ok(()) } else { Err(No::Ignored) });
        if r.is_err() && !t.is_normal() {
            let _ = self.reset();
        }
        r
    }
    fn change(&self, t: Tune, (core, memory, power): (Clock, Clock, Option<Dial>)) -> Result<(), No> {
        // the fans first: there are drivers that give the clocks back when the fans change (issue 16 of ADLX)
        if let Some(f) = t.fan {
            self.fan().ok_or(No::NotThere)?.put(f)?;
        }
        if let Some(v) = t.power {
            let p = power.ok_or(No::NotThere)?;
            p.put(v as i32 - p.normal - if p.normal == 0 { 100 } else { 0 })?;
        }
        core.put(t.core, t.volts)?;
        memory.put(t.memory, 0)
    }
}
/// The curve that the card itself follows: a few points of heat and speed.
struct Fan {
    o: Com,
    speed: Range,
    heat: Range,
}
impl Fan {
    fn now(&self) -> Option<[u8; 5]> {
        let l: Vec<(f32, f32)> = object(self.o.0, 4).ok()?.items().iter().filter_map(|s| Some((ask::<i32>(s.0, 5).ok()? as f32, ask::<i32>(s.0, 3).ok()? as f32))).collect();
        (l.len() > 1).then(|| HEAT.map(|h| reach(&l, f32::from(h)).round().clamp(0.0, 100.0) as u8))
    }
    fn put(&self, f: [u8; 5]) -> Result<(), No> {
        // the card stops its fans by itself when it is cold: only with a curve that starts at zero
        if ask::<u8>(self.o.0, 8).unwrap_or(0) != 0 {
            let stop = u8::from(f[0] == 0);
            patient(|| unsafe { method::<unsafe extern "system" fn(Ptr, u8) -> i32>(self.o.0, 10)(self.o.0, stop) })?;
        }
        let list = object(self.o.0, 5)?;
        let items = list.items();
        if items.len() < 2 {
            return Err(No::NotThere);
        }
        let last = items.len() - 1;
        for (i, s) in items.iter().enumerate() {
            // as many points as the card has, from the first of ours to the last
            let h = f32::from(HEAT[0]) + f32::from(HEAT[4] - HEAT[0]) * i as f32 / last as f32;
            tell(s.0, 6, (h.round() as i32).clamp(self.heat.min, self.heat.max))?;
            tell(s.0, 4, (fan_at(f, h) as i32).clamp(self.speed.min, self.speed.max))?;
        }
        give(self.o.0, 6, &list)
    }
}

fn gpus(sys: Ptr) -> Result<Vec<Gpu>, No> {
    let mut l: Vec<(i32, Com)> = object(sys, 1)?.items().into_iter().map(|g| (ask::<i32>(g.0, 5).unwrap_or(0), g)).collect();
    // 2 is a card, 1 the graphics inside the processor
    l.sort_by_key(|x| x.0 != 2);
    let mut out: Vec<Gpu> = vec![];
    for (_, gpu) in l {
        let name = gpu.text(9);
        // two of the same model may have the same name
        let twins = out.iter().filter(|g| g.uuid.split('#').next() == name.split('#').next()).count();
        out.push(Gpu { services: object(sys, 8)?, uuid: if twins == 0 { name } else { format!("{name}#{}", twins + 1) }, gpu });
    }
    Ok(out)
}
fn all<T>(f: impl Fn(Vec<Gpu>) -> Result<T, No>) -> Result<T, No> {
    let mut last = No::NoDriver;
    for _ in 0..2 {
        let mut g = system()?;
        match gpus(g.as_ref().ok_or(No::NoDriver)?.0) {
            Ok(l) => return f(l),
            // the driver was changed under it: it is opened again
            Err(e) => (last, *g) = (e, None),
        }
    }
    Err(last)
}
pub struct Amd;
impl Driver for Amd {
    fn cards(&self) -> Result<Vec<Card>, No> {
        let new = all(|l| Ok(l.iter().map(|g| g.card(g.seen())).collect::<Vec<_>>()));
        // what ADLX does not know, or knows and cannot change, may still answer to the library from before it
        let Ok(old) = amd_old::cards() else { return new };
        let mut l = new.unwrap_or_default();
        let (some, none): (Vec<_>, Vec<_>) = old.into_iter().filter(|o| !l.iter().any(|c| c.has_something() && c.name == o.name)).partition(Card::has_something);
        l.retain(|c| c.has_something() || !some.iter().any(|o| o.name == c.name));
        l.extend(some);
        if l.is_empty() {
            l = none;
        }
        Ok(l)
    }
    fn heat(&self, c: &Card) -> Option<f32> {
        amd_old::mine(c).then(|| amd_old::heat(c))?
    }
    fn spin(&self, c: &Card, percent: Option<u8>) -> Result<(), No> {
        if amd_old::mine(c) { amd_old::spin(c, percent) } else { Err(No::NotThere) }
    }
    fn put(&self, c: &Card, t: Tune) -> Result<(), No> {
        if amd_old::mine(c) {
            return amd_old::put(c, t);
        }
        all(|l| l.iter().find(|x| x.uuid == c.uuid).ok_or(No::NoDriver)?.put(t))
    }
}

/// Over a driver of paper, built from the headers of AMD: `paper/build.ps1`. Without it there is nothing to try, and a real
/// card is never touched.
#[test]
fn paper_radeon() {
    if std::env::var_os("DH_PAPER_DRIVERS").is_none() {
        return;
    }
    let lib = library(w!("amdadlx64.dll"), "amdadlx64.dll").unwrap();
    let get = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(i32) -> i32>(windows::Win32::System::LibraryLoader::GetProcAddress(lib, s!("paper_get")).unwrap()) };
    let is = |n| unsafe { get(n) };
    let l = Amd.cards().unwrap();
    assert_eq!(l.iter().map(|c| (c.name.as_str(), c.has_something())).collect::<Vec<_>>(), [("AMD Radeon RX 7800 XT", true), ("AMD Radeon(TM) Graphics", false), ("AMD Radeon R5 220", true), ("AMD Radeon R7 260X", true)]);
    let c = &l[0];
    assert_eq!((c.uuid.as_str(), c.core, c.memory, c.fan), ("PCI\\VEN_1002&DEV_747E", Some((-2300, 500)), Some((0, 250)), Some((15, 100))));
    assert_eq!(c.volts, Some(Volts { min: -450, max: 0, step: 5, unit: "mV" }));
    assert_eq!(c.power, Some(Power { min: 90, normal: 100, max: 115, unit: "%" }));
    assert!(c.now.is_normal(), "{:?}", c.now);
    let t = Tune { core: 102, memory: 101, volts: -72, power: Some(110), cap: None, fan: Some([20, 40, 55, 70, 90]) }.within(c);
    Amd.put(c, t).unwrap();
    assert_eq!([0, 1, 2, 3, 4, 5].map(is), [2900, 1075, 2600, 10, 0, 1], "on the steps of the card, and the fans never stop");
    assert_eq!([7, 8, 9, 10].map(is), [20, 90, 40, 85]);
    let again = Amd.cards().unwrap().remove(0);
    // the driver of this one does not say its normal power, and zero is it
    assert_eq!(again.now, Tune { core: 100, memory: 100, volts: -75, power: Some(110), cap: None, fan: Some([20, 40, 54, 70, 90]) });
    // something that the card refuses leaves it as it left the factory
    assert!(Amd.put(c, Tune { fan: Some([90, 80, 70, 60, 50]), core: 100, ..Default::default() }).is_err());
    assert_eq!([0, 5].map(is), [2800, 0]);
    Amd.put(c, t).unwrap();
    Amd.put(c, Tune::default()).unwrap();
    assert_eq!([0, 1, 2, 3, 4, 5].map(is), [2800, 1150, 2500, 0, 1, 0]);
    assert_eq!(is(6), 0, "every object was given back");

    // the other generations, and what real drivers do
    let be = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(i32, i32)>(windows::Win32::System::LibraryLoader::GetProcAddress(lib, s!("paper_be")).unwrap()) };
    let leave = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(i32, i32)>(windows::Win32::System::LibraryLoader::GetProcAddress(lib, s!("paper_leave")).unwrap()) };
    let state = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(i32, i32, i32) -> i32>(windows::Win32::System::LibraryLoader::GetProcAddress(lib, s!("paper_state")).unwrap()) };
    let be = |kind, how| {
        FACTORY.lock().unwrap().clear();
        unsafe { be(kind, how) }
    };
    let card = || Amd.cards().unwrap().remove(0);
    const OLD: i32 = 1;
    let t = Tune { core: 100, memory: 100, volts: -50, power: Some(110), ..Default::default() };
    // RX 9000: the numbers are offsets already
    be(1, 0);
    let c = card();
    assert_eq!((c.name.as_str(), c.core, c.memory, c.volts.map(|v| (v.min, v.max))), ("AMD Radeon RX 9070 XT", Some((-500, 1000)), Some((0, 282)), Some((-200, 0))));
    Amd.put(&c, t).unwrap();
    assert_eq!([0, 1, 2, 3].map(is), [100, -50, 2618, 10]);
    assert_eq!(card().now, t);
    // RX 500: only the last state moves, and the ones before it never pass it
    be(2, 0);
    let c = card();
    assert_eq!((c.core, c.memory, c.volts.map(|v| (v.min, v.max))), (Some((-1066, 634)), Some((-1700, 250)), Some((-400, 50))));
    assert!(c.now.is_normal());
    let top = |list| unsafe { [state(list, if list == 0 { 7 } else { 2 }, 0), state(list, if list == 0 { 7 } else { 2 }, 1)] };
    Amd.put(&c, Tune { core: 54, memory: 100, volts: -100, power: Some(110), ..Default::default() }).unwrap();
    assert_eq!((top(0), top(2), unsafe { state(0, 6, 1) }, unsafe { state(0, 6, 0) }), ([1420, 1050], [2100, 950], 1050, 1300));
    let now = card().now;
    assert_eq!((now.core, now.memory, now.volts, now.power), (54, 100, -100, Some(110)));
    Amd.put(&c, Tune { core: -200, ..Default::default() }).unwrap();
    assert_eq!((top(0), unsafe { state(0, 4, 0) }, unsafe { state(0, 6, 0) }), ([1160, 1150], 1160, 1160));
    Amd.put(&c, Tune::default()).unwrap();
    assert_eq!((top(0), top(2)), ([1366, 1150], [2000, 950]));
    // every generation, with each habit of a driver: the same result, and all of it comes off
    for kind in 0..3 {
        for how in [OLD, 2, 4, 8, 32, 64, 1 | 2 | 4 | 8 | 32 | 64] {
            be(kind, how);
            // the first look is at a card that another program may have changed; the put makes it known
            let c = card();
            Amd.put(&c, Tune::default()).unwrap();
            let c = card();
            let (now, fan) = (Tune { volts: -50, core: if kind == 2 { 54 } else { 100 }, ..t }, Some([20, 40, 55, 70, 90]));
            Amd.put(&c, Tune { fan, ..now }).unwrap_or_else(|e| panic!("{kind} {how}: {e:?}"));
            assert_eq!(Tune { fan: None, ..card().now }, now, "{kind} {how}");
            // twice the same is not twice as much
            Amd.put(&c, now).unwrap();
            assert_eq!(card().now, now, "{kind} {how}");
            Amd.put(&c, Tune::default()).unwrap();
            assert!(card().now.is_normal() && is(5) == 0, "{kind} {how}");
        }
        // it says yes and changes nothing: nobody is told that it worked
        be(kind, 16);
        assert_eq!(Amd.put(&card(), t), Err(No::Ignored));
    }
    // changed before DarkHub came, by a driver that does not know the normal: nothing is offered blind, and the reset finds it
    be(0, OLD);
    unsafe { leave(3000, 2600) };
    let c = card();
    assert_eq!((c.core, c.memory, c.now.fan), (None, None, None));
    Amd.put(&c, Tune::default()).unwrap();
    assert_eq!(card().core, Some((-2300, 500)));
    unsafe { leave(3000, 2600) };
    assert_eq!((card().now.core, card().now.memory), (200, 100), "known from then on");
    // the numbers of AMD Software give place to the ones of DarkHub, whole
    Amd.put(&card(), t).unwrap();
    assert_eq!(card().now, t);
    // anything at all, held to what the card says that it takes
    let mut r = super::dice(7);
    for kind in 0..3 {
        be(kind, 0);
        for n in 0..300 {
            let c = card();
            let t = super::any_tune(&mut r).within(&c);
            Amd.put(&c, t).unwrap_or_else(|e| panic!("{kind} {n} {t:?}: {e:?}"));
            let now = card().now;
            // the points of the card are at other temperatures: the curve comes back between them, never colder at the end
            let cool = now.fan.zip(t.fan).is_none_or(|(a, b)| a[4] >= super::HOT.min(b[4]) && a.windows(2).all(|w| w[0] <= w[1]));
            assert!(now.near(&Tune { fan: now.fan, ..t }) && now.fan.is_some() == t.fan.is_some() && cool, "{kind} {n}: {t:?} and the card has {now:?}");
        }
        Amd.put(&card(), Tune::default()).unwrap();
        assert!(card().now.is_normal(), "{kind}");
    }
    be(0, 0);
    assert_eq!(is(6), 0, "every object was given back");
}
