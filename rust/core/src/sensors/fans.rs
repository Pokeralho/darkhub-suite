//! The fans of the motherboard: which speed each header gets at which temperature. The helper of `lhm` writes it to the chip;
//! here it is only decided, once for every reading, and said again each time: a header that nobody speaks for goes back to
//! the motherboard by itself.
use super::lhm::{Advanced, Control};
use crate::settings;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// A curve: five temperatures (°C), each with its speed (%).
pub type Points = [(u8, u8); 5];
/// The temperatures of a new curve.
pub const HEAT: [u8; 5] = [35, 50, 60, 70, 80];
/// From here on every fan is at its most, whatever the curve says.
pub const HOT: f32 = 90.0;
/// Slower than this many fans stop, or do not start again.
pub const LEAST: u8 = 20;
/// The water must go on moving.
pub const LEAST_PUMP: u8 = 60;
/// A fan slows down only when the heat fell by this much: it does not go up and down with every program that opens.
const FALL: f32 = 3.0;
/// Readings in a row with a fan that does not turn, or with no temperature.
const TRUST: u8 = 6;
const FILE: &str = "fans";
/// For a fan that the motherboard cannot take back until Windows restarts.
const CARE: Points = curve([45, 55, 70, 90, 100]);

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Cpu,
    Gpu,
    /// The hotter of the two: for the fans of the case.
    Both,
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub enum How {
    /// The motherboard decides, as in the BIOS.
    #[default]
    Board,
    Curve(Source, Points),
    Fixed(u8),
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Plan {
    pub on: bool,
    pub how: BTreeMap<String, How>,
    /// What the person calls each header.
    pub names: BTreeMap<String, String>,
}

pub fn is_pump(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["pump", "aio", "water", "bomba"].iter().any(|w| n.contains(w))
}
/// Also by the name that the person gave: the pump of a water cooler may be on any header.
pub fn pumps(p: &Plan, c: &Control) -> bool {
    is_pump(&c.name) || p.names.get(&c.id).is_some_and(|n| is_pump(n))
}
pub fn is_cpu(name: &str) -> bool {
    name.to_ascii_lowercase().contains("cpu")
}
pub fn least(p: &Plan, c: &Control) -> u8 {
    if pumps(p, c) { LEAST_PUMP } else { LEAST }
}
/// These speeds at the usual temperatures.
pub const fn curve(f: [u8; 5]) -> Points {
    [(HEAT[0], f[0]), (HEAT[1], f[1]), (HEAT[2], f[2]), (HEAT[3], f[3]), (HEAT[4], f[4])]
}
/// A curve that never goes down as the PC heats, with its points in order, also when the file was written by hand.
pub fn safe(mut f: Points, least: u8) -> Points {
    for i in 0..5 {
        let (h, s) = if i > 0 { (f[i - 1].0 + 2, f[i - 1].1) } else { (20, 0) };
        f[i] = (f[i].0.clamp(h, 80 + 2 * i as u8), f[i].1.clamp(least, 100).max(s));
    }
    f
}
/// Between two points, on the line that joins them; over the last one, up to the most.
pub fn at(f: Points, heat: f32) -> u8 {
    height(f, heat).round() as u8
}
/// The same before it becomes a whole number, for the drawing.
pub fn height(f: Points, heat: f32) -> f32 {
    if heat >= HOT {
        return 100.0;
    }
    let l: Vec<(f32, f32)> = f.iter().map(|(h, s)| (f32::from(*h), f32::from(*s))).chain([(HOT, 100.0)]).collect();
    let i = l.iter().position(|p| heat <= p.0).unwrap_or(l.len() - 1);
    if i == 0 {
        return f[0].1.into();
    }
    let (a, b) = (l[i - 1], l[i]);
    a.1 + (b.1 - a.1) * (heat - a.0) / (b.0 - a.0)
}
pub fn heat(a: &Advanced, s: Source) -> Option<f32> {
    let gpu = || a.cards.iter().filter_map(|c| c.temp).reduce(f32::max);
    match s {
        Source::Cpu => a.cpu_temp,
        Source::Gpu => gpu(),
        // without the processor nobody knows whether it burns
        Source::Both => a.cpu_temp.map(|c| gpu().map_or(c, |g| c.max(g))),
    }
}

/// A part at this heat or over it.
pub fn burns(a: &Advanced, from: f32) -> bool {
    [Source::Cpu, Source::Gpu].iter().any(|s| heat(a, *s).is_some_and(|t| t >= from))
}

#[derive(Default, Debug)]
struct Seen {
    /// The heat that the speed of now was for, already without its peaks.
    heat: Option<f32>,
    smooth: Option<f32>,
    still: u8,
    blind: u8,
    /// A part passed `HOT` and has not cooled by `FALL` yet.
    burns: bool,
}
#[derive(Debug)]
struct Find {
    id: String,
    asked: Instant,
    /// When the chip was told. The helper may have to start again first, and that takes seconds.
    told: Option<Instant>,
}
impl Find {
    fn on(&self) -> bool {
        self.told.map_or(self.asked.elapsed() < Duration::from_secs(30), |t| t.elapsed() < FIND)
    }
    /// A little more than `on`: the last word is the one that gives the fan back.
    fn needs(&self) -> bool {
        self.on() || self.told.is_some_and(|t| t.elapsed() < FIND + Duration::from_secs(4))
    }
}
#[derive(Default, Debug)]
struct Inner {
    plan: Plan,
    seen: BTreeMap<String, Seen>,
    lost: bool,
    /// The last helper did not end in good order while it turned a fan, which may still be at that speed.
    left: bool,
    /// Given back to the motherboard because the fan does not turn with the speed that it got.
    stopped: Vec<String>,
    /// The one that goes to its most for a moment, for the person to see which one it is.
    find: Option<Find>,
    /// What went to each header the last time.
    said: BTreeMap<String, u8>,
}
#[derive(Clone, Default, Debug)]
pub struct Fans(Arc<Mutex<Inner>>);

/// How long `find` lasts.
pub const FIND: Duration = Duration::from_secs(6);

/// The ones of this DarkHub, as the person left them.
pub fn mine() -> Fans {
    static ONE: std::sync::LazyLock<Fans> = std::sync::LazyLock::new(Fans::load);
    ONE.clone()
}

impl Fans {
    fn load() -> Self {
        let me = Self::default();
        me.lock().plan = settings::load(FILE);
        me
    }
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn plan(&self) -> Plan {
        self.lock().plan.clone()
    }
    pub fn set(&self, p: Plan) {
        settings::save_later(FILE, &p);
        self.put(p);
    }
    /// Without writing it down.
    pub fn put(&self, p: Plan) {
        let mut g = self.lock();
        // another speed is another chance for the one that stopped
        let same = |id: &String| p.on && g.plan.on && p.how.get(id) == g.plan.how.get(id);
        let left: Vec<String> = g.stopped.iter().filter(|i| same(i)).cloned().collect();
        g.stopped = left;
        g.plan = p;
    }
    /// Somebody wants a speed of ours, also for the moment of `find`.
    pub fn driving(&self) -> bool {
        let g = self.lock();
        g.plan.on || g.lost || g.find.as_ref().is_some_and(Find::needs)
    }
    pub fn find(&self, id: &str) {
        self.lock().find = Some(Find { id: id.into(), asked: Instant::now(), told: None });
    }
    pub fn finding(&self) -> Option<String> {
        self.lock().find.as_ref().filter(|f| f.on()).map(|f| f.id.clone())
    }
    pub fn stopped(&self, id: &str) -> bool {
        self.lock().stopped.iter().any(|s| s == id)
    }
    /// The speed that DarkHub asked for the last time.
    pub fn asked(&self, id: &str) -> Option<u8> {
        self.lock().said.get(id).copied()
    }
    /// Every sample, also when nothing is asked.
    pub(super) fn heard(&self, a: &Advanced) {
        let mut g = self.lock();
        g.lost = a.controls.iter().any(|c| c.lost);
        g.left = g.lost;
    }
    pub(super) fn left(&self) -> bool {
        self.lock().left
    }
    /// The helper ended, and with it everything that it was told. `failed`: nobody asked it to.
    pub(super) fn rest(&self, failed: bool) {
        let mut g = self.lock();
        g.left = failed && (g.left || !g.said.is_empty());
        g.seen.clear();
        g.said.clear();
    }
    /// What to say to each header after a reading; `None`: to the motherboard.
    pub(super) fn turn(&self, a: &Advanced) -> Vec<(String, Option<u8>)> {
        let mut g = self.lock();
        let g = &mut *g;
        let find = g.find.as_mut().filter(|f| f.on() && a.controls.iter().any(|c| c.id == f.id)).map(|f| {
            f.told.get_or_insert_with(Instant::now);
            f.id.clone()
        });
        let mut out = vec![];
        for c in &a.controls {
            let s = g.seen.entry(c.id.clone()).or_default();
            let how = if g.plan.on { g.plan.how.get(&c.id).copied().unwrap_or_default() } else { How::Board };
            let want = if find.as_ref() == Some(&c.id) { Some(100) } else if g.stopped.contains(&c.id) && !c.lost { None } else { speed(s, how, c, least(&g.plan, c), a) };
            // also one that was already standing still: giving back a header with nothing in it does no harm
            let last = g.said.get(&c.id).copied();
            s.still = if want.is_some() && !c.lost && last.is_some() && c.rpm == Some(0.0) { s.still.saturating_add(1) } else { 0 };
            let want = if s.still >= TRUST && find.is_none() {
                s.still = 0;
                g.stopped.push(c.id.clone());
                None
            } else {
                want
            };
            match want {
                Some(p) => _ = g.said.insert(c.id.clone(), p),
                // said once: from then on the motherboard has it
                None if last.is_none() => continue,
                None => _ = g.said.remove(&c.id),
            }
            out.push((c.id.clone(), want));
        }
        out
    }
}
fn speed(s: &mut Seen, how: How, c: &Control, least: u8, a: &Advanced) -> Option<u8> {
    let how = if how == How::Board && c.lost { How::Curve(if is_cpu(&c.name) { Source::Cpu } else { Source::Both }, CARE) } else { how };
    // whatever it follows: a part that burns is worth more than the silence
    s.burns = burns(a, if s.burns { HOT - FALL } else { HOT });
    if how != How::Board && s.burns {
        // the mean of before the fire is worth nothing after it
        if let How::Curve(of, _) = how && let Some(now) = heat(a, of) {
            (s.smooth, s.heat) = (Some(now), Some(now));
        }
        s.blind = 0;
        return Some(100);
    }
    match how {
        How::Board => None,
        How::Fixed(p) => {
            // without the thermometer of the processor nobody would notice that it is too slow
            s.blind = if a.cpu_temp.is_some() { 0 } else { s.blind.saturating_add(1) };
            (s.blind < TRUST).then(|| p.clamp(least, 100))
        }
        How::Curve(of, f) => {
            // also one that follows the graphics card: without the processor nobody would see it burn
            let Some(now) = heat(a, of).filter(|_| a.cpu_temp.is_some()) else {
                s.blind = s.blind.saturating_add(1);
                // a reading that fails keeps the speed; without a thermometer the motherboard, which has its own, takes it
                return s.heat.filter(|_| s.blind < TRUST).map(|h| at(safe(f, least), h));
            };
            s.blind = 0;
            let smooth = s.smooth.map_or(now, |o| o + (now - o) * 0.35);
            s.smooth = Some(smooth);
            let h = match s.heat {
                Some(h) if smooth < h && h - smooth < FALL => h,
                _ => smooth,
            };
            s.heat = Some(h);
            Some(at(safe(f, least), h))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensors::lhm::Card;

    const F: Points = curve([30, 40, 55, 75, 100]);
    fn pc(cpu: Option<f32>, gpu: Option<f32>, rpm: f32) -> Advanced {
        let c = |id: &str, name: &str| Control { id: id.into(), name: name.into(), rpm: Some(rpm), ..Default::default() };
        Advanced { cpu_temp: cpu, cards: vec![Card { temp: gpu, ..Default::default() }], controls: vec![c("/a", "CPU Fan"), c("/b", "System Fan #1"), c("/p", "AIO Pump")], ..Default::default() }
    }
    fn fans(how: &[(&str, How)]) -> Fans {
        let f = Fans::default();
        f.put(Plan { on: true, how: how.iter().map(|(i, h)| (i.to_string(), *h)).collect(), ..Default::default() });
        f
    }
    #[test]
    fn a_curve_is_a_line_between_its_points() {
        assert_eq!([20.0, 35.0, 55.0, 80.0, 85.0, 89.9, 95.0].map(|h| at(F, h)), [30, 30, 48, 100, 100, 100, 100]);
        assert_eq!((at(curve([30, 30, 30, 40, 50]), 85.0), at(curve([30; 5]), 90.0)), (75, 100), "never slow on a hot PC");
        assert_eq!((safe(curve([50, 40, 10, 90, 80]), 20), safe(curve([0; 5]), 60)), (curve([50, 50, 50, 90, 90]), curve([60; 5])));
        assert_eq!(safe([(200, 30), (0, 30), (50, 30), (50, 30), (255, 200)], 20), [(80, 30), (82, 30), (84, 30), (86, 30), (88, 100)], "a file written by hand");
    }
    #[test]
    fn each_header_gets_its_own() {
        let f = fans(&[("/a", How::Curve(Source::Cpu, F)), ("/b", How::Curve(Source::Both, F)), ("/p", How::Fixed(10))]);
        let of = |l: Vec<(String, Option<u8>)>| l.into_iter().map(|x| x.1).collect::<Vec<_>>();
        assert_eq!(of(f.turn(&pc(Some(50.0), Some(70.0), 900.0))), [Some(40), Some(75), Some(60)], "the pump is never slow");
        assert_eq!(of(f.turn(&pc(Some(92.0), Some(70.0), 900.0))), [Some(100); 3], "at once, without waiting for the mean");
        // the switch gives them all back, once
        f.put(Plan { on: false, ..f.plan() });
        assert_eq!(of(f.turn(&pc(Some(50.0), None, 900.0))), [None; 3]);
        assert!(f.turn(&pc(Some(50.0), None, 900.0)).is_empty() && !f.driving());
    }
    #[test]
    fn a_peak_does_not_make_noise() {
        let f = fans(&[("/a", How::Curve(Source::Cpu, F))]);
        let now = |t| f.turn(&pc(Some(t), None, 900.0))[0].1.unwrap();
        assert_eq!(now(50.0), 40);
        assert!(now(75.0) < 60, "one reading");
        (0..20).for_each(|_| _ = now(75.0));
        let high = now(75.0);
        assert!((86..=88).contains(&high));
        (0..20).for_each(|_| _ = now(73.0));
        assert_eq!(now(73.0), high, "two degrees less is the same");
        (0..20).for_each(|_| _ = now(50.0));
        assert!(now(50.0) < 45);
    }
    #[test]
    fn without_a_thermometer_the_motherboard_takes_it() {
        let f = fans(&[("/a", How::Curve(Source::Cpu, F))]);
        f.turn(&pc(Some(60.0), None, 900.0));
        let l: Vec<_> = (0..7).map(|_| f.turn(&pc(None, None, 900.0)).first().map(|x| x.1)).collect();
        assert_eq!(l, [Some(Some(55)), Some(Some(55)), Some(Some(55)), Some(Some(55)), Some(Some(55)), Some(None), None]);
        assert_eq!(f.turn(&pc(Some(60.0), None, 900.0))[0].1, Some(55), "and it comes back with the readings");
    }
    #[test]
    fn a_fan_that_stops_goes_back_to_the_motherboard() {
        let f = fans(&[("/a", How::Fixed(20)), ("/b", How::Fixed(20))]);
        f.turn(&pc(Some(50.0), None, 700.0));
        (0..6).for_each(|_| _ = f.turn(&pc(Some(50.0), None, 0.0)));
        assert!(f.stopped("/a") && f.asked("/a").is_none());
        assert!(f.turn(&pc(Some(50.0), None, 0.0)).is_empty(), "not again with the same speed");
        let mut p = f.plan();
        p.how.insert("/a".into(), How::Fixed(45));
        f.put(p);
        assert_eq!(f.turn(&pc(Some(50.0), None, 700.0)), [("/a".to_string(), Some(45))]);
    }
    #[test]
    fn one_that_was_already_still_is_noticed() {
        let f = fans(&[("/a", How::Fixed(20))]);
        (0..7).for_each(|_| _ = f.turn(&pc(Some(50.0), None, 0.0)));
        assert!(f.stopped("/a"));
    }
    #[test]
    fn nothing_burns_in_silence() {
        let f = fans(&[("/a", How::Curve(Source::Gpu, F)), ("/b", How::Fixed(20))]);
        let of = |c, g| f.turn(&pc(c, g, 900.0)).into_iter().map(|x| x.1).collect::<Vec<_>>();
        assert_eq!(of(Some(50.0), Some(40.0)), [Some(33), Some(20)]);
        assert_eq!(of(Some(95.0), Some(40.0)), [Some(100); 2], "the processor, on a fan that follows the card");
        assert_eq!(of(Some(50.0), Some(91.0)), [Some(100); 2]);
        (0..6).for_each(|_| _ = of(None, Some(40.0)));
        assert_eq!((f.asked("/a"), f.asked("/b")), (None, None), "both need the thermometer of the processor");
    }
    #[test]
    fn what_was_burning_is_not_slow_a_second_later() {
        let f = fans(&[("/a", How::Curve(Source::Cpu, F)), ("/b", How::Fixed(20))]);
        let of = |c| f.turn(&pc(Some(c), None, 900.0)).into_iter().map(|x| x.1.unwrap()).collect::<Vec<_>>();
        of(50.0);
        (0..30).for_each(|_| assert_eq!(of(95.0), [100, 100]));
        assert_eq!(of(89.0), [100, 100], "one degree less is still burning");
        assert!(of(86.0)[0] >= 95, "from the heat of now, and not from the one of before the fire");
        assert_eq!(of(86.0)[1], 20);
    }
    #[test]
    fn a_fan_of_the_card_also_needs_the_processor() {
        let f = fans(&[("/a", How::Curve(Source::Gpu, F))]);
        f.turn(&pc(Some(60.0), Some(40.0), 900.0));
        (0..6).for_each(|_| _ = f.turn(&pc(None, Some(40.0), 900.0)));
        assert_eq!(f.asked("/a"), None, "nobody would see the processor burn");
        f.turn(&pc(Some(60.0), Some(40.0), 900.0));
        assert_eq!(f.asked("/a"), Some(33));
    }
    #[test]
    fn a_pump_by_the_name_that_the_person_gave() {
        let f = fans(&[("/b", How::Fixed(20))]);
        f.put(Plan { names: [("/b".to_string(), "Bomba do water cooler".to_string())].into(), ..f.plan() });
        assert_eq!(f.turn(&pc(Some(50.0), None, 900.0))[0].1, Some(60));
    }
    #[test]
    fn after_a_forced_end_somebody_takes_care() {
        let f = Fans::default();
        let mut a = pc(Some(60.0), None, 900.0);
        a.controls[0].lost = true;
        f.heard(&a);
        assert!(f.driving(), "with the switch off");
        assert_eq!(f.turn(&a), [("/a".to_string(), Some(70))]);
    }
    #[test]
    fn one_goes_to_its_most_to_be_found() {
        let f = Fans::default();
        assert!(!f.driving());
        f.find("/b");
        assert!(f.driving() && f.finding().as_deref() == Some("/b"));
        assert_eq!(f.turn(&pc(Some(40.0), None, 900.0)), [("/b".to_string(), Some(100))]);
        assert!(f.lock().find.as_ref().unwrap().told.is_some(), "the time runs from here, not from the click");
        f.lock().find.as_mut().unwrap().told = Some(Instant::now() - FIND);
        assert!(f.finding().is_none() && f.driving(), "still there to give it back");
        assert_eq!(f.turn(&pc(Some(40.0), None, 900.0)), [("/b".to_string(), None)]);
    }
}
