//! The clocks, the voltage, the power and the fans of a graphics card, changed through the driver of its maker, like MSI
//! Afterburner does. A new number goes back by itself unless the person says that the picture is fine, and one that killed
//! the PC is not put again.
mod amd;
mod amd_old;
mod intel;
mod nvidia;

use crate::fps::Maker;
use dh_core::settings;
use serde::{Deserialize, Serialize};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::PCWSTR;

pub const WAIT: Duration = Duration::from_secs(20);
/// Where a curve of the fans has its points (Celsius).
pub const HEAT: [u8; 5] = [40, 55, 65, 75, 85];
/// At the hottest point the fans never turn less than this, whatever the person asked for, and over 90 degrees they all go to the top.
const HOT: u8 = 80;
/// Between one try and the next, for a driver that is busy or a card that is asleep.
const BREATH: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 100 });

#[derive(Serialize, Deserialize, Clone, Copy, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Tune {
    /// MHz over (or under) the normal, as MSI Afterburner writes them.
    pub core: i32,
    pub memory: i32,
    /// Over (or under) the normal, in the unit of the card: mV, or percent of what NVIDIA lets it go over.
    pub volts: i32,
    /// Watts, or percent of the normal on an AMD card; `None`: the normal of the card.
    pub power: Option<u32>,
    /// The core never goes over it (MHz). With a positive `core`, the same clock with less voltage: an undervolt.
    pub cap: Option<u32>,
    /// Percent at each point of `HEAT`; `None`: the card decides.
    pub fan: Option<[u8; 5]>,
}
impl Tune {
    pub fn is_normal(&self) -> bool {
        *self == Self::default()
    }
    /// Only what this card takes.
    pub fn within(self, c: &Card) -> Self {
        let held = |v: i32, r: Option<(i32, i32)>| r.map_or(0, |r| v.clamp(r.0, r.1));
        Self {
            core: held(self.core, c.core),
            memory: held(self.memory, c.memory),
            volts: held(self.volts, c.volts.map(|v| (v.min, v.max))),
            power: self.power.zip(c.power).map(|(w, p)| w.clamp(p.min, p.max)).filter(|w| Some(*w) != c.power.map(|p| p.normal)),
            cap: self.cap.filter(|m| *m < c.top).map(|m| m.max(c.top / 3)),
            fan: self.fan.zip(c.fan).map(|(f, r)| safe(f, r)),
        }
    }
    /// The same numbers, as far as the steps of a card can tell.
    fn near(&self, now: &Self) -> bool {
        let of = |a: i32, b: i32, by: i32| (a - b).abs() < by;
        let power = self.power.is_some() == now.power.is_some() && self.power.zip(now.power).is_none_or(|(a, b)| a.abs_diff(b) < 3);
        let fan = self.fan.is_some() == now.fan.is_some() && self.fan.zip(now.fan).is_none_or(|(a, b)| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 6));
        of(self.core, now.core, 10) && of(self.memory, now.memory, 10) && of(self.volts, now.volts, 10) && power && fan
    }
    /// It can crash the PC: more clock than the normal, or another voltage. Less of a clock cannot, and fans neither.
    fn risky(&self) -> bool {
        self.core > 0 || self.memory > 0 || self.volts != 0
    }
}
/// A curve that never goes down as the card heats, and never leaves it hot.
pub fn safe(mut f: [u8; 5], (least, most): (u8, u8)) -> [u8; 5] {
    f[4] = f[4].max(HOT);
    for i in 0..5 {
        f[i] = f[i].clamp(least, most).max(if i > 0 { f[i - 1] } else { 0 });
    }
    f
}
/// The height at `x` of a line through these points; flat before the first and after the last.
pub fn reach(l: &[(f32, f32)], x: f32) -> f32 {
    let Some(first) = l.first() else { return 0.0 };
    if x <= first.0 {
        return first.1;
    }
    l.windows(2).find(|w| x <= w[1].0).map_or(l[l.len() - 1].1, |w| w[0].1 + (w[1].1 - w[0].1) * (x - w[0].0) / (w[1].0 - w[0].0).max(0.01))
}
pub fn fan_at(f: [u8; 5], heat: f32) -> u8 {
    fan_height(f, heat).round() as u8
}
/// The same before it becomes a whole number, for the drawing.
pub fn fan_height(f: [u8; 5], heat: f32) -> f32 {
    if heat >= 90.0 {
        return 100.0;
    }
    let l: Vec<(f32, f32)> = HEAT.iter().zip(f).map(|(h, v)| (f32::from(*h), f32::from(v))).collect();
    reach(&l, heat)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Power {
    pub min: u32,
    pub normal: u32,
    pub max: u32,
    pub unit: &'static str,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volts {
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub unit: &'static str,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    /// The name that the driver never changes.
    pub uuid: String,
    pub name: String,
    pub maker: Maker,
    /// The least and the most that the driver takes; `None`: it does not let this card be changed.
    pub core: Option<(i32, i32)>,
    pub memory: Option<(i32, i32)>,
    pub memory_unit: &'static str,
    pub power: Option<Power>,
    pub volts: Option<Volts>,
    /// The least and the most percent.
    pub fan: Option<(u8, u8)>,
    /// The card cannot follow a curve by itself: DarkHub turns the fans, while it is open.
    pub own_fan: bool,
    /// The driver puts the numbers again after a restart.
    pub keeps: bool,
    /// The highest clock of the core (MHz); 0: this card has no top to choose.
    pub top: u32,
    /// What the card asks for as it left the factory: (mV, MHz), rising. Empty when it does not say.
    pub points: Vec<(u16, u16)>,
    pub now: Tune,
}
impl Card {
    fn has_something(&self) -> bool {
        self.core.is_some() || self.memory.is_some() || self.power.is_some() || self.volts.is_some() || self.fan.is_some()
    }
}

/// Why it did not work, for the page to say in the language of the person.
#[derive(Clone, Debug, PartialEq)]
pub enum No {
    /// No card of these makers, or its driver does not answer.
    NoDriver,
    /// The driver is older than these controls, or the card does not have them.
    NotThere,
    Refused(String),
    /// The driver said yes, and the card is not with the numbers.
    Ignored,
    /// The driver only does it after a restart, when nobody would be there to say that the picture is fine.
    Later,
    /// The numbers of a tune that nobody confirmed are still on the card.
    Stuck,
    /// The driver crashed and came back: the tune is not put again.
    Dropped,
    /// Another program changes the numbers again and again.
    Fought,
    /// The card has its fans back: it stopped saying its heat, or did not take a speed.
    Fans,
}

/// What does the work: one for each maker. The tests have one of their own.
trait Driver: Send + Sync {
    fn cards(&self) -> Result<Vec<Card>, No>;
    /// The fans too, on a card that follows a curve by itself.
    fn put(&self, c: &Card, t: Tune) -> Result<(), No>;
    fn heat(&self, _: &Card) -> Option<f32> {
        None
    }
    /// `None`: as the card wants.
    fn spin(&self, _: &Card, _percent: Option<u8>) -> Result<(), No> {
        Err(No::NotThere)
    }
    /// What the core gets now.
    fn volts(&self, _: &Card) -> Option<f32> {
        None
    }
    /// Windows brought a video driver back from a crash in this last time. `None`: it does not say.
    fn crashed(&self, _: Duration) -> Option<bool> {
        None
    }
    /// Windows started, in this last time, after a PC that froze or lost its power.
    fn died(&self, _: Duration) -> Option<bool> {
        None
    }
}
/// The library of a maker, from the folder of Windows and nowhere else. `file`: the same name, for the tests.
fn library(name: PCWSTR, file: &str) -> Option<HMODULE> {
    #[cfg(test)]
    if let Some(dir) = std::env::var_os("DH_PAPER_DRIVERS") {
        let path = windows::core::HSTRING::from(std::path::Path::new(&dir).join(file).as_os_str());
        return unsafe { LoadLibraryExW(&path, None, Default::default()) }.ok();
    }
    let _ = file;
    unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()
}
/// The three makers as one: a PC may have cards of more than one.
struct All;
impl All {
    fn of(m: Maker) -> &'static dyn Driver {
        match m {
            Maker::Amd => &amd::Amd,
            Maker::Intel => &intel::Intel,
            _ => &nvidia::Nvidia,
        }
    }
}
impl Driver for All {
    fn cards(&self) -> Result<Vec<Card>, No> {
        let (mut l, mut why) = (vec![], No::NoDriver);
        for m in [Maker::Nvidia, Maker::Amd, Maker::Intel] {
            match Self::of(m).cards() {
                Ok(c) if c.iter().any(Card::has_something) => l.extend(c.into_iter().filter(Card::has_something)),
                Ok(c) if c.is_empty() => {}
                Ok(_) => why = No::NotThere,
                Err(No::NoDriver) => {}
                Err(e) => why = e,
            }
        }
        if l.is_empty() { Err(why) } else { Ok(l) }
    }
    fn put(&self, c: &Card, t: Tune) -> Result<(), No> {
        // the card of who runs the tests is a real one
        if cfg!(test) { Err(No::NotThere) } else { Self::of(c.maker).put(c, t) }
    }
    fn heat(&self, c: &Card) -> Option<f32> {
        Self::of(c.maker).heat(c)
    }
    fn spin(&self, c: &Card, percent: Option<u8>) -> Result<(), No> {
        if cfg!(test) { Err(No::NotThere) } else { Self::of(c.maker).spin(c, percent) }
    }
    fn volts(&self, c: &Card) -> Option<f32> {
        Self::of(c.maker).volts(c)
    }
    fn crashed(&self, last: Duration) -> Option<bool> {
        logged("Display", 4101, last)
    }
    fn died(&self, last: Duration) -> Option<bool> {
        logged("Microsoft-Windows-Kernel-Power", 41, last)
    }
}
/// Whether the log of Windows has this event in this last time. `None`: the log does not answer.
fn logged(who: &str, id: u32, last: Duration) -> Option<bool> {
    use windows::{Win32::{Foundation::ERROR_NO_MORE_ITEMS, System::EventLog::*}, core::{HSTRING, w}};
    let which = HSTRING::from(format!("*[System[Provider[@Name='{who}'] and EventID={id} and TimeCreated[timediff(@SystemTime) <= {}]]]", last.as_millis()));
    unsafe {
        let q = EvtQuery(None, w!("System"), &which, EvtQueryChannelPath.0 as u32).ok()?;
        let (mut one, mut n) = ([0isize; 1], 0u32);
        let r = match EvtNext(q, &mut one, 5000, 0, &mut n) {
            Ok(()) => Some(EvtClose(EVT_HANDLE(one[0])).is_ok()),
            Err(e) => (e.code() == ERROR_NO_MORE_ITEMS.to_hresult()).then_some(false),
        };
        let _ = EvtClose(q);
        r
    }
}
/// A driver that came back from a crash this long ago is still the crash of now.
const JUST: Duration = Duration::from_secs(180);

fn clock() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// `DarkHub --fans-back <process>`: a second copy, without a window.
pub const HEIR: &str = "--fans-back";
/// Waits for that DarkHub to end, and gives to the cards the fans that it still had in its hands.
pub fn heir(process: u32) {
    use windows::Win32::{Foundation::CloseHandle, System::Threading::{INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject}};
    // SAFETY: a handle that is only waited for and closed. Without one, it has already ended
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, process) {
            WaitForSingleObject(h, INFINITE);
            let _ = CloseHandle(h);
        }
    }
    give_back(&All, &settings::load::<Saved>(FILE).turning, Duration::from_secs(1));
}
/// It writes nothing: the next DarkHub looks again by itself.
fn give_back(d: &dyn Driver, turning: &[String], pause: Duration) {
    let mut left = turning.to_vec();
    for n in 0..10 {
        if left.is_empty() {
            return;
        }
        if n > 0 {
            std::thread::sleep(pause);
        }
        let Ok(l) = d.cards() else { continue };
        left.retain(|u| l.iter().any(|c| c.uuid == *u && c.own_fan && d.spin(c, None).is_err()));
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
    /// Nobody said yes yet to what is on the card `on`. Found at the start: the PC died with it.
    trying: bool,
    on: String,
    /// `tune` was put at the start and has not proved itself for a minute. Found at the start: the same.
    young: bool,
    /// When `tune` went on the card the last time, in seconds (UTC): what fell after it fell with it. 0: nobody wrote it down.
    since: u64,
    /// The cards whose fans DarkHub turns. Found at the start: it died, and they are still at the last speed.
    turning: Vec<String>,
    /// What was left on each card, for what its driver does not tell: the cap goes with a raised clock, and forgetting it
    /// would let that clock go free.
    left: Vec<(String, Tune)>,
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
    /// The one on the screen, as its driver told.
    card: Option<Result<Card, No>>,
    /// Of every card that can be changed: the id and the name.
    all: Vec<(String, String)>,
    pick: Option<String>,
    /// What a driver does not tell: the top clock that DarkHub put on each card.
    caps: Vec<(String, Option<u32>)>,
    /// What the person chose here, on the cards whose driver keeps the numbers: `guard` looks after it. With it, how the
    /// card told it back: its points for the fans are not ours, and the same curve comes back a little different.
    ours: Vec<(String, Tune, Option<Tune>)>,
    /// The curves that DarkHub follows by itself.
    fans: Vec<(Card, [u8; 5])>,
    /// Their fans did not go back to the card yet: it is asked again until they do.
    loose: Vec<Card>,
    /// DarkHub is closing: nothing new begins.
    closing: bool,
    saved: Saved,
    error: Option<No>,
    /// It was turned off by itself at the start: the last time ended badly.
    distrust: bool,
    answer: Option<bool>,
}
impl Inner {
    /// The card with what its driver does not tell.
    fn whole(&self, mut c: Card) -> Card {
        c.now.cap = c.now.cap.or_else(|| match self.caps.iter().find(|x| x.0 == c.uuid) {
            Some(x) => x.1,
            // DarkHub was opened again over the same numbers. All at normal: the PC was restarted, and the cap went too
            None => {
                let bare = |t: Tune| Tune { cap: None, fan: None, ..t };
                self.saved.left.iter().find(|x| x.0 == c.uuid && !bare(x.1).is_normal() && bare(x.1) == bare(c.now))?.1.cap
            }
        });
        if c.own_fan {
            c.now.fan = self.fans.iter().find(|x| x.0.uuid == c.uuid).map(|x| x.1);
        }
        c
    }
    fn own(&mut self, c: &Card, t: Tune, told: Option<Tune>) {
        self.ours.retain(|x| x.0 != c.uuid);
        if c.keeps && !t.is_normal() {
            self.ours.push((c.uuid.clone(), t, told));
        }
    }
    fn cap(&mut self, uuid: &str, cap: Option<u32>) {
        self.caps.retain(|x| x.0 != uuid);
        self.caps.push((uuid.into(), cap));
    }
}
pub struct Tuner {
    inner: Mutex<Inner>,
    bell: Condvar,
    /// Held by who gives speeds to the fans, so that a curve that ends does not get one more turn after it.
    turning: Mutex<()>,
    /// While DarkHub turns fans: gives them back if DarkHub is ended by force.
    heir: Mutex<Option<std::process::Child>>,
    driver: Box<dyn Driver>,
    wait: Duration,
    /// Tests write nothing.
    real: bool,
}
pub static TUNER: std::sync::LazyLock<Tuner> = std::sync::LazyLock::new(|| Tuner::new(Box::new(All), WAIT, true));

/// What the page shows, all of the same moment.
#[derive(Clone)]
pub struct View {
    pub state: State,
    pub card: Option<Result<Card, No>>,
    pub all: Vec<(String, String)>,
    pub always: bool,
    pub error: Option<No>,
    pub distrust: bool,
}

impl Tuner {
    fn new(driver: Box<dyn Driver>, wait: Duration, real: bool) -> Self {
        let saved = if real { settings::load(FILE) } else { Saved::default() };
        let inner = Inner { state: State::Rest, card: None, all: vec![], pick: None, caps: vec![], ours: vec![], fans: vec![], loose: vec![], closing: false, saved, error: None, distrust: false, answer: None };
        Self { inner: Mutex::new(inner), bell: Condvar::new(), turning: Mutex::new(()), heir: Mutex::default(), driver, wait, real }
    }
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn view(&self) -> View {
        let g = self.lock();
        let card = g.card.clone().map(|c| c.map(|c| g.whole(c)));
        let always = g.saved.always && matches!(&card, Some(Ok(c)) if c.uuid == g.saved.uuid);
        View { state: g.state.clone(), card, all: g.all.clone(), always, error: g.error.clone(), distrust: g.distrust }
    }
    fn write(&self, s: &Saved) {
        if self.real {
            // now and not later: it must be there if the PC dies in the next second
            let _ = settings::save(FILE, s);
        }
    }
    fn save(&self, change: impl FnOnce(&mut Saved)) {
        let mut g = self.lock();
        let was = g.saved.clone();
        change(&mut g.saved);
        if g.saved != was {
            self.write(&g.saved);
        }
    }
    /// Asks the driver. Never call it from the screen.
    pub fn read(&self) {
        self.look();
    }
    fn look(&self) -> Vec<Card> {
        let l = self.driver.cards();
        let found = l.iter().flatten().cloned().collect();
        let mut g = self.lock();
        g.all = l.iter().flatten().map(|c| (c.uuid.clone(), c.name.clone())).collect();
        g.card = Some(l.and_then(|l| {
            let n = l.iter().position(|c| Some(&c.uuid) == g.pick.as_ref()).unwrap_or(0);
            l.into_iter().nth(n).ok_or(No::NoDriver)
        }));
        found
    }
    /// Another card on the screen. Never call it from the screen.
    pub fn choose(&self, uuid: &str) {
        let mut g = self.lock();
        if g.state != State::Rest {
            return;
        }
        g.pick = Some(uuid.into());
        drop(g);
        self.read();
    }
    /// What the core of the card on the screen gets now. Never call it from the screen.
    pub fn volts(&self) -> Option<f32> {
        let c = self.lock().card.clone()?.ok()?;
        self.driver.volts(&c)
    }
    fn put(&self, c: &Card, t: Tune) -> Result<(), No> {
        self.driver.put(c, t)?;
        if c.own_fan && c.fan.is_some() { self.fans(c, t.fan) } else { Ok(()) }
    }
    /// Takes a tune off: `old` again, or everything at normal when the card no longer takes that. A driver that is restarting
    /// refuses for a moment.
    fn undo(&self, c: &Card, old: Tune) -> Result<Tune, No> {
        for (n, t) in [old, old, old, Tune::default(), Tune::default()].into_iter().enumerate() {
            if n > 0 {
                std::thread::sleep(self.wait / 40);
            }
            if self.put(c, t).is_ok() {
                return Ok(t);
            }
        }
        Err(No::Stuck)
    }
    /// The curve that DarkHub follows for this card from now on, or none.
    fn fans(&self, c: &Card, curve: Option<[u8; 5]>) -> Result<(), No> {
        let _one = self.turning.lock().unwrap_or_else(|e| e.into_inner());
        let mut g = self.lock();
        let had = g.fans.iter().any(|x| x.0.uuid == c.uuid);
        g.fans.retain(|x| x.0.uuid != c.uuid);
        g.loose.retain(|x| x.uuid != c.uuid || curve.is_none());
        g.fans.extend(curve.map(|f| (c.clone(), f)));
        drop(g);
        let r = if had && curve.is_none() { self.release(c) } else { Ok(()) };
        self.held();
        self.bell.notify_all();
        r
    }
    /// The fans to the card, or on the list of who still has to get them. The caller holds `turning`.
    fn release(&self, c: &Card) -> Result<(), No> {
        let r = self.driver.spin(c, None);
        let mut g = self.lock();
        g.loose.retain(|x| x.uuid != c.uuid);
        if r.is_err() {
            g.loose.push(c.clone());
        }
        r
    }
    /// Writes which fans are in the hands of DarkHub.
    fn held(&self) {
        let l: Vec<String> = {
            let g = self.lock();
            g.fans.iter().map(|x| &x.0).chain(&g.loose).map(|c| c.uuid.clone()).collect()
        };
        let any = !l.is_empty();
        self.save(|s| s.turning = l);
        if self.real {
            self.inherit(any);
        }
    }
    fn inherit(&self, any: bool) {
        use std::os::windows::process::CommandExt;
        let mut heir = self.heir.lock().unwrap_or_else(|e| e.into_inner());
        let alive = heir.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if any && !alive {
            // the handle stays in the hands of this process: nobody else waits for it
            *heir = std::env::current_exe().ok().and_then(|exe| std::process::Command::new(exe).args([HEIR, &std::process::id().to_string()]).creation_flags(0x0800_0000).spawn().ok());
        } else if !any && let Some(mut c) = heir.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    fn retry(&self) {
        let l = self.lock().loose.clone();
        if !l.is_empty() {
            let _ = l.iter().map(|c| self.release(c)).filter(Result::is_ok).count();
            self.held();
        }
    }
    /// One look at the heat, and the speed that goes with it. `last`: of each card, the speed, the heat it was for and
    /// the curve that gave it.
    fn turn(&self, last: &mut Vec<(String, u8, f32, [u8; 5])>, again: bool) {
        let _one = self.turning.lock().unwrap_or_else(|e| e.into_inner());
        self.retry();
        let l = self.lock().fans.clone();
        last.retain(|x| l.iter().any(|f| f.0.uuid == x.0 && f.1 == x.3));
        for (c, f) in l {
            let at = last.iter().position(|x| x.0 == c.uuid);
            let was = at.map(|i| (last[i].1, last[i].2));
            let r = match self.driver.heat(&c) {
                Some(h) => {
                    let want = fan_at(f, h).min(c.fan.map_or(100, |r| r.1));
                    // down only after three degrees: a fan that goes up and down all the time is worse than a loud one
                    let same = was.is_some_and(|(v, at)| v == want || want < v && h > at - 3.0);
                    if same && !again {
                        continue;
                    }
                    let v = if same { was.map_or(want, |w| w.0) } else { want };
                    let r = self.driver.spin(&c, Some(v));
                    if r.is_ok() && !same {
                        at.map(|i| last.remove(i));
                        last.push((c.uuid.clone(), v, h, f));
                    }
                    r
                }
                // blind: the card knows better
                None => Err(No::NotThere),
            };
            if r.is_err() {
                let _ = self.release(&c);
                let mut g = self.lock();
                g.fans.retain(|x| x.0.uuid != c.uuid);
                g.error = Some(No::Fans);
                drop(g);
                self.held();
            }
        }
    }
    /// Follows the curves for as long as the app is open. It sleeps while there is none.
    pub fn follow(&self) {
        let (mut last, mut n) = (vec![], 0u32);
        loop {
            let mut g = self.lock();
            while g.fans.is_empty() && g.loose.is_empty() {
                g = self.bell.wait(g).unwrap_or_else(|e| e.into_inner());
            }
            drop(g);
            // now and then even with nothing new: a driver that restarted, or the PC back from sleep, forgets it
            self.turn(&mut last, n % 15 == 0);
            n = n.wrapping_add(1);
            std::thread::sleep(Duration::from_secs(2));
        }
    }
    /// Puts `t`, and the old numbers again when nobody says yes. Never call it from the screen: it lasts until the answer.
    pub fn attempt(&self, t: Tune, tell: impl Fn()) {
        let (card, old) = {
            let mut g = self.lock();
            let Some(Ok(card)) = g.card.clone() else { return };
            if g.state != State::Rest || g.closing {
                return;
            }
            (g.state, g.error, g.answer, g.distrust) = (State::Working, None, None, false);
            let card = g.whole(card);
            let old = card.now;
            (card, old)
        };
        tell();
        let t = t.within(&card);
        // less than the normal does not need a question, and new fans over the same numbers neither
        let calm = !t.risky() || Tune { fan: None, ..t } == Tune { fan: None, ..old };
        if !calm {
            self.save(|s| (s.trying, s.on) = (true, card.uuid.clone()));
        }
        if let Err(e) = self.put(&card, t) {
            // a part of it may have been put
            let r = self.undo(&card, old);
            self.ended(&card, r, Some(e));
            return tell();
        }
        let until = Instant::now() + self.wait;
        let mut g = self.lock();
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
        let r = if keep { Ok(t) } else { self.undo(&card, old) };
        if keep {
            self.lock().own(&card, t, None);
            self.save(|s| {
                // what another card gets at every start is not of this one
                if s.uuid == card.uuid || !s.always {
                    (s.uuid, s.tune, s.always, s.young, s.since) = (card.uuid.clone(), t, s.always && !t.is_normal(), false, clock());
                }
            });
        }
        self.ended(&card, r, None);
        tell();
    }
    /// What is on the card after an attempt. When it could not be taken off, `trying` stays: the next start takes it off.
    fn ended(&self, card: &Card, on: Result<Tune, No>, error: Option<No>) {
        let mut stuck = None;
        match on {
            Ok(t) => {
                self.lock().cap(&card.uuid, t.cap);
                self.save(|s| {
                    s.trying = false;
                    s.left.retain(|x| x.0 != card.uuid);
                    if !t.is_normal() {
                        s.left.push((card.uuid.clone(), t));
                    }
                });
            }
            Err(e) => {
                self.save(|s| (s.trying, s.on) = (true, card.uuid.clone()));
                stuck = Some(e);
            }
        }
        let l = self.look();
        let mut g = self.lock();
        for x in g.ours.iter_mut().filter(|x| x.2.is_none()) {
            // unless somebody was faster and these are other clocks
            x.2 = l.iter().find(|c| c.uuid == x.0).map(|c| c.now).filter(|n| x.1.near(&Tune { fan: x.1.fan, ..*n }));
        }
        (g.state, g.error) = (State::Rest, stuck.or(error));
    }
    pub fn answer(&self, keep: bool) {
        self.lock().answer = Some(keep);
        self.bell.notify_all();
    }
    pub fn set_always(&self, on: bool) {
        // what is on the card may have come from another program
        let card = self.lock().card.clone().filter(|_| on);
        let now = card.and_then(Result::ok).map(|c| self.lock().whole(c));
        self.lock().distrust = false;
        self.save(|s| {
            if let Some(c) = now {
                (s.uuid, s.tune, s.since) = (c.uuid, c.now, clock());
            }
            s.always = on;
        });
    }
    /// DarkHub opened: the numbers that the person kept, if they asked for it. After a minute with them they are trusted.
    pub fn start(&self) {
        let s = self.lock().saved.clone();
        // more than a minute later too: a game finds what a test did not
        let (risky, ago) = (s.tune.risky() && s.since > 0, Duration::from_secs(clock().saturating_sub(s.since)));
        let died = risky && self.driver.died(ago) == Some(true);
        if !died && !s.trying && !s.young && s.turning.is_empty() && (!s.always || s.tune.is_normal()) {
            return;
        }
        let l = self.look();
        // no driver answers: what is left to undo waits for the next start
        if l.is_empty() {
            return;
        }
        let of = |uuid: &str| l.iter().find(|c| c.uuid == uuid);
        {
            let _one = self.turning.lock().unwrap_or_else(|e| e.into_inner());
            for c in s.turning.iter().filter_map(|u| of(u)).filter(|c| c.own_fan) {
                let _ = self.release(c);
            }
            self.held();
        }
        self.bell.notify_all();
        // the numbers of the person, and not of another program. The fans come back a little different, and bring no PC down
        let ours = |c: &&Card| !c.now.is_normal() && Tune { fan: c.now.fan, ..s.tune }.near(&c.now);
        let on = died && of(&s.uuid).filter(ours).is_some();
        if died && !on && !s.always && !s.trying && !s.young {
            return self.save(|s| s.since = 0);
        }
        if s.trying || s.young || died {
            // a driver that keeps the numbers has them on right now
            let done = [(s.trying, &s.on), (s.young || on, &s.uuid)].into_iter().filter(|x| x.0).filter_map(|x| of(x.1)).filter(|c| !c.now.is_normal()).all(|c| self.undo(c, Tune::default()).is_ok());
            self.save(|s| (s.trying, s.young, s.always, s.since) = (s.trying && !done, (s.young || on) && !done, false, 0));
            self.read();
            let mut g = self.lock();
            (g.distrust, g.error) = (true, (!done).then_some(No::Stuck));
            return;
        }
        let Some(card) = of(&s.uuid).filter(|_| s.always) else { return };
        let crashed = self.driver.crashed(if risky { ago.max(JUST) } else { JUST }) == Some(true);
        let on = ours(&card);
        if !card.now.is_normal() && !(on && risky && crashed) {
            // another program already changed it. The one of the maker does that by itself, and does not count
            if !card.keeps {
                // or DarkHub itself, before it was closed: only the fans went back to the card
                if on && card.own_fan && let f @ Some(_) = s.tune.within(card).fan {
                    let _ = self.fans(card, f);
                }
                return;
            }
            if s.tune.near(&card.now) {
                return self.lock().own(card, s.tune, Some(card.now));
            }
        }
        if crashed {
            let done = !on || self.undo(card, Tune::default()).is_ok();
            self.save(|s| (s.always, s.young, s.since) = (false, !done, 0));
            self.read();
            self.lock().error = Some(if done { No::Dropped } else { No::Stuck });
            return;
        }
        // a person who was faster than this is choosing right now
        {
            let mut g = self.lock();
            if g.state != State::Rest || g.closing {
                return;
            }
            g.state = State::Working;
        }
        self.save(|s| (s.young, s.since) = (true, clock()));
        let r = self.put(card, s.tune.within(card));
        let on = r.is_ok();
        let error = r.err();
        if on {
            self.lock().own(card, s.tune.within(card), None);
        }
        let now = if on { Ok(s.tune.within(card)) } else { self.undo(card, Tune::default()) };
        self.ended(card, now, error);
        if on {
            std::thread::sleep(self.wait * 3);
        }
        self.save(|s| s.young = false);
    }
    /// The program of the maker (AMD Software) keeps a tune of its own, and puts it over this one at its start or with a game.
    /// While DarkHub is open, what the person chose here goes back on.
    pub fn guard(&self) {
        let mut lost = 0;
        loop {
            std::thread::sleep(self.wait * 3 / 2);
            self.check(&mut lost);
        }
    }
    /// `lost`: how many looks in a row found other numbers.
    fn check(&self, lost: &mut u32) {
        let idle = || Some(self.lock()).filter(|g| g.state == State::Rest && !g.closing);
        // the driver is not asked for nothing: that takes a while, and a game may be running
        if !idle().is_some_and(|g| !g.ours.is_empty()) {
            return;
        }
        let other = |l: Vec<Card>| {
            let g = self.lock();
            l.into_iter().find_map(|c| g.ours.iter().find(|x| x.0 == c.uuid && !x.2.is_some_and(|t| t.near(&c.now))).map(|x| (c, x.1)))
        };
        if other(self.driver.cards().unwrap_or_default()).is_none() {
            *lost = 0;
            return;
        }
        let Some(mut g) = idle() else { return };
        g.state = State::Working;
        drop(g);
        // again, now that nobody else changes it: the person may have just done so
        let Some((c, t)) = other(self.driver.cards().unwrap_or_default()) else {
            self.lock().state = State::Rest;
            return;
        };
        *lost += 1;
        let end = if self.driver.crashed(JUST).unwrap_or(c.now.is_normal()) { Some(No::Dropped) } else { (*lost > 5).then_some(No::Fought) };
        if end.is_some() {
            *lost = 0;
            self.lock().ours.retain(|x| x.0 != c.uuid);
            if end == Some(No::Dropped) {
                // what brought the driver down is not put again at the next start either
                self.save(|s| s.always &= s.uuid != c.uuid);
            }
            return self.ended(&c, Ok(Tune::default()), end);
        }
        if self.put(&c, t).is_ok() {
            return self.ended(&c, Ok(t), None);
        }
        // it is busy with the other program, and left the card at normal: the next look tries again
        self.read();
        self.lock().state = State::Rest;
    }
    /// DarkHub or Windows is ending in good order: it was no crash, even in the first minute. What nobody said yes to still
    /// counts as one.
    pub fn ending(&self) {
        self.lock().closing = true;
        self.save(|s| s.young = false);
        self.give();
    }
    /// The fans that DarkHub turns, back to their cards.
    fn give(&self) {
        let l = self.lock().fans.clone();
        for (c, _) in l {
            let _ = self.fans(&c, None);
        }
    }
    /// Closing in the middle of a tune is a no, and the fans go back to the card.
    pub fn close(&self) {
        self.ending();
        let end = Instant::now() + Duration::from_secs(8);
        // the answer is also there for one that has not asked yet
        self.answer(false);
        while self.lock().state != State::Rest && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        // what was being put when it began
        self.give();
        for _ in 0..5 {
            if self.lock().loose.is_empty() {
                break;
            }
            std::thread::sleep(self.wait / 40);
            let _one = self.turning.lock().unwrap_or_else(|e| e.into_inner());
            self.retry();
        }
    }
}

/// The same "random" numbers at every run, from `a` to `b`.
#[cfg(test)]
fn dice(mut x: u64) -> impl FnMut(i32, i32) -> i32 {
    move |a, b| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        a + (x % (i64::from(b) - i64::from(a) + 1) as u64) as i32
    }
}
/// Anything that a person, a file or another program could ask for.
#[cfg(test)]
fn any_tune(r: &mut impl FnMut(i32, i32) -> i32) -> Tune {
    Tune {
        core: r(-4000, 4000), memory: r(-4000, 4000), volts: r(-600, 600), power: (r(0, 2) > 0).then(|| r(0, 700) as u32),
        cap: (r(0, 2) == 0).then(|| r(0, 5000) as u32), fan: (r(0, 1) == 0).then(|| std::array::from_fn(|_| r(0, 255) as u8)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    /// Whatever is asked for, by whom, and whatever the driver does in the middle: nothing over the limits of the card, no
    /// clock that nobody said yes to, and no fan in the hands of a DarkHub that closed.
    #[test]
    fn nothing_that_happens_leaves_the_card_in_danger() {
        let mut r = dice(0x9e37_79b9_7f4a_7c15);
        for n in 0..60 {
            let p = Paper(Arc::new(Mutex::new(Sheet { heat: Some(50.0), clever: n % 2 == 0, ..Default::default() })));
            let t = Arc::new(Tuner::new(Box::new(p.clone()), Duration::from_millis(if n % 5 == 0 { 40 } else { 5 }), false));
            t.read();
            let (mut last, mut lost, mut agreed) = (vec![], 0, vec![Tune::default()]);
            for _ in 0..25 {
                match r(0, 9) {
                    0..=3 => {
                        let (x, keep, t2) = (any_tune(&mut r), r(0, 1) == 1, t.clone());
                        let c = t.view().card.unwrap().unwrap();
                        t.attempt(x, move || if matches!(t2.view().state, State::Asking(..)) { t2.answer(keep) });
                        if keep || !x.within(&c).risky() {
                            agreed.push(Tune { fan: None, cap: None, ..x.within(&c) });
                        }
                    }
                    4 => p.on().down = r(0, 7) as u32,
                    5 => p.on().heat = (r(0, 3) > 0).then(|| r(20, 105) as f32),
                    6 => p.on().fans_down = r(0, 3) as u32,
                    7 => t.check(&mut lost),
                    8 => t.choose(if r(0, 1) == 0 { "a" } else { "b" }),
                    _ => t.start(),
                }
                t.turn(&mut last, r(0, 1) == 0);
                assert_eq!(t.view().state, State::Rest);
                for x in &p.on().put {
                    assert!((-1000..=1000).contains(&x.core) && (-1000..=3000).contains(&x.memory) && (0..=100).contains(&x.volts), "{x:?}");
                    assert!(x.power.is_none_or(|w| (123..=160).contains(&w)) && x.cap.is_none_or(|m| (1030..3090).contains(&m)), "{x:?}");
                    assert!(x.fan.is_none_or(|f| f[4] >= 80 && f[0] >= 30 && f.windows(2).all(|w| w[0] <= w[1])), "{x:?}");
                }
                let on = p.on().put.last().copied().unwrap_or_default();
                let bare = Tune { fan: None, cap: None, ..on };
                assert!(agreed.contains(&bare) || t.lock().saved.trying, "nobody said yes to {on:?}");
                assert!(p.on().spin.iter().flatten().all(|v| (30..=100).contains(v)));
            }
            (p.on().down, p.on().fans_down) = (0, 0);
            t.close();
            assert!(t.lock().fans.is_empty() && t.lock().loose.is_empty() && t.lock().saved.turning.is_empty());
            assert!(p.on().spin.last().is_none_or(Option::is_none), "the fans are at a fixed speed");
        }
    }
    /// The card that had the tune was taken out, or its driver was not back yet.
    #[test]
    fn a_card_that_is_gone_does_not_give_its_numbers_to_another() {
        let (t, p) = tuner(Sheet::default());
        let tune = Tune { core: 120, fan: Some(FAN), ..Default::default() };
        t.lock().saved = Saved { uuid: "gone".into(), tune, always: true, turning: vec!["gone".into()], ..Default::default() };
        t.start();
        let s = t.lock().saved.clone();
        assert!(p.on().put.is_empty() && p.on().spin.is_empty() && s.always && s.tune == tune && s.turning.is_empty(), "it comes back with its card");
        assert!(!t.view().always && t.view().error.is_none());
        t.lock().saved = Saved { trying: true, on: "gone".into(), ..Default::default() };
        t.start();
        assert!(p.on().put.is_empty() && !t.lock().saved.trying);
    }
    /// What happened to a card of paper.
    #[derive(Default)]
    struct Sheet {
        put: Vec<Tune>,
        spin: Vec<Option<u8>>,
        heat: Option<f32>,
        /// It refuses the memory.
        refuses: bool,
        /// How many of the next calls fail, as with a driver that is restarting.
        down: u32,
        fans_down: u32,
        /// It is of the kind that keeps the numbers and follows a curve by itself.
        clever: bool,
        crashed: bool,
        /// When the driver crashed, and when the PC came back from a sudden end.
        fell: Option<Instant>,
        died: Option<Instant>,
        /// It tells the curve of the fans back with other speeds, as a card with other points does.
        bends: bool,
    }
    #[derive(Clone, Default)]
    struct Paper(Arc<Mutex<Sheet>>);
    impl Paper {
        fn on(&self) -> MutexGuard<'_, Sheet> {
            self.0.lock().unwrap()
        }
    }
    impl Driver for Paper {
        fn cards(&self) -> Result<Vec<Card>, No> {
            let g = self.on();
            let now = g.put.last().copied().unwrap_or_default();
            let c = Card {
                uuid: "a".into(), name: "card".into(), maker: Maker::Nvidia, core: Some((-1000, 1000)), memory: Some((-1000, 3000)), memory_unit: "MHz",
                power: Some(Power { min: 123, normal: 145, max: 160, unit: "W" }), volts: Some(Volts { min: 0, max: 100, step: 5, unit: "%" }), fan: Some((30, 100)),
                own_fan: !g.clever, keeps: g.clever, top: 3090, points: vec![], now: Tune { cap: None, fan: now.fan.filter(|_| g.clever).map(|f| if g.bends { [f[0], f[1] + 8, f[2], f[3], f[4]] } else { f }), ..now },
            };
            Ok(vec![c.clone(), Card { uuid: "b".into(), name: "other".into(), ..c }])
        }
        fn put(&self, _: &Card, t: Tune) -> Result<(), No> {
            let mut g = self.on();
            if g.down > 0 {
                g.down -= 1;
                return Err(No::Refused("restarting".into()));
            }
            g.put.push(t);
            if g.refuses && t.memory > 0 { Err(No::NotThere) } else { Ok(()) }
        }
        fn heat(&self, _: &Card) -> Option<f32> {
            self.on().heat
        }
        fn crashed(&self, last: Duration) -> Option<bool> {
            let g = self.on();
            Some(g.crashed || g.fell.is_some_and(|t| t.elapsed() <= last))
        }
        fn died(&self, last: Duration) -> Option<bool> {
            Some(self.on().died.is_some_and(|t| t.elapsed() <= last))
        }
        fn spin(&self, _: &Card, p: Option<u8>) -> Result<(), No> {
            let mut g = self.on();
            if g.fans_down > 0 {
                g.fans_down -= 1;
                return Err(No::NotThere);
            }
            g.spin.push(p);
            Ok(())
        }
    }
    fn tuner(sheet: Sheet) -> (Arc<Tuner>, Paper) {
        let p = Paper(Arc::new(Mutex::new(sheet)));
        let t = Arc::new(Tuner::new(Box::new(p.clone()), Duration::from_millis(80), false));
        t.read();
        (t, p)
    }
    fn yes(t: &Arc<Tuner>, x: Tune) {
        let t2 = t.clone();
        t.attempt(x, move || if matches!(t2.view().state, State::Asking(..)) { t2.answer(true) });
    }
    fn now(t: &Tuner) -> Tune {
        t.view().card.unwrap().unwrap().now
    }
    const FAN: [u8; 5] = [30, 40, 50, 60, 80];
    #[test]
    fn a_new_clock_stays_only_with_a_yes() {
        let (t, p) = tuner(Sheet::default());
        let new = Tune { core: 150, memory: 9000, volts: 300, power: Some(500), cap: Some(2800), fan: None };
        let held = Tune { core: 150, memory: 3000, volts: 100, power: Some(160), cap: Some(2800), fan: None };
        t.attempt(new, || ());
        assert_eq!(p.on().put, [held, Tune::default()], "held to what the card takes, then back");
        assert_eq!(t.view().state, State::Rest);
        assert!(!t.lock().saved.trying);
        // the answer comes while it asks
        yes(&t, new);
        assert_eq!(now(&t), held);
        // back to the normal is not a question
        t.attempt(Tune::default(), || ());
        assert!(now(&t).is_normal() && t.lock().saved.tune.is_normal());
        // less voltage is one: it is what crashes an undervolt
        assert!(Tune { volts: -50, ..Default::default() }.risky() && !Tune { core: -50, power: Some(100), cap: Some(2000), fan: Some(FAN), ..Default::default() }.risky());
    }
    #[test]
    fn what_the_driver_refuses_leaves_nothing_behind() {
        let (t, p) = tuner(Sheet { refuses: true, ..Default::default() });
        t.attempt(Tune { core: 100, memory: 500, fan: Some(FAN), ..Default::default() }, || ());
        assert_eq!(t.view().error, Some(No::NotThere));
        assert_eq!(p.on().put.last(), Some(&Tune::default()));
        assert!(t.lock().fans.is_empty() && !t.lock().saved.trying);
    }
    #[test]
    fn a_tune_that_killed_the_pc_is_not_put_again() {
        let (t, p) = tuner(Sheet::default());
        let tune = Tune { core: 120, ..Default::default() };
        t.lock().saved = Saved { uuid: "a".into(), tune, always: true, ..Default::default() };
        t.start();
        assert!(p.on().put.last() == Some(&tune) && !t.lock().saved.young);
        t.lock().saved.young = true;
        p.on().put.clear();
        t.start();
        let v = t.view();
        assert!(v.distrust && !v.always && p.on().put.is_empty(), "the restart already took it off");
        // this driver still has it on
        let (t, p) = tuner(Sheet { clever: true, put: vec![tune], ..Default::default() });
        t.lock().saved = Saved { trying: true, on: "b".into(), ..Default::default() };
        t.start();
        assert!(t.view().distrust && p.on().put.last() == Some(&Tune::default()), "the card that was tried, not the first");
        assert!(!t.lock().saved.trying);
    }
    /// It held for the first minute, and a game brought the PC or the driver down an hour later.
    #[test]
    fn a_tune_that_fell_in_a_game_does_not_come_back_at_the_next_start() {
        let ago = |s: u64| Instant::now().checked_sub(Duration::from_secs(s));
        let tune = Tune { core: 120, ..Default::default() };
        let saved = |tune, hours: u64| Saved { uuid: "a".into(), tune, always: true, since: clock() - hours * 3600, left: vec![("a".into(), tune)], ..Default::default() };
        let after = |sheet: Sheet, s: Saved| {
            let (t, p) = tuner(sheet);
            t.lock().saved = s;
            t.start();
            let v = t.view();
            (p.on().put.last().copied().unwrap_or_default(), v.always, v.distrust, v.error)
        };
        assert_eq!(after(Sheet { died: ago(60), ..Default::default() }, saved(tune, 3)), (Tune::default(), false, true, None), "the PC froze with it");
        assert_eq!(after(Sheet { fell: ago(3600), ..Default::default() }, saved(tune, 3)), (Tune::default(), false, false, Some(No::Dropped)), "only the driver");
        // a driver that kept it on the card
        assert_eq!(after(Sheet { clever: true, put: vec![tune], died: ago(60), ..Default::default() }, saved(tune, 3)), (Tune::default(), false, true, None));
        // before the tune was there, or something that brings no PC down
        assert_eq!(after(Sheet { died: ago(7200), fell: ago(7200), ..Default::default() }, saved(tune, 1)), (tune, true, false, None));
        let cool = Tune { cap: Some(2000), ..Default::default() };
        assert_eq!(after(Sheet { died: ago(60), fell: ago(3600), ..Default::default() }, saved(cool, 3)), (cool, true, false, None));
        // the person said yes to it, and from then on it counts
        let (t, _) = tuner(Sheet::default());
        yes(&t, tune);
        assert!(clock() - t.lock().saved.since < 5);
        t.lock().saved.since = 0;
        t.set_always(true);
        assert!(clock() - t.lock().saved.since < 5);
        t.lock().saved.since = 0;
        t.lock().saved.young = false;
        t.driver.put(&t.view().card.unwrap().unwrap(), Tune::default()).unwrap();
        t.start();
        assert!(clock() - t.lock().saved.since < 5 && t.view().always);
    }
    /// DarkHub closed and opened again with the PC on: the clocks stayed on the card, and the fans went back to it.
    #[test]
    fn the_curve_of_the_fans_comes_back_with_darkhub() {
        let tune = Tune { core: 120, cap: Some(2600), fan: Some(FAN), ..Default::default() };
        let on = |now: Tune| {
            let (t, p) = tuner(Sheet { put: vec![now], heat: Some(60.0), ..Default::default() });
            t.lock().saved = Saved { uuid: "a".into(), tune, always: true, left: vec![("a".into(), tune)], ..Default::default() };
            t.start();
            let r = (t.view().card.unwrap().unwrap().now.fan, p.on().put.len());
            r
        };
        assert_eq!(on(Tune { fan: None, cap: None, ..tune }), (Some(FAN), 1), "only the fans: nothing else is written again");
        assert_eq!(on(Tune { core: 60, ..Default::default() }), (None, 1), "another program tunes this card now");
    }
    /// Windows ends the session: `close` does not run, and nobody would look at the heat.
    #[test]
    fn the_fans_go_back_when_the_person_signs_out() {
        let (t, p) = tuner(Sheet { heat: Some(40.0), ..Default::default() });
        t.attempt(Tune { fan: Some(FAN), ..Default::default() }, || ());
        t.turn(&mut vec![], false);
        assert_eq!(p.on().spin.last(), Some(&Some(30)));
        t.ending();
        assert_eq!(p.on().spin.last(), Some(&None), "they stay at 30%");
        assert!(t.lock().saved.turning.is_empty());
    }
    /// The Task Manager ended DarkHub: the other process does what it could not.
    #[test]
    fn the_fans_go_back_when_darkhub_is_ended_by_force() {
        let end = |turning: &[&str], sheet: Sheet| {
            let p = Paper(Arc::new(Mutex::new(sheet)));
            give_back(&p, &turning.iter().map(|x| x.to_string()).collect::<Vec<_>>(), Duration::ZERO);
            let l = p.on().spin.clone();
            l
        };
        assert_eq!(end(&["a"], Sheet::default()), [None]);
        assert_eq!(end(&["a", "gone"], Sheet { fans_down: 3, ..Default::default() }), [None], "a driver that refuses for a moment is asked again");
        assert!(end(&[], Sheet::default()).is_empty() && end(&["gone"], Sheet::default()).is_empty());
        assert!(end(&["a"], Sheet { clever: true, ..Default::default() }).is_empty(), "this card follows the curve by itself");
    }
    #[test]
    fn numbers_that_cannot_be_taken_off_are_not_forgotten() {
        let (t, p) = tuner(Sheet::default());
        let (new, q, t2) = (Tune { core: 150, ..Default::default() }, p.clone(), t.clone());
        // the driver restarts while it asks: a little later it takes the old numbers
        t.attempt(new, move || if matches!(t2.view().state, State::Asking(..)) { q.on().down = 2 });
        assert!(now(&t).is_normal() && t.view().error.is_none() && !t.lock().saved.trying);
        let q = p.clone();
        let t2 = t.clone();
        t.attempt(new, move || if matches!(t2.view().state, State::Asking(..)) { q.on().down = 99 });
        let left = t.lock().saved.clone();
        assert_eq!((t.view().error, left.trying, left.on.as_str()), (Some(No::Stuck), true, "a"));
        t.ending();
        assert!(t.lock().saved.trying, "closing in good order does not make it good");
        p.on().down = 0;
        t.start();
        assert!(now(&t).is_normal() && !t.lock().saved.trying);
    }
    #[test]
    fn closing_takes_off_what_nobody_confirmed() {
        let (t, p) = tuner(Sheet::default());
        let (t2, new) = (t.clone(), Tune { core: 150, ..Default::default() });
        // still working, before the question
        t.attempt(new, move || if t2.view().state == State::Working && !t2.lock().closing {
            let t3 = t2.clone();
            std::thread::spawn(move || t3.close());
            while !t2.lock().closing || t2.lock().answer.is_none() {
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        assert_eq!(p.on().put, [new, Tune::default()]);
        t.attempt(new, || ());
        assert_eq!(p.on().put.len(), 2, "nothing begins after it");
    }
    #[test]
    fn the_cap_is_known_after_darkhub_opens_again() {
        let (t, _) = tuner(Sheet::default());
        let tune = Tune { core: 150, cap: Some(2600), ..Default::default() };
        yes(&t, tune);
        t.lock().caps.clear();
        assert_eq!(now(&t), tune);
        t.attempt(Tune { fan: Some(FAN), ..tune }, || ());
        assert_eq!(now(&t).cap, Some(2600));
        // the PC was restarted: nothing of it is on the card
        t.lock().caps.clear();
        let bare = t.view().card.unwrap().unwrap();
        assert_eq!(t.lock().whole(Card { now: Tune::default(), ..bare }).now.cap, None);
    }
    #[test]
    fn the_program_of_the_maker_does_not_win() {
        let (ours, theirs) = (Tune { core: 100, volts: 50, ..Default::default() }, Tune { core: 40, power: Some(150), ..Default::default() });
        let (t, p) = tuner(Sheet { clever: true, ..Default::default() });
        let mut lost = 0;
        let mut look = |t: &Tuner| t.check(&mut lost);
        // a tune that DarkHub did not put is of nobody's concern
        p.on().put.push(theirs);
        look(&t);
        assert_eq!(p.on().put.len(), 1);
        yes(&t, ours);
        look(&t);
        assert_eq!(p.on().put.last(), Some(&ours));
        // AMD Software opens a game with its own numbers, or its own fans, or with everything at normal
        for x in [theirs, Tune { fan: Some(FAN), ..ours }, Tune::default()] {
            p.on().put.push(x);
            look(&t);
            assert_eq!((now(&t), t.view().error), (ours, None));
        }
        look(&t);
        // the driver came back from a crash with everything at normal: that tune is not put again
        t.set_always(true);
        p.on().put.push(Tune::default());
        p.on().crashed = true;
        look(&t);
        p.on().crashed = false;
        assert_eq!((now(&t), t.view().error, t.view().always, t.view().state), (Tune::default(), Some(No::Dropped), false, State::Rest));
        let n = p.on().put.len();
        look(&t);
        assert_eq!(p.on().put.len(), n);
        // a program that never stops wins, and the person is told
        yes(&t, ours);
        for _ in 0..6 {
            p.on().put.push(theirs);
            look(&t);
        }
        assert_eq!((now(&t), t.view().error), (theirs, Some(No::Fought)));
        // it was given up for good
        p.on().put.push(Tune::default());
        look(&t);
        assert_eq!(p.on().put.last(), Some(&Tune::default()));
        p.on().put.push(theirs);
        t.read();
        // a no to the question brings back the numbers of the other program, which are its own to change
        t.attempt(ours, || ());
        assert_eq!(now(&t), theirs);
        p.on().put.push(Tune::default());
        look(&t);
        assert_eq!(p.on().put.last(), Some(&Tune::default()));
        // at the start: the numbers of the maker's program give place, and the ones that are already right are left alone
        for (on, puts) in [(theirs, 2), (Tune { core: 96, ..ours }, 1)] {
            let (t, p) = tuner(Sheet { clever: true, put: vec![on], ..Default::default() });
            t.lock().saved = Saved { uuid: "a".into(), tune: ours, always: true, left: vec![("a".into(), ours)], ..Default::default() };
            t.start();
            assert_eq!(p.on().put.len(), puts);
            p.on().put.push(theirs);
            t.check(&mut 0);
            assert_eq!(p.on().put.last(), Some(&ours));
        }
        // a no to something else does not forget what was confirmed before the other program came
        let (t, p) = tuner(Sheet { clever: true, ..Default::default() });
        yes(&t, ours);
        p.on().put.push(theirs);
        t.read();
        t.attempt(Tune { core: 200, ..ours }, || ());
        assert_eq!(now(&t), theirs);
        // the driver is busy with a game that opens: not given up at the first no
        p.on().down = 1;
        t.check(&mut 0);
        assert_eq!((now(&t), t.view().state), (theirs, State::Rest));
        t.check(&mut 0);
        assert_eq!((now(&t), t.view().error), (ours, None));
        // a curve that comes back a little different is the same one, and fans back at the factory are not
        let (t, p) = tuner(Sheet { clever: true, bends: true, ..Default::default() });
        let fans = Tune { fan: Some(FAN), ..Default::default() };
        t.attempt(fans, || ());
        t.check(&mut 0);
        assert_eq!(p.on().put.len(), 1);
        p.on().put.push(Tune::default());
        t.check(&mut 0);
        assert_eq!(p.on().put.last(), Some(&fans));
        // the same after a crash: forgotten, whatever comes later
        p.on().put.push(theirs);
        p.on().crashed = true;
        t.check(&mut 0);
        p.on().crashed = false;
        t.check(&mut 0);
        assert_eq!((p.on().put.last(), t.view().error), (Some(&theirs), Some(No::Dropped)));
        // the crash took DarkHub too, and the person opens it again
        let (t, p) = tuner(Sheet { crashed: true, ..Default::default() });
        t.lock().saved = Saved { uuid: "a".into(), tune: ours, always: true, ..Default::default() };
        t.start();
        assert!(p.on().put.is_empty() && !t.lock().saved.always && t.view().error == Some(No::Dropped));
        // the real log of Windows answers
        assert!(All.crashed(JUST).is_some() && All.died(Duration::from_secs(400 * 86_400)).is_some());
        assert_eq!(logged("Nobody", 41, Duration::from_secs(400 * 86_400)), Some(false));
        // a card that forgets everything at a restart is not watched
        let (t, p) = tuner(Sheet::default());
        yes(&t, ours);
        p.on().put.push(theirs);
        t.check(&mut 0);
        assert_eq!(p.on().put.last(), Some(&theirs));
    }
    #[test]
    fn closing_in_the_first_minute_is_not_a_crash() {
        let (t, _) = tuner(Sheet::default());
        t.lock().saved = Saved { uuid: "a".into(), tune: Tune { core: 120, ..Default::default() }, always: true, young: true, ..Default::default() };
        t.close();
        let kept = t.lock().saved.clone();
        assert!(kept.always && !kept.young);
        // but the PC turned off with the question open is
        t.lock().saved.trying = true;
        t.lock().state = State::Asking(Tune::default(), Instant::now());
        t.ending();
        assert!(t.lock().saved.trying);
    }
    #[test]
    fn what_is_put_again_is_what_is_on_the_card() {
        let (t, p) = tuner(Sheet::default());
        let (old, other) = (Tune { core: 200, cap: Some(2600), fan: Some(FAN), ..Default::default() }, Tune { core: 60, ..Default::default() });
        yes(&t, old);
        t.set_always(true);
        assert_eq!(t.lock().saved.tune, old, "with its cap and its fans");
        p.on().put.push(other);
        t.read();
        t.set_always(true);
        assert_eq!(t.lock().saved.tune, Tune { cap: Some(2600), fan: Some(FAN), ..other }, "another program changed the clock");
    }
    #[test]
    fn the_fans_follow_the_heat_and_go_back_to_the_card() {
        let (t, p) = tuner(Sheet { heat: Some(60.0), ..Default::default() });
        // no question for fans, and never a hot card with slow ones
        t.attempt(Tune { fan: Some([10, 50, 40, 60, 60]), ..Default::default() }, || ());
        assert_eq!(now(&t).fan, Some([30, 50, 50, 60, 80]));
        let mut last = vec![];
        for (heat, again) in [(60.0, false), (75.0, false), (73.0, false), (73.0, true), (71.0, false), (95.0, false)] {
            p.on().heat = Some(heat);
            t.turn(&mut last, again);
        }
        assert_eq!(p.on().spin, [50, 60, 60, 56, 100].map(Some), "down only after three degrees");
        assert_eq!(t.lock().saved.turning, ["a"]);
        // a slower curve counts at the same heat
        p.on().heat = Some(75.0);
        t.turn(&mut last, false);
        t.attempt(Tune { fan: Some([30, 30, 30, 30, 80]), ..Default::default() }, || ());
        t.turn(&mut last, false);
        assert!(p.on().spin.ends_with(&[Some(60), Some(30)]));
        t.attempt(Tune::default(), || ());
        assert_eq!(p.on().spin.last(), Some(&None));
        t.turn(&mut last, true);
        assert!(p.on().spin.last() == Some(&None) && last.is_empty() && t.lock().saved.turning.is_empty());
        // a card that no longer says its heat takes care of itself
        t.attempt(Tune { fan: Some(FAN), ..Default::default() }, || ());
        p.on().heat = None;
        t.turn(&mut last, false);
        assert!(p.on().spin.last() == Some(&None) && t.lock().fans.is_empty() && t.view().error == Some(No::Fans));
        // DarkHub died with the fans in its hands
        let n = p.on().spin.len();
        t.lock().saved.turning = vec!["a".into()];
        t.start();
        assert!(p.on().spin.len() == n + 1 && t.lock().saved.turning.is_empty());
        t.attempt(Tune { fan: Some(FAN), ..Default::default() }, || ());
        // the driver does not take them back at first
        p.on().fans_down = 2;
        t.close();
        assert!(p.on().spin.last() == Some(&None) && t.lock().fans.is_empty() && t.lock().loose.is_empty() && t.lock().saved.turning.is_empty());
    }
    #[test]
    fn each_card_keeps_its_own_numbers() {
        let (t, _) = tuner(Sheet::default());
        yes(&t, Tune { cap: Some(2500), fan: Some(FAN), ..Default::default() });
        t.choose("b");
        let c = t.view().card.unwrap().unwrap();
        assert_eq!((c.name.as_str(), c.now.cap, c.now.fan, t.view().all.len()), ("other", None, None, 2));
        t.choose("a");
        assert_eq!((now(&t).cap, now(&t).fan), (Some(2500), Some(FAN)));
    }
    #[test]
    fn the_curve_of_the_fans_is_a_line_between_the_points() {
        assert_eq!([20.0, 40.0, 47.5, 70.0, 85.0, 89.0, 90.0].map(|h| fan_at(FAN, h)), [30, 30, 35, 55, 80, 80, 100]);
        assert_eq!(safe([0, 0, 0, 0, 0], (0, 100)), [0, 0, 0, 0, 80]);
        assert_eq!(safe([90, 20, 20, 20, 20], (15, 70)), [70; 5], "a card that takes no more");
    }
    /// The card of this PC, with small numbers and all of them taken off at the end. As administrator, with something that
    /// keeps the card busy at the same time.
    #[test]
    #[ignore = "changes the clocks of the real card: only with the yes of its owner"]
    fn a_real_nvidia_takes_it_and_gives_it_back() {
        use nvml_wrapper::enum_wrappers::device::Clock;
        struct Real;
        impl Driver for Real {
            fn cards(&self) -> Result<Vec<Card>, No> {
                nvidia::Nvidia.cards()
            }
            fn put(&self, c: &Card, t: Tune) -> Result<(), No> {
                nvidia::Nvidia.put(c, t)
            }
            fn heat(&self, c: &Card) -> Option<f32> {
                nvidia::Nvidia.heat(c)
            }
            fn spin(&self, c: &Card, p: Option<u8>) -> Result<(), No> {
                nvidia::Nvidia.spin(c, p)
            }
            fn volts(&self, c: &Card) -> Option<f32> {
                nvidia::Nvidia.volts(c)
            }
        }
        fn normal(c: &Card) -> bool {
            (0..5).any(|n| {
                std::thread::sleep(Duration::from_millis(n * 500));
                let (a, b) = (Real.put(c, Tune::default()), Real.spin(c, None));
                a.is_ok() && b.is_ok()
            })
        }
        struct Back(Card);
        impl Drop for Back {
            fn drop(&mut self) {
                println!("everything at normal: {}", normal(&self.0));
            }
        }
        let t = Arc::new(Tuner::new(Box::new(Real), Duration::from_secs(3), false));
        t.read();
        let card = t.view().card.unwrap().unwrap();
        assert!(card.now.is_normal(), "somebody else is tuning it: {:?}", card.now);
        let back = Back(card.clone());
        let c = card.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(120));
            println!("too long; everything at normal: {}", normal(&c));
            std::process::exit(9);
        });
        let t2 = t.clone();
        std::thread::spawn(move || t2.follow());
        let nv = nvml_wrapper::Nvml::init().unwrap();
        let d = nv.device_by_uuid(card.uuid.as_str()).unwrap();
        // core, memory, watts, limit, fan
        let seen = |what: &str| {
            std::thread::sleep(Duration::from_secs(2));
            let mut x = [0u32; 5];
            for _ in 0..5 {
                std::thread::sleep(Duration::from_millis(300));
                let one = [d.clock_info(Clock::Graphics).unwrap(), d.clock_info(Clock::Memory).unwrap(), d.power_usage().unwrap() / 1000, d.power_management_limit().unwrap() / 1000, d.fan_speed(0).unwrap()];
                x = std::array::from_fn(|i| x[i] + one[i]);
            }
            let x = x.map(|v| v / 5);
            println!("{what}: core {} memory {} at {} of {} W, fan {} %, {:?} V, {:?} C, {:?}", x[0], x[1], x[2], x[3], x[4], t.volts(), Real.heat(&card), Real.cards().map(|l| l[0].now));
            x
        };
        let first = seen("as it was");
        // nobody answers
        let up = Tune { core: 60, ..Default::default() };
        let t2 = t.clone();
        t.attempt(up, || if matches!(t2.view().state, State::Asking(..)) {
            assert_eq!(Real.cards().unwrap()[0].now, up);
            seen("core +60, asking");
        });
        assert!(Real.cards().unwrap()[0].now.is_normal() && t.view().error.is_none(), "it went back by itself: {:?}", t.view().error);
        let light = Tune { core: 50, memory: 250, ..Default::default() };
        yes(&t, light);
        assert_eq!((now(&t), t.view().error), (light, None));
        let x = seen("light");
        println!("  gained {} and {} MHz", x[0] as i32 - first[0] as i32, x[1] as i32 - first[1] as i32);
        let all = Tune { volts: 5, power: Some(125), cap: Some(2010), fan: Some([45, 50, 55, 60, 80]), ..light };
        yes(&t, all);
        assert_eq!((now(&t), t.view().error), (all, None));
        std::thread::sleep(Duration::from_secs(5));
        let x = seen("all of the controls");
        assert!(x[0] <= 2010 && x[3] == 125 && x[4] >= 40, "{x:?}");
        yes(&t, Tune::default());
        assert!(now(&t).is_normal() && t.view().error.is_none(), "{:?}", t.view().error);
        seen("back to normal");
        // DarkHub closes with the question open
        let t2 = t.clone();
        t.attempt(Tune { fan: Some(FAN), ..up }, move || if matches!(t2.view().state, State::Asking(..)) {
            let t3 = t2.clone();
            std::thread::spawn(move || t3.close());
        });
        std::thread::sleep(Duration::from_secs(2));
        assert!(Real.cards().unwrap()[0].now.is_normal() && t.lock().fans.is_empty() && t.lock().loose.is_empty());
        drop(back);
        let x = seen("the end");
        assert!(x[3] == first[3] && x[1].abs_diff(first[1]) < 50, "{x:?} was {first:?}");
        println!("fans: {:?}", d.fan_control_policy(0));
    }
}
