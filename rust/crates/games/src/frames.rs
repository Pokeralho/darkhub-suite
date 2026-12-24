//! Frame times of a game, from the lines Intel's PresentMon writes.
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Without a new frame for this long the numbers are old news: the game is minimized, loading or closed.
const STALE: Duration = Duration::from_secs(2);

/// Fields of a line; quotes only surround names with commas.
fn fields(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (vec![], String::new(), false);
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    out.push(cur);
    out
}

#[derive(Debug, Default, Clone)]
pub struct Frame {
    pub pid: u32,
    pub mode: String,
    pub ms: f64,
    pub gpu: Option<f64>,
    pub latency: Option<f64>,
    pub render: Option<f64>,
}
/// The first line names the columns.
#[derive(Default)]
pub struct Csv(HashMap<String, usize>);
impl Csv {
    pub fn line(&mut self, raw: &str) -> Option<Frame> {
        let f = fields(raw.trim_end());
        if self.0.is_empty() {
            if f[0] == "Application" {
                self.0 = f.into_iter().enumerate().map(|(i, n)| (n, i)).collect();
            }
            return None;
        }
        let num = |k: &str| f.get(*self.0.get(k)?)?.trim().parse::<f64>().ok().filter(|v| v.is_finite());
        Some(Frame {
            pid: num("ProcessID")? as u32,
            mode: self.0.get("PresentMode").and_then(|i| f.get(*i)).cloned().unwrap_or_default(),
            ms: num("MsBetweenPresents").filter(|v| *v > 0.0 && *v <= 5000.0)?,
            gpu: num("MsGPUBusy"),
            // only from a click or key to the screen: the time until a frame shows is another, smaller number
            latency: num("MsAllInputToPhotonLatency").filter(|v| *v > 0.0),
            render: num("MsRenderPresentLatency").filter(|v| *v >= 0.0),
        })
    }
}

fn mean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}
/// FPS of the mean of the slowest `p` % of the frames: the same definition as DarkPacer and the graphics card test.
fn low(sorted: &[f64], p: f64) -> f64 {
    let k = ((sorted.len() as f64 * p / 100.0) as usize).max(1);
    1000.0 * k as f64 / sorted[sorted.len() - k..].iter().sum::<f64>()
}

#[derive(Debug, Clone, Default)]
pub struct Stats {
    pub fps: f64,
    pub ms: f64,
    pub low1: f64,
    pub low01: f64,
    pub max: f64,
    pub gpu: Option<f64>,
    pub latency: Option<f64>,
    pub render: Option<f64>,
    pub mode: String,
}
/// The last frames: FPS of the last second, lows of everything kept.
#[derive(Default)]
pub struct Window {
    ms: Vec<f64>,
    gpu: Vec<f64>,
    latency: Vec<f64>,
    render: Vec<f64>,
    mode: String,
    last: Option<Instant>,
}
const KEEP: usize = 3000;
impl Window {
    pub fn push(&mut self, f: &Frame) {
        let add = |v: &mut Vec<f64>, x: Option<f64>| {
            v.extend(x);
            // in blocks, so a frame does not move the whole list
            if v.len() > KEEP + 500 {
                v.drain(..v.len() - KEEP);
            }
        };
        self.last = Some(Instant::now());
        add(&mut self.ms, Some(f.ms));
        add(&mut self.gpu, f.gpu);
        add(&mut self.latency, f.latency);
        add(&mut self.render, f.render);
        if !f.mode.is_empty() && self.mode != f.mode {
            self.mode = f.mode.clone();
        }
    }
    fn fresh(&self) -> bool {
        self.last.is_some_and(|l| l.elapsed() < STALE)
    }
    pub fn graph(&self) -> Vec<f32> {
        if !self.fresh() {
            return vec![];
        }
        self.ms[self.ms.len().saturating_sub(240)..].iter().map(|x| *x as f32).collect()
    }
    pub fn stats(&self) -> Option<Stats> {
        let (mut sum, mut n) = (0.0, 0);
        for x in self.ms.iter().rev() {
            if sum >= 1000.0 {
                break;
            }
            sum += x;
            n += 1;
        }
        if n == 0 || !self.fresh() {
            return None;
        }
        let mut s = self.ms.clone();
        s.sort_by(f64::total_cmp);
        let last = |v: &[f64]| mean(&v[v.len().saturating_sub(n)..]);
        Some(Stats {
            fps: n as f64 * 1000.0 / sum,
            ms: sum / n as f64,
            low1: low(&s, 1.0),
            low01: low(&s, 0.1),
            max: s[s.len() - 1],
            gpu: last(&self.gpu),
            latency: last(&self.latency),
            render: last(&self.render),
            mode: self.mode.replace('_', " "),
        })
    }
}

const BUCKETS: usize = 2501; // 0 to 250 ms in steps of 0.1
/// The whole session in constant memory. A stutter is a frame over twice the recent average and at least 8 ms longer.
#[derive(Clone)]
pub struct Session {
    pub frames: u64,
    pub total: f64,
    squares: f64,
    pub worst: f64,
    hist: Vec<u32>,
    /// Time of the frames past the last bucket.
    over: f64,
    pub stutters: u32,
    ema: f64,
    second: (f64, u32),
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Render latency: smallest, sum, largest, count.
    render: (f64, f64, f64, u64),
}
impl Default for Session {
    fn default() -> Self {
        Self { frames: 0, total: 0.0, squares: 0.0, worst: 0.0, hist: vec![0; BUCKETS], over: 0.0, stutters: 0, ema: 0.0, second: (0.0, 0), min: None, max: None, render: (f64::MAX, 0.0, 0.0, 0) }
    }
}
impl Session {
    pub fn push(&mut self, f: &Frame) {
        let ms = f.ms;
        self.frames += 1;
        self.total += ms;
        self.squares += ms * ms;
        self.worst = self.worst.max(ms);
        let at = ((ms * 10.0).round() as usize).min(BUCKETS - 1);
        self.hist[at] += 1;
        if at == BUCKETS - 1 {
            self.over += ms;
        }
        if self.ema > 0.0 && ms > self.ema * 2.0 && ms - self.ema >= 8.0 {
            self.stutters += 1;
        }
        self.ema = if self.ema > 0.0 { self.ema * 0.95 + ms * 0.05 } else { ms };
        self.second = (self.second.0 + ms, self.second.1 + 1);
        if self.second.0 >= 1000.0 {
            let fps = self.second.1 as f64 * 1000.0 / self.second.0;
            self.min = Some(self.min.map_or(fps, |x| x.min(fps)));
            self.max = Some(self.max.map_or(fps, |x| x.max(fps)));
            self.second = (0.0, 0);
        }
        if let Some(r) = f.render {
            self.render = (self.render.0.min(r), self.render.1 + r, self.render.2.max(r), self.render.3 + 1);
        }
    }
    pub fn seconds(&self) -> f64 {
        self.total / 1000.0
    }
    pub fn fps(&self) -> Option<f64> {
        (self.frames > 0).then(|| self.frames as f64 * 1000.0 / self.total)
    }
    /// FPS of the mean of the slowest `p` % of the frames.
    pub fn low(&self, p: f64) -> Option<f64> {
        if self.frames == 0 {
            return None;
        }
        let k = ((self.frames as f64 * p / 100.0) as u64).max(1);
        let (mut left, mut sum) = (k, 0.0);
        for (i, n) in self.hist.iter().enumerate().rev().filter(|x| *x.1 > 0) {
            let take = left.min(u64::from(*n));
            let ms = if i == BUCKETS - 1 { self.over / f64::from(*n) } else { (i as f64 * 0.1).max(0.1) };
            sum += ms * take as f64;
            left -= take;
            if left == 0 {
                break;
            }
        }
        Some(1000.0 * k as f64 / sum)
    }
    pub fn deviation(&self) -> Option<f64> {
        let n = self.frames as f64;
        (n > 0.0).then(|| (self.squares / n - (self.total / n).powi(2)).max(0.0).sqrt())
    }
    /// Render latency: smallest, average, largest.
    pub fn render(&self) -> Option<(f64, f64, f64)> {
        let r = self.render;
        (r.3 > 0).then(|| (r.0, r.1 / r.3 as f64, r.2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn f(ms: f64) -> Frame {
        Frame { ms, ..Default::default() }
    }
    #[test]
    fn lines_of_presentmon() {
        let mut c = Csv::default();
        assert!(c.line("warning: something").is_none());
        assert!(c.line("Application,ProcessID,PresentMode,MsBetweenPresents,MsGPUBusy,MsUntilDisplayed,MsAllInputToPhotonLatency\r").is_none());
        let x = c.line("\"a, b.exe\",42,Hardware: Independent Flip,6.94,6.1,9.9,18.5\r").unwrap();
        assert_eq!((x.pid, x.ms, x.gpu, x.latency, x.render), (42, 6.94, Some(6.1), Some(18.5), None));
        assert_eq!(c.line("a.exe,42,x,7,1,9.9,NA").unwrap().latency, None);
        assert!(c.line("a.exe,42,x,NA,1,1").is_none());
        assert!(c.line("a.exe").is_none());
    }
    #[test]
    fn window_and_session() {
        let (mut w, mut s) = (Window::default(), Session::default());
        assert!(w.stats().is_none() && s.low(1.0).is_none());
        for i in 0..1000 {
            let x = f(if i % 100 == 99 { 50.0 } else { 10.0 });
            w.push(&x);
            s.push(&x);
        }
        let t = w.stats().unwrap();
        assert!((t.fps - 96.15).abs() < 2.0, "{}", t.fps);
        assert_eq!((t.low1.round(), t.low01.round(), t.max), (20.0, 20.0, 50.0));
        assert_eq!((s.frames, s.stutters, s.low(0.1).unwrap().round(), s.low(2.0).unwrap().round()), (1000, 10, 20.0, 33.0));
        w.last = Instant::now().checked_sub(STALE);
        assert!(w.stats().is_none() && w.graph().is_empty(), "old frames are not shown as if they were now");
        assert!((s.fps().unwrap() - 96.15).abs() < 0.1 && s.deviation().unwrap() > 3.9 && s.min.is_some());
        for _ in 0..9000 {
            w.push(&f(5.0));
        }
        assert!(w.ms.len() <= KEEP + 500 && w.graph().len() == 240);
    }
}
