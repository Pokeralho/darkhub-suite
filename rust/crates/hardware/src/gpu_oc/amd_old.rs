//! Radeon cards from before ADLX (HD 5000 to R9 300, and an R5 220), through ADL: the library that every Radeon driver
//! brought for fifteen years (github.com/GPUOpen-LibrariesAndSDKs/display-library). Overdrive 5 is of the older ones,
//! Overdrive 6 of the ones after them; from Overdrive 7 on, ADLX does it.
//!
//! These drivers do not keep the numbers after a restart and cannot follow a curve: DarkHub does both.
use super::{Card, No, Power, Tune, Volts, library};
use crate::fps::Maker;
use std::ffi::{CStr, c_char, c_void};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::GetProcAddress;
use windows::core::{PCSTR, s, w};

/// Every card of here has a name that begins with this.
const MARK: &str = "adl ";
const PERCENT: i32 = 1;
const USER: i32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
struct Adapter {
    size: i32,
    index: i32,
    udid: [c_char; 256],
    bus: i32,
    device: i32,
    function: i32,
    vendor: i32,
    name: [c_char; 256],
    display: [c_char; 256],
    present: i32,
    exist: i32,
    path: [c_char; 256],
    path_ext: [c_char; 256],
    pnp: [c_char; 256],
    os_index: i32,
}
extern "system" fn room(n: i32) -> *mut c_void {
    // only for the calls that give a list back, and none of them is made here
    std::alloc::Layout::from_size_align(n.max(1) as usize, 16).map_or(std::ptr::null_mut(), |l| unsafe { std::alloc::alloc_zeroed(l) }.cast())
}
fn ok(r: i32) -> Result<(), No> {
    match r {
        0.. => Ok(()),
        -8 => Err(No::NotThere),
        r => Err(No::Refused(format!("ADL {r}"))),
    }
}

/// The library, open since the first time that it answered.
#[derive(Clone, Copy)]
struct Adl(HMODULE);
unsafe impl Send for Adl {}
impl Adl {
    /// # Safety
    /// `F` must be the type of the function `name`.
    unsafe fn of<F: Copy>(self, name: PCSTR) -> Result<F, No> {
        const { assert!(size_of::<F>() == size_of::<usize>()) };
        let f = unsafe { GetProcAddress(self.0, name) }.ok_or(No::NotThere)?;
        Ok(unsafe { std::mem::transmute_copy(&f) })
    }
    fn open() -> Option<Self> {
        let me = Self(library(w!("atiadlxx.dll"), "atiadlxx.dll")?);
        let make: unsafe extern "system" fn(extern "system" fn(i32) -> *mut c_void, i32) -> i32 = unsafe { me.of(s!("ADL_Main_Control_Create")) }.ok()?;
        ok(unsafe { make(room, 1) }).ok().map(|()| me)
    }
    /// The functions `(card, out)`.
    fn ask(self, name: PCSTR, card: i32, out: &mut [i32]) -> Result<(), No> {
        ok(unsafe { self.of::<unsafe extern "system" fn(i32, *mut i32) -> i32>(name)?(card, out.as_mut_ptr()) })
    }
    /// The functions `(card, which, in or out)`.
    fn ask_of(self, name: PCSTR, card: i32, which: i32, out: &mut [i32]) -> Result<(), No> {
        ok(unsafe { self.of::<unsafe extern "system" fn(i32, i32, *mut i32) -> i32>(name)?(card, which, out.as_mut_ptr()) })
    }
    fn tell(self, name: PCSTR, card: i32, v: i32) -> Result<(), No> {
        ok(unsafe { self.of::<unsafe extern "system" fn(i32, i32) -> i32>(name)?(card, v) })
    }
    fn pair(self, name: PCSTR, card: i32) -> Result<(i32, i32), No> {
        let (mut a, mut b) = (0, 0);
        ok(unsafe { self.of::<unsafe extern "system" fn(i32, *mut i32, *mut i32) -> i32>(name)?(card, &mut a, &mut b) })?;
        Ok((a, b))
    }
    fn cards(self) -> Result<Vec<Old>, No> {
        let mut n = 0;
        ok(unsafe { self.of::<unsafe extern "system" fn(*mut i32) -> i32>(s!("ADL_Adapter_NumberOfAdapters_Get"))?(&mut n) })?;
        if !(1..=512).contains(&n) {
            return Ok(vec![]);
        }
        let mut l = vec![unsafe { std::mem::zeroed::<Adapter>() }; n as usize];
        let bytes = size_of_val(&l[..]) as i32;
        l.iter_mut().for_each(|a| a.size = size_of::<Adapter>() as i32);
        ok(unsafe { self.of::<unsafe extern "system" fn(*mut Adapter, i32) -> i32>(s!("ADL_Adapter_AdapterInfo_Get"))?(l.as_mut_ptr(), bytes) })?;
        // one line for each output of each card, and the ones in use first
        l.sort_by_key(|a| a.present == 0);
        let mut out: Vec<Old> = vec![];
        for a in l.iter().filter(|a| matches!(a.vendor, 1002 | 0x1002)) {
            if out.iter().any(|o| o.place == (a.bus, a.device)) {
                continue;
            }
            let (mut yes, mut on, mut version) = (0, 0, 0);
            let caps = unsafe { self.of::<unsafe extern "system" fn(i32, *mut i32, *mut i32, *mut i32) -> i32>(s!("ADL_Overdrive_Caps")) }?;
            if ok(unsafe { caps(a.index, &mut yes, &mut on, &mut version) }).is_err() || yes == 0 || !(5..=6).contains(&version) {
                continue;
            }
            let mut name = a.name;
            name[255] = 0;
            let name = unsafe { CStr::from_ptr(name.as_ptr()) }.to_string_lossy().trim().to_string();
            out.push(Old { adl: self, index: a.index, place: (a.bus, a.device), six: version == 6, name });
        }
        Ok(out)
    }
}

/// The least, the most and the step of a number.
type Range = [i32; 3];
/// The states of a card, from the one of rest to the one of games: 10 kHz, 10 kHz and mV.
type Levels = Vec<[i32; 3]>;
struct Clocks {
    core: Range,
    memory: Range,
    volts: Range,
    normal: Levels,
    now: Levels,
}
/// `None`: the driver does not let this number move.
fn span([min, max, _]: Range, normal: i32, by: i32) -> Option<(i32, i32)> {
    (min < max && (min..=max).contains(&normal)).then(|| ((min - normal) / by, (max - normal) / by)).filter(|r| r.0 < r.1)
}
/// Some cards write the number of a table where the voltage should be.
fn real(r: Range) -> Range {
    if (500..=1500).contains(&r[0]) && (500..=1500).contains(&r[1]) { r } else { [0; 3] }
}
fn held(v: i32, [min, max, step]: Range) -> i32 {
    (min + (v - min + step.max(1) / 2) / step.max(1) * step.max(1)).clamp(min, max)
}
impl Clocks {
    fn top(l: &Levels) -> [i32; 3] {
        l.last().copied().unwrap_or_default()
    }
    /// Only the state of games moves; the others never go over it.
    fn with(&self, t: Tune) -> Levels {
        let (mut l, n) = (self.normal.clone(), Self::top(&self.normal));
        let to = |v: i32, by: i32, of: i32, r: Range| if v == 0 || span(r, of, by).is_none() { of } else { held(of + v * by, r) };
        let top = [to(t.core, 100, n[0], self.core), to(t.memory, 100, n[1], self.memory), to(t.volts, 1, n[2], self.volts)];
        for x in &mut l {
            for i in 0..3 {
                x[i] = x[i].min(top[i]);
            }
        }
        if let Some(x) = l.last_mut() {
            *x = top;
        }
        l
    }
}

struct Old {
    adl: Adl,
    index: i32,
    place: (i32, i32),
    six: bool,
    name: String,
}
impl Old {
    fn uuid(&self) -> String {
        format!("{MARK}{}.{} {}", self.place.0, self.place.1, self.name)
    }
    fn clocks(&self) -> Result<Clocks, No> {
        if self.six {
            let mut c = [0; 11];
            self.adl.ask(s!("ADL_Overdrive6_Capabilities_Get"), self.index, &mut c)?;
            let n = c[2].clamp(2, 16) as usize;
            // 0x20: the ranges are percents, of cards that ADLX takes care of
            let r = |bit: i32, at: usize| if c[0] & bit != 0 && c[0] & 0x20 == 0 { [c[at], c[at + 1], c[at + 2]] } else { [0; 3] };
            let state = |kind| {
                let mut b = vec![0; 3 + 2 * n];
                b[0] = n as i32;
                self.adl.ask_of(s!("ADL_Overdrive6_StateInfo_Get"), self.index, kind, &mut b)?;
                Ok::<Levels, No>(b[3..].chunks_exact(2).map(|x| [x[0], x[1], 0]).collect())
            };
            let normal = state(1)?;
            // 4: the numbers of the person; the driver has none before the first time
            let now = state(4).ok().filter(|l| Clocks::top(l)[0] > 0).unwrap_or_else(|| normal.clone());
            return Ok(Clocks { core: r(1, 3), memory: r(2, 6), volts: [0; 3], normal, now });
        }
        let mut p = [0; 14];
        p[0] = 56;
        self.adl.ask(s!("ADL_Overdrive5_ODParameters_Get"), self.index, &mut p)?;
        let n = p[1];
        if !(1..=16).contains(&n) {
            return Err(No::NotThere);
        }
        let state = |normal| {
            let mut b = vec![0; 2 + 3 * n as usize];
            b[0] = 4 * b.len() as i32;
            self.adl.ask_of(s!("ADL_Overdrive5_ODPerformanceLevels_Get"), self.index, normal, &mut b)?;
            Ok::<Levels, No>(b[2..].chunks_exact(3).map(|x| [x[0], x[1], x[2]]).collect())
        };
        let r = |at: usize| [p[at], p[at + 1], p[at + 2]];
        Ok(Clocks { core: r(5), memory: r(8), volts: real(r(11)), normal: state(1)?, now: state(0)? })
    }
    fn set(&self, l: &Levels) -> Result<(), No> {
        if self.six {
            // the least and the most, and not one for each state
            let ends = [l.first(), l.last()].map(|x| x.copied().unwrap_or_default());
            let mut b = vec![2, 0, 0, ends[0][0], ends[0][1], ends[1][0], ends[1][1]];
            return self.adl.ask_of(s!("ADL_Overdrive6_State_Set"), self.index, 1, &mut b);
        }
        let mut b = vec![8 + 12 * l.len() as i32, 0];
        b.extend(l.iter().flatten());
        self.adl.ask(s!("ADL_Overdrive5_ODPerformanceLevels_Set"), self.index, &mut b)
    }
    /// Percent over and under the normal: the range, what is on and what it left the factory with.
    fn power(&self) -> Option<(Range, i32, i32)> {
        let names = if self.six { [s!("ADL_Overdrive6_PowerControl_Caps"), s!("ADL_Overdrive6_PowerControlInfo_Get"), s!("ADL_Overdrive6_PowerControl_Get")] } else { [s!("ADL_Overdrive5_PowerControl_Caps"), s!("ADL_Overdrive5_PowerControlInfo_Get"), s!("ADL_Overdrive5_PowerControl_Get")] };
        let (mut yes, mut r) = ([0], [0; 5]);
        self.adl.ask(names[0], self.index, &mut yes).ok().filter(|()| yes[0] != 0)?;
        self.adl.ask(names[1], self.index, &mut r).ok()?;
        let (now, normal) = self.adl.pair(names[2], self.index).ok()?;
        (r[0] < r[1] && r[0] > -100 && (r[0]..=r[1]).contains(&normal)).then_some(([r[0], r[1], r[2]], now, normal))
    }
    fn fan(&self) -> Option<(u8, u8)> {
        let (yes, min, max) = if self.six {
            let mut c = [0; 7];
            self.adl.ask(s!("ADL_Overdrive6_ThermalController_Caps"), self.index, &mut c).ok()?;
            (c[0] & 0x200 != 0, c[1], c[2])
        } else {
            let mut c = [24, 0, 0, 0, 0, 0];
            self.adl.ask_of(s!("ADL_Overdrive5_FanSpeedInfo_Get"), self.index, 0, &mut c).ok()?;
            (c[1] & 2 != 0, c[2], c[3])
        };
        (yes && 0 <= min && min < max && max <= 100).then_some((min as u8, max as u8))
    }
    fn card(&self) -> Card {
        let c = self.clocks().ok();
        let (n, x) = c.as_ref().map_or(([0; 3], [0; 3]), |c| (Clocks::top(&c.normal), Clocks::top(&c.now)));
        let of = |r: fn(&Clocks) -> Range, i: usize, by| c.as_ref().and_then(|c| span(r(c), n[i], by));
        let (core, memory, volts) = (of(|c| c.core, 0, 100), of(|c| c.memory, 1, 100), of(|c| c.volts, 2, 1));
        let power = self.power();
        Card {
            uuid: self.uuid(),
            name: self.name.clone(),
            maker: Maker::Amd,
            now: Tune {
                core: core.map_or(0, |_| (x[0] - n[0]) / 100),
                memory: memory.map_or(0, |_| (x[1] - n[1]) / 100),
                volts: volts.map_or(0, |_| x[2] - n[2]),
                power: power.filter(|p| p.1 != p.2).map(|p| (100 + p.1).max(0) as u32),
                cap: None,
                fan: None,
            },
            core,
            memory,
            memory_unit: "MHz",
            power: power.map(|(r, _, n)| Power { min: (100 + r[0]) as u32, normal: (100 + n) as u32, max: (100 + r[1]) as u32, unit: "%" }),
            volts: volts.map(|v| Volts { min: v.0, max: v.1, step: c.as_ref().map_or(1, |c| c.volts[2].max(1)), unit: "mV" }),
            fan: self.fan(),
            own_fan: true,
            keeps: false,
            top: 0,
            points: vec![],
        }
    }
    fn put(&self, t: Tune) -> Result<(), No> {
        let power = match self.power() {
            Some((r, now, normal)) if t.power.map_or(normal, |w| held(w as i32 - 100, r)) != now => {
                let want = t.power.map_or(normal, |w| held(w as i32 - 100, r));
                self.adl.tell(if self.six { s!("ADL_Overdrive6_PowerControl_Set") } else { s!("ADL_Overdrive5_PowerControl_Set") }, self.index, want)
            }
            _ => Ok(()),
        };
        // the clocks go back to normal also when the power refuses to; nothing else goes on without it
        if (t.core, t.memory, t.volts) != (0, 0, 0) {
            power.clone()?;
        }
        self.levels(t).and(power)
    }
    fn levels(&self, t: Tune) -> Result<(), No> {
        let c = match self.clocks() {
            Ok(c) => c,
            // a card with nothing but fans or power
            Err(No::NotThere) if t.core == 0 && t.memory == 0 && t.volts == 0 => return Ok(()),
            Err(e) => return Err(e),
        };
        let want = c.with(t);
        if Clocks::top(&want) == Clocks::top(&c.now) {
            return Ok(());
        }
        self.set(&want)?;
        // the driver says yes also to what it leaves as it was
        let (w, kept) = (Clocks::top(&want), |x: [i32; 3], w: [i32; 3]| (x[0] - w[0]).abs() < 1000 && (x[1] - w[1]).abs() < 1000 && (x[2] - w[2]).abs() < 10);
        for _ in 0..10 {
            if self.clocks().is_ok_and(|c| kept(Clocks::top(&c.now), w)) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(No::Ignored)
    }
    fn heat(&self) -> Option<f32> {
        let mut t = [8, 0];
        let v = if self.six {
            self.adl.ask(s!("ADL_Overdrive6_Temperature_Get"), self.index, &mut t).ok()?;
            t[0]
        } else {
            self.adl.ask_of(s!("ADL_Overdrive5_Temperature_Get"), self.index, 0, &mut t).ok()?;
            t[1]
        };
        Some(v as f32 / 1000.0).filter(|t| (1.0..130.0).contains(t))
    }
    fn spin(&self, percent: Option<u8>) -> Result<(), No> {
        match (percent, self.six) {
            (Some(p), true) => self.adl.ask(s!("ADL_Overdrive6_FanSpeed_Set"), self.index, &mut [PERCENT, p.into(), 0, 0]),
            (Some(p), false) => self.adl.ask_of(s!("ADL_Overdrive5_FanSpeed_Set"), self.index, 0, &mut [16, PERCENT, p.into(), USER]),
            (None, true) => ok(unsafe { self.adl.of::<unsafe extern "system" fn(i32) -> i32>(s!("ADL_Overdrive6_FanSpeed_Reset"))?(self.index) }),
            (None, false) => self.adl.tell(s!("ADL_Overdrive5_FanSpeedToDefault_Set"), self.index, 0),
        }
    }
}

fn open() -> MutexGuard<'static, Option<Adl>> {
    static ONE: Mutex<Option<Adl>> = Mutex::new(None);
    let mut g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        *g = Adl::open();
    }
    g
}
fn with<T>(c: &Card, f: impl FnOnce(&Old) -> Result<T, No>) -> Result<T, No> {
    let g = open();
    f(g.ok_or(No::NoDriver)?.cards()?.iter().find(|o| o.uuid() == c.uuid).ok_or(No::NoDriver)?)
}
pub fn cards() -> Result<Vec<Card>, No> {
    let g = open();
    Ok(g.ok_or(No::NoDriver)?.cards()?.iter().map(Old::card).collect())
}
/// Whether this card came from here.
pub fn mine(c: &Card) -> bool {
    c.uuid.starts_with(MARK)
}
pub fn put(c: &Card, t: Tune) -> Result<(), No> {
    with(c, |o| o.put(t))
}
pub fn heat(c: &Card) -> Option<f32> {
    with(c, |o| o.heat().ok_or(No::NotThere)).ok()
}
pub fn spin(c: &Card, percent: Option<u8>) -> Result<(), No> {
    with(c, |o| o.spin(percent))
}

#[test]
fn only_the_clocks_of_games_move() {
    let l = vec![[15700, 20000, 900], [40000, 53300, 1000], [62500, 53300, 1100]];
    let c = Clocks { core: [10000, 80000, 500], memory: [15000, 80000, 500], volts: [900, 1200, 25], normal: l.clone(), now: l };
    assert_eq!(c.with(Tune { core: 53, memory: 40, ..Default::default() }), [[15700, 20000, 900], [40000, 53300, 1000], [68000, 57500, 1100]], "on the steps");
    assert_eq!(c.with(Tune { core: -325, volts: -150, ..Default::default() }), [[15700, 20000, 900], [30000, 53300, 950], [30000, 53300, 950]], "none over the one of games");
    assert_eq!(c.with(Tune::default()), c.normal);
    assert_eq!((span(c.core, 62500, 100), span([0; 3], 1100, 1), real([0xff01, 0xff08, 1])), (Some((-525, 175)), None, [0; 3]));
}
#[test]
fn paper_old_radeon() {
    if std::env::var_os("DH_PAPER_DRIVERS").is_none() {
        return;
    }
    let l = cards().unwrap();
    assert_eq!(l.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["AMD Radeon R5 220", "AMD Radeon R7 260X"], "one of each, not one for each output");
    for (c, core, power) in [(&l[0], (-525, 175), None), (&l[1], (-800, 200), Some(Power { min: 80, normal: 100, max: 120, unit: "%" }))] {
        assert_eq!((c.core, c.power, c.fan, heat(c)), (Some(core), power, Some((20, 100)), Some(51.0)), "{}", c.name);
        assert!(c.now.is_normal() && c.memory.is_some() && mine(c));
        let t = Tune { core: 50, memory: 40, power: power.map(|_| 110), ..Default::default() };
        put(c, t).unwrap();
        let now = |c: &Card| cards().unwrap().into_iter().find(|x| x.uuid == c.uuid).unwrap().now;
        let on = now(c);
        assert!((on.core, on.power) == (50, t.power) && (on.memory - 40).abs() < 5, "{on:?}");
        put(c, Tune::default()).unwrap();
        assert!(now(c).is_normal());
        spin(c, Some(60)).unwrap();
        spin(c, None).unwrap();
        // 666 MHz: what this driver says yes to and does not keep
        assert_eq!(put(c, Tune { memory: 66, ..Default::default() }), Err(No::Ignored));
        put(c, Tune::default()).unwrap();
    }
    // 113%: from there on, this driver refuses to move the power. The clocks come off all the same
    let c = &l[1];
    put(c, Tune { core: 50, power: Some(113), ..Default::default() }).unwrap();
    assert!(put(c, Tune::default()).is_err());
    let now = cards().unwrap()[1].now;
    assert_eq!((now.core, now.power), (0, Some(113)), "a clock that nobody confirmed stayed on the card");
    // and with the power refused nothing goes up
    assert!(put(c, Tune { core: 60, ..Default::default() }).is_err());
    assert_eq!(cards().unwrap()[1].now.core, 0);
}
