//! Intel Arc, through the Intel Graphics Control Library that comes with its driver
//! (github.com/intel/drivers.gpu.control-library). The structures are the ones of `igcl_api.h`.
use super::{Card, Driver, HEAT, No, Power, Tune, Volts, library, reach};
use crate::fps::Maker;
use std::ffi::{CStr, c_char, c_void};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::GetProcAddress;
use windows::core::{PCSTR, s, w};

type Ptr = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Init {
    size: u32,
    version: u8,
    app: u32,
    flags: u32,
    supported: u32,
    uid: [u32; 4],
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Device {
    size: u32,
    version: u8,
    id: Ptr,
    id_size: u32,
    kind: i32,
    functions: u32,
    driver: u64,
    firmware: [u64; 3],
    vendor: u32,
    device: u32,
    revision: u32,
    units: [u32; 3],
    name: [c_char; 100],
    flags: u32,
    clock: u32,
    subsystem: [u16; 2],
    bdf: [u8; 3],
    cores: u32,
    reserved: [u8; 108],
}
/// One thing that can be changed, in the units that this card uses for it.
#[repr(C)]
#[derive(Clone, Copy)]
struct Control {
    supported: u8,
    relative: u8,
    reference_known: u8,
    units: i32,
    min: f64,
    max: f64,
    step: f64,
    normal: f64,
    reference: f64,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Limits {
    size: u32,
    version: u8,
    supported: u8,
    core: Control,
    volts: Control,
    old_memory: Control,
    old_memory_volts: Control,
    power: Control,
    heat: Control,
    memory: Control,
    curve_volts: Control,
    curve_clock: Control,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Speed {
    size: u32,
    version: u8,
    speed: i32,
    units: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    size: u32,
    version: u8,
    heat: u32,
    speed: Speed,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Table {
    size: u32,
    version: u8,
    count: i32,
    points: [Point; 32],
}
#[repr(C)]
#[derive(Clone, Copy)]
struct FanAbout {
    size: u32,
    version: u8,
    can: u8,
    modes: u32,
    units: u32,
    rpm: i32,
    points: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct FanNow {
    size: u32,
    version: u8,
    mode: i32,
    fixed: Speed,
    table: Table,
}
// what the C compiler of the header says
const _: () = assert!(size_of::<Init>() == 36 && size_of::<Device>() == 320 && size_of::<Control>() == 48 && size_of::<Limits>() == 440 && size_of::<Speed>() == 16 && size_of::<Point>() == 28 && size_of::<Table>() == 908 && size_of::<FanAbout>() == 24 && size_of::<FanNow>() == 936);

/// All these structures are numbers and addresses, and zero is good for each.
fn blank<T>() -> Box<T> {
    unsafe { Box::<T>::new_zeroed().assume_init() }
}
fn ok(r: i32) -> Result<(), No> {
    match r as u32 {
        0 | 1 => Ok(()),
        // a version, a feature or a whole overclock that this driver or this card does not have
        0x4000_0009 | 0x4000_000a | 0x4400_0001 => Err(No::NotThere),
        // kept by the driver for after a reset of the card, or a restart of the PC
        0x4400_0007 | 0x4000_0024 | 0x4000_0025 => Err(No::Later),
        r => Err(No::Refused(format!("IGCL 0x{r:x}"))),
    }
}
/// The card may be asleep, or coming back from a fall of the driver, and a moment later it answers.
fn patient(f: impl Fn() -> i32) -> Result<(), No> {
    for _ in 0..20 {
        match f() as u32 {
            0x4000_0027 | 0x4001_0000 => std::thread::sleep(super::BREATH),
            r => return ok(r as i32),
        }
    }
    ok(f())
}
/// How many of ours are one of theirs, and what ours is called.
fn units(u: i32) -> Option<(f64, &'static str)> {
    Some(match u {
        0 => (1.0, "MHz"),
        1 => (1000.0, "MT/s"),
        2 => (1.0, "MT/s"),
        3 => (1000.0, "mV"),
        4 => (1.0, "W"),
        10 => (0.001, "W"),
        11 => (1.0, "%"),
        12 => (1000.0, "Mbps"),
        13 => (1.0, "mV"),
        _ => return None,
    })
}
impl Control {
    fn known(&self) -> Option<(f64, &'static str)> {
        units(self.units).filter(|_| self.supported != 0 && self.min < self.max)
    }
    /// From the normal, in our units.
    fn reach(&self) -> Option<(i32, i32)> {
        let (f, _) = self.known()?;
        Some((((self.min - self.normal) * f).ceil() as i32, ((self.max - self.normal) * f).floor() as i32))
    }
    /// What the driver wants for so much over the normal, on one of its steps.
    fn at(&self, by: i32) -> Option<f64> {
        let v = self.normal + f64::from(by) / self.known()?.0;
        let v = if self.step > 0.0 { self.normal + ((v - self.normal) / self.step).round() * self.step } else { v };
        Some(v.clamp(self.min, self.max))
    }
    fn by(&self, now: f64) -> i32 {
        self.known().map_or(0, |(f, _)| ((now - self.normal) * f).round() as i32)
    }
}

struct Library {
    lib: HMODULE,
    api: Ptr,
}
unsafe impl Send for Library {}
impl Library {
    /// # Safety
    /// `F` must be the type of the function `name`.
    unsafe fn fun<F: Copy>(&self, name: PCSTR) -> Result<F, No> {
        const { assert!(size_of::<F>() == size_of::<Ptr>()) };
        // an older driver does not have the newer functions
        unsafe { GetProcAddress(self.lib, name).map(|f| std::mem::transmute_copy(&f)).ok_or(No::NotThere) }
    }
    fn plain(&self, name: PCSTR, h: Ptr) -> Result<(), No> {
        let f = unsafe { self.fun::<unsafe extern "C" fn(Ptr) -> i32>(name)? };
        patient(|| unsafe { f(h) })
    }
    fn fill<T>(&self, name: PCSTR, h: Ptr, v: &mut T) -> Result<(), No> {
        let (f, v) = (unsafe { self.fun::<unsafe extern "C" fn(Ptr, *mut T) -> i32>(name)? }, &raw mut *v);
        patient(|| unsafe { f(h, v) })
    }
    fn number(&self, name: PCSTR, h: Ptr) -> Result<f64, No> {
        let mut v = 0.0;
        self.fill(name, h, &mut v).map(|()| v)
    }
    fn set(&self, name: PCSTR, h: Ptr, v: f64) -> Result<(), No> {
        let f = unsafe { self.fun::<unsafe extern "C" fn(Ptr, f64) -> i32>(name)? };
        patient(|| unsafe { f(h, v) })
    }
    /// Handles come in two calls: how many, and which.
    fn list(&self, name: PCSTR, h: Ptr) -> Result<Vec<Ptr>, No> {
        let f = unsafe { self.fun::<unsafe extern "C" fn(Ptr, *mut u32, *mut Ptr) -> i32>(name)? };
        let mut n = 0u32;
        ok(unsafe { f(h, &mut n, std::ptr::null_mut()) })?;
        let mut l = vec![std::ptr::null_mut(); n as usize];
        if n > 0 {
            ok(unsafe { f(h, &mut n, l.as_mut_ptr()) })?;
        }
        l.truncate(n as usize);
        Ok(l)
    }
    /// The cards that are Intel's, with a name for each that does not change.
    fn devices(&self) -> Result<Vec<(Ptr, String, String)>, No> {
        let (mut out, mut lost) = (vec![], None);
        for h in self.list(s!("ctlEnumerateDevices"), self.api)? {
            let mut luid = 0u64;
            let mut d = blank::<Device>();
            (d.size, d.version, d.id, d.id_size) = (size_of::<Device>() as u32, 2, (&raw mut luid).cast(), 8);
            if let Err(e) = self.fill(s!("ctlGetDeviceProperties"), h, &mut *d) {
                lost = Some(e);
                continue;
            }
            if d.kind != 1 || d.vendor != 0x8086 {
                continue;
            }
            d.name[99] = 0;
            let name = unsafe { CStr::from_ptr(d.name.as_ptr()) }.to_string_lossy().trim().to_string();
            out.push((h, format!("intel-{:04x}-{:02x}{:02x}{:02x}", d.device, d.bdf[0], d.bdf[1], d.bdf[2]), name));
        }
        lost.filter(|_| out.is_empty()).map_or(Ok(out), Err)
    }
    fn limits(&self, h: Ptr) -> Result<Box<Limits>, No> {
        let mut l = blank::<Limits>();
        (l.size, l.version) = (size_of::<Limits>() as u32, 1);
        self.fill(s!("ctlOverclockGetProperties"), h, &mut *l)?;
        if l.supported == 0 { Err(No::NotThere) } else { Ok(l) }
    }
    /// The fans that take a table of heat and speed in percent.
    fn fans(&self, h: Ptr) -> Result<Vec<Ptr>, No> {
        let mut out = vec![];
        for f in self.list(s!("ctlEnumFans"), h)? {
            let mut a = blank::<FanAbout>();
            a.size = size_of::<FanAbout>() as u32;
            self.fill(s!("ctlFanGetProperties"), f, &mut *a)?;
            if a.can != 0 && a.modes & (1 << 2) != 0 && a.units & (1 << 1) != 0 && a.points >= HEAT.len() as i32 {
                out.push(f);
            }
        }
        Ok(out)
    }
    fn turning(&self, f: Ptr) -> Result<Box<FanNow>, No> {
        let mut c = blank::<FanNow>();
        c.size = size_of::<FanNow>() as u32;
        self.fill(s!("ctlFanGetConfig"), f, &mut *c).map(|()| c)
    }
    fn fan(&self, f: Ptr) -> Option<[u8; 5]> {
        let c = self.turning(f).ok()?;
        let l: Vec<(f32, f32)> = c.table.points.iter().take(c.table.count.clamp(0, 32) as usize).map(|p| (p.heat as f32, p.speed.speed as f32)).collect();
        (c.mode == 2 && l.len() > 1).then(|| HEAT.map(|h| reach(&l, f32::from(h)).round().clamp(0.0, 100.0) as u8))
    }
    fn card(&self, (h, uuid, name): &(Ptr, String, String)) -> Card {
        let l = self.limits(*h).ok();
        let fans = self.fans(*h).unwrap_or_default();
        let of = |c: Option<&Control>, get| c.filter(|c| c.known().is_some()).and_then(|c| Some((*c, self.number(get, *h).ok()?)));
        let core = of(l.as_deref().map(|l| &l.core), s!("ctlOverclockGpuFrequencyOffsetGetV2"));
        let volts = of(l.as_deref().map(|l| &l.volts), s!("ctlOverclockGpuMaxVoltageOffsetGetV2"));
        let memory = of(l.as_deref().map(|l| &l.memory), s!("ctlOverclockVramMemSpeedLimitGetV2"));
        // a limit of zero is no limit of its own
        let power = of(l.as_deref().map(|l| &l.power), s!("ctlOverclockPowerLimitGetV2")).map(|(c, v)| (c, if v > 0.0 { v } else { c.normal }));
        let unit = |c: &Control| c.known().map_or("", |k| k.1);
        let by = |x: &Option<(Control, f64)>| x.map_or(0, |(c, v)| c.by(v));
        let watts = |c: &Control, v: f64| (v * c.known().map_or(1.0, |k| k.0)).round().max(0.0) as u32;
        Card {
            uuid: uuid.clone(),
            name: name.clone(),
            maker: Maker::Intel,
            now: Tune { core: by(&core), memory: by(&memory), volts: by(&volts), power: power.filter(|(c, v)| watts(c, *v) != watts(c, c.normal)).map(|(c, v)| watts(&c, v)), cap: None, fan: fans.first().and_then(|f| self.fan(*f)) },
            core: core.and_then(|x| x.0.reach()),
            memory: memory.and_then(|x| x.0.reach()),
            memory_unit: memory.map_or("MHz", |x| unit(&x.0)),
            power: power.map(|(c, _)| Power { min: watts(&c, c.min), normal: watts(&c, c.normal), max: watts(&c, c.max), unit: unit(&c) }),
            volts: volts.and_then(|(c, _)| c.reach().map(|(min, max)| Volts { min, max, step: 5, unit: unit(&c) })),
            fan: (!fans.is_empty()).then_some((0, 100)),
            own_fan: false,
            keeps: false,
            top: 0,
            points: vec![],
        }
    }
    fn put(&self, h: Ptr, was: &Card, t: Tune) -> Result<(), No> {
        let off = self.off(h, was);
        if t.is_normal() {
            return off;
        }
        let r = off.and_then(|()| self.change(h, t));
        if r.is_err() {
            let _ = self.off(h, was);
        }
        r
    }
    /// Everything as it left the factory. What fails does not stop the rest from being taken off, and what this card had (`was`)
    /// and can no longer be read is not called normal.
    fn off(&self, h: Ptr, was: &Card) -> Result<(), No> {
        let mut all = vec![];
        match self.limits(h) {
            Ok(l) => {
                // without this the driver refuses: the person has read what an overclock is and said yes to it
                all.push(self.plain(s!("ctlOverclockWaiverSet"), h));
                // an older driver does not have it, and it leaves the memory out: each one that is still changed goes back
                all.push(self.plain(s!("ctlOverclockResetToDefault"), h).or_else(|e| if matches!(e, No::NotThere | No::Later) { Ok(()) } else { Err(e) }));
                let had = [was.power.is_some(), was.volts.is_some(), was.core.is_some(), was.memory.is_some()];
                for ((c, put, get), had) in Self::dials(&l).into_iter().zip(had).filter(|x| x.0.0.known().is_some()) {
                    let none = |v: f64| v == 0.0 && std::ptr::eq(c, &l.power);
                    match self.number(get, h) {
                        Ok(v) if !none(v) && c.by(v) != 0 => all.push(self.set(put, h, c.normal.clamp(c.min, c.max))),
                        Err(e) if had => all.push(Err(e)),
                        _ => {}
                    }
                }
            }
            // only fans on this one
            Err(No::NotThere) => {}
            Err(e) => all.push(Err(e)),
        }
        // some makers turn their fans by themselves, and the driver has nothing to give back
        let fans = self.fans(h).and_then(|l| l.into_iter().map(|f| if self.turning(f)?.mode != 0 { self.plain(s!("ctlFanSetDefaultMode"), f) } else { Ok(()) }).collect());
        if was.fan.is_some() {
            all.push(fans);
        }
        all.into_iter().collect()
    }
    /// Power, voltage, core and memory: the order in which they go in.
    fn dials(l: &Limits) -> [(&Control, PCSTR, PCSTR); 4] {
        [
            (&l.power, s!("ctlOverclockPowerLimitSetV2"), s!("ctlOverclockPowerLimitGetV2")),
            (&l.volts, s!("ctlOverclockGpuMaxVoltageOffsetSetV2"), s!("ctlOverclockGpuMaxVoltageOffsetGetV2")),
            (&l.core, s!("ctlOverclockGpuFrequencyOffsetSetV2"), s!("ctlOverclockGpuFrequencyOffsetGetV2")),
            (&l.memory, s!("ctlOverclockVramMemSpeedLimitSetV2"), s!("ctlOverclockVramMemSpeedLimitGetV2")),
        ]
    }
    fn change(&self, h: Ptr, t: Tune) -> Result<(), No> {
        if let Some(c) = t.fan {
            let fans = self.fans(h)?;
            if fans.is_empty() {
                return Err(No::NotThere);
            }
            let mut b = blank::<Table>();
            (b.size, b.count) = (size_of::<Table>() as u32, HEAT.len() as i32);
            for (p, (heat, speed)) in b.points.iter_mut().zip(HEAT.into_iter().zip(c)) {
                *p = Point { size: size_of::<Point>() as u32, version: 0, heat: heat.into(), speed: Speed { size: size_of::<Speed>() as u32, version: 0, speed: speed.into(), units: 1 } };
            }
            for f in fans {
                self.fill(s!("ctlFanSetSpeedTableMode"), f, &mut *b)?;
            }
        }
        if (Tune { fan: None, ..t }).is_normal() {
            return Ok(());
        }
        let l = self.limits(h)?;
        let watts = t.power.and_then(|w| Some(((f64::from(w) / l.power.known()?.0 - l.power.normal) * l.power.known()?.0).round() as i32));
        for ((c, put, get), by) in Self::dials(&l).into_iter().zip([watts.unwrap_or(0), t.volts, t.core, t.memory]) {
            if by == 0 {
                continue;
            }
            // the memory goes up little by little: a big jump at once is what freezes an Arc B
            let step = if std::ptr::eq(c, &l.memory) { 250 } else { i32::MAX };
            let mut to = 0;
            while to != by {
                if to > 0 {
                    std::thread::sleep(Duration::from_millis(50));
                }
                to = by.min(to.saturating_add(step));
                let r = self.set(put, h, c.at(to).ok_or(No::NotThere)?);
                if r == Err(No::Later) {
                    // or the driver would do it at the next start
                    let _ = self.set(put, h, c.normal.clamp(c.min, c.max));
                }
                r?;
            }
            // Intel says that its software takes back what it finds too much
            let want = c.by(c.at(by).ok_or(No::NotThere)?);
            let holds = (0..10).any(|n| {
                std::thread::sleep(Duration::from_millis(if n == 0 { 0 } else { 100 }));
                self.number(get, h).is_ok_and(|v| (c.by(v) - want).abs() <= 1 + want.abs() / 50)
            });
            if !holds {
                return Err(No::Ignored);
            }
        }
        if t.power.is_some() && watts.is_none() { Err(No::NotThere) } else { Ok(()) }
    }
}
/// Open for as long as the app is, and one at a time in it.
fn open() -> Result<MutexGuard<'static, Option<Library>>, No> {
    static ONE: Mutex<Option<Library>> = Mutex::new(None);
    let mut g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let mut l = Library { lib: library(w!("ControlLib.dll"), "ControlLib.dll").ok_or(No::NoDriver)?, api: std::ptr::null_mut() };
        let init = unsafe { l.fun::<unsafe extern "C" fn(*mut Init, *mut Ptr) -> i32>(s!("ctlInit")) }.map_err(|_| No::NoDriver)?;
        // 1.1 of the library, with the part that knows clocks and power. An old driver only takes 1.0: the card is then shown,
        // with the advice to update it
        [(1 << 16 | 1, 1), (1 << 16, 0)].into_iter().find_map(|(app, flags)| {
            let mut i = Init { size: size_of::<Init>() as u32, version: 0, app, flags, supported: 0, uid: [0; 4] };
            ok(unsafe { init(&mut i, &mut l.api) }).ok()
        }).ok_or(No::NoDriver)?;
        *g = Some(l);
    }
    Ok(g)
}
fn all<T>(f: impl Fn(&Library, Vec<(Ptr, String, String)>) -> Result<T, No>) -> Result<T, No> {
    let mut last = No::NoDriver;
    for _ in 0..2 {
        let mut g = open()?;
        let l = g.as_ref().ok_or(No::NoDriver)?;
        match l.devices() {
            Ok(d) => return f(l, d),
            // the driver was changed under it: it is opened again
            Err(e) => (last, *g) = (e, None),
        }
    }
    Err(last)
}
pub struct Intel;
impl Driver for Intel {
    fn cards(&self) -> Result<Vec<Card>, No> {
        all(|l, d| Ok(d.iter().map(|d| l.card(d)).collect()))
    }
    fn put(&self, c: &Card, t: Tune) -> Result<(), No> {
        all(|l, d| l.put(d.iter().find(|d| d.1 == c.uuid).ok_or(No::NoDriver)?.0, c, t))
    }
}

/// Over a driver of paper, built from the header of Intel: `paper/build.ps1`. Without it there is nothing to try, and a real
/// card is never touched.
#[test]
fn paper_arc() {
    if std::env::var_os("DH_PAPER_DRIVERS").is_none() {
        return;
    }
    let lib = library(w!("ControlLib.dll"), "ControlLib.dll").unwrap();
    let find = |n| unsafe { GetProcAddress(lib, n).unwrap() };
    let get = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(i32) -> f64>(find(s!("paper_get"))) };
    let size = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(i32) -> u32>(find(s!("paper_size"))) };
    let is = |n| unsafe { get(n) };
    use std::mem::offset_of;
    let ours = [
        size_of::<Init>(), size_of::<Device>(), size_of::<Control>(), size_of::<Limits>(), size_of::<Speed>(), size_of::<Point>(), size_of::<Table>(), size_of::<FanAbout>(), size_of::<FanNow>(),
        offset_of!(Device, vendor), offset_of!(Device, name), offset_of!(Device, bdf), offset_of!(Limits, memory), offset_of!(FanNow, table), offset_of!(Init, flags),
    ];
    assert_eq!(ours.map(|n| n as u32), std::array::from_fn(|i| unsafe { size(i as i32) }));
    let l = Intel.cards().unwrap();
    let c = &l[0];
    assert_eq!((l.len(), c.name.as_str(), c.uuid.as_str()), (1, "Intel(R) Arc(TM) B580 Graphics", "intel-e20b-030000"));
    assert_eq!((c.core, c.memory, c.memory_unit, c.fan), (Some((-500, 1000)), Some((0, 2000)), "Mbps", Some((0, 100))));
    assert_eq!((c.volts, c.power), (Some(Volts { min: 0, max: 100, step: 5, unit: "%" }), Some(Power { min: 50, normal: 100, max: 110, unit: "%" })));
    assert!(c.now.is_normal(), "{:?}", c.now);
    let t = Tune { core: 120, memory: 1040, volts: 30, power: Some(110), cap: None, fan: Some([0, 40, 55, 70, 90]) }.within(c);
    Intel.put(c, t).unwrap();
    assert_eq!([0, 1, 3, 4, 5, 6, 7, 8].map(is), [120.0, 30.0, 110.0, 1.0, 2.0, 5.0, 85.0, 90.0]);
    assert!((is(2) - 20.0).abs() < 1e-9);
    assert_eq!(Intel.cards().unwrap()[0].now, Tune { memory: 1000, ..t });
    Intel.put(c, Tune::default()).unwrap();
    assert_eq!([0, 1, 2, 3, 5].map(is), [0.0, 0.0, 19.0, 100.0, 0.0], "the memory and the fans too, that the reset leaves out");

    // the other generation, and what real drivers do
    let be = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(i32, i32)>(find(s!("paper_be"))) };
    let fans = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn()>(find(s!("paper_fans"))) };
    let card = || Intel.cards().unwrap().remove(0);
    // Arc A: volts and milliwatts there are millivolts and watts here, and it has no memory
    unsafe { be(1, 0) };
    let a = card();
    assert_eq!((a.name.as_str(), a.core, a.memory), ("Intel(R) Arc(TM) A770 Graphics", Some((0, 700)), None));
    assert_eq!((a.volts, a.power), (Some(Volts { min: 0, max: 232, step: 5, unit: "mV" }), Some(Power { min: 95, normal: 190, max: 228, unit: "W" })));
    let ta = Tune { core: 100, volts: 50, power: Some(228), ..Default::default() };
    Intel.put(&a, ta).unwrap();
    assert!([0, 3].map(is) == [100.0, 228_000.0] && (is(1) - 0.05).abs() < 1e-9);
    assert_eq!(card().now, ta);
    let tb = Tune { core: 100, volts: 30, memory: 1000, power: Some(110), ..Default::default() };
    for (kind, t) in [(0, tb), (1, ta)] {
        for how in [1, 2, 16, 64, 1 | 2 | 16 | 64] {
            unsafe { be(kind, how) };
            let c = card();
            assert!(c.now.is_normal(), "{kind} {how}: {:?}", c.now);
            let t = Tune { fan: Some([0, 40, 55, 70, 90]), ..t };
            Intel.put(&c, t).unwrap_or_else(|e| panic!("{kind} {how}: {e:?}"));
            assert_eq!(card().now, t, "{kind} {how}");
            assert_eq!(is(10), 0.0, "the memory goes up in small steps");
            Intel.put(&c, Tune::default()).unwrap();
            assert!(card().now.is_normal(), "{kind} {how}");
        }
        // it says yes and takes it back
        unsafe { be(kind, 32) };
        assert_eq!(Intel.put(&card(), t), Err(No::Ignored));
    }
    // a memory that waits for a restart: nothing is left waiting, and the way back works
    unsafe { be(0, 4) };
    assert_eq!(Intel.put(&card(), tb), Err(No::Later));
    assert_eq!([0, 1, 2, 3, 9].map(is), [0.0, 0.0, 19.0, 100.0, 19.0]);
    Intel.put(&card(), Tune::default()).unwrap();
    // fans that the maker turns by itself do not stop the rest; fans that do not come back do not stop the clocks from coming off
    unsafe { be(0, 8) };
    Intel.put(&card(), tb).unwrap();
    unsafe { fans() };
    assert!(Intel.put(&card(), Tune::default()).is_err());
    assert_eq!([0, 1, 2, 3].map(is), [0.0, 0.0, 19.0, 100.0]);
    // what cannot be read is not called normal, and a memory of another program that waits for a restart is not either
    let how = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(i32)>(find(s!("paper_how"))) };
    for (how_, e) in [(256, "IGCL 0x40000017"), (512, "IGCL 0x40000017")] {
        unsafe { be(0, 0) };
        let c = card();
        Intel.put(&c, Tune { fan: Some([0, 40, 55, 70, 90]), ..tb }).unwrap();
        unsafe { how(how_) };
        assert_eq!(Intel.put(&c, Tune::default()), Err(No::Refused(e.into())));
        assert_eq!(is(0), 0.0, "the rest came off");
        unsafe { how(0) };
        Intel.put(&c, Tune::default()).unwrap();
        assert!(card().now.is_normal());
    }
    unsafe { be(0, 0) };
    let c = card();
    Intel.put(&c, tb).unwrap();
    unsafe { how(4) };
    assert_eq!(Intel.put(&c, Tune::default()), Err(No::Later));
    // anything at all, held to what the card says that it takes
    let mut r = super::dice(7);
    for kind in 0..2 {
        unsafe { be(kind, 0) };
        for n in 0..300 {
            let c = card();
            let t = super::any_tune(&mut r).within(&c);
            Intel.put(&c, t).unwrap_or_else(|e| panic!("{kind} {n} {t:?}: {e:?}"));
            let now = card().now;
            // the memory of this one goes in steps of 200 Mbps
            assert!(now.near(&Tune { memory: now.memory, ..t }) && (now.memory - t.memory).abs() < 200, "{kind} {n}: {t:?} and the card has {now:?}");
        }
        Intel.put(&card(), Tune::default()).unwrap();
        assert!(card().now.is_normal(), "{kind}");
    }
    // a driver of the first version: the card is there, with nothing to change
    unsafe { be(0, 128) };
    *open().unwrap() = None;
    assert!(!card().has_something() || card().core.is_none());
    unsafe { be(0, 0) };
    *open().unwrap() = None;
    assert!(card().core.is_some());
}
