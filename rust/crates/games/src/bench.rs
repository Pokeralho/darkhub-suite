//! Before/after benchmark: a change only counts when it is larger than the variation both runs showed.
use crate::fsx::{self, Res, fail};
use crate::say::{Say, fill, settle};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, motion, nav, settings};
use eframe::egui::{self, Align2, Color32, RichText, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

/// Bumped when a measurement changes. 1 and 2 belong to the Electron edition: their numbers are not comparable.
/// The quick one is one more since its file is smaller.
const SUITE: u32 = 3;
/// Name, text, unit, higher is better.
const METRICS: [(&str, &str, &str, bool); 8] = [
    ("cpuSingle", "bench.m.cpuSingle", "Mops/s", true),
    ("cpuMulti", "bench.m.cpuMulti", "Mops/s", true),
    ("memBandwidth", "bench.m.memBandwidth", "GB/s", true),
    ("memLatency", "bench.m.memLatency", "ns", false),
    ("timerJitterAvg", "bench.m.timerAvg", "µs", false),
    ("timerJitterP99", "bench.m.timerP99", "µs", false),
    ("diskSeqWrite", "bench.m.diskSeq", "MB/s", true),
    ("disk4kSyncWrite", "bench.m.disk4k", "IOPS", true),
];

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Metric {
    pub median: f64,
    pub noise: f64,
    pub samples: Vec<f64>,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Context {
    pub power_plan: Option<String>,
    pub on_battery: Option<bool>,
    pub cpu: Option<String>,
    pub threads: Option<usize>,
    pub ram_gb: Option<u64>,
    pub os_build: Option<String>,
    pub background_cpu: Option<f64>,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Run {
    pub id: String,
    pub suite: Option<u32>,
    pub at: i64,
    pub ms: f64,
    pub label: String,
    pub quick: bool,
    pub context: Context,
    pub metrics: BTreeMap<String, Metric>,
}

pub fn median(v: &[f64]) -> f64 {
    let mut s: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    s.sort_by(f64::total_cmp);
    match s.len() {
        0 => 0.0,
        n if n % 2 == 1 => s[n / 2],
        n => (s[n / 2 - 1] + s[n / 2]) / 2.0,
    }
}
/// Median and natural variation: the median distance to it, scaled to a standard deviation, as a share of the median.
pub fn metric(samples: Vec<f64>) -> Metric {
    let m = median(&samples);
    let d = median(&samples.iter().map(|x| (x - m).abs()).collect::<Vec<_>>());
    Metric { median: m, noise: if m == 0.0 { 0.0 } else { d * 1.4826 / m.abs() }, samples }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verdict {
    Better,
    Worse,
    Same,
}
/// Change (0.05 = 5 %), the smallest change that counts, and what it means.
pub fn compare(a: &Metric, b: &Metric, higher: bool) -> Option<(f64, f64, Verdict)> {
    if a.median <= 0.0 || a.samples.is_empty() || b.samples.is_empty() {
        return None;
    }
    let change = (b.median - a.median) / a.median;
    let min = (2.0 * a.noise.max(b.noise)).max(0.03);
    let range = |m: &Metric| (m.samples.iter().copied().fold(f64::MAX, f64::min), m.samples.iter().copied().fold(f64::MIN, f64::max));
    let ((a0, a1), (b0, b1)) = (range(a), range(b));
    // with few samples the variation is a rough guess: the two sets must not overlap either. Three against three are apart by chance
    // one time in twenty, and there are eight measures: those must be as far from each other as they are wide
    let (gap, wide) = ((b0 - a1).max(a0 - b1), (a1 - a0).max(b1 - b0));
    let few = a.samples.len().min(b.samples.len()) < 5;
    let v = if change.abs() < min || gap <= 0.0 || few && gap < wide { Verdict::Same } else if (change > 0.0) == higher { Verdict::Better } else { Verdict::Worse };
    Some((change, min, v))
}
/// Text keys of what differs between the two runs besides the change being tested.
pub fn unfair(a: &Run, b: &Run) -> Vec<&'static str> {
    fn d<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
        a.is_some() && b.is_some() && a != b
    }
    let (x, y) = (&a.context, &b.context);
    let load = x.background_cpu.zip(y.background_cpu).is_some_and(|(a, b)| (a - b).abs() > 10.0);
    [(a.suite.unwrap_or(1) != b.suite.unwrap_or(1), "bench.ctx.suite"), (a.quick != b.quick, "bench.ctx.quick"), (d(&x.power_plan, &y.power_plan), "bench.ctx.powerPlan"), (d(&x.on_battery, &y.on_battery), "bench.ctx.battery"), (d(&x.cpu, &y.cpu), "CPU"), (d(&x.ram_gb, &y.ram_gb), "RAM"), (d(&x.os_build, &y.os_build), "bench.ctx.os"), (load, "bench.ctx.load")]
        .into_iter().filter(|x| x.0).map(|x| x.1).collect()
}

// ----------------------------------------------------------------- workloads
/// Fixed integer and floating point work, 4 operations each step.
fn kernel(steps: u64) -> f64 {
    let (mut x, mut f, mut acc) = (0x9e37_79b9u32, 1.0001f64, 0u32);
    for _ in 0..steps {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        f = f * 1.000_000_1 + (x & 1023) as f64 * 1e-9;
        acc = acc.wrapping_add(x % 977);
    }
    black_box(acc as f64 + f)
}
fn mops(steps: u64, t: Duration) -> f64 {
    steps as f64 * 4.0 / t.as_secs_f64() / 1e6
}
fn cpu(steps: u64) -> f64 {
    let t = Instant::now();
    kernel(black_box(steps));
    mops(steps, t.elapsed())
}
/// All threads at once; only the work is timed, not starting the threads.
fn cpu_all(steps: u64) -> f64 {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    let gate = Barrier::new(n + 1);
    std::thread::scope(|s| {
        let l: Vec<_> = (0..n).map(|_| s.spawn(|| {
            kernel(black_box(steps / 8));
            gate.wait();
            kernel(black_box(steps));
        })).collect();
        gate.wait();
        let t = Instant::now();
        for h in l {
            let _ = h.join();
        }
        mops(steps * n as u64, t.elapsed())
    })
}
struct Memory {
    a: Vec<u64>,
    b: Vec<u64>,
    chain: Vec<u32>,
}
fn random(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}
impl Memory {
    /// `bytes` is far above any processor cache, X3D included.
    fn new(bytes: usize) -> Self {
        // one random cycle through the whole block: every step waits for the one before (Sattolo)
        let mut chain: Vec<u32> = (0..(bytes / 4) as u32).collect();
        let mut s = 0x1234_5678_9abc_def1;
        for i in (1..chain.len()).rev() {
            chain.swap(i, (random(&mut s) % i as u64) as usize);
        }
        Self { a: vec![1; bytes / 8], b: vec![2; bytes / 8], chain }
    }
    fn bandwidth(&mut self) -> f64 {
        let t = Instant::now();
        for _ in 0..4 {
            self.b.copy_from_slice(black_box(&self.a));
            black_box(&mut self.b);
        }
        self.a.len() as f64 * 8.0 * 2.0 * 4.0 / t.elapsed().as_secs_f64() / 1e9 // read and write
    }
    fn latency(&self) -> f64 {
        const N: u32 = 4_000_000;
        let (mut p, t) = (0u32, Instant::now());
        for _ in 0..N {
            p = self.chain[p as usize];
        }
        black_box(p);
        t.elapsed().as_nanos() as f64 / N as f64
    }
}
/// How late a "wait 1 ms" wakes up, in microseconds: average and worst 1 %. The plain Windows timer is used, the one the
/// system's timer resolution decides, not the precise one Rust would pick.
fn timer(n: usize) -> (f64, f64) {
    let mut v: Vec<f64> = (0..n).map(|_| {
        let t = Instant::now();
        unsafe { windows::Win32::System::Threading::Sleep(1) };
        (t.elapsed().as_nanos() as f64 / 1000.0 - 1000.0).max(0.0)
    }).collect();
    v.sort_by(f64::total_cmp);
    (v.iter().sum::<f64>() / n as f64, v[(n * 99).div_ceil(100) - 1])
}
fn noise(bytes: usize) -> Vec<u8> {
    let mut s = 0x9e37_79b9_7f4a_7c15;
    (0..bytes / 8).flat_map(|_| random(&mut s).to_le_bytes()).collect() // drives that compress would cheat on zeros
}
fn disk_write(file: &Path, total: usize, stop: &AtomicBool) -> std::io::Result<f64> {
    let buf = noise(4 << 20);
    let mut f = std::fs::File::create(file)?;
    let t = Instant::now();
    for _ in 0..total / buf.len() {
        if stop.load(Relaxed) {
            break;
        }
        f.write_all(&buf)?;
    }
    f.sync_all()?;
    Ok(total as f64 / t.elapsed().as_secs_f64() / 1e6)
}
/// 4 KB writes, each confirmed by the drive.
fn disk_4k(file: &Path, limit: Duration, stop: &AtomicBool) -> std::io::Result<f64> {
    const SPAN: u64 = 64 << 20;
    let (buf, mut s) = (noise(4096), 7u64);
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(file)?;
    f.set_len(SPAN)?;
    let (mut n, t) = (0u32, Instant::now());
    while t.elapsed() < limit && !stop.load(Relaxed) {
        f.seek(SeekFrom::Start(random(&mut s) % (SPAN / 4096) * 4096))?;
        f.write_all(&buf)?;
        f.sync_data()?;
        n += 1;
    }
    Ok(n as f64 / t.elapsed().as_secs_f64())
}

/// How large each part is.
struct Size {
    runs: usize,
    cpu: u64,
    mem: usize,
    ticks: usize,
    disk: usize,
    sync: Duration,
}
fn size(quick: bool) -> Size {
    if quick {
        Size { runs: 5, cpu: 100_000_000, mem: 128 << 20, ticks: 300, disk: 144 << 20, sync: Duration::from_secs(1) }
    } else {
        Size { runs: 5, cpu: 300_000_000, mem: 256 << 20, ticks: 1000, disk: 1 << 30, sync: Duration::from_secs(2) }
    }
}
fn measure(z: &Size, disk: Option<&Path>, stop: &AtomicBool, step: &dyn Fn(&'static str, usize)) -> Res<(BTreeMap<String, Metric>, Option<fsx::Fail>)> {
    let mut out: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    let mut mem = Memory::new(z.mem);
    cpu(z.cpu);
    mem.bandwidth(); // clocks settle and every page exists before anything counts
    let mut go = |name: &'static str, f: &mut dyn FnMut() -> std::io::Result<Vec<(&'static str, f64)>>| -> Res<()> {
        for r in 0..z.runs {
            step(name, r + 1);
            let v = f()?;
            if stop.load(Relaxed) {
                return Err(fail("Cancelado.", "Cancelled.")); // a cut measurement is thrown away
            }
            for (k, x) in v {
                out.entry(k).or_default().push(x);
            }
        }
        Ok(())
    };
    go("cpuSingle", &mut || Ok(vec![("cpuSingle", cpu(z.cpu))]))?;
    go("cpuMulti", &mut || Ok(vec![("cpuMulti", cpu_all(z.cpu / 2))]))?;
    go("memBandwidth", &mut || Ok(vec![("memBandwidth", mem.bandwidth())]))?;
    go("memLatency", &mut || Ok(vec![("memLatency", mem.latency())]))?;
    go("timerJitterP99", &mut || {
        let (avg, p99) = timer(z.ticks);
        Ok(vec![("timerJitterAvg", avg), ("timerJitterP99", p99)])
    })?;
    let mut bad = None;
    if let Some(f) = disk {
        let r = go("diskSeqWrite", &mut || Ok(vec![("diskSeqWrite", disk_write(f, z.disk, stop)?)])).and_then(|()| go("disk4kSyncWrite", &mut || Ok(vec![("disk4kSyncWrite", disk_4k(f, z.sync, stop)?)])));
        match r {
            // a full disk does not undo what the processor and memory already measured
            Err(e) if !stop.load(Relaxed) => bad = Some(e),
            r => r?,
        }
    }
    out.retain(|_, v| v.len() == z.runs);
    Ok((out.into_iter().map(|(k, v)| (k.to_string(), metric(v))).collect(), bad))
}

/// Test files of a DarkHub that was closed in the middle.
fn sweep(dir: &Path) {
    let running = fsx::processes();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let pid = n.strip_prefix("darkhub-bench-").filter(|n| n.ends_with(".tmp")).and_then(|n| n.split('-').next()?.parse::<u32>().ok());
        if pid.is_some_and(|p| p != std::process::id() && !running.iter().any(|r| r.0 == p)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn context(cpu: String) -> Context {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::System::Threading::GetSystemTimes;
    let times = || {
        let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).ok()? };
        let n = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64;
        Some((n(i), n(k) + n(u))) // kernel time includes idle
    };
    let a = times();
    std::thread::sleep(Duration::from_secs(1));
    let busy = a.zip(times()).filter(|(a, b)| b.1 > a.1).map(|(a, b)| (100.0 * (1.0 - (b.0 - a.0) / (b.1 - a.1))).round());
    let mut p = SYSTEM_POWER_STATUS::default();
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let (p, m) = unsafe { (GetSystemPowerStatus(&mut p).ok().map(|()| p), GlobalMemoryStatusEx(&mut m).ok().map(|()| m)) };
    let nt = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok();
    let build = nt.and_then(|k| Some(format!("10.0.{}.{}", k.get_value::<String, _>("CurrentBuild").ok()?, k.get_value::<u32, _>("UBR").ok()?)));
    Context {
        power_plan: crate::launch::plan_name(),
        on_battery: p.map(|p| p.ACLineStatus == 0),
        cpu: Some(cpu).filter(|c| !c.is_empty()),
        threads: std::thread::available_parallelism().ok().map(|n| n.get()),
        ram_gb: m.map(|m| (m.ullTotalPhys as f64 / (1u64 << 30) as f64).round() as u64),
        os_build: build,
        background_cpu: busy,
    }
}

fn history() -> Vec<Run> {
    let f = settings::data_dir().join("benchmarks.json");
    if f.is_file() {
        return settings::load("benchmarks");
    }
    // first time: the runs of the Electron edition, read only
    std::fs::read(settings::electron_dir().join("benchmarks.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

type Step = Arc<Mutex<(&'static str, usize)>>;
#[derive(Default)]
pub struct Page {
    runs: Option<Vec<Run>>,
    load: Job<Vec<Run>>,
    label: String,
    quick: bool,
    no_disk: bool,
    work: Job<Res<(Run, Option<fsx::Fail>)>>,
    stop: Arc<AtomicBool>,
    step: Step,
    /// The two that are compared: "before" and "after". Empty: still to be measured.
    slots: [String; 2],
    /// What the measurement that is running is for.
    slot: usize,
    /// The one whose numbers are open in the list.
    open: String,
    delete: Option<String>,
    written: Job<Res<()>>,
    /// The list changed while it was being written.
    unwritten: bool,
    say: Say,
}

/// Where the person is in the guide: 0 measure, 1 change something and measure again, 2 compare.
fn guide(runs: &[Run], slots: &[String; 2]) -> usize {
    slots.iter().take_while(|id| runs.iter().any(|r| r.id == **id)).count()
}
/// How far a measurement is, 0..1. The parts take about the same time.
fn progress(now: (&str, usize), disk: bool, runs: usize) -> f32 {
    const PARTS: [&str; 7] = ["cpuSingle", "cpuMulti", "memBandwidth", "memLatency", "timerJitterP99", "diskSeqWrite", "disk4kSyncWrite"];
    let Some(n) = PARTS.iter().position(|p| *p == now.0) else { return 0.0 };
    (n * runs + now.1.saturating_sub(1)) as f32 / (if disk { PARTS.len() } else { 5 } * runs) as f32
}

impl dh_core::Page for Page {
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        self.work.running().then(|| (t.tx("Medindo", "Measuring").into(), P.ok))
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        self.stop.store(true, Relaxed); // the thread takes its file away when it is given the time
        // one that ended while another page was on the screen is not on the disk yet
        // nor is what was being written: the thread may not have had its time
        let mut again = self.written.running() || self.unwritten;
        let l = self.runs.as_mut()?;
        if let Some(Ok(Ok((r, _)))) = self.work.poll() {
            l.insert(0, r);
            l.truncate(100);
            again = true;
        }
        let l = std::mem::take(l);
        again.then(|| Box::new(move || drop(settings::save("benchmarks", &l))) as Box<dyn FnOnce() + Send>)
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let busy = self.work.running();
        let mut fresh = false;
        ui::head(ui, t, |ui| {
            if !busy && self.slots.iter().all(|s| !s.is_empty()) {
                fresh = ui::act(ui, "RotateCcw", t.tx("Nova comparação", "New comparison"), true).clicked();
            }
        });
        if fresh {
            self.slots = Default::default();
        }
        if self.runs.is_none() && !self.load.running() {
            self.load.start(ui.ctx(), || {
                sweep(&std::env::temp_dir());
                history()
            });
        }
        if let Some(r) = self.load.poll() {
            self.runs = Some(r.unwrap_or_default());
            self.pick();
        }
        if let Some(Err(e)) = self.written.poll().map(settle) {
            self.say.bad(t, &e);
        }
        if self.unwritten && !self.written.running() {
            self.save(ui.ctx());
        }
        if let Some(r) = self.work.poll() {
            match settle(r) {
                // also when it ended while the button was being pressed
                _ if self.stop.load(Relaxed) => {}
                Ok((r, bad)) => {
                    if let Some(e) = bad {
                        self.say.warn(format!("{} {}", t.tx("O disco não foi medido; o resto foi guardado.", "The disk was not measured; the rest was kept."), e.text(t)));
                    }
                    self.slots[self.slot] = r.id.clone();
                    let l = self.runs.get_or_insert_default();
                    l.insert(0, r);
                    l.truncate(100);
                    self.label.clear();
                    self.save(ui.ctx());
                }
                Err(e) => self.say.bad(t, &e),
            }
        }
        self.say.show(ui);
        let Some(runs) = self.runs.clone() else {
            ui::waiting(ui, t, None, 2, 200.0);
            return;
        };
        let at = guide(&runs, &self.slots);
        ui::grid(ui, 250.0, 3, |ui, n| self.part(ui, cx, &runs, n, at));
        self.options(ui, t, &runs, busy);
        let get = |id: &str| runs.iter().find(|r| r.id == id);
        if let Some((a, b)) = get(&self.slots[0]).zip(get(&self.slots[1])) {
            comparison(ui, t, a, b);
        }
        self.list(ui, t, &runs, busy);
        if let Some(id) = self.delete.clone() {
            let what = get(&id).map(|r| name(t, r)).unwrap_or_default();
            if let Some(yes) = ui::confirm(ui.ctx(), t, "bench-delete", t.t("bench.confirmDelete"), &what, t.t("bench.delete")) {
                self.delete = None;
                if yes {
                    self.runs.iter_mut().for_each(|l| l.retain(|r| r.id != id));
                    self.slots.iter_mut().filter(|s| **s == id).for_each(String::clear);
                    self.save(ui.ctx());
                }
            }
        }
    }
}

fn name(t: &I18n, r: &Run) -> String {
    let mut s = fsx::when(t, r.at);
    if !r.label.is_empty() {
        s = format!("{} · {s}", r.label);
    }
    if r.quick {
        s += &format!(" · {}", t.t("bench.quickShort"));
    }
    s
}
fn value(t: &I18n, v: f64) -> String {
    t.num(v, if v >= 100.0 { 0 } else if v >= 10.0 { 1 } else { 2 })
}

impl Page {
    /// Newest against the one before it, until the user picks others.
    fn pick(&mut self) {
        let l = self.runs.as_deref().unwrap_or_default();
        self.slots = match l {
            [b, a, ..] => [a.id.clone(), b.id.clone()],
            [a] => [a.id.clone(), String::new()],
            [] => Default::default(),
        };
    }
    /// On a thread: a slow disk must not hold the window. One at a time, so that the last list is the one that stays.
    fn save(&mut self, ctx: &egui::Context) {
        self.unwritten = self.runs.is_some();
        if self.written.running() || !self.unwritten {
            return;
        }
        self.unwritten = false;
        let l = self.runs.clone();
        self.written.start(ctx, move || Ok(settings::save("benchmarks", &l)?));
    }
    fn start(&mut self, ctx: &egui::Context, cpu: String, slot: usize) {
        self.say.clear();
        self.slot = slot;
        self.stop.store(false, Relaxed);
        *self.step.lock().unwrap_or_else(|e| e.into_inner()) = ("", 0);
        let (stop, step, c, label, quick, disk) = (self.stop.clone(), self.step.clone(), ctx.clone(), self.label.trim().to_string(), self.quick, !self.no_disk);
        self.work.start(ctx, move || {
            let _busy = dh_core::proc::Busy::new("a medição do desempenho", "the performance measurement");
            let (at, t) = (fsx::now_ms(), Instant::now());
            let context = context(cpu);
            let file = std::env::temp_dir().join(format!("darkhub-bench-{}-{at}.tmp", std::process::id()));
            let r = measure(&size(quick), disk.then_some(file.as_path()), &stop, &|n, i| {
                *step.lock().unwrap_or_else(|e| e.into_inner()) = (n, i);
                c.request_repaint_of(egui::ViewportId::ROOT);
            });
            let _ = std::fs::remove_file(&file);
            let (metrics, bad) = r?;
            Ok((Run { id: format!("b{at}"), suite: Some(SUITE + u32::from(quick)), at, ms: t.elapsed().as_millis() as f64, label, quick, context, metrics }, bad))
        });
    }

    /// One of the three steps. `at`: the one the person is in.
    fn part(&mut self, ui: &mut Ui, cx: &mut Cx, runs: &[Run], n: usize, at: usize) {
        let t = cx.t;
        let busy = self.work.running();
        let slot = [0, 2, 1][n]; // 2: the change itself
        let mine = busy && slot == self.slot;
        let now = mine || !busy && if n == 0 { at == 0 } else { at == 1 };
        let done = !mine && if n == 0 { at > 0 } else { at > 1 };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 196.0), Sense::hover());
        let tint = ui::here(ui.ctx()).tint;
        let lit = motion::on(ui.ctx(), ui.scope_id().with("now"), now, motion::SLOW);
        ui.painter().add(ui::plate(r, P.card.lerp_to_gamma(P.raised, 0.45 * lit), P.line.lerp_to_gamma(tint, 0.55 * lit)));
        ui::glow(ui, r.shrink(1.0), r.left_top() + vec2(30.0, 30.0), 210.0, tint, 0.10 * lit);
        let c = r.left_top() + vec2(33.0, 34.0);
        ui.painter().circle_filled(c, 16.0, P.bg);
        ui::crescent(ui.painter(), c, 16.0, 2.6, -2.2, tint.gamma_multiply(0.45 + 0.55 * lit));
        if done {
            ui::icon_at(ui, "Check", c, 14.0, P.ok);
        } else {
            ui.painter().text(c, Align2::CENTER_CENTER, n + 1, theme::display(14.0), if now { P.strong } else { P.soft });
        }
        let (title, line) = [
            (t.tx("Meça como está", "Measure as it is"), t.tx("Esta é a referência de \"antes\"", "This is the \"before\" reference")),
            (t.tx("Mude uma coisa só", "Change one thing"), t.tx("Um perfil, um ajuste, um driver", "A profile, a tweak, a driver")),
            (t.tx("Meça de novo", "Measure again"), t.tx("E veja se a diferença é de verdade", "And see if the difference is real")),
        ][n];
        let mut inside = ui.new_child(UiBuilder::new().max_rect(egui::Rect::from_min_max(r.min + vec2(60.0, 16.0), r.max - vec2(16.0, 14.0))));
        ui::lines(&mut inside, title, line);
        let mut inside = ui.new_child(UiBuilder::new().max_rect(egui::Rect::from_min_max(r.min + vec2(17.0, 72.0), r.max - vec2(16.0, 14.0))));
        let ui = &mut inside;
        ui.spacing_mut().item_spacing.y = 8.0;
        if n == 1 {
            for (page, icon) in [("optimizer", "Zap"), ("ultra-latency", "Flame"), ("driver", "Board")] {
                let to = nav::name(t, page);
                if ui::row(ui, page, to, false, 32.0, |ui| {
                    ui::at_right(ui, |ui| ui::icon(ui, "ChevronRight", 13.0, P.muted));
                    ui::icon(ui, icon, 16.0, tint);
                    ui::lines(ui, to, "");
                }).clicked() {
                    nav::go_to(cx, page, "");
                }
            }
            return;
        }
        if mine {
            return self.measuring(ui, t);
        }
        let run = runs.iter().find(|r| r.id == self.slots[slot]);
        if n == 2 && at == 0 {
            return drop(ui::help(ui, t.tx("Depois do passo 1", "After step 1")));
        }
        if runs.len() > slot {
            let other = self.slots[1 - slot].clone();
            let text = run.map_or_else(|| t.tx("Usar uma medição guardada", "Use a saved measurement").to_string(), |r| name(t, r));
            let wide = ui.available_width() - 8.0;
            let title = t.t(if slot == 0 { "bench.before" } else { "bench.after" });
            let r = ui::combo(("run", slot)).width(wide).truncate().selected_text(text).show_ui(ui, |ui| for r in runs.iter().filter(|r| r.id != other) {
                ui::choice(ui, &mut self.slots[slot], r.id.clone(), name(t, r));
            });
            r.response.ctx.accesskit_node_builder(r.response.id, |n| n.set_label(title));
        }
        if let Some(r) = run {
            let c = &r.context;
            let facts: Vec<String> = [c.power_plan.clone(), c.background_cpu.map(|x| format!("{} % {}", t.num(x, 0), t.tx("de CPU já em uso", "of CPU already in use")))].into_iter().flatten().collect();
            ui.add(egui::Label::new(RichText::new(facts.join(" · ")).size(12.0).color(P.muted)).truncate());
        }
        let cpu = || cx.sensors.snapshot().cpu_name.clone();
        let hit = if now && run.is_none() { ui::play(ui, t.tx("Medir", "Measure"), true) } else { ui::act(ui, "RotateCcw", t.tx("Medir outra vez", "Measure once more"), !busy) };
        if hit.clicked() {
            if let Some(a) = runs.iter().find(|r| slot == 1 && r.id == self.slots[0]) {
                self.quick = a.quick; // the same test, or there is nothing to compare
            }
            self.start(ui.ctx(), cpu(), slot);
        }
    }
    /// Nothing moves here by itself: the drawing would take from what is being measured.
    fn measuring(&self, ui: &mut Ui, t: &I18n) {
        let now = *self.step.lock().unwrap_or_else(|e| e.into_inner());
        let runs = size(self.quick).runs;
        let done = progress(now, !self.no_disk, runs);
        ui.horizontal(|ui| {
            ui::ring(ui, 92.0, Some(done), ui::here(ui.ctx()).tint, t.tx("Medindo", "Measuring"), &format!("{} %", t.num(f64::from(done * 100.0), 0)));
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.add_space(8.0);
                let (what, times) = METRICS.iter().find(|m| m.0 == now.0).map_or((t.t("bench.preparing"), String::new()), |m| (t.t(m.1), format!("{} {} {runs}", now.1, t.tx("de", "of"))));
                ui.add(egui::Label::new(RichText::new(what).font(theme::medium(13.0)).color(P.strong)).wrap());
                ui.label(RichText::new(times).size(12.0).color(P.muted));
                if ui::danger(ui, t.t("bench.cancel"), !self.stop.load(Relaxed)).clicked() {
                    self.stop.store(true, Relaxed);
                }
            });
        });
    }
    fn options(&mut self, ui: &mut Ui, t: &I18n, runs: &[Run], busy: bool) {
        ui::card(ui, |ui| ui.add_enabled_ui(!busy, |ui| ui.horizontal_wrapped(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.label).hint_text(t.t("bench.labelPh")).char_limit(80).desired_width(250.0));
            r.ctx.accesskit_node_builder(r.id, |n| n.set_label(t.tx("Nome da medição", "Name of the measurement")));
            ui.add_space(10.0);
            ui::check(ui, &mut self.quick, t.tx("Rápido (testes menores)", "Quick (smaller tests)"));
            ui.add_space(6.0);
            let mut disk = !self.no_disk;
            ui::check(ui, &mut disk, t.t("bench.disk"));
            self.no_disk = !disk;
            ui::tip(ui, t.t("bench.diskHelp"));
            ui.add_space(6.0);
            ui::icon(ui, "Lightbulb", 14.0, P.soft);
            ui.label(RichText::new(t.tx("Feche jogos e navegadores antes", "Close games and browsers first")).size(12.0).color(P.muted)).on_hover_text(t.t("bench.tip"));
        })));
        if let Some(n) = runs.first().and_then(|r| r.context.background_cpu).filter(|n| *n > 15.0) {
            ui::notice(ui, P.warn, &fill(t.t("bench.busy"), &[("n", &t.num(n, 0))]));
        }
    }
    fn list(&mut self, ui: &mut Ui, t: &I18n, runs: &[Run], busy: bool) {
        if runs.is_empty() {
            return;
        }
        ui.add_space(4.0);
        ui::section(ui, t.tx("Medições guardadas", "Saved measurements"));
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for r in runs {
                let on = self.open == r.id;
                let title = if r.label.is_empty() { fsx::when(t, r.at) } else { r.label.clone() };
                let mut line = vec![];
                if !r.label.is_empty() {
                    line.push(fsx::when(t, r.at));
                }
                line.extend(r.context.power_plan.clone());
                let times = r.metrics.values().map(|m| m.samples.len()).max().unwrap_or(0);
                line.push(fill(if r.quick { t.tx("Rápido ({n} repetições)", "Quick ({n} repetitions)") } else { t.tx("Completo ({n} repetições)", "Full ({n} repetitions)") }, &[("n", &times.to_string())]));
                let hit = ui::row(ui, &r.id, &title, on, 48.0, |ui| {
                    ui::at_right(ui, |ui| {
                        let c = ui.cursor().right_center() - vec2(8.0, 0.0);
                        ui::chevron(ui, c, if on { 1.0 } else { 0.0 }, P.soft);
                        ui.add_space(24.0);
                        ui.add_enabled_ui(!busy, |ui| if ui::icon_button(ui, "Trash2", t.t("bench.delete")).clicked() {
                            self.delete = Some(r.id.clone());
                        });
                        for (n, k) in [(1, "bench.after"), (0, "bench.before")] {
                            if self.slots[n] == r.id {
                                ui::badge(ui, t.t(k), ui::here(ui.ctx()).tint);
                            }
                        }
                    });
                    ui::lines(ui, &title, &line.join(" · "));
                });
                if hit.clicked() {
                    self.open = if on { String::new() } else { r.id.clone() };
                }
                if on {
                    let rows: Vec<_> = METRICS.iter().filter_map(|m| r.metrics.get(m.0).map(|x| (t.t(m.1), format!("{} {}  ±{} %", value(t, x.median), m.2, t.num(x.noise * 100.0, 1))))).collect();
                    egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 4, bottom: 10 }).show(ui, |ui| ui::grid(ui, 330.0, rows.len(), |ui, n| {
                        ui.horizontal(|ui| {
                            ui::at_right(ui, |ui| ui.label(RichText::new(&rows[n].1).font(theme::mono(12.0)).color(P.text)));
                            ui.add(egui::Label::new(RichText::new(rows[n].0).size(12.5).color(P.muted)).truncate());
                        });
                    }));
                }
            }
        });
    }
}

fn comparison(ui: &mut Ui, t: &I18n, a: &Run, b: &Run) {
    let all: Vec<_> = METRICS.iter().filter_map(|m| {
        let (x, y) = (a.metrics.get(m.0)?, b.metrics.get(m.0)?);
        Some((m, x, y, compare(x, y, m.3)?))
    }).collect();
    let n = |v| all.iter().filter(|x| x.3.2 == v).count();
    let (better, worse, same) = (n(Verdict::Better), n(Verdict::Worse), n(Verdict::Same));
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        let line = match (better, worse) {
            (0, 0) => t.tx("Nenhuma diferença de verdade", "No real difference"),
            // one measure of eight is not the PC
            (n, 0) if n < same => t.tx("Melhorou só em parte", "Only partly better"),
            (0, n) if n < same => t.tx("Piorou só em parte", "Only partly worse"),
            (_, 0) => t.tx("Ficou mais rápido", "It got faster"),
            (0, _) => t.tx("Ficou mais lento", "It got slower"),
            _ => t.tx("Melhorou em parte, piorou em parte", "Better in part, worse in part"),
        };
        ui.label(RichText::new(line).font(theme::display(20.0)).color(P.strong));
        ui.add_space(6.0);
        for (n, one, many, c) in [(better, t.t("bench.better"), t.tx("melhoraram", "improved"), P.ok), (worse, t.t("bench.worse"), t.tx("pioraram", "got worse"), P.bad), (same, t.t("bench.same"), t.t("bench.same"), P.muted)] {
            if n > 0 {
                ui::badge(ui, &format!("{n} {}", if n == 1 { one } else { many }), c);
            }
        }
        ui::tip(ui, t.tx("Cada medida é repetida. Uma diferença só conta quando é maior que a variação entre as repetições; o traço fino no fim de cada barra mostra essa variação.", "Each measure is repeated. A difference only counts when it is larger than the variation between repetitions; the thin line at the end of each bar shows that variation."));
    });
    let w = unfair(a, b);
    if !w.is_empty() {
        ui::notice(ui, P.warn, &fill(t.t("bench.unfair"), &[("list", &w.iter().map(|k| t.t(k)).collect::<Vec<_>>().join(", "))]));
    }
    ui::grid(ui, 380.0, all.len(), |ui, n| {
        let (m, x, y, d) = &all[n];
        pair(ui, t, m, x, y, *d);
    });
}
/// One measure: the two bars, how much it changed and whether that counts.
fn pair(ui: &mut Ui, t: &I18n, m: &(&str, &str, &str, bool), a: &Metric, b: &Metric, (change, min, v): (f64, f64, Verdict)) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
    let (word, color) = match v {
        Verdict::Better => ("bench.better", P.ok),
        Verdict::Worse => ("bench.worse", P.bad),
        Verdict::Same => ("bench.same", P.muted),
    };
    let change = format!("{}{} %", if change > 0.0 { "+" } else { "" }, t.num(change * 100.0, 1));
    let of = |x: &Metric| format!("{} {}", value(t, x.median), m.2);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{}: {} / {}. {change}, {}", t.t(m.1), of(a), of(b), t.t(word))));
    ui.painter().add(ui::plate(r, P.card, P.line));
    let inside = r.shrink2(vec2(16.0, 13.0));
    let mut top = ui.new_child(UiBuilder::new().max_rect(inside.with_max_y(inside.top() + 22.0)).layout(egui::Layout::left_to_right(egui::Align::Center)));
    ui::at_right(&mut top, |ui| {
        ui::badge(ui, t.t(word), color);
        ui.label(RichText::new(&change).font(theme::display(15.0)).color(if v == Verdict::Same { P.soft } else { P.strong }));
    });
    top.add(egui::Label::new(RichText::new(t.t(m.1)).font(theme::medium(13.0)).color(P.text)).truncate());
    if !m.3 {
        top.add(egui::Label::new(RichText::new(t.tx("menor é melhor", "lower is better")).size(11.5).color(P.muted)).truncate());
    }
    let most = a.samples.iter().chain(&b.samples).copied().fold(a.median.max(b.median), f64::max).max(f64::MIN_POSITIVE);
    let track = inside.x_range();
    let (from, to) = (track.min + 54.0, track.max - 92.0);
    let x = |v: f64| from + (to - from) * (v / most) as f32;
    let tint = ui::here(ui.ctx()).tint;
    for (n, (s, name, color)) in [(a, "bench.before", P.faint), (b, "bench.after", tint)].into_iter().enumerate() {
        let y = inside.top() + 40.0 + 25.0 * n as f32;
        let p = ui.painter();
        p.text(pos2(track.min, y), Align2::LEFT_CENTER, t.t(name), egui::FontId::proportional(12.0), P.muted);
        p.text(pos2(track.max, y), Align2::RIGHT_CENTER, of(s), theme::medium(12.5), P.strong);
        let line = egui::Rect::from_x_y_ranges(from..=to, y - 5.0..=y + 5.0);
        p.rect_filled(line, 5, P.line);
        let grown = motion::grow(ui.ctx(), resp.id.with(n), motion::SLOW);
        let end = from + (x(s.median) - from).max(8.0) * grown;
        let p = ui.painter();
        p.rect_filled(line.with_max_x(end), 5, color);
        let (lo, hi) = s.samples.iter().fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        if hi > lo {
            let edge = Stroke::new(3.2, P.card);
            for stroke in [edge, Stroke::new(1.4, P.strong)] {
                p.hline(x(lo)..=x(hi), y, stroke);
            }
            for v in [lo, hi] {
                p.vline(x(v), y - 4.0..=y + 4.0, Stroke::new(1.4, P.strong));
            }
        }
    }
    let mut help = fill(t.tx("Aqui, uma diferença só conta acima de {n} %.", "Here, a difference only counts above {n} %."), &[("n", &t.num(min * 100.0, 1))]);
    if m.0.starts_with("timer") {
        help = format!("{help}\n{}", t.t("bench.timerHelp"));
    }
    resp.on_hover_text(help);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;
    #[test]
    fn only_real_differences_count() {
        let m = |v: &[f64]| metric(v.to_vec());
        assert_eq!(median(&[3.0, 1.0, 2.0, f64::NAN]), 2.0);
        let a = m(&[100.0, 101.0, 99.0]);
        assert!((a.noise - 0.014826).abs() < 1e-9);
        assert_eq!(compare(&a, &m(&[110.0, 111.0, 112.0]), true).unwrap().2, Verdict::Better);
        assert_eq!(compare(&a, &m(&[110.0, 111.0, 112.0]), false).unwrap().2, Verdict::Worse);
        assert_eq!(compare(&a, &m(&[102.0, 102.0, 102.0]), true).unwrap().2, Verdict::Same); // under 3 %
        assert_eq!(compare(&a, &m(&[100.5, 110.0, 111.0]), true).unwrap().2, Verdict::Same); // overlaps
        assert!(compare(&Metric::default(), &a, true).is_none());
        // three repetitions that only just do not touch say nothing; five do
        let (few, more) = ([97.0, 100.0, 103.0], [97.0, 98.0, 100.0, 102.0, 103.0]);
        let up = |v: &[f64], by: f64| m(&v.iter().map(|x| x + by).collect::<Vec<_>>());
        assert_eq!([(&few[..], 10.0), (&few[..], 13.0), (&more[..], 10.0)].map(|(v, by)| compare(&m(v), &up(v, by), true).unwrap().2), [Verdict::Same, Verdict::Better, Verdict::Better]);
    }
    #[test]
    fn a_cancelled_measurement_is_not_kept() {
        for stop in [true, false] {
            let mut h = crate::testing::harness(Page { runs: Some(vec![]), label: "antes".into(), ..Default::default() });
            h.step();
            let ctx = h.ctx.clone();
            let p = h.state_mut();
            p.stop.store(stop, Relaxed); // pressed when nothing looked at it any more
            p.work.start(&ctx, || Ok((Run { id: "b1".into(), ..Default::default() }, None)));
            for _ in 0..200 {
                h.step();
                if !h.state().work.running() && !h.state().written.running() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let p = h.state();
            assert_eq!((p.runs.as_ref().unwrap().len(), p.label.as_str()), if stop { (0, "antes") } else { (1, "") });
        }
    }
    #[test]
    fn the_guide_goes_step_by_step() {
        let run = |id: &str| Run { id: id.into(), ..Default::default() };
        let l = [run("c"), run("b"), run("a")];
        let at = |a: &str, b: &str| guide(&l, &[a.into(), b.into()]);
        assert_eq!((at("", ""), at("a", ""), at("a", "c"), at("gone", "c"), at("a", "gone")), (0, 1, 2, 0, 1));
        let mut p = Page { runs: Some(l[..1].to_vec()), ..Default::default() };
        p.pick();
        assert_eq!(p.slots, ["c", ""]); // the only one is the reference
        p.runs = Some(l.to_vec());
        p.pick();
        assert_eq!(p.slots, ["b", "c"]);
        assert_eq!((progress(("", 0), true, 3), progress(("cpuSingle", 1), true, 3), progress(("cpuMulti", 2), false, 3)), (0.0, 0.0, 4.0 / 15.0));
        assert!(progress(("disk4kSyncWrite", 5), true, 5) < 1.0);
    }
    #[test]
    fn a_result_not_shown_yet_is_kept_on_closing() {
        let mut p = Page { runs: Some(vec![]), ..Default::default() };
        assert!(dh_core::Page::close(&mut p).is_none());
        p.work.start(&egui::Context::default(), || Ok((Run::default(), None)));
        // the answer comes from another thread; `close` asks once
        std::thread::sleep(Duration::from_millis(300));
        assert!(dh_core::Page::close(&mut p).is_some()); // not run: it writes the real history
    }
    #[test]
    fn electron_history_is_read_and_flagged() {
        let r: Run = serde_json::from_str(r#"{"id":"b1","suite":2,"at":1,"ms":5.5,"label":"x","quick":false,"context":{"powerPlan":"Alto","onBattery":false,"cpu":"c","threads":8,"ramGb":32,"osBuild":"10.0.1","backgroundCpu":2},"metrics":{"cpuSingle":{"median":1.5,"noise":0.01,"samples":[1.5]}}}"#).unwrap();
        let mut n = r.clone();
        n.suite = Some(SUITE);
        n.context.background_cpu = Some(30.0);
        n.context.power_plan = None;
        n.quick = true;
        assert_eq!(unfair(&r, &n), ["bench.ctx.suite", "bench.ctx.quick", "bench.ctx.load"]);
    }
    #[test]
    fn a_small_real_run() {
        let d = temp("bench");
        let z = Size { runs: 2, cpu: 2_000_000, mem: 4 << 20, ticks: 20, disk: 8 << 20, sync: Duration::from_millis(50) };
        let f = d.join("x.tmp");
        let (m, bad) = measure(&z, Some(&f), &AtomicBool::new(false), &|_, _| {}).unwrap();
        assert!(bad.is_none() && m.len() == METRICS.len());
        assert!(METRICS.iter().all(|k| m[k.0].samples.len() == 2 && m[k.0].median > 0.0), "{m:?}");
        assert!(measure(&z, None, &AtomicBool::new(true), &|_, _| {}).is_err());
        let (m, bad) = measure(&z, Some(&d.join("gone").join("x")), &AtomicBool::new(false), &|_, _| {}).unwrap();
        assert!(bad.is_some() && m.contains_key("cpuSingle") && !m.contains_key("diskSeqWrite"), "a disk that fails does not lose the rest");
        let mine = d.join(format!("darkhub-bench-{}-1.tmp", std::process::id()));
        for f in [&mine, &d.join("darkhub-bench-4294967294-1.tmp"), &d.join("darkhub-bench-notes.txt")] {
            std::fs::write(f, "x").unwrap();
        }
        sweep(&d);
        assert!(mine.exists() && d.join("darkhub-bench-notes.txt").exists() && !d.join("darkhub-bench-4294967294-1.tmp").exists());
        // the walk visits the whole block, so no cache can hold it
        let c = Memory::new(4096).chain;
        let (mut p, mut n) = (c[0], 1);
        while p != 0 {
            p = c[p as usize];
            n += 1;
        }
        assert_eq!(n, c.len());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    #[ignore = "takes minutes and fills the disk: only in the test VM"]
    fn vm_full_run_and_cancel() {
        dh_core::sys::only_in_vm();
        let f = temp("bench-full").join("x.tmp");
        let c = context("VM".into());
        println!("{c:?}");
        for quick in [true, false] {
            let t = Instant::now();
            let (m, _) = measure(&size(quick), Some(&f), &AtomicBool::new(false), &|_, _| {}).unwrap();
            println!("quick={quick} {:?}", t.elapsed());
            m.iter().for_each(|(k, v)| println!("  {k} {:.2} {:?}", v.median, v.samples.iter().map(|x| x.round()).collect::<Vec<_>>()));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (s2, f2) = (stop.clone(), f.clone());
        let h = std::thread::spawn(move || measure(&size(false), Some(&f2), &s2, &|_, _| {}).is_err());
        std::thread::sleep(Duration::from_secs(5));
        let t = Instant::now();
        stop.store(true, Relaxed);
        assert!(h.join().unwrap());
        println!("cancelled in {:?}", t.elapsed());
        std::fs::remove_dir_all(f.parent().unwrap()).unwrap();
    }
}
