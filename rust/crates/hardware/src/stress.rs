//! Processor stress test: every thread repeats the same calculation and checks the answer. A wrong answer means the
//! processor (or its overclock or voltage) is not stable. The work done per second doubles as a benchmark.
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Ends the test when neither the processor (only Intel does) nor its family tells the limit.
const TOO_HOT: f32 = 95.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum End {
    Finished,
    Stopped,
    Hot,
    Wrong,
}
#[derive(Default)]
struct Shared {
    stop: AtomicBool,
    rounds: AtomicU64,
    wrong: AtomicU64,
    why: AtomicU8,
}
pub struct Test {
    shared: Arc<Shared>,
    threads: Vec<std::thread::JoinHandle<()>>,
    started: Instant,
    pub length: Duration,
    ended: Option<Duration>,
    pub hottest: Option<f32>,
    pub slowest: Option<f32>,
}

static CURRENT: Mutex<Option<Test>> = Mutex::new(None);
/// The test that is running or ended last. The sensor thread watches it, whatever page is open.
pub fn current<T>(f: impl FnOnce(&mut Option<Test>) -> T) -> T {
    f(&mut CURRENT.lock().unwrap_or_else(|e| e.into_inner()))
}
/// A Ryzen works at its limit under full load, as AMD made it to: only over it something is wrong.
fn known(cpu: &str) -> f32 {
    crate::know::hottest(cpu).filter(|_| cpu.contains("Ryzen")).map_or(TOO_HOT, |t| t + 2.0)
}
/// Temperature that ends the test, and whether it is the limit that this very processor tells.
pub fn stop_at(limit: Option<f32>, cpu: &str) -> (f32, bool) {
    // asked on every frame, and a PC has one processor
    static KNOWN: OnceLock<f32> = OnceLock::new();
    (limit.unwrap_or_else(|| if cpu.is_empty() { TOO_HOT } else { *KNOWN.get_or_init(|| known(cpu)) }), limit.is_some())
}

/// Integers and floating point, long enough to keep the units busy and short enough to stop at once (a few ms).
fn round(seed: u64) -> u64 {
    let (mut x, mut f, mut g) = (seed | 1, 1.000_000_1f64, 0.5f64);
    for i in 0..400_000u64 {
        x = x.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(i).rotate_left(17);
        f = (f * 1.000_000_7).mul_add(0.999_999_2, 1e-9);
        g = (g + f / (1.0 + g)).sqrt();
    }
    x ^ f.to_bits() ^ g.to_bits()
}

impl Test {
    pub fn start(length: Duration, threads: usize) -> Self {
        let shared = Arc::new(Shared::default());
        let started = Instant::now();
        let threads = (0..threads.max(1)).map(|n| {
            let s = shared.clone();
            std::thread::spawn(move || {
                use windows::Win32::System::Threading::*;
                // the rest of the PC, this window included, still answers
                unsafe {
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                }
                let seed = std::hint::black_box(n as u64);
                let right = round(seed);
                while !s.stop.load(Relaxed) && started.elapsed() < length {
                    if round(std::hint::black_box(seed)) != right {
                        s.wrong.fetch_add(1, Relaxed);
                        s.stop.store(true, Relaxed);
                    }
                    s.rounds.fetch_add(1, Relaxed);
                }
            })
        }).collect();
        Self { shared, threads, started, length, ended: None, hottest: None, slowest: None }
    }
    pub fn stop(&self) {
        self.shared.why.store(1, Relaxed);
        self.shared.stop.store(true, Relaxed);
    }
    pub fn running(&mut self) -> bool {
        if self.ended.is_none() && self.threads.iter().all(|t| t.is_finished()) {
            self.ended = Some(self.started.elapsed());
        }
        self.ended.is_none()
    }
    /// The readings of this second; stops when it is too hot.
    pub fn watch(&mut self, temp: Option<f32>, clock: Option<f32>, stop: f32) {
        // the first seconds still show the idle clock
        if !self.running() || self.started.elapsed() < Duration::from_secs(3) {
            return;
        }
        self.hottest = [self.hottest, temp].into_iter().flatten().reduce(f32::max);
        self.slowest = [self.slowest, clock].into_iter().flatten().reduce(f32::min);
        if temp.is_some_and(|t| t >= stop) {
            self.shared.why.store(2, Relaxed);
            self.shared.stop.store(true, Relaxed);
        }
    }
    pub fn end(&self) -> End {
        match self.shared.why.load(Relaxed) {
            _ if self.shared.wrong.load(Relaxed) > 0 => End::Wrong,
            1 => End::Stopped,
            2 => End::Hot,
            _ => End::Finished,
        }
    }
    pub fn elapsed(&self) -> Duration {
        self.ended.unwrap_or_else(|| self.started.elapsed())
    }
    /// Rounds per second, all threads together.
    pub fn score(&self) -> f64 {
        self.shared.rounds.load(Relaxed) as f64 / self.elapsed().as_secs_f64().max(0.001)
    }
}
impl Drop for Test {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn finish(t: &mut Test) {
        while t.running() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn ends_by_time_by_hand_and_by_heat() {
        assert_eq!(round(3), round(3));
        assert_ne!(round(3), round(5));
        let mut t = Test::start(Duration::from_secs(2), 2); // a busy PC takes long to give these threads a turn
        finish(&mut t);
        assert!(t.end() == End::Finished && t.score() > 0.0);
        let mut t = Test::start(Duration::from_secs(60), 1);
        t.stop();
        finish(&mut t);
        assert!(t.end() == End::Stopped && t.elapsed() < Duration::from_secs(5));
        let mut t = Test::start(Duration::from_secs(60), 1);
        t.started -= Duration::from_secs(4);
        t.watch(Some(96.0), Some(4000.0), stop_at(Some(100.0), "").0);
        assert!(!t.shared.stop.load(Relaxed), "this processor goes up to 100");
        t.watch(Some(96.0), Some(3500.0), stop_at(None, "").0);
        finish(&mut t);
        assert_eq!((t.end(), t.hottest, t.slowest), (End::Hot, Some(96.0), Some(3500.0)));
    }
    #[test]
    fn a_ryzen_may_work_at_its_own_limit() {
        for (cpu, stop) in [
            ("AMD Ryzen 7 7700X 8-Core Processor", 97.0),
            ("AMD Ryzen 7 7800X3D 8-Core Processor", 91.0),
            ("AMD Ryzen 7 5700 8-Core Processor", 97.0),
            ("AMD Ryzen 7 7745HX with Radeon Graphics", TOO_HOT),
            ("13th Gen Intel(R) Core(TM) i7-13700K", TOO_HOT),
            ("AMD FX(tm)-8350 Eight-Core Processor", TOO_HOT),
        ] {
            assert_eq!(known(cpu), stop, "{cpu}");
        }
    }
}
