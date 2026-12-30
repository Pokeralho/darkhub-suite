//! Frame times of a game, from the lines Intel's PresentMon writes.
use std::collections::HashMap;
use std::sync::LazyLock;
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

/// Milliseconds since DarkHub opened: the clock the frames are compared with.
pub fn real() -> f64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_secs_f64() * 1000.0
}
/// Recent average of the frame times. A stutter is a frame over twice of it and at least 8 ms longer.
#[derive(Clone, Default, Debug)]
struct Pace(f64);
impl Pace {
    fn stutter(&mut self, ms: f64) -> bool {
        let felt = self.0 > 0.0 && ms > self.0 * 2.0 && ms - self.0 >= 8.0;
        self.0 = if self.0 > 0.0 { self.0 * 0.95 + ms * 0.05 } else { ms };
        felt
    }
}

/// The last seconds, for a graph that glides. Its time is the sum of the frame times: the game's own clock.
#[derive(Clone, Default, Debug)]
pub struct Trace {
    /// When each frame ended (ms), how long it took, and whether it was a stutter.
    pub frames: Vec<(f64, f32, bool)>,
    /// The game's clock minus ours, when the frames came the soonest.
    base: f64,
    /// Frames come in groups. This far behind, the graph never waits for one.
    gap: f64,
}
impl Trace {
    pub fn last(&self) -> f64 {
        self.frames.last().map_or(0.0, |f| f.0)
    }
    /// The frames of the last `span` ms up to `edge`.
    pub fn within(&self, edge: f64, span: f64) -> impl Iterator<Item = &(f64, f32, bool)> {
        self.frames.iter().filter(move |f| f.0 > edge - span && f.0 <= edge)
    }
    /// The slowest frame of each slice of time as (0 to 1 from left to right, ms), so a spike is never lost between two
    /// points. The slices are fixed on the game's clock: the line glides, it does not tremble.
    pub fn slices(&self, edge: f64, span: f64, n: usize) -> Vec<(f32, f32)> {
        let step = span / n.max(1) as f64;
        let mut out: Vec<(i64, f32)> = vec![];
        for (t, ms, _) in self.within(edge + step, span + step * 3.0) {
            let i = (t / step).floor() as i64;
            match out.last_mut().filter(|l| l.0 == i) {
                Some(l) => l.1 = l.1.max(*ms),
                None => out.push((i, *ms)),
            }
        }
        out.into_iter().map(|(i, ms)| ((1.0 - (edge - (i as f64 + 0.5) * step) / span) as f32, ms)).collect()
    }
}
/// The right end of a graph that moves: it follows our clock, whatever way the frames come.
#[derive(Clone, Copy, Default, Debug)]
pub struct Edge(Option<(f64, f64)>);
impl Edge {
    pub fn at(&mut self, real: f64, t: &Trace) -> f64 {
        let goal = t.base - t.gap;
        let off = match self.0 {
            Some((off, last)) if (goal - off).abs() < 1000.0 => off + (goal - off) * ((real - last) / 350.0).clamp(0.0, 1.0),
            _ => goal,
        };
        self.0 = Some((off, real));
        real + off
    }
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
    /// One for each frame, also when it said nothing: else the average of "now" would take in values of minutes ago.
    gpu: Vec<Option<f64>>,
    latency: Vec<Option<f64>>,
    render: Vec<Option<f64>>,
    mode: String,
    last: Option<Instant>,
    pace: Pace,
    trace: Trace,
    /// Of the groups of the last seconds: when it came, the game's clock minus ours, and the clock before it.
    came: Vec<(f64, f64, f64)>,
}
const KEEP: usize = 3000;
/// Only the frames that answer to a click or a key have a latency: its average covers more than the last second.
const CLICKS: f64 = 5000.0;
/// A graph shows 4 seconds; a page may stop it for a moment to look at it.
const TRACE: f64 = 8000.0;
impl Window {
    /// The frames that came together, at `real` of our clock.
    pub fn add(&mut self, real: f64, frames: &[Frame]) {
        if frames.is_empty() {
            return;
        }
        let before = self.trace.last();
        frames.iter().for_each(|f| self.push(f));
        self.came.retain(|c| real - c.0 < 2000.0);
        self.came.push((real, self.trace.last() - real, before));
        self.trace.base = self.came.iter().map(|c| c.1).fold(f64::MIN, f64::max);
        let late = |c: &(f64, f64, f64)| c.0 + self.trace.base - c.2;
        self.trace.gap = self.came.iter().skip(1).map(late).fold(100.0, f64::max).min(800.0);
    }
    fn push(&mut self, f: &Frame) {
        fn add<T>(v: &mut Vec<T>, x: T) {
            v.push(x);
            // in blocks, so a frame does not move the whole list
            if v.len() > KEEP + 500 {
                v.drain(..v.len() - KEEP);
            }
        }
        self.last = Some(Instant::now());
        add(&mut self.ms, f.ms);
        add(&mut self.gpu, f.gpu);
        add(&mut self.latency, f.latency);
        add(&mut self.render, f.render);
        if !f.mode.is_empty() && self.mode != f.mode {
            self.mode = f.mode.clone();
        }
        let (at, felt) = (self.trace.last() + f.ms, self.pace.stutter(f.ms));
        self.trace.frames.push((at, f.ms as f32, felt));
        let old = self.trace.frames.partition_point(|x| x.0 < at - TRACE);
        if old > 500 {
            self.trace.frames.drain(..old);
        }
    }
    fn fresh(&self) -> bool {
        self.last.is_some_and(|l| l.elapsed() < STALE)
    }
    pub fn trace(&self) -> Trace {
        if self.fresh() { self.trace.clone() } else { Trace::default() }
    }
    /// The newest frames that fill `span` ms: their time and how many they are.
    fn newest(&self, span: f64) -> (f64, usize) {
        let (mut sum, mut n) = (0.0, 0);
        for x in self.ms.iter().rev() {
            if sum >= span {
                break;
            }
            sum += x;
            n += 1;
        }
        (sum, n)
    }
    pub fn stats(&self) -> Option<Stats> {
        let (sum, n) = self.newest(1000.0);
        if n == 0 || !self.fresh() {
            return None;
        }
        let mut s = self.ms.clone();
        s.sort_by(f64::total_cmp);
        let last = |v: &[Option<f64>], n: usize| mean(&v[v.len().saturating_sub(n)..].iter().flatten().copied().collect::<Vec<_>>());
        Some(Stats {
            fps: n as f64 * 1000.0 / sum,
            ms: sum / n as f64,
            low1: low(&s, 1.0),
            low01: low(&s, 0.1),
            max: s[s.len() - 1],
            gpu: last(&self.gpu, n),
            latency: last(&self.latency, self.newest(CLICKS).1),
            render: last(&self.render, n),
            mode: self.mode.replace('_', " "),
        })
    }
}

const BUCKETS: usize = 2501; // 0 to 250 ms in steps of 0.1
/// Points of the drawing of a session; past them each one covers twice the time.
const LINE: usize = 120;
/// The whole session in constant memory.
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
    pace: Pace,
    second: (f64, u32),
    /// FPS along the session, each point `stretch` seconds long.
    pub line: Vec<f32>,
    stretch: u32,
    part: (f32, u32),
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// Render latency: smallest, sum, largest, count.
    render: (f64, f64, f64, u64),
}
impl Default for Session {
    fn default() -> Self {
        Self { frames: 0, total: 0.0, squares: 0.0, worst: 0.0, hist: vec![0; BUCKETS], over: 0.0, stutters: 0, pace: Pace::default(), second: (0.0, 0), line: vec![], stretch: 1, part: (0.0, 0), min: None, max: None, render: (f64::MAX, 0.0, 0.0, 0) }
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
        self.stutters += u32::from(self.pace.stutter(ms));
        self.second = (self.second.0 + ms, self.second.1 + 1);
        if self.second.0 >= 1000.0 {
            let fps = self.second.1 as f64 * 1000.0 / self.second.0;
            self.min = Some(self.min.map_or(fps, |x| x.min(fps)));
            self.max = Some(self.max.map_or(fps, |x| x.max(fps)));
            self.second = (0.0, 0);
            self.draw(fps as f32);
        }
        if let Some(r) = f.render {
            self.render = (self.render.0.min(r), self.render.1 + r, self.render.2.max(r), self.render.3 + 1);
        }
    }
    fn draw(&mut self, fps: f32) {
        self.part = (self.part.0 + fps, self.part.1 + 1);
        if self.part.1 < self.stretch {
            return;
        }
        self.line.push(self.part.0 / self.part.1 as f32);
        self.part = (0.0, 0);
        if self.line.len() >= LINE * 2 {
            self.line = self.line.chunks(2).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
            self.stretch *= 2;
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
            w.add(f64::from(i), std::slice::from_ref(&x));
            s.push(&x);
        }
        let t = w.stats().unwrap();
        assert!((t.fps - 96.15).abs() < 2.0, "{}", t.fps);
        assert_eq!((t.low1.round(), t.low01.round(), t.max), (20.0, 20.0, 50.0));
        assert_eq!((s.frames, s.stutters, s.low(0.1).unwrap().round(), s.low(2.0).unwrap().round()), (1000, 10, 20.0, 33.0));
        w.last = Instant::now().checked_sub(STALE);
        assert!(w.stats().is_none() && w.trace().frames.is_empty(), "old frames are not shown as if they were now");
        assert!((s.fps().unwrap() - 96.15).abs() < 0.1 && s.deviation().unwrap() > 3.9 && s.min.is_some());
        w.add(0.0, &vec![f(5.0); 9000]);
        assert!(w.ms.len() <= KEEP + 500 && w.trace().frames.len() <= (TRACE / 5.0) as usize + 502);
        // hours of play are drawn with the same number of points
        assert_eq!(s.line.len(), 10);
        for _ in 0..3 * 3600 * 10 {
            s.push(&f(100.0));
        }
        assert!((LINE..LINE * 2).contains(&s.line.len()) && s.line.iter().skip(1).all(|v| (*v - 10.0).abs() < 0.2), "{:?}", s.line);
    }
    /// A click of a minute ago is not the latency of now, and a card that stopped answering has no number.
    #[test]
    fn a_value_of_before_is_not_the_one_of_now() {
        let mut w = Window::default();
        let click = Frame { ms: 10.0, gpu: Some(9.0), render: Some(20.0), latency: Some(80.0), ..Default::default() };
        w.add(0.0, &[click.clone(), Frame { latency: Some(40.0), ..click.clone() }]);
        let t = w.stats().unwrap();
        assert_eq!((t.gpu, t.render, t.latency), (Some(9.0), Some(20.0), Some(60.0)));
        w.add(1.0, &vec![f(10.0); 200]);
        let t = w.stats().unwrap();
        assert_eq!((t.gpu, t.render, t.latency), (None, None, Some(60.0)), "two seconds later the click still counts");
        w.add(2.0, &vec![f(10.0); 500]);
        assert_eq!(w.stats().unwrap().latency, None);
        w.add(3.0, &[Frame { latency: Some(30.0), ..click }]);
        assert_eq!(w.stats().unwrap().latency, Some(30.0), "nor does it mix with the next one");
    }
    /// Frames come in uneven groups; the graph glides at the pace of the clock and never runs out of them.
    #[test]
    fn a_graph_glides() {
        for fps in [30.0, 60.0, 240.0, 900.0] {
            let (mut w, mut e, ms) = (Window::default(), Edge::default(), 1000.0 / fps);
            let (mut made, mut last, mut late) = (0.0, None::<f64>, 0);
            for tick in 0..900 {
                let real = f64::from(tick) * 16.0;
                // every quarter of a second, with what left the game up to 0 to 90 ms before
                if tick % 16 == 0 {
                    let until = real - f64::from(tick / 16 * 37 % 90);
                    let n = ((until - made) / ms).max(0.0) as usize;
                    made += n as f64 * ms;
                    w.add(real, &vec![f(ms); n]);
                }
                let t = w.trace();
                if t.frames.is_empty() {
                    continue;
                }
                let at = e.at(real, &t);
                if tick > 300 {
                    let step = at - last.unwrap();
                    assert!((8.0..26.0).contains(&step), "{fps}: it moved {step} ms in 16");
                    late += u32::from(at > t.last() + ms);
                    let s = t.slices(at, 4000.0, 100);
                    assert!((95..=104).contains(&s.len()) && s.windows(2).all(|p| p[0].0 < p[1].0) && s.last().unwrap().0 > 0.98, "{fps}: {} {:?}", s.len(), s.last());
                }
                last = Some(at);
            }
            assert_eq!(late, 0, "{fps}: the end of the graph was empty");
        }
    }
    #[test]
    fn a_spike_is_drawn_and_marked() {
        let mut w = Window::default();
        let all: Vec<Frame> = (0..2000).map(|i| f(if i == 1700 { 60.0 } else { 4.0 })).collect();
        w.add(0.0, &all);
        let t = w.trace();
        let s = t.slices(t.last(), 4000.0, 50);
        assert_eq!(s.iter().filter(|p| p.1 == 60.0).count(), 1);
        assert_eq!(t.within(t.last(), 4000.0).filter(|x| x.2).count(), 1);
        assert_eq!(t.within(t.last(), 500.0).filter(|x| x.2).count(), 0);
    }
}
