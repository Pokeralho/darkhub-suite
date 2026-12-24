//! Before/after benchmark: a change only counts when it is larger than the variation both runs showed.
use crate::fsx::{self, Res, fail};
use crate::say::{Say, fill, settle};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, settings};
use eframe::egui::{self, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::hint::black_box;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Barrier, Mutex};
use std::time::{Duration, Instant};

/// Bumped when a measurement changes. 1 and 2 belong to the Electron edition: their numbers are not comparable.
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
    // with few samples the variation is a rough guess: the two sets must not overlap either
    let v = if change.abs() < min || (b0 <= a1 && b1 >= a0) { Verdict::Same } else if (change > 0.0) == higher { Verdict::Better } else { Verdict::Worse };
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
        Size { runs: 3, cpu: 100_000_000, mem: 128 << 20, ticks: 300, disk: 256 << 20, sync: Duration::from_secs(1) }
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
    a: String,
    b: String,
    delete: Option<String>,
    say: Say,
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("nav.benchmark"), t.t("bench.subtitle"));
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
        if let Some(r) = self.work.poll() {
            match settle(r) {
                Ok((r, bad)) => {
                    if let Some(e) = bad {
                        self.say.warn(&format!("{} {}", t.tx("O disco não foi medido; o resto foi guardado.", "The disk was not measured; the rest was kept."), e.text(t)));
                    }
                    let l = self.runs.get_or_insert_default();
                    l.insert(0, r);
                    l.truncate(100);
                    self.pick();
                    self.save(t);
                }
                Err(e) => self.say.bad(t, &e),
            }
        }
        self.say.show(ui);
        let busy = self.work.running();
        ui::card(ui, |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.label).hint_text(t.t("bench.labelPh")).char_limit(80).desired_width(280.0));
                    dh_core::ui::check(ui, &mut self.quick, t.t("bench.quick"));
                    let mut disk = !self.no_disk;
                    dh_core::ui::check(ui, &mut disk, t.t("bench.disk")).on_hover_text(t.t("bench.diskHelp"));
                    self.no_disk = !disk;
                });
            });
            ui.horizontal(|ui| {
                if busy {
                    if ui::danger(ui, t.t("bench.cancel"), !self.stop.load(Relaxed)).clicked() {
                        self.stop.store(true, Relaxed);
                    }
                    dh_core::ui::spinner(ui);
                    let (name, n) = *self.step.lock().unwrap_or_else(|e| e.into_inner());
                    let text = METRICS.iter().find(|m| m.0 == name).map_or(t.t("bench.preparing").to_string(), |m| format!("{} {n}/{}", t.t(m.1), size(self.quick).runs));
                    ui.label(text);
                } else if ui::primary(ui, t.t("bench.run"), self.runs.is_some()).clicked() {
                    self.start(ui.ctx(), cx.sensors.snapshot().cpu_name.clone());
                }
            });
            ui::help(ui, t.t("bench.tip"));
            if let Some(n) = self.runs.iter().flatten().next().and_then(|r| r.context.background_cpu).filter(|n| *n > 15.0) {
                ui::notice(ui, P.warn, &fill(t.t("bench.busy"), &[("n", &t.num(n, 0))]));
            }
        });
        let runs = self.runs.clone().unwrap_or_default();
        self.comparison(ui, t, &runs);
        ui::section(ui, t.t("bench.history"));
        if runs.is_empty() {
            ui::help(ui, t.t("bench.empty"));
        }
        for r in &runs {
            ui.push_id(&r.id, |ui| {
                ui.horizontal(|ui| {
                    dh_core::ui::fold(name(t, r)).show(ui, |ui| {
                        let rows: Vec<_> = METRICS.iter().filter_map(|m| Some((t.t(m.1).to_string(), format!("{} {}  (±{} %)", value(t, r.metrics.get(m.0)?.median), m.2, t.num(r.metrics[m.0].noise * 100.0, 1))))).chain(r.context.power_plan.clone().map(|p| (t.t("bench.ctx.powerPlan").to_string(), p))).collect();
                        ui::facts(ui, "run", &rows);
                        if ui::danger(ui, t.t("bench.delete"), !busy).clicked() {
                            self.delete = Some(r.id.clone());
                        }
                    });
                });
            });
        }
        if let Some(id) = self.delete.clone() {
            let what = runs.iter().find(|r| r.id == id).map(|r| name(t, r)).unwrap_or_default();
            if let Some(yes) = ui::confirm(ui.ctx(), t, "bench-delete", t.t("bench.confirmDelete"), &what, t.t("bench.delete")) {
                self.delete = None;
                if yes {
                    self.runs.iter_mut().for_each(|l| l.retain(|r| r.id != id));
                    self.pick();
                    self.save(t);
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
        self.b = l.first().map(|r| r.id.clone()).unwrap_or_default();
        self.a = l.get(1).map(|r| r.id.clone()).unwrap_or_default();
    }
    fn save(&mut self, t: &I18n) {
        if let Err(e) = settings::save("benchmarks", &self.runs) {
            self.say.bad(t, &e.into());
        }
    }
    fn start(&mut self, ctx: &egui::Context, cpu: String) {
        self.say.clear();
        self.stop.store(false, Relaxed);
        *self.step.lock().unwrap_or_else(|e| e.into_inner()) = ("", 0);
        let (stop, step, c, label, quick, disk) = (self.stop.clone(), self.step.clone(), ctx.clone(), self.label.trim().to_string(), self.quick, !self.no_disk);
        self.work.start(ctx, move || {
            let (at, t) = (fsx::now_ms(), Instant::now());
            let context = context(cpu);
            let file = std::env::temp_dir().join(format!("darkhub-bench-{}-{at}.tmp", std::process::id()));
            let r = measure(&size(quick), disk.then_some(file.as_path()), &stop, &|n, i| {
                *step.lock().unwrap_or_else(|e| e.into_inner()) = (n, i);
                c.request_repaint();
            });
            let _ = std::fs::remove_file(&file);
            let (metrics, bad) = r?;
            Ok((Run { id: format!("b{at}"), suite: Some(SUITE), at, ms: t.elapsed().as_millis() as f64, label, quick, context, metrics }, bad))
        });
    }
    fn comparison(&mut self, ui: &mut Ui, t: &I18n, runs: &[Run]) {
        if runs.len() < 2 {
            return;
        }
        ui::card(ui, |ui| {
            ui::section(ui, t.t("bench.compare"));
            let names: Vec<(&str, String)> = runs.iter().map(|r| (r.id.as_str(), name(t, r))).collect();
            let items: Vec<(&str, &str)> = names.iter().map(|n| (n.0, n.1.as_str())).collect();
            crate::optiscaler_page::pick(ui, t.t("bench.before"), &mut self.a, &items);
            crate::optiscaler_page::pick(ui, t.t("bench.after"), &mut self.b, &items);
            let get = |id: &str| runs.iter().find(|r| r.id == id);
            let (Some(a), Some(b)) = (get(&self.a), get(&self.b)) else { return };
            let w = unfair(a, b);
            if !w.is_empty() {
                ui::notice(ui, P.warn, &fill(t.t("bench.unfair"), &[("list", &w.iter().map(|k| t.t(k)).collect::<Vec<_>>().join(", "))]));
            }
            egui::Grid::new("bench-compare").striped(true).spacing([28.0, 8.0]).show(ui, |ui| {
                for h in ["bench.metric", "bench.before", "bench.after", "bench.change", "bench.verdict"] {
                    ui.label(RichText::new(t.t(h)).size(12.0).color(P.muted));
                }
                ui.end_row();
                for (k, label, unit, higher) in METRICS {
                    let (Some(x), Some(y)) = (a.metrics.get(k), b.metrics.get(k)) else { continue };
                    let Some((change, min, v)) = compare(x, y, higher) else { continue };
                    let l = ui.label(t.t(label));
                    if k.starts_with("timer") {
                        l.on_hover_text(t.t("bench.timerHelp"));
                    }
                    for m in [x, y] {
                        ui.label(RichText::new(format!("{} {unit}", value(t, m.median))).font(theme::mono(12.5)));
                    }
                    ui.label(RichText::new(format!("{}{} %", if change > 0.0 { "+" } else { "" }, t.num(change * 100.0, 1))).font(theme::mono(12.5))).on_hover_text(fill(t.t("bench.noiseHelp"), &[("n", &t.num(min * 100.0, 1))]));
                    let (s, c) = match v {
                        Verdict::Better => ("bench.better", P.ok),
                        Verdict::Worse => ("bench.worse", P.bad),
                        Verdict::Same => ("bench.same", P.muted),
                    };
                    ui.label(RichText::new(t.t(s)).color(c));
                    ui.end_row();
                }
            });
        });
    }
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
