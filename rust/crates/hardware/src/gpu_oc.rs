//! The clocks and the power of an NVIDIA card, changed through its own driver (NVML), like MSI Afterburner does. The driver
//! forgets everything when the PC restarts, so a bad number never lasts; and a new one goes back by itself unless the person
//! says that the picture is fine. Voltage and fans are never touched.
use dh_core::settings;
use nvml_wrapper::enum_wrappers::device::{Clock, PerformanceState};
use nvml_wrapper::enums::device::GpuLockedClocksSetting;
use nvml_wrapper::{Device, Nvml};
use serde::{Deserialize, Serialize};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const WAIT: Duration = Duration::from_secs(20);
/// A memory clock is sent twice per tick: the driver counts the sends, and MSI Afterburner (and every guide) the ticks.
const TWICE: i32 = 2;

#[derive(Serialize, Deserialize, Clone, Copy, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Tune {
    /// MHz over (or under) the normal, as MSI Afterburner writes them.
    pub core: i32,
    pub memory: i32,
    /// Watts; `None`: the normal of the card.
    pub power: Option<u32>,
    /// The core never goes over it (MHz). With a positive `core`, the same clock with less voltage: an undervolt.
    pub cap: Option<u32>,
}
impl Tune {
    pub fn is_normal(&self) -> bool {
        *self == Self::default()
    }
    /// Only what this card takes.
    fn within(self, c: &Card) -> Self {
        let held = |v: i32, r: Option<(i32, i32)>| r.map_or(0, |r| v.clamp(r.0, r.1));
        Self {
            core: held(self.core, c.core),
            memory: held(self.memory, c.memory),
            power: self.power.zip(c.power).map(|(w, p)| w.clamp(p.min, p.max)).filter(|w| Some(*w) != c.power.map(|p| p.normal)),
            cap: self.cap.filter(|m| *m < c.top).map(|m| m.max(c.top / 3)),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Power {
    pub min: u32,
    pub normal: u32,
    pub max: u32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub uuid: String,
    pub name: String,
    /// The least and the most that the driver takes; `None`: it does not let this card be changed.
    pub core: Option<(i32, i32)>,
    pub memory: Option<(i32, i32)>,
    pub power: Option<Power>,
    /// The highest clock of the core (MHz).
    pub top: u32,
    pub now: Tune,
}

/// Why it did not work, for the page to say in the language of the person.
#[derive(Clone, Debug, PartialEq)]
pub enum No {
    /// No NVIDIA card, or its driver does not answer.
    NoDriver,
    /// The driver is older than these controls, or the card does not have them.
    NotThere,
    Refused(String),
}
fn no(e: nvml_wrapper::error::NvmlError) -> No {
    use nvml_wrapper::error::NvmlError as E;
    match e {
        E::NotSupported | E::FailedToLoadSymbol(_) | E::FunctionNotFound => No::NotThere,
        e => No::Refused(e.to_string()),
    }
}

/// What does the work. The tests have one of their own.
trait Driver: Send + Sync {
    fn card(&self) -> Result<Card, No>;
    fn put(&self, c: &Card, t: Tune) -> Result<(), No>;
}
struct Nvidia;
impl Nvidia {
    /// The card with the most memory, as everywhere in DarkHub.
    fn with<T>(f: impl FnOnce(&mut Device) -> Result<T, No>) -> Result<T, No> {
        let n = Nvml::init().map_err(|_| No::NoDriver)?;
        let mut best: Option<(u64, Device)> = None;
        for i in 0..n.device_count().map_err(no)? {
            let Ok(d) = n.device_by_index(i) else { continue };
            let m = d.memory_info().map_or(0, |m| m.total);
            if best.as_ref().is_none_or(|b| m > b.0) {
                best = Some((m, d));
            }
        }
        f(&mut best.ok_or(No::NoDriver)?.1)
    }
}
impl Driver for Nvidia {
    fn card(&self) -> Result<Card, No> {
        Self::with(|d| {
            let of = |k| d.clock_offset(k, PerformanceState::Zero).ok();
            let (core, memory) = (of(Clock::Graphics), of(Clock::Memory));
            let power = d.power_management_limit_constraints().ok().zip(d.power_management_limit_default().ok()).map(|(c, n)| Power { min: c.min_limit.div_ceil(1000), normal: n / 1000, max: c.max_limit / 1000 }).filter(|p| p.max > p.min);
            let limit = d.power_management_limit().ok().map(|w| w / 1000);
            Ok(Card {
                uuid: d.uuid().map_err(no)?,
                name: d.name().map_err(no)?,
                now: Tune {
                    core: core.as_ref().map_or(0, |o| o.clock_offset_mhz),
                    memory: memory.as_ref().map_or(0, |o| o.clock_offset_mhz / TWICE),
                    power: limit.zip(power).filter(|(w, p)| *w != p.normal).map(|x| x.0),
                    // the driver does not say which one is set: `state` remembers what DarkHub put
                    cap: None,
                },
                core: core.map(|o| (o.min_clock_offset_mhz, o.max_clock_offset_mhz)).filter(|r| r.0 < r.1),
                memory: memory.map(|o| (o.min_clock_offset_mhz / TWICE, o.max_clock_offset_mhz / TWICE)).filter(|r| r.0 < r.1),
                power,
                top: d.max_clock_info(Clock::Graphics).unwrap_or(0),
            })
        })
    }
    fn put(&self, c: &Card, t: Tune) -> Result<(), No> {
        Self::with(|d| {
            if d.uuid().map_err(no)? != c.uuid {
                return Err(No::NoDriver);
            }
            // less first: clocks that go down do it before the cap leaves, and the others rise only with the power and the cap in place
            let below = |kind, v: i32| d.clock_offset(kind, PerformanceState::Zero).is_ok_and(|o| v < o.clock_offset_mhz);
            let (core, memory) = (c.core.is_some() && below(Clock::Graphics, t.core), c.memory.is_some() && below(Clock::Memory, t.memory * TWICE));
            if core {
                d.set_clock_offset(Clock::Graphics, PerformanceState::Zero, t.core).map_err(no)?;
            }
            if memory {
                d.set_clock_offset(Clock::Memory, PerformanceState::Zero, t.memory * TWICE).map_err(no)?;
            }
            if let Some(p) = c.power {
                d.set_power_management_limit(t.power.unwrap_or(p.normal) * 1000).map_err(no)?;
            }
            match t.cap {
                Some(m) => d.set_gpu_locked_clocks(GpuLockedClocksSetting::Numeric { min_clock_mhz: 0, max_clock_mhz: m }).map_err(no)?,
                // never asked for: a card without this control is not an error
                None => _ = d.reset_gpu_locked_clocks(),
            }
            if c.core.is_some() && !core {
                d.set_clock_offset(Clock::Graphics, PerformanceState::Zero, t.core).map_err(no)?;
            }
            if c.memory.is_some() && !memory {
                d.set_clock_offset(Clock::Memory, PerformanceState::Zero, t.memory * TWICE).map_err(no)?;
            }
            Ok(())
        })
    }
}

/// What is kept between one start and the next.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Saved {
    pub uuid: String,
    pub tune: Tune,
    /// Puts it again when DarkHub opens.
    pub always: bool,
    /// It was put and has not proved itself for a minute. Found at the start: the PC died with it.
    trying: bool,
}
const FILE: &str = "gpu-tune";

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Rest,
    Working,
    /// The new numbers are on; without an answer the old ones come back at this time.
    Asking(Tune, Instant),
}
struct Inner {
    state: State,
    card: Option<Result<Card, No>>,
    cap: Option<u32>,
    saved: Saved,
    error: Option<No>,
    /// It was turned off by itself at the start: the last time ended badly.
    distrust: bool,
    answer: Option<bool>,
}
pub struct Tuner {
    inner: Mutex<Inner>,
    bell: Condvar,
    driver: Box<dyn Driver>,
    wait: Duration,
    /// Tests write nothing.
    real: bool,
}
pub static TUNER: std::sync::LazyLock<Tuner> = std::sync::LazyLock::new(|| Tuner::new(Box::new(Nvidia), WAIT, true));

/// What the page shows, all of the same moment.
#[derive(Clone)]
pub struct View {
    pub state: State,
    pub card: Option<Result<Card, No>>,
    pub always: bool,
    pub error: Option<No>,
    pub distrust: bool,
}

impl Tuner {
    fn new(driver: Box<dyn Driver>, wait: Duration, real: bool) -> Self {
        let saved = if real { settings::load(FILE) } else { Saved::default() };
        Self { inner: Mutex::new(Inner { state: State::Rest, card: None, cap: None, saved, error: None, distrust: false, answer: None }), bell: Condvar::new(), driver, wait, real }
    }
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn view(&self) -> View {
        let g = self.lock();
        let card = g.card.clone().map(|c| c.map(|mut c| { c.now.cap = g.cap; c }));
        View { state: g.state.clone(), card, always: g.saved.always, error: g.error.clone(), distrust: g.distrust }
    }
    fn write(&self, s: &Saved) {
        if self.real {
            // now and not later: it must be there if the PC dies in the next second
            let _ = settings::save(FILE, s);
        }
    }
    /// Asks the driver. Never call it from the screen.
    pub fn read(&self) {
        let c = self.driver.card();
        self.lock().card = Some(c);
    }
    /// Puts `t`, and the old numbers again when nobody says yes. Never call it from the screen: it lasts until the answer.
    pub fn attempt(&self, t: Tune, tell: impl Fn()) {
        let (card, old) = {
            let mut g = self.lock();
            let Some(Ok(card)) = g.card.clone() else { return };
            if g.state != State::Rest {
                return;
            }
            (g.state, g.error, g.answer, g.distrust) = (State::Working, None, None, false);
            (card.clone(), Tune { cap: g.cap, ..card.now })
        };
        tell();
        let t = t.within(&card);
        if let Err(e) = self.driver.put(&card, t) {
            // a part of it may have been put
            let _ = self.driver.put(&card, old);
            let mut g = self.lock();
            (g.state, g.error) = (State::Rest, Some(e));
            drop(g);
            return tell();
        }
        // less than the normal does not need a question: nothing can go wrong with it
        let until = Instant::now() + self.wait;
        let mut g = self.lock();
        let calm = t.core <= 0 && t.memory <= 0;
        if !calm {
            g.state = State::Asking(t, until);
            drop(g);
            tell();
            g = self.lock();
        }
        while !calm && g.answer.is_none() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            g = self.bell.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        let keep = calm || g.answer == Some(true);
        g.state = State::Working;
        drop(g);
        let r = if keep { Ok(()) } else { self.driver.put(&card, old) };
        let now = self.driver.card();
        let mut g = self.lock();
        g.cap = if keep { t.cap } else { old.cap };
        if keep {
            g.saved = Saved { uuid: card.uuid, tune: t, always: g.saved.always && !t.is_normal(), trying: false };
            self.write(&g.saved);
        }
        (g.state, g.card, g.error) = (State::Rest, Some(now), r.err());
        drop(g);
        tell();
    }
    pub fn answer(&self, keep: bool) {
        self.lock().answer = Some(keep);
        self.bell.notify_all();
    }
    pub fn set_always(&self, on: bool) {
        let mut g = self.lock();
        // what is on the card may have come from another program; the cap is the one thing that the card does not tell
        if let Some(Ok(c)) = g.card.clone().filter(|_| on) && (c.uuid != g.saved.uuid || Tune { cap: g.saved.tune.cap, ..c.now } != g.saved.tune) {
            (g.saved.uuid, g.saved.tune) = (c.uuid, Tune { cap: g.cap, ..c.now });
        }
        g.saved.always = on;
        g.distrust = false;
        self.write(&g.saved);
    }
    /// DarkHub opened: the numbers that the person kept, if they asked for it. After a minute with them they are trusted.
    pub fn start(&self) {
        let s = self.lock().saved.clone();
        if s.trying {
            let mut g = self.lock();
            (g.saved.trying, g.saved.always, g.distrust) = (false, false, true);
            return self.write(&g.saved);
        }
        if !s.always || s.tune.is_normal() {
            return;
        }
        self.read();
        let Some(Ok(card)) = self.lock().card.clone() else { return };
        // another card, or another program already changed it
        if card.uuid != s.uuid || !card.now.is_normal() {
            return;
        }
        let try_it = |trying| {
            let mut g = self.lock();
            g.saved.trying = trying;
            self.write(&g.saved);
        };
        try_it(true);
        let t = s.tune.within(&card);
        match self.driver.put(&card, t) {
            Ok(()) => self.lock().cap = t.cap,
            Err(e) => self.lock().error = Some(e),
        }
        self.read();
        std::thread::sleep(self.wait * 3);
        try_it(false);
    }
    /// DarkHub or Windows is ending in good order: it was no crash, even in the first minute.
    pub fn ending(&self) {
        let mut g = self.lock();
        if g.saved.trying {
            g.saved.trying = false;
            self.write(&g.saved);
        }
    }
    /// Closing in the middle of a question is a no.
    pub fn close(&self) {
        self.ending();
        if matches!(self.lock().state, State::Asking(..)) {
            self.answer(false);
            let end = Instant::now() + Duration::from_secs(4);
            while self.lock().state != State::Rest && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    /// A card of paper: what was put, in order, and whether it refuses the memory.
    #[derive(Clone, Default)]
    struct Paper(Arc<Mutex<Vec<Tune>>>, bool);
    impl Driver for Paper {
        fn card(&self) -> Result<Card, No> {
            let now = self.0.lock().unwrap().last().copied().unwrap_or_default();
            Ok(Card { uuid: "a".into(), name: "card".into(), core: Some((-1000, 1000)), memory: Some((-1000, 3000)), power: Some(Power { min: 123, normal: 145, max: 160 }), top: 3090, now: Tune { cap: None, ..now } })
        }
        fn put(&self, _: &Card, t: Tune) -> Result<(), No> {
            self.0.lock().unwrap().push(t);
            if self.1 && t.memory > 0 { Err(No::NotThere) } else { Ok(()) }
        }
    }
    fn tuner(refuses: bool) -> (Arc<Tuner>, Paper) {
        let p = Paper(Default::default(), refuses);
        let t = Arc::new(Tuner::new(Box::new(p.clone()), Duration::from_millis(80), false));
        t.read();
        (t, p)
    }
    #[test]
    fn a_new_clock_stays_only_with_a_yes() {
        let (t, p) = tuner(false);
        let new = Tune { core: 150, memory: 9000, power: Some(500), cap: Some(2800) };
        t.attempt(new, || ());
        let l = p.0.lock().unwrap().clone();
        assert_eq!(l, [Tune { core: 150, memory: 3000, power: Some(160), cap: Some(2800) }, Tune::default()], "held to what the card takes, then back");
        assert_eq!(t.view().state, State::Rest);
        // the answer comes while it asks
        let t2 = t.clone();
        t.attempt(new, move || if matches!(t2.view().state, State::Asking(..)) { t2.answer(true) });
        let v = t.view();
        assert_eq!(v.card.unwrap().unwrap().now, Tune { core: 150, memory: 3000, power: Some(160), cap: Some(2800) });
        // back to the normal is not a question
        t.attempt(Tune::default(), || ());
        assert!(t.view().card.unwrap().unwrap().now.is_normal() && t.lock().saved.tune.is_normal());
    }
    #[test]
    fn what_the_driver_refuses_leaves_nothing_behind() {
        let (t, p) = tuner(true);
        t.attempt(Tune { core: 100, memory: 500, ..Default::default() }, || ());
        assert_eq!(t.view().error, Some(No::NotThere));
        assert_eq!(p.0.lock().unwrap().last(), Some(&Tune::default()));
    }
    #[test]
    fn a_tune_that_killed_the_pc_is_not_put_again() {
        let (t, p) = tuner(false);
        let tune = Tune { core: 120, ..Default::default() };
        t.lock().saved = Saved { uuid: "a".into(), tune, always: true, trying: false };
        t.start();
        assert!(p.0.lock().unwrap().last() == Some(&tune) && !t.lock().saved.trying);
        t.lock().saved.trying = true;
        t.start();
        let v = t.view();
        assert!(v.distrust && !v.always && p.0.lock().unwrap().len() == 1);
    }
    #[test]
    fn closing_in_the_first_minute_is_not_a_crash() {
        let (t, _) = tuner(false);
        t.lock().saved = Saved { uuid: "a".into(), tune: Tune { core: 120, ..Default::default() }, always: true, trying: true };
        t.close();
        let kept = t.lock().saved.clone();
        assert!(kept.always && !kept.trying);
    }
    #[test]
    fn what_is_put_again_is_what_is_on_the_card() {
        let (t, p) = tuner(false);
        let (old, other) = (Tune { core: 200, cap: Some(2600), ..Default::default() }, Tune { core: 60, ..Default::default() });
        t.lock().saved = Saved { uuid: "a".into(), tune: old, ..Default::default() };
        p.0.lock().unwrap().push(old);
        t.read();
        t.set_always(true);
        assert_eq!(t.lock().saved.tune, old, "with its cap");
        p.0.lock().unwrap().push(other);
        t.read();
        t.set_always(true);
        assert_eq!(t.lock().saved.tune, other, "another program changed it");
    }
    /// This PC, only read.
    #[test]
    fn reads_the_card() {
        println!("{:?}", Nvidia.card());
    }
}
