//! Sensor history: fixed-size ring of samples, read as min/avg/max buckets so a short spike is never averaged away.
use crate::drive::Drive;
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Metric {
    GpuTemp,
    DiskTemp,
    CpuLoad,
    GpuLoad,
    RamUsed,
    DiskActivity,
    CpuClock,
    GpuClock,
    GpuPower,
    Kernel,
    NetDown,
    NetUp,
    CpuTemp,
    GpuHotspot,
    CpuPower,
}

impl Metric {
    pub const ALL: [Metric; 15] = [
        Metric::GpuTemp, Metric::DiskTemp, Metric::CpuLoad, Metric::GpuLoad, Metric::RamUsed, Metric::DiskActivity,
        Metric::CpuClock, Metric::GpuClock, Metric::GpuPower, Metric::Kernel, Metric::NetDown, Metric::NetUp,
        Metric::CpuTemp, Metric::GpuHotspot, Metric::CpuPower,
    ];
    pub fn key(self) -> &'static str {
        match self {
            Metric::GpuTemp => "monitor.hist.m.gpuTemp",
            Metric::DiskTemp => "monitor.hist.m.diskTemp",
            Metric::CpuLoad => "monitor.hist.m.cpuLoad",
            Metric::GpuLoad => "monitor.hist.m.gpuLoad",
            Metric::RamUsed => "monitor.hist.m.ramUsed",
            Metric::DiskActivity => "monitor.hist.m.diskActivity",
            Metric::CpuClock => "monitor.hist.m.cpuClock",
            Metric::GpuClock => "monitor.hist.m.gpuClock",
            Metric::GpuPower => "monitor.hist.m.gpuPower",
            Metric::Kernel => "monitor.gauge.kernel",
            Metric::NetDown => "monitor.hist.m.netDown",
            Metric::NetUp => "monitor.hist.m.netUp",
            Metric::CpuTemp => "monitor.hist.m.cpuTemp",
            Metric::GpuHotspot => "monitor.hist.m.gpuHotspot",
            Metric::CpuPower => "monitor.hist.m.cpuPower",
        }
    }
    pub fn unit(self) -> &'static str {
        match self {
            Metric::GpuTemp | Metric::DiskTemp | Metric::CpuTemp | Metric::GpuHotspot => "°C",
            Metric::CpuClock | Metric::GpuClock => "MHz",
            Metric::GpuPower | Metric::CpuPower => "W",
            Metric::NetDown | Metric::NetUp => "B/s",
            _ => "%",
        }
    }
}

pub type Row = [Option<f32>; Metric::ALL.len()];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bucket {
    pub min: f32,
    pub avg: f32,
    pub max: f32,
}

#[derive(Default)]
pub struct History {
    rows: VecDeque<(f64, Row)>,
    /// The last minutes of each drive, by its number: time, bytes read and bytes written per second.
    drives: HashMap<u32, VecDeque<(f64, Option<f32>, Option<f32>)>>,
}

const KEEP_SECONDS: f64 = 3600.0;
const KEEP_DRIVES: f64 = 90.0;

impl History {
    pub fn push(&mut self, at: f64, row: Row) {
        self.rows.push_back((at, row));
        while self.rows.front().is_some_and(|(t, _)| *t < at - KEEP_SECONDS) {
            self.rows.pop_front();
        }
    }
    pub fn push_drives(&mut self, at: f64, drives: &[Drive]) {
        self.drives.retain(|n, _| drives.iter().any(|d| d.number == *n));
        for d in drives {
            let l = self.drives.entry(d.number).or_default();
            l.push_back((at, d.read.map(|v| v as f32), d.write.map(|v| v as f32)));
            while l.front().is_some_and(|x| x.0 < at - KEEP_DRIVES) {
                l.pop_front();
            }
        }
    }
    /// What a drive read and what it wrote, oldest first.
    pub fn drive(&self, number: u32) -> [Vec<(f64, Option<f32>)>; 2] {
        let l = self.drives.get(&number);
        [l.into_iter().flatten().map(|x| (x.0, x.1)).collect(), l.into_iter().flatten().map(|x| (x.0, x.2)).collect()]
    }
    pub fn last(&self, m: Metric) -> Option<f32> {
        self.rows.back()?.1[m as usize]
    }
    /// Time of the oldest and of the newest sample.
    pub fn span(&self) -> Option<(f64, f64)> {
        Some((self.rows.front()?.0, self.rows.back()?.0))
    }
    /// The samples since `from`, and the one before it: a line needs both its ends.
    pub fn window(&self, m: Metric, from: f64) -> Vec<(f64, Option<f32>)> {
        let first = self.rows.partition_point(|r| r.0 < from).saturating_sub(1);
        self.rows.range(first..).map(|(at, r)| (*at, r[m as usize])).collect()
    }
    /// Average of the last `seconds`: one sample alone says little.
    pub fn average(&self, m: Metric, seconds: f64) -> Option<f32> {
        let now = self.rows.back()?.0;
        let v: Vec<f32> = self.window(m, now - seconds).into_iter().filter_map(|x| x.1).collect();
        (!v.is_empty()).then(|| v.iter().sum::<f32>() / v.len() as f32)
    }
    /// One entry per time bucket, oldest first; a bucket without samples is a gap (`None`).
    pub fn series(&self, m: Metric, seconds: f64, points: usize) -> Vec<Option<Bucket>> {
        let mut out: Vec<Option<(f32, f32, f32, u32)>> = vec![None; points];
        let Some((now, _)) = self.rows.back() else { return vec![None; points] };
        // the edges are fixed in time, so a sample never moves to another bucket and what was drawn does not change
        let step = seconds / points as f64;
        let newest = (now / step).floor() as i64;
        for (at, row) in self.rows.iter().rev() {
            let back = (newest - (at / step).floor() as i64) as usize;
            if back >= points {
                break;
            }
            let Some(v) = row[m as usize] else { continue };
            let i = points - 1 - back;
            let b = out[i].get_or_insert((v, 0.0, v, 0));
            *b = (b.0.min(v), b.1 + v, b.2.max(v), b.3 + 1);
        }
        let mut s: Vec<Option<Bucket>> = out.into_iter().map(|b| b.map(|(min, sum, max, n)| Bucket { min, avg: sum / n as f32, max })).collect();
        // samples come one to five seconds apart (`sensors::pace`), so a narrow bucket can be empty with nothing missing: join
        // its neighbours
        let reach = (6.0 / step).ceil() as usize;
        let mut last: Option<(usize, Bucket)> = None;
        for i in 0..s.len() {
            let Some(b) = s[i] else { continue };
            if let Some((j, a)) = last.filter(|(j, _)| i - j > 1 && i - j <= reach) {
                for (k, slot) in s.iter_mut().enumerate().take(i).skip(j + 1) {
                    let f = (k - j) as f32 / (i - j) as f32;
                    let v = a.avg + (b.avg - a.avg) * f;
                    *slot = Some(Bucket { min: v, avg: v, max: v });
                }
            }
            last = Some((i, b));
        }
        s
    }
}

/// min, average, max of a series (the average weighs every bucket the same).
pub fn stats(s: &[Option<Bucket>]) -> Option<Bucket> {
    let v: Vec<&Bucket> = s.iter().flatten().collect();
    if v.is_empty() {
        return None;
    }
    Some(Bucket { min: v.iter().map(|b| b.min).fold(f32::MAX, f32::min), avg: v.iter().map(|b| b.avg).sum::<f32>() / v.len() as f32, max: v.iter().map(|b| b.max).fold(f32::MIN, f32::max) })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(v: Option<f32>) -> Row {
        [v; Metric::ALL.len()]
    }
    #[test]
    fn indexes_match_the_list() {
        for (i, m) in Metric::ALL.iter().enumerate() {
            assert_eq!(*m as usize, i);
        }
    }
    #[test]
    fn spikes_survive_and_gaps_stay_gaps() {
        let mut h = History::default();
        for i in 0..100 {
            if (40..60).contains(&i) {
                continue; // sleeping PC
            }
            h.push(f64::from(i), row(Some(if i == 30 { 99.0 } else { 10.0 })));
        }
        let s = h.series(Metric::CpuLoad, 99.0, 10);
        assert_eq!(stats(&s).unwrap().max, 99.0);
        assert!(s[4].is_none(), "49.5 to 59.4 s");
        assert!(s[0].is_some() && s[9].is_some());
    }
    /// The chart must not change its past when a sample arrives.
    #[test]
    fn a_finished_bucket_stays_as_it_was() {
        let mut h = History::default();
        let mut was: Vec<Option<Bucket>> = vec![];
        for i in 0..400 {
            h.push(f64::from(i), row(Some((i * 37 % 100) as f32)));
            let s = h.series(Metric::CpuLoad, 100.0, 10);
            if i % 10 != 0 && !was.is_empty() {
                assert_eq!(s[..9], was[..9], "at {i}");
            }
            was = s;
        }
        assert_eq!((h.window(Metric::CpuLoad, 397.5).len(), h.span()), (3, Some((0.0, 399.0))));
        assert!(h.average(Metric::CpuLoad, 10.0).is_some());
    }
    #[test]
    fn slow_ticks_are_not_gaps() {
        let mut h = History::default();
        for i in 0..50 {
            h.push(f64::from(i) * 1.07, row(Some(5.0)));
        }
        assert!(h.series(Metric::CpuLoad, 40.0, 40).iter().all(Option::is_some));
        // nobody was looking, on battery
        for i in 0..800 {
            h.push(60.0 + f64::from(i) * 5.03, row(Some(5.0)));
        }
        for (seconds, points) in [(60.0, 20), (300.0, 100), (900.0, 150), (3600.0, 150)] {
            assert!(h.series(Metric::CpuLoad, seconds, points)[1..].iter().all(Option::is_some), "{seconds}");
        }
    }
    #[test]
    fn unread_is_not_zero_and_old_samples_leave() {
        let mut h = History::default();
        h.push(0.0, row(None));
        assert_eq!(h.last(Metric::GpuTemp), None);
        assert!(stats(&h.series(Metric::GpuTemp, 60.0, 5)).is_none());
        h.push(4000.0, row(Some(1.0)));
        assert_eq!(h.rows.len(), 1);
    }
    #[test]
    fn speeds_are_kept_by_drive() {
        let d = |number, read| Drive { number, read, write: Some(1.0), ..Default::default() };
        let mut h = History::default();
        h.push_drives(0.0, &[d(0, None), d(1, Some(5.0))]);
        h.push_drives(80.0, &[d(0, Some(2.0)), d(1, Some(6.0))]);
        assert_eq!(h.drive(0)[0], [(0.0, None), (80.0, Some(2.0))]);
        h.push_drives(100.0, &[d(1, Some(7.0))]);
        assert_eq!((h.drive(0), h.drive(1)), ([vec![], vec![]], [vec![(80.0, Some(6.0)), (100.0, Some(7.0))], vec![(80.0, Some(1.0)), (100.0, Some(1.0))]]));
    }
}
