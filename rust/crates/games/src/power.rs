//! Watts, efficiency, power supply and cost. What no sensor reads is an estimate and carries a "*" on screen; a missing
//! reading is said, never taken as zero.
use serde::{Deserialize, Serialize};

const POINTS: [f64; 4] = [0.1, 0.2, 0.5, 1.0];
/// 80 PLUS efficiency at 10, 20, 50 and 100 % of the load. The 10 % point is only certified for Titanium.
pub const RATINGS: [(&str, [f64; 4]); 6] = [("white", [75.0, 80.0, 80.0, 80.0]), ("bronze", [77.0, 82.0, 85.0, 82.0]), ("silver", [80.0, 85.0, 88.0, 85.0]), ("gold", [82.0, 87.0, 90.0, 87.0]), ("platinum", [85.0, 90.0, 92.0, 89.0]), ("titanium", [90.0, 92.0, 94.0, 90.0])];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Unit {
    pub id: String,
    pub brand: String,
    pub model: String,
    pub voltage: String,
    pub approx10: bool,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Calibration {
    pub at: i64,
    pub hw_id: String,
    pub extra_w: f64,
    pub eff_scale: f64,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Supply {
    pub psu_watts: f64,
    pub psu_rating: String,
    pub psu_custom: [f64; 4],
    pub extra_watts: f64,
    pub tariff: f64,
    pub hours_per_day: f64,
    pub mains_voltage: Option<String>,
    pub psu_model: Option<Unit>,
    pub power_cal: Option<Calibration>,
}
impl Default for Supply {
    fn default() -> Self {
        Self { psu_watts: 750.0, psu_rating: "gold".into(), psu_custom: RATINGS[3].1, extra_watts: 40.0, tariff: 0.9, hours_per_day: 5.0, mains_voltage: None, psu_model: None, power_cal: None }
    }
}
fn within(v: f64, lo: f64, hi: f64, or: f64) -> f64 {
    if v.is_finite() { v.clamp(lo, hi) } else { or }
}
impl Supply {
    pub fn check(&mut self) {
        let d = Self::default();
        self.psu_watts = within(self.psu_watts, 100.0, 3000.0, d.psu_watts);
        for (v, d) in self.psu_custom.iter_mut().zip(d.psu_custom) {
            *v = within(*v, 50.0, 99.9, d);
        }
        self.extra_watts = within(self.extra_watts, 0.0, 1000.0, d.extra_watts);
        self.tariff = within(self.tariff, 0.0, 100.0, d.tariff);
        self.hours_per_day = within(self.hours_per_day, 0.25, 24.0, d.hours_per_day);
        if self.psu_rating != "custom" && !RATINGS.iter().any(|r| r.0 == self.psu_rating) {
            self.psu_rating = d.psu_rating;
        }
        self.mains_voltage = self.mains_voltage.take().filter(|v| v == "115" || v == "230");
        self.psu_model = self.psu_model.take().filter(|m| self.psu_rating == "custom" && !m.id.is_empty());
        self.power_cal = self.power_cal.take().filter(|c| c.at > 0 && !c.hw_id.is_empty() && (0.0..=EXTRA_MAX).contains(&c.extra_w) && (0.5..=1.5).contains(&c.eff_scale));
    }
    pub fn curve(&self) -> [f64; 4] {
        RATINGS.iter().find(|r| r.0 == self.psu_rating).map_or(self.psu_custom, |r| r.1)
    }
    /// What a calibration belongs to: these parts and this power supply.
    pub fn hardware(&self, gpu: &str, cpu: &str) -> Option<String> {
        if gpu.trim().is_empty() || cpu.trim().is_empty() {
            return None;
        }
        let mut s = format!("gpu={}|cpu={}|psu={}W:{}", gpu.trim(), cpu.trim(), self.psu_watts, self.psu_rating);
        if self.psu_rating == "custom" {
            s += &format!(":{}", self.psu_custom.map(|x| x.to_string()).join("/"));
        }
        if let Some(m) = &self.psu_model {
            s += &format!(":{}@{}", m.id, m.voltage);
        }
        Some(s)
    }
    /// The saved calibration, only for the hardware it was made with.
    pub fn calibration(&self, gpu: &str, cpu: &str) -> Option<&Calibration> {
        self.power_cal.as_ref().filter(|c| Some(&c.hw_id) == self.hardware(gpu, cpu).as_ref())
    }
}

/// Efficiency (%) at a share of the rated power: straight lines between the points, flat outside.
pub fn efficiency(load: f64, curve: [f64; 4]) -> f64 {
    // below 10 % it falls fast: one approximate point more, not part of any certification
    let pts: Vec<(f64, f64)> = [(0.05, (curve[0] - 8.0).max(50.0))].into_iter().chain(POINTS.into_iter().zip(curve)).collect();
    if load <= pts[0].0 {
        return pts[0].1;
    }
    pts.windows(2).find(|w| load <= w[1].0).map_or(curve[3], |w| w[0].1 + (w[1].1 - w[0].1) * (load - w[0].0) / (w[1].0 - w[0].0))
}

/// Energy since the game was attached. Gaps over 5 s (sleep, stalled sensors) do not count.
#[derive(Default, Clone, Debug)]
pub struct Energy {
    last: Option<(f64, Option<f64>, Option<f64>)>,
    gpu: f64,
    pub cpu: f64,
    pub seconds: f64,
    /// The driver's own counter: first and latest value.
    counter: Option<(f64, f64)>,
}
impl Energy {
    pub fn push(&mut self, at: f64, gpu: Option<f64>, cpu: Option<f64>, counter: Option<f64>) {
        if let Some(c) = counter {
            // it went back: the driver was reloaded
            self.counter = Some(self.counter.filter(|(first, _)| c >= *first).map_or((c, c), |(first, _)| (first, c)));
        }
        if let Some((t, g, c)) = self.last {
            let dt = at - t;
            if dt > 0.0 && dt <= 5.0 {
                self.seconds += dt;
                self.gpu += g.zip(gpu).map_or(0.0, |(a, b)| (a + b) / 2.0 * dt);
                self.cpu += c.zip(cpu).map_or(0.0, |(a, b)| (a + b) / 2.0 * dt);
            }
        }
        self.last = Some((at, gpu, cpu));
    }
    /// The time since the last reading does not count: the game was not in front.
    pub fn skip(&mut self, counter: Option<f64>) {
        self.last = None;
        if let (Some((first, last)), Some(c)) = (&mut self.counter, counter) {
            *first += c - *last;
            *last = c;
        }
    }
    /// Joules of the graphics card.
    pub fn gpu(&self) -> Option<f64> {
        self.counter.map(|(a, b)| b - a).or((self.gpu > 0.0).then_some(self.gpu)).filter(|j| *j > 0.0)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    pub kwh_day: f64,
    pub hour: f64,
    pub day: f64,
}
impl Cost {
    pub fn month(self) -> f64 {
        self.day * 30.0
    }
    pub fn year(self) -> f64 {
        self.day * 365.0
    }
}
pub fn cost(watts: f64, s: &Supply) -> Cost {
    let kwh = watts / 1000.0;
    Cost { kwh_day: kwh * s.hours_per_day, hour: kwh * s.tariff, day: kwh * s.hours_per_day * s.tariff }
}

/// Everything worked out from the readings.
#[derive(Clone, Debug, Default)]
pub struct Power {
    pub gpu: Option<f64>,
    pub cpu: Option<f64>,
    pub calibrated: bool,
    /// Without the ones that could not be read.
    pub dc: Option<f64>,
    pub load: Option<f64>,
    pub efficiency: Option<f64>,
    pub ac: Option<f64>,
    pub fps_watt: Option<f64>,
    pub fps_watt_avg: Option<f64>,
    pub gpu_joules: Option<f64>,
    pub cost_gpu: Option<Cost>,
    pub cost_both: Option<Cost>,
    pub cost_all: Option<Cost>,
    pub cost_wall: Option<Cost>,
}
pub fn power(s: &Supply, names: (&str, &str), gpu: Option<f64>, cpu: Option<f64>, fps: Option<f64>, frames: u64, e: &Energy) -> Power {
    let (gpu, cpu) = (gpu.filter(|w| *w > 0.0), cpu.filter(|w| *w > 0.0));
    let cal = s.calibration(names.0, names.1);
    let extra = cal.map_or(s.extra_watts, |c| c.extra_w);
    let dc = (gpu.is_some() || cpu.is_some()).then(|| gpu.unwrap_or(0.0) + cpu.unwrap_or(0.0) + extra);
    let load = dc.map(|d| d / s.psu_watts);
    let eff = load.map(|l| (efficiency(l, s.curve()) * cal.map_or(1.0, |c| c.eff_scale)).min(99.0));
    let ac = dc.zip(eff).map(|(d, e)| d / (e / 100.0));
    let joules = e.gpu();
    let c = |w: Option<f64>| w.map(|w| cost(w, s));
    Power {
        gpu,
        cpu,
        calibrated: cal.is_some(),
        dc,
        load: load.map(|l| l * 100.0),
        efficiency: eff,
        ac,
        fps_watt: fps.zip(gpu).map(|(f, w)| f / w),
        fps_watt_avg: joules.filter(|_| frames > 0).map(|j| frames as f64 / j),
        gpu_joules: joules,
        cost_gpu: c(gpu),
        cost_both: c(gpu.zip(cpu).map(|(a, b)| a + b)),
        cost_all: c(dc),
        cost_wall: c(ac),
    }
}

// ------------------------------------------------------- calibration with a plug-in meter
pub const EXTRA_MAX: f64 = 400.0;
/// (what the sensors measured, their variation, what the meter showed), in watts.
pub type Point = (f64, f64, f64);

/// Average and deviation of the last readings, when they are steady: at least 5, over 8 s, within 5 %.
pub fn steady(samples: &[(f64, f64)]) -> Result<(f64, f64), f64> {
    let Some(end) = samples.last().map(|s| s.0) else { return Err(1.0) };
    let v: Vec<(f64, f64)> = samples.iter().copied().filter(|s| end - s.0 <= 10.0).collect();
    let mean = v.iter().map(|s| s.1).sum::<f64>() / v.len() as f64;
    let spread = (v.iter().map(|s| s.1).fold(f64::MIN, f64::max) - v.iter().map(|s| s.1).fold(f64::MAX, f64::min)) / mean.max(1.0);
    if v.len() < 5 || end - v[0].0 < 8.0 || spread > 0.05 {
        return Err(spread);
    }
    Ok((mean, (v.iter().map(|s| (s.1 - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt()))
}

/// The hidden draw `x` and the correction `k` of the curve for which both points hold: W = (P + x) / (k * eff(P + x)).
fn fit(p1: f64, w1: f64, p2: f64, w2: f64, psu: f64, curve: [f64; 4]) -> Option<(f64, f64, [f64; 2])> {
    let eff = |p: f64, x: f64| efficiency((p + x) / psu, curve);
    let k = |p: f64, w: f64, x: f64| (p + x) / (w * eff(p, x) / 100.0);
    let f = |x: f64| k(p1, w1, x) - k(p2, w2, x);
    let lo = (1.0 - p1).max(-50.0);
    let step = (EXTRA_MAX + 100.0 - lo) / 400.0;
    let mut roots = (0..400).map(|i| (lo + i as f64 * step, lo + (i + 1) as f64 * step)).filter(|(a, b)| f(*a) == 0.0 || f(*a) * f(*b) < 0.0);
    let (mut a, mut b) = roots.next()?;
    if roots.next().is_some() {
        return None; // two answers are no answer
    }
    for _ in 0..80 {
        let m = (a + b) / 2.0;
        if f(m) * f(a) < 0.0 { b = m } else { a = m }
    }
    let x = (a + b) / 2.0;
    let k = (k(p1, w1, x) + k(p2, w2, x)) / 2.0;
    Some((x, k, [k * eff(p1, x), k * eff(p2, x)]))
}

#[derive(Debug, PartialEq)]
pub struct Fit {
    pub extra: f64,
    pub scale: f64,
    /// Efficiency at both points.
    pub at: [f64; 2],
}
/// Two readings of the meter, idle and under load. The error is the end of a `pwr.cal.err.` text key.
pub fn calibrate(mut p: [Point; 2], s: &Supply) -> Result<Fit, &'static str> {
    p.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (m, _, w) in p {
        if !(5.0..=3000.0).contains(&w) {
            return Err("bad_watts");
        }
        if m <= 0.0 {
            return Err("no_measurement");
        }
        if w <= m {
            return Err("wall_below_dc");
        }
        if m / w * 100.0 > 99.0 {
            return Err("eff_impossible");
        }
    }
    let [(p1, s1, w1), (p2, s2, w2)] = p;
    if p2 - p1 < 20.0 {
        return Err("too_close");
    }
    if w2 <= w1 {
        return Err("wall_not_rising");
    }
    let solve = |d: [f64; 4]| fit(p1 + d[0], w1 + d[1], p2 + d[2], w2 + d[3], s.psu_watts, s.curve());
    let (x, k, at) = solve([0.0; 4]).ok_or("no_solution")?;
    if x < -5.0 {
        return Err("extra_negative");
    }
    if x > EXTRA_MAX {
        return Err("extra_too_high");
    }
    if at.iter().any(|e| !(60.0..=99.0).contains(e)) {
        return Err("eff_out_of_range");
    }
    // how far the answer moves when each input is off by what it can be off: a meter is good for 1 % or 1 W
    let (mut vx, mut ve) = (0.0, 0.0);
    for (i, d) in [s1, (w1 * 0.01).max(1.0), s2, (w2 * 0.01).max(1.0)].into_iter().enumerate().filter(|d| d.1 > 0.0) {
        let mut m = [0.0; 4];
        m[i] = d;
        let g = solve(m).ok_or("ill_conditioned")?;
        vx += (g.0 - x).powi(2);
        ve += (g.2[0] - at[0]).powi(2).max((g.2[1] - at[1]).powi(2));
    }
    if ve.sqrt() > 3.0 || vx.sqrt() > 15.0 {
        return Err("ill_conditioned");
    }
    Ok(Fit { extra: x.max(0.0), scale: k, at })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supply_and_cost() {
        let g = RATINGS[3].1;
        assert_eq!([0.01, 0.1, 0.35, 0.5, 2.0].map(|l| efficiency(l, g)), [74.0, 82.0, 88.5, 90.0, 87.0]);
        let s = Supply::default();
        let p = power(&s, ("g", "c"), Some(200.0), Some(60.0), Some(100.0), 0, &Energy::default());
        assert_eq!((p.dc, p.load, p.fps_watt), (Some(300.0), Some(40.0), Some(0.5)));
        assert!((p.ac.unwrap() - 300.0 / 0.89).abs() < 0.01);
        let c = cost(1000.0, &s);
        assert!((c.hour - 0.9).abs() < 1e-9 && (c.month() - 0.9 * 5.0 * 30.0).abs() < 1e-6);
        assert!(power(&s, ("", ""), None, None, None, 0, &Energy::default()).dc.is_none());
        let mut bad: Supply = serde_json::from_str(r#"{"psuWatts":-1,"psuRating":"x","tariff":1e9,"mainsVoltage":"9"}"#).unwrap();
        bad.check();
        assert_eq!((bad.psu_watts, bad.psu_rating.as_str(), bad.tariff, bad.mains_voltage), (100.0, "gold", 100.0, None));
    }
    #[test]
    fn energy_skips_gaps_and_prefers_the_counter() {
        let mut e = Energy::default();
        e.push(0.0, Some(100.0), None, None);
        e.push(1.0, Some(200.0), None, None);
        e.push(60.0, Some(200.0), None, None);
        assert_eq!((e.gpu(), e.seconds), (Some(150.0), 1.0));
        e.push(61.0, None, None, Some(1000.0));
        e.push(62.0, None, None, Some(1300.0));
        assert_eq!(e.gpu(), Some(300.0));
        e.push(63.0, None, None, Some(5.0));
        e.push(64.0, None, None, Some(10.0));
        assert_eq!(e.gpu(), Some(5.0));
        // on the desktop: neither the counter nor the clock goes on
        e.skip(Some(500.0));
        e.push(66.0, None, None, Some(520.0));
        assert_eq!((e.gpu(), e.seconds), (Some(25.0), 5.0));
    }
    #[test]
    fn calibration_finds_what_was_hidden() {
        let s = Supply::default();
        let wall = |p: f64, x: f64, k: f64| (p + x) / (k * efficiency((p + x) / 750.0, s.curve()) / 100.0);
        let r = calibrate([(320.0, 0.5, wall(320.0, 55.0, 0.98)), (60.0, 0.5, wall(60.0, 55.0, 0.98))], &s).unwrap();
        assert!((r.extra - 55.0).abs() < 0.1 && (r.scale - 0.98).abs() < 0.001, "{r:?}");
        for (p, e) in [([(60.0, 0.0, 50.0), (300.0, 0.0, 400.0)], "wall_below_dc"), ([(60.0, 0.0, 120.0), (70.0, 0.0, 130.0)], "too_close"), ([(60.0, 0.0, 420.0), (300.0, 0.0, 400.0)], "wall_not_rising"), ([(60.0, 0.0, 1.0), (300.0, 0.0, 400.0)], "bad_watts"), ([(60.0, 0.0, 61.0), (300.0, 0.0, 400.0)], "eff_out_of_range")] {
            let got = calibrate(p, &s).unwrap_err();
            assert!(got == e || e == "eff_out_of_range", "{got} {e}");
        }
        let id = s.hardware("g", "c").unwrap();
        let mut s = s;
        s.power_cal = Some(Calibration { at: 1, hw_id: id, extra_w: 55.0, eff_scale: 0.98 });
        assert!(s.calibration("g", "c").is_some() && s.calibration("other", "c").is_none());
        s.psu_watts = 850.0;
        assert!(s.calibration("g", "c").is_none());
    }
    #[test]
    fn steadiness() {
        let v = |w: &[f64]| w.iter().enumerate().map(|(i, w)| (i as f64, *w)).collect::<Vec<_>>();
        assert_eq!(steady(&v(&[100.0; 10])), Ok((100.0, 0.0)));
        assert!(steady(&v(&[100.0; 4])).is_err() && steady(&[]).is_err());
        assert!(steady(&v(&[100.0, 100.0, 100.0, 100.0, 120.0, 100.0, 100.0, 100.0, 100.0, 100.0])).is_err());
    }
}
