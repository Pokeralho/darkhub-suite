//! NVIDIA. Clocks, power and fans go through the public library of the driver (NVML). The voltage has no public door: it
//! goes through the functions of NVAPI that MSI Afterburner and the others use, and a card without them just has no voltage.
use super::{Card, Driver, No, Power, Tune, Volts};
use crate::fps::Maker;
use nvml_wrapper::enum_wrappers::device::{Clock, PerformanceState, TemperatureSensor};
use nvml_wrapper::enums::device::GpuLockedClocksSetting;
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

pub struct Nvidia;
impl Nvidia {
    fn read(d: &Device) -> Result<Card, No> {
        let of = |k| d.clock_offset(k, PerformanceState::Zero).ok();
        let (core, memory) = (of(Clock::Graphics), of(Clock::Memory));
        let power = d.power_management_limit_constraints().ok().zip(d.power_management_limit_default().ok()).map(|(c, n)| Power { min: c.min_limit.div_ceil(1000), normal: n / 1000, max: c.max_limit / 1000, unit: "W" }).filter(|p| p.max > p.min);
        let limit = d.power_management_limit().ok().map(|w| w / 1000);
        let bus = d.pci_info().ok().map(|p| p.bus);
        let boost = bus.and_then(volts::boost);
        let shift = core.as_ref().map_or(0, |o| o.clock_offset_mhz);
        Ok(Card {
            uuid: d.uuid().map_err(no)?,
            name: d.name().map_err(no)?,
            maker: Maker::Nvidia,
            now: Tune {
                core: shift,
                memory: memory.as_ref().map_or(0, |o| o.clock_offset_mhz / TWICE),
                volts: boost.unwrap_or(0),
                power: limit.zip(power).filter(|(w, p)| *w != p.normal).map(|x| x.0),
                // the driver does not say which ones are set: the tuner remembers what DarkHub put
                cap: None,
                fan: None,
            },
            core: core.map(|o| (o.min_clock_offset_mhz, o.max_clock_offset_mhz)).filter(|r| r.0 < r.1),
            memory: memory.map(|o| (o.min_clock_offset_mhz / TWICE, o.max_clock_offset_mhz / TWICE)).filter(|r| r.0 < r.1),
            memory_unit: "MHz",
            power,
            volts: boost.map(|_| Volts { min: 0, max: 100, step: 5, unit: "%" }),
            fan: d.num_fans().ok().filter(|n| *n > 0).and_then(|_| d.min_max_fan_speed().ok()).map(|(a, b)| (a.min(100) as u8, b.min(100) as u8)).filter(|r| r.0 < r.1),
            own_fan: true,
            keeps: false,
            top: d.max_clock_info(Clock::Graphics).unwrap_or(0),
            points: bus.map(|b| volts::curve(b, shift)).unwrap_or_default(),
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
            let below = |kind, v: i32| d.clock_offset(kind, PerformanceState::Zero).is_ok_and(|o| v < o.clock_offset_mhz);
            let (core, memory) = (c.core.is_some() && below(Clock::Graphics, t.core), c.memory.is_some() && below(Clock::Memory, t.memory * TWICE));
            let offset = |d: &mut Device, kind, v| d.set_clock_offset(kind, PerformanceState::Zero, v).map_err(no);
            // what takes load off is tried to the end, even after one that refused
            let mut l = vec![];
            if core {
                l.push(offset(d, Clock::Graphics, t.core));
            }
            if memory {
                l.push(offset(d, Clock::Memory, t.memory * TWICE));
            }
            if c.volts.is_some() {
                l.push(d.pci_info().map_err(no).and_then(|p| if volts::boost(p.bus) == Some(t.volts) { Ok(()) } else { volts::set_boost(p.bus, t.volts).map_err(|e| No::Refused(format!("NVAPI {e}"))) }));
            }
            if let Some(p) = c.power {
                l.push(d.set_power_management_limit(t.power.unwrap_or(p.normal) * 1000).map_err(no));
            }
            if let Some(m) = t.cap {
                l.push(d.set_gpu_locked_clocks(GpuLockedClocksSetting::Numeric { min_clock_mhz: 0, max_clock_mhz: m }).map_err(no));
            }
            l.into_iter().collect::<Result<(), _>>()?;
            // and only with all of that in place the cap leaves and the clocks rise
            if t.cap.is_none() {
                // never asked for: a card without this control is not an error
                let _ = d.reset_gpu_locked_clocks();
            }
            if c.core.is_some() && !core {
                offset(d, Clock::Graphics, t.core)?;
            }
            if c.memory.is_some() && !memory {
                offset(d, Clock::Memory, t.memory * TWICE)?;
            }
            Ok(())
        })
    }
    fn heat(&self, c: &Card) -> Option<f32> {
        with(c, |d| d.temperature(TemperatureSensor::Gpu).map_err(no)).ok().map(|t| t as f32)
    }
    fn spin(&self, c: &Card, percent: Option<u8>) -> Result<(), No> {
        with(c, |d| {
            // every one of them, even after one that refused: none stays forgotten at a low speed
            let r: Vec<_> = (0..d.num_fans().map_err(no)?).map(|i| match percent {
                Some(p) => d.set_fan_speed(i, u32::from(p)),
                None => d.set_default_fan_speed(i),
            }).collect();
            r.into_iter().collect::<Result<(), _>>().map_err(no)
        })
    }
    fn volts(&self, c: &Card) -> Option<f32> {
        with(c, |d| d.pci_info().map_err(no)).ok().and_then(|p| volts::now(p.bus))
    }
}

/// The private functions, by the names that the community gave them. Each structure begins with its size and its version, and
/// the driver refuses one that it does not know: a change in a new driver takes the control away, it does not break the card.
mod volts {
    use std::ffi::c_void;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    use windows::core::{s, w};

    const INITIALIZE: u32 = 0x0150_e828;
    const CARDS: u32 = 0xe5ac_921f;
    const BUS: u32 = 0x1be0_b8e5;
    const VOLTS: u32 = 0x465f_9bcf;
    const GET_BOOST: u32 = 0x9df2_3ca1;
    const SET_BOOST: u32 = 0xb930_6d9b;
    const POINTS: u32 = 0x507b_4b59;
    const CURVE: u32 = 0x2153_7ad4;

    #[derive(Clone, Copy)]
    struct Api(unsafe extern "C" fn(u32) -> *const c_void);
    impl Api {
        fn load() -> Option<Self> {
            static ONE: std::sync::OnceLock<Option<Api>> = std::sync::OnceLock::new();
            *ONE.get_or_init(|| unsafe {
                let lib = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
                let f = GetProcAddress(lib, s!("nvapi_QueryInterface"))?;
                let me = Api(std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(u32) -> *const c_void>(f));
                me.call(INITIALIZE, 0, 0).ok()?;
                Some(me)
            })
        }
        /// # Safety
        /// `a` and `b` must be what the function `id` expects.
        unsafe fn call(self, id: u32, a: usize, b: usize) -> Result<(), i32> {
            unsafe {
                let f = (self.0)(id);
                if f.is_null() {
                    return Err(-3); // NVAPI_NO_IMPLEMENTATION
                }
                match std::mem::transmute::<*const c_void, unsafe extern "C" fn(usize, usize) -> i32>(f)(a, b) {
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
    /// The clock that the card asks for at each voltage, as it left the factory: (mV, MHz). `shift`: the offset in use.
    pub fn curve(bus: u32, shift: i32) -> Vec<(u16, u16)> {
        let read = || {
            let a = Api::load()?;
            let c = a.card(bus)?;
            let mask = a.get::<1547>(POINTS, c, &[]).ok()?;
            let s = a.get::<1802>(CURVE, c, &mask[1..5]).ok()?;
            // seven words for each point: kind, kHz, uV and four more. Kind 1 is the memory
            Some(points((0..127).map(|i| [s[17 + 7 * i], s[18 + 7 * i], s[19 + 7 * i]]), shift))
        };
        read().unwrap_or_default()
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
        println!("{} points, {:?} to {:?}; {:?} V at {:?} C", c.points.len(), c.points.first(), c.points.last(), Nvidia.volts(&c), Nvidia.heat(&c));
    }
}
