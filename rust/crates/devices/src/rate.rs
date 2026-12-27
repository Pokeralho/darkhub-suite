//! How many times a second a device reports, from the moment of each report.
use std::collections::VecDeque;

/// A device that is not touched sends nothing, or little: only what comes without a pause counts.
const PAUSE: f64 = 0.06;
const WINDOW: f64 = 0.25;

#[derive(Clone, Debug, Default)]
pub struct Rate {
    times: VecDeque<f64>,
    /// The highest that lasted.
    pub best: Option<f32>,
}
impl Rate {
    pub fn tick(&mut self, at: f64) {
        if self.times.back().is_some_and(|l| at - l > PAUSE) {
            self.times.clear();
        }
        self.times.push_back(at);
        while self.times.front().is_some_and(|f| at - f > WINDOW) {
            self.times.pop_front();
        }
        if let Some(r) = self.now() {
            self.best = Some(self.best.unwrap_or(0.0).max(r));
        }
    }
    /// None until it moved for a moment.
    pub fn now(&self) -> Option<f32> {
        let (a, b) = (self.times.front()?, self.times.back()?);
        (b - a > WINDOW * 0.8).then(|| ((self.times.len() - 1) as f64 / (b - a)) as f32)
    }
    /// The same, if the last report is not old.
    pub fn at(&self, now: f64) -> Option<f32> {
        self.now().filter(|_| self.times.back().is_some_and(|l| now - l < PAUSE * 2.0))
    }
}
/// The rate that the maker writes on the box, when the measure is near one.
pub fn standard(hz: f32) -> Option<u32> {
    [125, 250, 500, 1000, 2000, 4000, 8000].into_iter().find(|s| (hz / *s as f32 - 1.0).abs() < 0.14)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_are_counted_only_while_they_come() {
        let mut r = Rate::default();
        for n in 0..100 {
            r.tick(f64::from(n) / 1000.0);
        }
        assert_eq!((r.now(), r.best), (None, None), "a tenth of a second says little");
        for n in 100..600 {
            r.tick(f64::from(n) / 1000.0 + if n % 2 == 0 { 0.0003 } else { 0.0 });
        }
        assert!((r.now().unwrap() - 1000.0).abs() < 5.0);
        assert_eq!((r.at(0.61).map(|v| standard(v)), r.at(2.0)), (Some(Some(1000)), None));
        r.tick(3.0);
        assert_eq!((r.now(), r.best.and_then(standard)), (None, Some(1000)));
        for n in 0..90 {
            r.tick(4.0 + f64::from(n) / 125.0);
        }
        assert_eq!((r.now().and_then(standard), standard(700.0), standard(7600.0)), (Some(125), None, Some(8000)));
    }
}
