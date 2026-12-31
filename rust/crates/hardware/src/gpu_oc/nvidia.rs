//! NVIDIA. Clocks, power and fans go through the public library of the driver (NVML). The voltage has no public door: it
//! goes through the functions of NVAPI that MSI Afterburner and the others use, and a card without them just has no voltage.
//!
//! The clocks, the power and the fans of NVML came late: a GTX 600 or 700, whose last driver is an old one, has them only in
//! NVAPI. Each number that NVML does not have is looked for there.
use super::{Card, Driver, No, Power, Tune, Volts};
use crate::fps::Maker;
use nvml_wrapper::enum_wrappers::device::{Clock, PerformanceState, TemperatureSensor};
use nvml_wrapper::enums::device::{DeviceArchitecture, GpuLockedClocksSetting};
use nvml_wrapper::error::NvmlError;
use nvml_wrapper::{Device, Nvml};

/// A memory clock is sent twice per tick: the driver counts the sends, and MSI Afterburner (and every guide) the ticks.
const TWICE: i32 = 2;

fn no(e: NvmlError) -> No {
    match e {
        NvmlError::NotSupported | NvmlError::FailedToLoadSymbol(_) | NvmlError::FunctionNotFound => No::NotThere,
        e => No::Refused(e.to_string()),
    }
}

/// `None`: no NVIDIA driver here. Kept open: the fans are looked at every two seconds.
fn nvml() -> Option<&'static Nvml> {
    static ONE: std::sync::OnceLock<Nvml> = std::sync::OnceLock::new();
    if ONE.get().is_none()
        && let Ok(n) = Nvml::init()
    {
        let _ = ONE.set(n);
    }
    ONE.get()
}
fn with<T>(c: &Card, f: impl FnOnce(&mut Device) -> Result<T, No>) -> Result<T, No> {
    let mut d = nvml().ok_or(No::NoDriver)?.device_by_uuid(c.uuid.as_str()).map_err(no)?;
    f(&mut d)
}

fn bus(d: &Device) -> Option<u32> {
    d.pci_info().ok().map(|p| p.bus)
}
fn times(k: &Clock) -> i32 {
    if matches!(k, Clock::Memory) { TWICE } else { 1 }
}
/// How much over the normal a clock is, and how far it goes, in MHz as Afterburner counts them.
fn shift(d: &Device, k: Clock) -> Option<(i32, i32, i32)> {
    let by = times(&k);
    match d.clock_offset(k.clone(), PerformanceState::Zero) {
        Ok(o) => Some((o.clock_offset_mhz / by, o.min_clock_offset_mhz / by, o.max_clock_offset_mhz / by)),
        Err(_) => volts::shift(bus(d)?, by == TWICE),
    }.filter(|o| o.1 < o.2)
}
fn set_shift(d: &mut Device, k: Clock, mhz: i32) -> Result<(), No> {
    let by = times(&k);
    if d.clock_offset(k.clone(), PerformanceState::Zero).is_ok() {
        return d.set_clock_offset(k, PerformanceState::Zero, mhz * by).map_err(no);
    }
    let bus = bus(d).ok_or(No::NotThere)?;
    volts::set_shift(bus, by == TWICE, mhz).map_err(refused)?;
    // the old drivers say yes also to what they leave as it was
    if volts::shift(bus, by == TWICE).is_some_and(|o| (o.0 - mhz).abs() > 13) { Err(No::Ignored) } else { Ok(()) }
}
/// The driver holds the clock of a card under a top only from the GTX 16 and the RTX 20 on.
fn locks(d: &Device) -> bool {
    let made = d.architecture();
    !matches!(made, Ok(DeviceArchitecture::Kepler | DeviceArchitecture::Maxwell | DeviceArchitecture::Pascal)) && (made.is_ok() || d.clock_offset(Clock::Graphics, PerformanceState::Zero).is_ok())
}
/// The GTX 10, held by the points of its curve. Never a newer card: there the same table also has the offset of the core.
fn bends(d: &Device) -> Option<u32> {
    matches!(d.architecture(), Ok(DeviceArchitecture::Pascal)).then(|| bus(d)).flatten()
}
fn refused(e: i32) -> No {
    No::Refused(format!("NVAPI {e}"))
}

pub struct Nvidia;
impl Nvidia {
    fn read(d: &Device) -> Result<Card, No> {
        let (core, memory) = (shift(d, Clock::Graphics), shift(d, Clock::Memory));
        let power = d.power_management_limit_constraints().ok().zip(d.power_management_limit_default().ok()).map(|(c, n)| Power { min: c.min_limit.div_ceil(1000), normal: n / 1000, max: c.max_limit / 1000, unit: "W" }).filter(|p| p.max > p.min);
        let limit = d.power_management_limit().ok().map(|w| w / 1000);
        let bus = bus(d);
        // percent of the normal, on the cards that do not take watts
        let (limit, power) = match (power, bus.and_then(volts::power)) {
            (None, Some((now, p))) => (Some(now), Some(p)),
            _ => (limit, power),
        };
        let boost = bus.and_then(volts::boost);
        let kepler = matches!(d.architecture(), Ok(DeviceArchitecture::Kepler));
        let points = bus.map(|b| volts::curve(b, core.map_or(0, |o| o.0), d.max_clock_info(Clock::Graphics).unwrap_or(0), bends(d).is_some())).unwrap_or_default();
        let fan = d.num_fans().ok().filter(|n| *n > 0 && !kepler).and_then(|_| d.min_max_fan_speed().ok()).map(|(a, b)| (a.min(100) as u8, b.min(100) as u8));
        Ok(Card {
            uuid: d.uuid().map_err(no)?,
            name: d.name().map_err(no)?,
            maker: Maker::Nvidia,
            now: Tune {
                core: core.map_or(0, |o| o.0),
                memory: memory.map_or(0, |o| o.0),
                volts: boost.unwrap_or(0),
                power: limit.zip(power).filter(|(w, p)| *w != p.normal).map(|x| x.0),
                // the driver does not say which ones are set: the tuner remembers what DarkHub put
                cap: None,
                fan: None,
            },
            core: core.map(|o| (o.1, o.2)),
            memory: memory.map(|o| (o.1, o.2)),
            memory_unit: "MHz",
            power,
            volts: boost.map(|_| Volts { min: 0, max: 100, step: 5, unit: "%" }),
            fan: fan.or_else(|| bus.and_then(volts::fan)).filter(|r| r.0 < r.1),
            own_fan: true,
            keeps: false,
            top: if locks(d) { d.max_clock_info(Clock::Graphics).unwrap_or(0) } else { bends(d).filter(|b| volts::bends(*b)).and(points.last()).map_or(0, |p| p.1.into()) },
            points,
        })
    }
}
impl Driver for Nvidia {
    fn cards(&self) -> Result<Vec<Card>, No> {
        let n = nvml().ok_or(No::NoDriver)?;
        // the one with the most memory first, as everywhere in DarkHub
        let mut l: Vec<_> = (0..n.device_count().map_err(no)?).filter_map(|i| n.device_by_index(i).ok()).map(|d| (d.memory_info().map_or(0, |m| m.total), d)).collect();
        l.sort_by_key(|x| std::cmp::Reverse(x.0));
        l.iter().map(|x| Self::read(&x.1)).collect()
    }
    fn put(&self, c: &Card, t: Tune) -> Result<(), No> {
        with(c, |d| {
            // less first: clocks that go down do it before the cap leaves, and the others rise only with the power and the cap in place
            let below = |kind, v: i32| shift(d, kind).is_some_and(|o| v < o.0);
            let (core, memory) = (c.core.is_some() && below(Clock::Graphics, t.core), c.memory.is_some() && below(Clock::Memory, t.memory));
            // what takes load off is tried to the end, even after one that refused
            let mut l = vec![];
            if core {
                l.push(set_shift(d, Clock::Graphics, t.core));
            }
            if memory {
                l.push(set_shift(d, Clock::Memory, t.memory));
            }
            if c.volts.is_some() {
                l.push(d.pci_info().map_err(no).and_then(|p| if volts::boost(p.bus) == Some(t.volts) { Ok(()) } else { volts::set_boost(p.bus, t.volts).map_err(refused) }));
            }
            if let Some(p) = c.power {
                let w = t.power.unwrap_or(p.normal);
                l.push(if p.unit == "%" { bus(d).ok_or(No::NotThere).and_then(|b| volts::set_power(b, w).map_err(refused)) } else { d.set_power_management_limit(w * 1000).map_err(no) });
            }
            let old = bends(d).filter(|_| c.top > 0);
            if let Some(m) = t.cap.filter(|_| old.is_none()) {
                l.push(d.set_gpu_locked_clocks(GpuLockedClocksSetting::Numeric { min_clock_mhz: 0, max_clock_mhz: m }).map_err(no));
            }
            l.into_iter().collect::<Result<(), _>>()?;
            // and only with all of that in place the cap leaves and the clocks rise
            if t.cap.is_none() && old.is_none() {
                // never asked for: a card without this control is not an error
                let _ = d.reset_gpu_locked_clocks();
            }
            if c.core.is_some() && !core {
                set_shift(d, Clock::Graphics, t.core)?;
            }
            if c.memory.is_some() && !memory {
                set_shift(d, Clock::Memory, t.memory)?;
            }
            // the last one: on some drivers the clocks clear what the curve had
            old.map_or(Ok(()), |b| volts::hold(b, t.cap, d.max_clock_info(Clock::Graphics).unwrap_or(0)).map_err(refused))
        })
    }
    fn heat(&self, c: &Card) -> Option<f32> {
        with(c, |d| d.temperature(TemperatureSensor::Gpu).map_err(no)).ok().map(|t| t as f32)
    }
    fn spin(&self, c: &Card, percent: Option<u8>) -> Result<(), No> {
        with(c, |d| {
            // every one of them, even after one that refused: none stays forgotten at a low speed
            let r: Vec<_> = (0..d.num_fans().unwrap_or(1).max(1)).map(|i| match percent {
                Some(p) => d.set_fan_speed(i, u32::from(p)),
                None => d.set_default_fan_speed(i),
            }).collect();
            match r.into_iter().collect::<Result<(), _>>().map_err(no) {
                Err(No::NotThere) => volts::spin(bus(d).ok_or(No::NotThere)?, percent).map_err(refused),
                r => r,
            }
        })
    }
    fn volts(&self, c: &Card) -> Option<f32> {
        with(c, |d| d.pci_info().map_err(no)).ok().and_then(|p| volts::now(p.bus))
    }
}

/// The private functions, by the names that the community gave them. Each structure begins with its size and its version, and
/// the driver refuses one that it does not know: a change in a new driver takes the control away, it does not break the card.
mod volts {
    use super::Power;
    use std::ffi::c_void;
    use windows::Win32::System::LibraryLoader::GetProcAddress;
    use windows::core::{s, w};

    const INITIALIZE: u32 = 0x0150_e828;
    const CARDS: u32 = 0xe5ac_921f;
    const BUS: u32 = 0x1be0_b8e5;
    const VOLTS: u32 = 0x465f_9bcf;
    const GET_BOOST: u32 = 0x9df2_3ca1;
    const SET_BOOST: u32 = 0xb930_6d9b;
    const POINTS: u32 = 0x507b_4b59;
    const CURVE: u32 = 0x2153_7ad4;
    const GET_BENDS: u32 = 0x23f1_b133;
    const SET_BENDS: u32 = 0x0733_e009;
    const GET_STATES: u32 = 0x6ff8_1213;
    const SET_STATES: u32 = 0x0f4d_ae6b;
    const POWER_INFO: u32 = 0x3420_6d86;
    const GET_POWER: u32 = 0x7091_6171;
    const SET_POWER: u32 = 0xad95_f5ed;
    const GET_COOLERS: u32 = 0xda14_1340;
    const SET_COOLERS: u32 = 0x891f_a0ae;

    #[derive(Clone, Copy)]
    struct Api(unsafe extern "C" fn(u32) -> *const c_void);
    impl Api {
        fn load() -> Option<Self> {
            static ONE: std::sync::OnceLock<Option<Api>> = std::sync::OnceLock::new();
            *ONE.get_or_init(|| unsafe {
                let lib = super::super::library(w!("nvapi64.dll"), "nvapi64.dll")?;
                let f = GetProcAddress(lib, s!("nvapi_QueryInterface"))?;
                let me = Api(std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(u32) -> *const c_void>(f));
                me.call(INITIALIZE, 0, 0).ok()?;
                Some(me)
            })
        }
        /// # Safety
        /// `a` and `b` must be what the function `id` expects.
        unsafe fn call(self, id: u32, a: usize, b: usize) -> Result<(), i32> {
            // a third number that the function does not look at is no harm in this calling convention
            unsafe { self.call_of(id, a, b, 0) }
        }
        /// # Safety
        /// `a`, `b` and `c` must be what the function `id` expects.
        unsafe fn call_of(self, id: u32, a: usize, b: usize, c: usize) -> Result<(), i32> {
            unsafe {
                let f = (self.0)(id);
                if f.is_null() {
                    return Err(-3); // NVAPI_NO_IMPLEMENTATION
                }
                match std::mem::transmute::<*const c_void, unsafe extern "C" fn(usize, usize, usize) -> i32>(f)(a, b, c) {
                    0 => Ok(()),
                    e => Err(e),
                }
            }
        }
        /// The same card for NVML and for NVAPI has the same place on the bus.
        fn card(self, bus: u32) -> Option<usize> {
            let (mut l, mut n) = ([0usize; 64], 0u32);
            unsafe { self.call(CARDS, l.as_mut_ptr() as usize, &raw mut n as usize) }.ok()?;
            l.iter().take(n as usize).copied().find(|h| {
                let mut b = 0u32;
                unsafe { self.call(BUS, *h, &raw mut b as usize) }.is_ok() && b == bus
            })
        }
        /// `N` words, filled by a function that reads. `mask` goes after the version.
        fn get<const N: usize>(self, id: u32, card: usize, mask: &[u32]) -> Result<Box<[u32; N]>, i32> {
            let mut b = Box::new([0u32; N]);
            b[0] = version(N);
            b[1..=mask.len()].copy_from_slice(mask);
            unsafe { self.call(id, card, b.as_mut_ptr() as usize) }.map(|()| b)
        }
    }
    const fn version(words: usize) -> u32 {
        (words * 4) as u32 | 1 << 16
    }

    /// The states of the card, of rest (8) to of games (0), as the public `NV_GPU_PERF_PSTATES20_INFO` has them: five words, and for each state
    /// its number, a flag, eight clocks of eleven words and four voltages of six. The second version has voltages at the end.
    const STATE: usize = 2 + 8 * 11 + 4 * 6;
    const STATES: usize = 5 + 16 * STATE;
    const STATES_2: usize = STATES + 1 + 4 * 6;
    fn states(a: Api, card: usize) -> Result<Vec<u32>, i32> {
        let ask = |words: usize, v: u32| {
            let mut b = vec![0u32; words];
            b[0] = (words * 4) as u32 | v << 16;
            unsafe { a.call(GET_STATES, card, b.as_mut_ptr() as usize) }.map(|()| b)
        };
        ask(STATES_2, 2).or_else(|_| ask(STATES, 1))
    }
    /// Where the clock `domain` of the state of games is.
    fn place(b: &[u32], domain: u32) -> Option<usize> {
        let state = (0..b[2].min(16) as usize).map(|i| 5 + i * STATE).find(|s| b[*s] == 0)?;
        (0..b[3].min(8) as usize).map(|i| state + 2 + i * 11).find(|c| b[*c] == domain)
    }
    fn domain(memory: bool) -> u32 {
        if memory { 4 } else { 0 }
    }
    fn offset(b: &[u32], memory: bool) -> Option<(i32, i32, i32)> {
        let c = place(b, domain(memory)).filter(|c| b[c + 2] & 1 != 0)?;
        Some((b[c + 3] as i32 / 1000, b[c + 4] as i32 / 1000, b[c + 5] as i32 / 1000))
    }
    /// Over the normal, the least and the most, in MHz.
    pub fn shift(bus: u32, memory: bool) -> Option<(i32, i32, i32)> {
        let a = Api::load()?;
        offset(&states(a, a.card(bus)?).ok()?, memory)
    }
    pub fn set_shift(bus: u32, memory: bool, mhz: i32) -> Result<(), i32> {
        let a = Api::load().ok_or(-3)?;
        let card = a.card(bus).ok_or(-3)?;
        let now = states(a, card)?;
        // only this clock of this state, in the version that the driver knows
        let mut b = vec![0u32; now.len()];
        (b[0], b[2], b[3]) = (now[0], 1, 1);
        (b[7], b[10]) = (domain(memory), (mhz * 1000) as u32);
        unsafe { a.call(SET_STATES, card, b.as_ptr() as usize) }
    }
    /// What is on and what it may be, in percent of the normal.
    pub fn power(bus: u32) -> Option<(u32, Power)> {
        let a = Api::load()?;
        let c = a.card(bus)?;
        let (i, now) = (a.get::<46>(POWER_INFO, c, &[]).ok()?, a.get::<18>(GET_POWER, c, &[]).ok()?);
        let p = Power { min: i[5].div_ceil(1000), normal: i[8] / 1000, max: i[11] / 1000, unit: "%" };
        // the first byte says whether the rest is worth something
        (i[1] & 0xff != 0 && now[1] > 0 && p.min < p.max && (p.min..=p.max).contains(&p.normal) && p.max < 1000).then_some((now[4] / 1000, p))
    }
    pub fn set_power(bus: u32, percent: u32) -> Result<(), i32> {
        let a = Api::load().ok_or(-3)?;
        let mut b = [0u32; 18];
        (b[0], b[1], b[4]) = (version(18), 1, percent * 1000);
        unsafe { a.call(SET_POWER, a.card(bus).ok_or(-3)?, b.as_ptr() as usize) }
    }
    /// The least and the most percent of the fans.
    pub fn fan(bus: u32) -> Option<(u8, u8)> {
        let a = Api::load()?;
        // up to twenty coolers of twelve numbers
        let mut b = [0u32; 2 + 20 * 12];
        b[0] = (b.len() * 4) as u32 | 2 << 16;
        unsafe { a.call_of(GET_COOLERS, a.card(bus)?, 0, b.as_mut_ptr() as usize) }.ok()?;
        let r = (b[4].min(100) as u8, b[5].min(100) as u8);
        (b[1] > 0 && r.0 < r.1).then_some(r)
    }
    pub fn spin(bus: u32, percent: Option<u8>) -> Result<(), i32> {
        const BY_HAND: u32 = 1;
        const BY_ITSELF: u32 = 32;
        let a = Api::load().ok_or(-3)?;
        let mut b = [0u32; 1 + 20 * 2];
        b[0] = version(b.len());
        (b[1], b[2]) = percent.map_or((0, BY_ITSELF), |p| (p.into(), BY_HAND));
        unsafe { a.call_of(SET_COOLERS, a.card(bus).ok_or(-3)?, 0, b.as_ptr() as usize) }
    }

    /// Over a driver of paper with a GTX 670 (`paper/build.ps1`).
    #[test]
    fn paper_old_geforce() {
        if std::env::var_os("DH_PAPER_DRIVERS").is_none() {
            return;
        }
        const BUS: u32 = 7;
        assert_eq!((shift(BUS, false), shift(BUS, true)), (Some((0, -135, 549)), Some((0, -1000, 3000))));
        set_shift(BUS, false, 65).unwrap();
        set_shift(BUS, true, -200).unwrap();
        assert_eq!((shift(BUS, false).unwrap().0, shift(BUS, true).unwrap().0), (65, -200));
        assert_eq!(power(BUS), Some((100, Power { min: 45, normal: 100, max: 122, unit: "%" })));
        set_power(BUS, 115).unwrap();
        assert_eq!(power(BUS).unwrap().0, 115);
        assert_eq!(fan(BUS), Some((30, 95)));
        spin(BUS, Some(60)).unwrap();
        spin(BUS, None).unwrap();
        assert!(!bends(BUS) && curve(BUS, 0, 1200, true).is_empty());
        // a GTX 1080 there too: clocks counted twice, a curve that ends at 1974 MHz, a point that cannot be changed and the memory
        const NEW: u32 = 8;
        let last = |own| curve(NEW, 0, 1911, own).last().copied();
        assert!(bends(NEW));
        assert_eq!((curve(NEW, 0, 1911, true).len(), last(true)), (80, Some((1245, 1974))));
        hold(NEW, Some(1800), 1911).unwrap();
        assert_eq!((last(false), last(true)), (Some((1245, 1800)), Some((1245, 1974))), "held, and the curve of the factory is still known");
        hold(NEW, Some(1900), 1911).unwrap();
        assert_eq!(last(false), Some((1245, 1900)), "from the factory again, not from the last one");
        hold(NEW, Some(1000), 1911).unwrap();
        assert_eq!((last(false), last(true)), (Some((1245, 1000)), Some((1245, 1974))), "far under it, the unit is still known");
        hold(NEW, None, 1911).unwrap();
        assert_eq!(last(false), Some((1245, 1974)));
        assert_eq!((hold(BUS, Some(900), 1200), hold(9, None, 0)), (Err(-3), Err(-3)));
        assert_eq!((boost(BUS), shift(9, false)), (None, None), "a voltage that this card does not have, a card that is not there");
    }

    /// What the core gets now, in volts.
    pub fn now(bus: u32) -> Option<f32> {
        let a = Api::load()?;
        let v = a.get::<19>(VOLTS, a.card(bus)?, &[]).ok()?[10];
        (v > 0).then_some(v as f32 / 1e6)
    }
    /// 0 to 100: how much of the voltage above the normal, up to the ceiling that NVIDIA set, the card may use.
    pub fn boost(bus: u32) -> Option<i32> {
        let a = Api::load()?;
        Some(a.get::<10>(GET_BOOST, a.card(bus)?, &[]).ok()?[1] as i32).filter(|p| (0..=100).contains(p))
    }
    pub fn set_boost(bus: u32, percent: i32) -> Result<(), i32> {
        let a = Api::load().ok_or(-3)?;
        let mut b = a.get::<10>(GET_BOOST, a.card(bus).ok_or(-3)?, &[])?;
        b[1] = percent.clamp(0, 100) as u32;
        unsafe { a.call(SET_BOOST, a.card(bus).ok_or(-3)?, b.as_ptr() as usize) }
    }
    /// Which points there are (six words for each), and what each one is now: seven words, of which the first three are the
    /// kind, kHz and uV. Kind 1 is the memory.
    type Now = (Box<[u32; 1547]>, Box<[u32; 1802]>);
    fn table(a: Api, card: usize) -> Result<Now, i32> {
        let about = a.get::<1547>(POINTS, card, &[])?;
        let now = a.get::<1802>(CURVE, card, &about[1..9])?;
        Ok((about, now))
    }
    /// What was put on each point of a GTX 10, in the unit of `table`: nine words for each, and the sixth is it.
    fn bent(a: Api, card: usize, about: &[u32]) -> Result<Box<[u32; 2312]>, i32> {
        a.get::<2312>(GET_BENDS, card, &about[1..9])
    }
    const fn by(point: usize) -> usize {
        17 + 9 * point + 5
    }
    /// The clock of a point as it left the factory, in the unit of the driver.
    fn made(now: &[u32], bent: Option<&[u32; 2312]>, i: usize) -> i32 {
        now[18 + 7 * i] as i32 - bent.map_or(0, |b| b[by(i)] as i32)
    }
    /// A GTX 10 counts these clocks twice: a curve that ends near half of its `top` (MHz) is the sign of it.
    fn halved(now: &[u32], bent: Option<&[u32; 2312]>, top: u32) -> bool {
        (0..127).filter(|i| now[17 + 7 * i] == 0).map(|i| made(now, bent, i)).max().is_some_and(|k| k > 0 && (k as u32) < top * 700)
    }
    /// The clock that the card asks for at each voltage, as it left the factory: (mV, MHz). `shift`: the offset in use;
    /// `top`: the most that the card says it does, in MHz; `own`: its points may have been changed one by one.
    pub fn curve(bus: u32, shift: i32, top: u32, own: bool) -> Vec<(u16, u16)> {
        let read = || {
            let a = Api::load()?;
            let c = a.card(bus)?;
            let (about, s) = table(a, c).ok()?;
            let bent = own.then(|| bent(a, c, &about[..]).ok()).flatten();
            let twice = if halved(&s[..], bent.as_deref(), top) { 2 } else { 1 };
            let khz = |i: usize| made(&s[..], bent.as_deref(), i).max(0) as u32 * twice;
            Some(points((0..127).map(|i| [s[17 + 7 * i], khz(i), s[19 + 7 * i]]), shift))
        };
        read().unwrap_or_default()
    }
    /// The driver lets the points of this card be changed.
    pub fn bends(bus: u32) -> bool {
        let read = || {
            let a = Api::load()?;
            let c = a.card(bus)?;
            bent(a, c, &table(a, c).ok()?.0[..]).ok()
        };
        read().is_some()
    }
    /// No point of the curve goes over `cap` MHz; `None`: as they left the factory. It only ever takes clock away, and what
    /// the card did not keep is undone.
    pub fn hold(bus: u32, cap: Option<u32>, top: u32) -> Result<(), i32> {
        let a = Api::load().ok_or(-3)?;
        let card = a.card(bus).ok_or(-3)?;
        let (about, now) = table(a, card)?;
        let was = bent(a, card, &about[..])?;
        let cap = cap.map(|m| (m * 1000 / if halved(&now[..], Some(&was), top) { 2 } else { 1 }) as i32);
        let mut new = was.clone();
        for i in 0..127 {
            let (kind, khz) = (now[17 + 7 * i], now[18 + 7 * i] as i32);
            if kind == 0 && khz > 0 && about[17 + 6 * i] == 0 && about[18 + 6 * i] & 0xff == 1 {
                new[by(i)] = cap.map_or(0, |m| (m - made(&now[..], Some(&was), i)).min(0)) as u32;
            }
        }
        if new == was {
            return Ok(());
        }
        let put = |b: &[u32; 2312]| unsafe { a.call(SET_BENDS, card, b.as_ptr() as usize) };
        put(&new)?;
        let most = |s: &[u32]| (0..127).filter(|i| s[17 + 7 * i] == 0).map(|i| s[18 + 7 * i] as i32).max().unwrap_or(0);
        // two steps of the clock
        if cap.is_none_or(|m| table(a, card).is_ok_and(|s| most(&s.1[..]) <= m + 26_000)) {
            return Ok(());
        }
        put(&was)?;
        Err(-1)
    }
    fn points(l: impl Iterator<Item = [u32; 3]>, shift: i32) -> Vec<(u16, u16)> {
        let mut v: Vec<(u16, u16)> = l.filter(|p| p[0] == 0 && p[1] > 0 && p[2] > 0).map(|p| ((p[2] / 1000) as u16, (p[1] as i32 / 1000 - shift).max(0) as u16)).collect();
        // it must be a curve that rises, or it is not what we think it is
        if v.len() < 8 || !v.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 <= w[1].1) || !v.iter().all(|p| (300..1600).contains(&p.0) && p.1 < 6000) {
            v.clear();
        }
        // the flat foot, where the card rests, says nothing
        let foot = v.iter().take_while(|p| p.1 == v[0].1).count().saturating_sub(1);
        v.drain(..foot);
        v
    }
    #[test]
    fn a_curve_that_is_not_one_is_left_out() {
        let good = |n: u32| (0..n).map(|i| [0, 180_000 + i.saturating_sub(3) * 90_000, 450_000 + i * 10_000]);
        let v = points(good(20).chain([[1, 405_000, 545_000]]), 90);
        assert_eq!((v.len(), v[0], v[1]), (17, (480, 90), (490, 180)), "without the foot, the memory and the offset in use");
        assert!(points(good(4), 0).is_empty() && points(good(20).map(|p| [0, p[1], 900_000]), 0).is_empty());
    }
}

/// This PC, only read.
#[test]
fn reads_the_card() {
    for c in Nvidia.cards().unwrap_or_default() {
        println!("{} core {:?} memory {:?} power {:?} volts {:?} fan {:?} top {} now {:?}", c.name, c.core, c.memory, c.power, c.volts, c.fan, c.top, c.now);
        let old = nvml().and_then(|n| n.device_by_uuid(c.uuid.as_str()).ok()).and_then(|d| bus(&d)).map(|b| (volts::shift(b, false), volts::shift(b, true), volts::power(b), volts::fan(b)));
        println!("the old way: {old:?}");
        println!("undervolts {:?}", crate::undervolt::levels(crate::know::card(&c.name, false), &c));
        println!("curve {:?}", c.points);
        println!("{} points, {:?} to {:?}; {:?} V at {:?} C", c.points.len(), c.points.first(), c.points.last(), Nvidia.volts(&c), Nvidia.heat(&c));
    }
}
