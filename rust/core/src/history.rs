//! Sensor history: fixed-size ring of samples, read as min/avg/max buckets so a short spike is never averaged away.
use std::collections::VecDeque;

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
}

const KEEP_SECONDS: f64 = 3600.0;

impl History {
    pub fn push(&mut self, at: f64, row: Row) {
        self.rows.push_back((at, row));
        while self.rows.front().is_some_and(|(t, _)| *t < at - KEEP_SECONDS) {
            self.rows.pop_front();
        }
    }
    pub fn last(&self, m: Metric) -> Option<f32> {
        self.rows.back()?.1[m as usize]
    }
    /// One entry per time bucket, oldest first; a bucket without samples is a gap (`None`).
    pub fn series(&self, m: Metric, seconds: f64, points: usize) -> Vec<Option<Bucket>> {
        let mut out: Vec<Option<(f32, f32, f32, u32)>> = vec![None; points];
        let Some((now, _)) = self.rows.back() else { return vec![None; points] };
        let (from, step) = (now - seconds, seconds / points as f64);
        for (at, row) in self.rows.iter().rev().take_while(|(t, _)| *t >= from) {
            let Some(v) = row[m as usize] else { continue };
            let i = (((at - from) / step) as usize).min(points - 1);
            let b = out[i].get_or_insert((v, 0.0, v, 0));
            *b = (b.0.min(v), b.1 + v, b.2.max(v), b.3 + 1);
        }
        let mut s: Vec<Option<Bucket>> = out.into_iter().map(|b| b.map(|(min, sum, max, n)| Bucket { min, avg: sum / n as f32, max })).collect();
        // samples come a little over a second apart, so a narrow bucket can be empty with nothing missing: join its neighbours
        let reach = (3.0 / step) as usize;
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
        assert!(s[5].is_none());
        assert!(s[0].is_some() && s[9].is_some());
    }
    #[test]
    fn slow_ticks_are_not_gaps() {
        let mut h = History::default();
        for i in 0..50 {
            h.push(f64::from(i) * 1.07, row(Some(5.0)));
        }
        assert!(h.series(Metric::CpuLoad, 40.0, 40).iter().all(Option::is_some));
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
}
