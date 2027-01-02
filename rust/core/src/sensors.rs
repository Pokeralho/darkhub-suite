//! One background thread reads everything once a second, or less often while nobody looks (`pace`). What the hardware does not report is `None`, never 0.
pub mod fans;
pub mod lhm;
pub use crate::drive::{Drive, State};
use crate::drive;
use crate::history::{History, Metric, Row};
use lhm::Advanced;
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::System::Performance::*;
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Default, Debug)]
pub struct Gpu {
    pub name: String,
    pub load: Option<f32>,
    pub temp: Option<f32>,
    pub clock: Option<f32>,
    pub mem_clock: Option<f32>,
    pub power: Option<f32>,
    pub power_limit: Option<f32>,
    pub fan: Option<f32>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub driver: String,
    // from the advanced sensors
    pub hotspot: Option<f32>,
    pub mem_temp: Option<f32>,
    pub fan_rpm: Option<f32>,
    pub rails: Vec<lhm::Rail>,
    // only NVIDIA tells the rest
    /// Its own limits: the most it should reach in use, and where it slows down to protect itself.
    pub warm: Option<f32>,
    pub hot: Option<f32>,
    /// Generation and lanes of its link, now and at best.
    pub pcie: Option<(u32, u32)>,
    pub pcie_max: Option<(u32, u32)>,
    pub encoder: Option<f32>,
    pub decoder: Option<f32>,
    /// What holds its clock back now, by the names of `pwr.throttle.*`.
    pub held: Option<Vec<&'static str>>,
}
impl Gpu {
    /// What the box of the card says about its memory ("28 Gbps"). NVIDIA counts the clock as half of it (14,001 MHz), which looks
    /// like a mistake alone; the others count each kind of memory in its own way.
    pub fn mem_rate(&self) -> Option<f32> {
        let nvidia = ["NVIDIA", "GeForce", "Quadro"].iter().any(|n| self.name.contains(n));
        self.mem_clock.filter(|c| nvidia && *c > 0.0).map(|c| (c / 50.0).round() / 10.0)
    }
}

#[derive(Clone, Default, Debug)]
pub struct Volume {
    pub mount: String,
    pub label: String,
    pub fs: String,
    pub total: u64,
    pub free: u64,
}
impl Volume {
    /// "C:"
    pub fn letter(&self) -> &str {
        self.mount.trim_end_matches('\\')
    }
    /// A volume without room stops programs and updates. A hundred GB are room enough, whatever part of a big disk they are.
    pub fn room(&self) -> State {
        const GB: u64 = 1 << 30;
        let part = self.free as f64 / self.total.max(1) as f64;
        if self.total == 0 { State::Unknown } else if part < 0.05 && self.free < 25 * GB { State::Failing } else if part < 0.1 && self.free < 100 * GB { State::Attention } else { State::Healthy }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub cpu: f32,
    pub mem: u64,
}

#[derive(Clone, Default, Debug)]
pub struct Snapshot {
    pub ready: bool,
    pub cpu_name: String,
    pub cores_physical: Option<usize>,
    pub cpu_load: Option<f32>,
    pub cores: Vec<f32>,
    /// The average of all cores.
    pub cpu_clock: Option<f32>,
    /// The fastest core.
    pub cpu_clock_max: Option<f32>,
    pub ram_used: u64,
    pub ram_total: u64,
    pub page_used: Option<u64>,
    pub page_total: u64,
    pub gpus: Vec<Gpu>,
    pub drives: Vec<Drive>,
    pub volumes: Vec<Volume>,
    /// The busiest drive: an average over all of them hides one that is stuck at 100%.
    pub disk_activity: Option<f32>,
    pub disk_read: Option<f64>,
    pub disk_write: Option<f64>,
    pub dpc: Option<f32>,
    pub isr: Option<f32>,
    /// The core that spends the most time in drivers, and its DPC + ISR percentage. Drivers usually stay on one core.
    pub kernel_peak: Option<(String, f32)>,
    /// Calls and interrupts per second, over all cores.
    pub dpcs: Option<f32>,
    pub interrupts: Option<f32>,
    pub net_down: Option<f64>,
    pub net_up: Option<f64>,
    pub procs: Vec<Proc>,
    /// The use of the processor in `procs` is real: it needs two readings, and the first one says 0 for all.
    pub procs_cpu: bool,
    pub os: String,
    pub host: String,
    pub uptime: u64,
    /// CPU temperature and package power: only with the advanced sensors, their driver and administrator.
    pub cpu_temp: Option<f32>,
    pub cpu_power: Option<f32>,
    pub advanced: Option<Arc<Advanced>>,
    /// What DarkHub and its sensor reader use: share of the whole processor and memory in RAM.
    pub own_cpu: Option<f32>,
    pub own_mem: u64,
}

/// What a temperature belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Of {
    Cpu,
    Gpu,
    Drive,
    Memory,
    Board,
}
/// One temperature of a part, with the limits it is judged by.
#[derive(Clone, PartialEq, Debug)]
pub struct Heat {
    pub of: Of,
    pub name: String,
    /// Portuguese and English: which place of the part, when it is not the part as a whole.
    pub spot: Option<[&'static str; 2]>,
    pub value: f32,
    pub warm: f32,
    pub hot: f32,
    /// The limits come from the part itself and not from what is usual for its kind.
    pub own: bool,
}
impl Heat {
    pub fn state(&self) -> State {
        if self.value >= self.hot { State::Failing } else if self.value >= self.warm { State::Attention } else { State::Healthy }
    }
}

impl Snapshot {
    /// Every temperature that says how a part is, the hottest first. Inputs of the board without a clear name are not here: a
    /// loose one reads anything.
    pub fn heats(&self) -> Vec<Heat> {
        let mut l = vec![];
        let mut add = |of, name: &str, spot, value: Option<f32>, (warm, hot): (f32, f32), own| if let Some(value) = value.filter(|v| (5.0..=125.0).contains(v)) {
            l.push(Heat { of, name: name.into(), spot, value, warm, hot, own });
        };
        let limit = self.advanced.as_ref().and_then(|a| a.cpu_limit);
        add(Of::Cpu, &self.cpu_name, None, self.cpu_temp, limit.map_or((80.0, 90.0), |l| (l - 10.0, l)), limit.is_some());
        for g in &self.gpus {
            add(Of::Gpu, &g.name, None, g.temp, (g.warm.unwrap_or(80.0), g.hot.unwrap_or(85.0)), g.warm.is_some() && g.hot.is_some());
            add(Of::Gpu, &g.name, Some(["ponto mais quente", "hot spot"]), g.hotspot, (90.0, 100.0), false);
            add(Of::Gpu, &g.name, Some(["memória de vídeo", "video memory"]), g.mem_temp, (90.0, 100.0), false);
        }
        for d in &self.drives {
            add(Of::Drive, &self.drive_name(d), None, d.temp, d.limits(), d.own_limits());
        }
        if let Some(a) = &self.advanced {
            for (name, v) in &a.modules {
                add(Of::Memory, name, None, Some(*v), (70.0, 85.0), false);
            }
            let known = |n: &str| ["vrm", "mos", "chipset"].iter().any(|k| n.to_lowercase().contains(k));
            for (name, v) in a.board.iter().filter(|b| known(&b.0)) {
                add(Of::Board, name, None, Some(*v), (90.0, 105.0), false);
            }
        }
        l.sort_by(|a, b| b.value.total_cmp(&a.value));
        l
    }
    /// The model and, when there are two of the same, what tells this one from the other.
    pub fn drive_name(&self, d: &Drive) -> String {
        if self.drives.iter().filter(|x| x.model == d.model).count() < 2 {
            return d.model.clone();
        }
        let letters = d.letters();
        format!("{} ({})", d.model, if letters.is_empty() { d.number.to_string() } else { letters })
    }
    pub fn ram_pct(&self) -> Option<f32> {
        (self.ram_total > 0).then(|| self.ram_used as f32 / self.ram_total as f32 * 100.0)
    }
    /// The card that does the work: dedicated memory decides, load breaks ties.
    pub fn main_gpu(&self) -> Option<&Gpu> {
        self.gpus.iter().max_by(|a, b| (a.vram_total, a.load.unwrap_or(0.0) as u32).cmp(&(b.vram_total, b.load.unwrap_or(0.0) as u32)))
    }
    pub fn kernel(&self) -> Option<f32> {
        Some(self.dpc? + self.isr?)
    }
    /// Adds what only the advanced sensors know. What Windows or the vendor library already read stays.
    fn add(&mut self, a: Arc<Advanced>) {
        self.cpu_temp = a.cpu_temp;
        self.cpu_power = a.cpu_power;
        self.cpu_clock_max = a.core_clocks.iter().map(|c| c.1).reduce(f32::max).or(self.cpu_clock_max);
        for (i, g) in self.gpus.iter_mut().enumerate() {
            let same = |c: &&lhm::Card| c.name.contains(&g.name) || g.name.contains(&c.name);
            // two equal cards: the one in the same position
            let Some(c) = a.cards.get(i).filter(same).or_else(|| a.cards.iter().find(same)) else { continue };
            g.temp = g.temp.or(c.temp);
            g.load = g.load.or(c.load);
            g.power = g.power.or(c.power);
            g.clock = g.clock.or(c.clock);
            g.mem_clock = g.mem_clock.or(c.mem_clock);
            g.fan = g.fan.or(c.fan_pct);
            g.vram_used = g.vram_used.or(c.vram_used);
            // the hottest place cannot be colder than the core: some cards leave an old or empty number there
            let hotspot = c.hotspot.filter(|h| g.temp.is_none_or(|t| *h >= t - 3.0));
            (g.hotspot, g.mem_temp, g.fan_rpm) = (hotspot, c.memory, c.fan_rpm);
            g.rails = a.rails.iter().filter(|r| r.card.contains(&g.name) || g.name.contains(&r.card)).cloned().collect();
        }
        for i in 0..self.drives.len() {
            let name = self.drives[i].model.clone();
            let same = |m: &str| m.contains(&name) || name.contains(m);
            // equal models cannot be told apart here: better no reading than the neighbour's
            let mut hits = a.disks.iter().filter(|d| same(&d.name));
            let (Some(h), None) = (hits.next().filter(|_| self.drives.iter().filter(|d| d.model == name).count() == 1), hits.next()) else { continue };
            let d = &mut self.drives[i];
            d.temp = d.temp.or(h.temp);
            d.used = d.used.or(h.life.map(|l| 100 - l));
            if h.hours.or(h.written).is_some() {
                let s = d.smart.get_or_insert_default();
                (s.hours, s.cycles) = (s.hours.or(h.hours), s.cycles.or(h.cycles));
                (s.read, s.written) = (s.read.or(h.read), s.written.or(h.written));
            }
        }
        self.advanced = Some(a);
    }
    pub fn row(&self) -> Row {
        let g = self.main_gpu();
        let mut r: Row = Default::default();
        for m in Metric::ALL {
            r[m as usize] = match m {
                Metric::GpuTemp => g.and_then(|g| g.temp),
                Metric::DiskTemp => self.drives.iter().filter_map(|d| d.temp).reduce(f32::max),
                Metric::CpuLoad => self.cpu_load,
                Metric::GpuLoad => g.and_then(|g| g.load),
                Metric::RamUsed => self.ram_pct(),
                Metric::DiskActivity => self.disk_activity,
                Metric::CpuClock => self.cpu_clock,
                Metric::GpuClock => g.and_then(|g| g.clock),
                Metric::GpuPower => g.and_then(|g| g.power),
                Metric::Kernel => self.kernel(),
                Metric::NetDown => self.net_down.map(|v| v as f32),
                Metric::NetUp => self.net_up.map(|v| v as f32),
                Metric::CpuTemp => self.cpu_temp,
                Metric::GpuHotspot => g.and_then(|g| g.hotspot),
                Metric::CpuPower => self.cpu_power,
            };
        }
        r
    }
}

#[derive(Clone)]
pub struct Sensors {
    pub shared: Arc<Mutex<(Snapshot, History)>>,
    /// Listing processes costs more than everything else together: only while its tab is on screen. Each sample
    /// clears it and the page asks again when it is drawn, so a minimized window stops the listing. See `list_procs`.
    pub want_procs: Arc<AtomicBool>,
    pub advanced: lhm::Client,
    /// The zero of the times in the history.
    birth: Instant,
    /// The one that reads, to wake it up; a picture that stands still has none.
    thread: Option<std::thread::Thread>,
    listing: Arc<AtomicBool>,
    unseen: Arc<AtomicBool>,
}

type Observer = Box<dyn FnMut(&Snapshot) + Send>;
static OBSERVERS: Mutex<Vec<Observer>> = Mutex::new(Vec::new());
/// Calls `f` with every sample, on the sensor thread, whatever page is open. For alerts and recordings: keep it short.
pub fn observe(f: impl FnMut(&Snapshot) + Send + 'static) {
    OBSERVERS.lock().unwrap_or_else(|e| e.into_inner()).push(Box::new(f));
}
static EASY: AtomicBool = AtomicBool::new(false);
static NEEDED: Mutex<Option<Instant>> = Mutex::new(None);
/// Said on every sample by the one who follows the readings with the window closed (alerts, recordings, the stress test) while
/// it has nothing going on. Without this word they come every second, also with nobody looking.
pub fn may_rest() {
    EASY.store(true, Relaxed);
}
/// Whatever is on the screen: said at least every two seconds by an overlay or a measurement, for as long as it reads.
pub fn every_second() {
    *NEEDED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}
/// Between two readings. Not longer than what `History::series` takes for a gap.
fn pace(rest: bool, battery: bool) -> Duration {
    Duration::from_secs(match (rest, battery) {
        (false, _) => 1,
        (true, false) => 3,
        (true, true) => 5,
    })
}

impl Sensors {
    pub fn start(repaint: impl Fn() + Send + 'static) -> Self {
        let mut s = Self { advanced: lhm::Client::start(), ..Self::still(Default::default(), Default::default()) };
        let (shared, want, advanced, start, listing, unseen) = (s.shared.clone(), s.want_procs.clone(), s.advanced.clone(), s.birth, s.listing.clone(), s.unseen.clone());
        let thread = std::thread::Builder::new().name("sensors".into()).spawn(move || {
            let mut r = Reader::new();
            let mut left = 0; // one slow frame must not empty the list
            for n in 0u64.. {
                let t = Instant::now();
                left = if want.swap(false, Relaxed) { 3 } else { i32::max(left - 1, 0) };
                listing.store(left > 0, Relaxed);
                let mut snap = r.read(left > 0, advanced.helper());
                if let Some(a) = advanced.sample() {
                    snap.add(a);
                }
                // one that fails (it is in `crash.log`) goes, and the readings of the others go on
                OBSERVERS.lock().unwrap_or_else(|e| e.into_inner()).retain_mut(|f| catch_unwind(AssertUnwindSafe(|| f(&snap))).is_ok());
                // the first ones come fast: the pages open with numbers and with the beginning of a line
                let soon = n < 4 || left > 0 && !snap.procs_cpu;
                {
                    let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
                    let at = t.duration_since(start).as_secs_f64();
                    g.1.push(at, snap.row());
                    g.1.push_drives(at, &snap.drives);
                    g.0 = snap;
                }
                repaint();
                let needed = NEEDED.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|t| t.elapsed() < Duration::from_millis(2500));
                let rest = EASY.swap(false, Relaxed) && !needed && unseen.load(Relaxed) && left == 0;
                let next = pace(rest, rest && crate::sys::in_use().battery);
                advanced.pace(next);
                std::thread::park_timeout(if soon { Duration::from_millis(250) } else { next }.saturating_sub(t.elapsed()));
            }
        }).expect("the sensor thread starts");
        s.thread = Some(thread.thread().clone());
        s
    }
    /// A picture that stands still, for tests of pages.
    pub fn still(snap: Snapshot, history: History) -> Self {
        let advanced = lhm::Client::still(snap.advanced.is_some());
        Self { shared: Arc::new(Mutex::new((snap, history))), want_procs: Default::default(), advanced, birth: Instant::now(), thread: None, listing: Default::default(), unseen: Default::default() }
    }
    /// Asks for the processes: called in every frame that shows them. The first time the answer comes at once.
    pub fn list_procs(&self) {
        if !self.want_procs.swap(true, Relaxed) && !self.listing.load(Relaxed) && let Some(t) = &self.thread {
            t.unpark();
        }
    }
    /// Whether no part of DarkHub is on the screen. Back on it, the first reading comes at once.
    pub fn unseen(&self, on: bool) {
        if self.unseen.swap(on, Relaxed) && !on && let Some(t) = &self.thread {
            t.unpark();
        }
    }
    /// The present, on the clock of the history.
    pub fn now(&self) -> f64 {
        self.birth.elapsed().as_secs_f64()
    }
    pub fn snapshot(&self) -> Snapshot {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).0.clone()
    }
}

struct Reader {
    sys: System,
    nvml: Option<nvml_wrapper::Nvml>,
    pdh: Option<Pdh>,
    adapters: Vec<(String, u64, u64)>,
    /// Says when `adapters` is out of date: a new card, a driver that was installed or restarted.
    dxgi: Option<IDXGIFactory1>,
    /// Samples in a row in which the NVIDIA library gave nothing.
    lost: u32,
    /// Nominal clock from the registry; what Windows reports as "current" already moves with the load.
    base: Option<f32>,
    net: Option<(Instant, u64, u64)>,
    own: Option<(Instant, f64)>,
    first: bool,
    watch: drive::Watch,
    speeds: drive::Speeds,
    /// What never changes on an NVIDIA card: its limits and its best link. In the order of the library.
    fixed: Vec<Fixed>,
    /// When processes were listed last.
    listed: Option<Instant>,
}
type Fixed = (Option<f32>, Option<f32>, Option<(u32, u32)>);

impl Reader {
    fn new() -> Self {
        let sys = System::new_with_specifics(RefreshKind::nothing().with_cpu(CpuRefreshKind::everything()).with_memory(MemoryRefreshKind::everything()));
        let base = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").and_then(|k| k.get_value::<u32, _>("~MHz")).ok().map(|v| v as f32);
        let mut r = Self { sys, nvml: None, pdh: None, adapters: vec![], dxgi: None, lost: 0, base, net: None, own: None, first: true, watch: drive::Watch::start(), speeds: Default::default(), fixed: vec![], listed: None };
        r.open_cards();
        r
    }

    /// Also after the graphics driver was replaced or restarted: the old connections never answer again.
    fn open_cards(&mut self) {
        self.nvml = None; // closes it: opening twice gives back the dead one
        self.nvml = nvml_wrapper::Nvml::init().ok();
        self.fixed.clear();
        let (dxgi, adapters) = adapters();
        self.dxgi = dxgi;
        // a new counter query has no rates for one sample: only when something changed
        if self.pdh.is_some() && self.nvml.is_none() && adapters == self.adapters {
            return;
        }
        self.adapters = adapters;
        // one counter per process and engine, hundreds in all: only opened when a card needs it
        let by_nvml = self.nvml.as_ref().and_then(|n| n.device_count().ok()).unwrap_or(0) as usize;
        self.pdh = Pdh::open(self.adapters.len() > by_nvml);
    }

    fn read(&mut self, procs: bool, helper: u32) -> Snapshot {
        if reopen(self.lost) || self.dxgi.as_ref().is_some_and(|f| !unsafe { f.IsCurrent() }.as_bool()) {
            self.open_cards();
        }
        self.sys.refresh_cpu_all();
        self.sys.refresh_memory();
        let first = std::mem::take(&mut self.first); // rates need two samples
        let (mut drives, volumes) = self.watch.get();
        self.speeds.read(&mut drives);
        let (net_down, net_up) = self.net_rate();
        let pdh = self.pdh.as_ref().filter(|p| p.collect() && !first);
        let engines = pdh.map(Pdh::gpu_load).unwrap_or_default();
        let gpus = gpus(self.nvml.as_ref(), &self.adapters, &mut self.fixed, &engines);
        let silent = self.adapters.iter().any(|a| a.0.contains("NVIDIA")) && !gpus.iter().any(|g| !g.driver.is_empty() && (g.temp.is_some() || g.vram_used.is_some()));
        self.lost = if silent { self.lost.saturating_add(1) } else { 0 };
        let (busy, own_mem) = own_use(helper);
        let own_cpu = self.own.replace((Instant::now(), busy)).map(|(at, was)| (busy - was).max(0.0) as f32 / at.elapsed().as_secs_f32().max(0.001) / self.sys.cpus().len().max(1) as f32 * 100.0);
        let cpus = self.sys.cpus();
        // the performance counter says how far above or below the nominal clock the CPU runs
        let clock = |pct: Option<f64>| pct.zip(self.base.or(cpus.first().map(|c| c.frequency() as f32))).map(|(pct, base)| pct as f32 / 100.0 * base);
        let sum = |f: fn(&Drive) -> Option<f64>| drives.iter().filter_map(f).reduce(|a, b| a + b);
        let mut s = Snapshot {
            ready: !first,
            cpu_name: cpus.first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
            cores_physical: System::physical_core_count(),
            cpu_load: (!first).then(|| self.sys.global_cpu_usage()),
            cores: cpus.iter().map(|c| c.cpu_usage()).collect(),
            cpu_clock: clock(pdh.and_then(|p| p.value(p.perf))),
            cpu_clock_max: clock(pdh.and_then(|p| p.each(p.core_perf).into_iter().filter(|c| !c.0.contains("_Total")).map(|c| c.1).reduce(f64::max))),
            ram_used: self.sys.used_memory(),
            ram_total: self.sys.total_memory(),
            page_used: pdh.and_then(|p| p.value(p.page)).map(|pct| (pct / 100.0 * self.sys.total_swap() as f64) as u64),
            page_total: self.sys.total_swap(),
            gpus,
            disk_activity: drives.iter().filter_map(|d| d.busy).reduce(f32::max),
            disk_read: sum(|d| d.read),
            disk_write: sum(|d| d.write),
            drives,
            volumes,
            dpc: pdh.and_then(|p| p.value(p.dpc)).map(|v| v as f32),
            isr: pdh.and_then(|p| p.value(p.isr)).map(|v| v as f32),
            kernel_peak: pdh.and_then(|p| peak(&p.each(p.core_dpc), &p.each(p.core_isr))),
            dpcs: pdh.and_then(|p| p.value(p.dpcs)).map(|v| v as f32),
            interrupts: pdh.and_then(|p| p.value(p.interrupts)).map(|v| v as f32),
            net_down,
            net_up,
            procs: vec![],
            os: System::long_os_version().unwrap_or_default(),
            host: System::host_name().unwrap_or_default(),
            uptime: System::uptime(),
            own_cpu,
            own_mem,
            ..Default::default()
        };
        s.procs_cpu = procs && self.listed.is_some_and(|t| t.elapsed() < Duration::from_secs(4));
        self.listed = procs.then(Instant::now);
        if procs {
            self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cpu().with_memory().with_exe(UpdateKind::Never));
            let n = s.cores.len().max(1) as f32;
            s.procs = self.sys.processes().values().map(|p| Proc { pid: p.pid().as_u32(), name: p.name().to_string_lossy().into_owned(), cpu: p.cpu_usage() / n, mem: p.memory() }).collect();
        }
        s
    }

    fn net_rate(&mut self) -> (Option<f64>, Option<f64>) {
        let Some((rx, tx)) = net_totals() else { return (None, None) };
        let now = Instant::now();
        let r = self.net.map(|(t, r0, t0)| {
            let s = now.duration_since(t).as_secs_f64().max(0.001);
            // an adapter that went away makes the total drop: that is not a negative rate
            (rx.checked_sub(r0).map(|d| d as f64 / s), tx.checked_sub(t0).map(|d| d as f64 / s))
        });
        self.net = Some((now, rx, tx));
        r.unwrap_or((None, None))
    }
}

fn gpus(nvml: Option<&nvml_wrapper::Nvml>, adapters: &[(String, u64, u64)], fixed: &mut Vec<Fixed>, engines: &HashMap<u64, f32>) -> Vec<Gpu> {
    use nvml_wrapper::bitmasks::device::ThrottleReasons as T;
    use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor, TemperatureThreshold};
    const HELD: [(T, &str); 7] = [(T::SW_POWER_CAP, "swPowerCap"), (T::HW_SLOWDOWN, "hwSlowdown"), (T::SYNC_BOOST, "syncBoost"), (T::SW_THERMAL_SLOWDOWN, "swThermal"), (T::HW_THERMAL_SLOWDOWN, "hwThermal"), (T::HW_POWER_BRAKE_SLOWDOWN, "hwPowerBrake"), (T::DISPLAY_CLOCK_SETTING, "displayClock")];
    let mut nv: Vec<Gpu> = vec![];
    if let Some(n) = nvml {
        let driver = n.sys_driver_version().unwrap_or_default();
        for i in 0..n.device_count().unwrap_or(0) {
            let Ok(d) = n.device_by_index(i) else { continue };
            let mem = d.memory_info().ok();
            if fixed.len() <= nv.len() {
                let limit = |t| d.temperature_threshold(t).ok().map(|t| t as f32).filter(|t| (50.0..120.0).contains(t));
                let (warm, hot) = (limit(TemperatureThreshold::GpuMax), limit(TemperatureThreshold::Slowdown));
                // some cards give the same number, or a lower one, for the second
                let hot = hot.filter(|h| warm.is_none_or(|w| *h > w)).or(warm.map(|w| w + 3.0));
                fixed.push((warm, hot, d.max_pcie_link_gen().ok().zip(d.max_pcie_link_width().ok())));
            }
            let (warm, hot, pcie_max) = fixed[nv.len()];
            nv.push(Gpu {
                name: d.name().unwrap_or_default(),
                load: d.utilization_rates().ok().map(|u| u.gpu as f32),
                // 0 while the driver restarts or the card of a laptop sleeps
                temp: d.temperature(TemperatureSensor::Gpu).ok().map(|t| t as f32).filter(|t| (1.0..=130.0).contains(t)),
                clock: d.clock_info(Clock::Graphics).ok().map(|c| c as f32),
                mem_clock: d.clock_info(Clock::Memory).ok().map(|c| c as f32),
                power: d.power_usage().ok().map(|w| w as f32 / 1000.0),
                power_limit: d.enforced_power_limit().ok().map(|w| w as f32 / 1000.0),
                fan: d.fan_speed(0).ok().map(|f| f as f32),
                vram_used: mem.as_ref().map(|m| m.used),
                vram_total: mem.as_ref().map(|m| m.total),
                driver: driver.clone(),
                warm,
                hot,
                pcie: d.current_pcie_link_gen().ok().zip(d.current_pcie_link_width().ok()),
                pcie_max,
                encoder: d.encoder_utilization().ok().map(|u| u.utilization as f32),
                decoder: d.decoder_utilization().ok().map(|u| u.utilization as f32),
                held: d.current_throttle_reasons().ok().map(|r| HELD.into_iter().filter(|(b, _)| r.contains(*b)).map(|(_, s)| s).collect()),
                ..Default::default()
            });
        }
    }
    // AMD, Intel and anything NVML did not list: name and memory from DXGI, load from Windows' own counters
    let mut left: Vec<&(String, u64, u64)> = adapters.iter().collect();
    for g in &nv {
        if let Some(i) = left.iter().position(|a| a.0.contains(&g.name) || g.name.contains(&a.0)) {
            left.remove(i);
        }
    }
    nv.extend(left.into_iter().map(|(name, vram, luid)| Gpu { name: name.clone(), vram_total: (*vram > 0).then_some(*vram), load: engines.get(luid).copied(), ..Default::default() }));
    nv
}

/// The graphics library is opened again after 5 silent samples, then once a minute.
fn reopen(lost: u32) -> bool {
    lost == 5 || (lost > 0 && lost % 60 == 0)
}

/// Core with the highest DPC + ISR time.
fn peak(dpc: &[(String, f64)], isr: &[(String, f64)]) -> Option<(String, f32)> {
    dpc.iter().filter(|d| d.0 != "_Total").filter_map(|(n, d)| Some((n.clone(), (d + isr.iter().find(|i| i.0 == *n)?.1) as f32))).max_by(|a, b| a.1.total_cmp(&b.1))
}

/// Seconds of processor time so far and bytes in RAM of this process and of the sensor reader it started (0 = none).
fn own_use(helper: u32) -> (f64, u64) {
    use windows::Win32::System::{ProcessStatus::*, Threading::*};
    let of = |p: HANDLE| unsafe {
        let (mut a, mut b, mut kernel, mut user) = Default::default();
        let _ = GetProcessTimes(p, &mut a, &mut b, &mut kernel, &mut user);
        let mut m = PROCESS_MEMORY_COUNTERS::default();
        let _ = K32GetProcessMemoryInfo(p, &mut m, size_of_val(&m) as u32);
        let s = |t: windows::Win32::Foundation::FILETIME| ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 1e7;
        (s(kernel) + s(user), m.WorkingSetSize as u64)
    };
    let me = of(unsafe { GetCurrentProcess() });
    let child = (helper != 0).then(|| unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, helper) }.ok().map(Handle)).flatten().map_or((0.0, 0), |h| of(h.0));
    (me.0 + child.0, me.1 + child.1)
}

/// Bytes of the physical adapters only: VPN and virtual switches would count the same traffic twice.
fn net_totals() -> Option<(u64, u64)> {
    unsafe {
        let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut t).is_err() || t.is_null() {
            return None;
        }
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        let sum = rows.iter().filter(|r| r.InterfaceAndOperStatusFlags._bitfield & 0b11 == 0b01).fold((0u64, 0u64), |a, r| (a.0 + r.InOctets, a.1 + r.OutOctets));
        FreeMibTable(t.cast());
        Some(sum)
    }
}

fn adapters() -> (Option<IDXGIFactory1>, Vec<(String, u64, u64)>) {
    let mut out: Vec<(String, u64, u64)> = vec![];
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return (None, out) };
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            let Ok(d) = a.GetDesc1() else { continue };
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let name = String::from_utf16_lossy(&d.Description).trim_end_matches('\0').trim().to_string();
            let luid = (u64::from(d.AdapterLuid.HighPart as u32) << 32) | u64::from(d.AdapterLuid.LowPart);
            if !out.iter().any(|x| x.2 == luid) {
                out.push((name, d.DedicatedVideoMemory as u64, luid));
            }
        }
        (Some(f), out)
    }
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// Windows performance counters, by their English names so they work in every language.
struct Pdh {
    q: PDH_HQUERY,
    dpc: PDH_HCOUNTER,
    isr: PDH_HCOUNTER,
    core_dpc: PDH_HCOUNTER,
    core_isr: PDH_HCOUNTER,
    page: PDH_HCOUNTER,
    dpcs: PDH_HCOUNTER,
    interrupts: PDH_HCOUNTER,
    perf: PDH_HCOUNTER,
    core_perf: PDH_HCOUNTER,
    gpu: PDH_HCOUNTER,
}
unsafe impl Send for Pdh {}

impl Pdh {
    fn open(gpu: bool) -> Option<Self> {
        unsafe {
            let mut q = PDH_HQUERY::default();
            if PdhOpenQueryW(PCWSTR::null(), 0, &mut q) != 0 {
                return None;
            }
            let add = |p: &str| {
                let mut c = PDH_HCOUNTER::default();
                PdhAddEnglishCounterW(q, &HSTRING::from(p), 0, &mut c);
                c // stays null when the counter does not exist: reads as "no value"
            };
            Some(Self {
                q,
                dpc: add(r"\Processor(_Total)\% DPC Time"),
                isr: add(r"\Processor(_Total)\% Interrupt Time"),
                core_dpc: add(r"\Processor(*)\% DPC Time"),
                core_isr: add(r"\Processor(*)\% Interrupt Time"),
                page: add(r"\Paging File(_Total)\% Usage"),
                dpcs: add(r"\Processor(_Total)\DPCs Queued/sec"),
                interrupts: add(r"\Processor(_Total)\Interrupts/sec"),
                perf: add(r"\Processor Information(_Total)\% Processor Performance"),
                core_perf: add(r"\Processor Information(*)\% Processor Performance"),
                gpu: if gpu { add(r"\GPU Engine(*)\Utilization Percentage") } else { PDH_HCOUNTER::default() },
            })
        }
    }
    fn collect(&self) -> bool {
        unsafe { PdhCollectQueryData(self.q) == 0 }
    }
    fn value(&self, c: PDH_HCOUNTER) -> Option<f64> {
        if c.is_invalid() {
            return None;
        }
        unsafe {
            let mut v = PDH_FMT_COUNTERVALUE::default();
            (PdhGetFormattedCounterValue(c, PDH_FMT_DOUBLE, None, &mut v) == 0 && v.CStatus <= 1).then(|| v.Anonymous.doubleValue)
        }
    }
    /// Every instance of a counter opened with `*`.
    fn each(&self, c: PDH_HCOUNTER) -> Vec<(String, f64)> {
        if c.is_invalid() {
            return vec![];
        }
        unsafe {
            let (mut size, mut n) = (0u32, 0u32);
            PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut n, None);
            if size == 0 {
                return vec![];
            }
            let mut buf = vec![0u64; size as usize / 8 + 1];
            let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut size, &mut n, Some(items)) != 0 {
                return vec![];
            }
            std::slice::from_raw_parts(items, n as usize).iter().filter(|it| it.FmtValue.CStatus <= 1).map(|it| (it.szName.to_string().unwrap_or_default(), it.FmtValue.Anonymous.doubleValue)).collect()
        }
    }
    /// Load per adapter (LUID): each engine type is summed over the processes and the busiest type counts, like Task Manager.
    fn gpu_load(&self) -> HashMap<u64, f32> {
        let mut engines: HashMap<(u64, String), f32> = HashMap::new();
        for (name, v) in self.each(self.gpu) {
            if let Some(k) = parse_engine(&name) {
                *engines.entry(k).or_default() += v as f32;
            }
        }
        let mut out = HashMap::new();
        for ((luid, _), v) in engines {
            let e: &mut f32 = out.entry(luid).or_default();
            *e = e.max(v.min(100.0));
        }
        out
    }
}

impl Drop for Pdh {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.q);
        }
    }
}

/// What tells a processor or a graphics card from the others, without the words of who makes it: "RTX 5060".
pub fn short_name(full: &str) -> String {
    let bare = ["(R)", "(TM)", "(r)", "(tm)", "®", "™"].iter().fold(full.to_string(), |s, m| s.replace(m, " ")).replace("Radeon RX", "RX");
    let count = |w: &str| ["st", "nd", "rd", "th"].iter().any(|e| w.strip_suffix(e).is_some_and(|n| n.parse::<u8>().is_ok()));
    let noise = |w: &&str| !["NVIDIA", "GeForce", "AMD", "Intel", "CPU", "GPU", "Processor", "Gen"].contains(w) && !w.ends_with("-Core") && !w.ends_with("-Cores") && !count(w);
    let short: Vec<&str> = bare.split_whitespace().take_while(|w| !["@", "with", "w/"].contains(w)).filter(noise).collect();
    if short.is_empty() { full.trim().to_string() } else { short.join(" ") }
}

/// `pid_1234_luid_0x00000000_0x0000C2B8_phys_0_eng_0_engtype_3D` -> (LUID, engine)
fn parse_engine(name: &str) -> Option<(u64, String)> {
    let rest = name.split_once("luid_0x")?.1;
    let (hi, rest) = rest.split_once("_0x")?;
    let (lo, rest) = rest.split_once("_phys_")?;
    let luid = (u64::from_str_radix(hi, 16).ok()? << 32) | u64::from_str_radix(lo, 16).ok()?;
    Some((luid, rest.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readings_slow_down_only_when_nobody_needs_them() {
        assert_eq!([(false, false), (false, true), (true, false), (true, true)].map(|(rest, battery)| pace(rest, battery).as_secs()), [1, 1, 3, 5]);
        let (tx, rx) = std::sync::mpsc::channel();
        observe(|_| may_rest());
        let s = Sensors::start(move || _ = tx.send(Instant::now()));
        s.unseen(true);
        let mut last = rx.recv().unwrap();
        // the first ones come fast, and another test may take the word
        let slow = (0..15).any(|_| {
            let at = rx.recv_timeout(Duration::from_secs(60)).expect("a reading");
            at.duration_since(std::mem::replace(&mut last, at)) > Duration::from_millis(2500)
        });
        assert!(slow, "nobody looks and nobody needs them");
        s.unseen(false);
        rx.recv_timeout(Duration::from_millis(2500)).expect("back on the screen, at once");
    }
    #[test]
    fn a_page_that_fails_does_not_stop_the_readings() {
        let (tx, rx) = std::sync::mpsc::channel();
        observe(|_| panic!("on purpose"));
        observe(move |_| _ = tx.send(()));
        let _s = Sensors::start(|| {});
        for _ in 0..3 {
            rx.recv_timeout(Duration::from_secs(60)).expect("the readings go on");
        }
    }
    #[test]
    fn engine_names() {
        let (l, e) = parse_engine("pid_1234_luid_0x00000001_0x0000C2B8_phys_0_eng_0_engtype_3D").unwrap();
        assert_eq!((l, e.as_str()), (0x1_0000_C2B8, "0_eng_0_engtype_3D"));
        assert!(parse_engine("x").is_none());
    }
    #[test]
    fn names_fit_a_card() {
        for (full, short) in [
            ("NVIDIA GeForce RTX 5060 Ti", "RTX 5060 Ti"),
            ("AMD Ryzen 7 7800X3D 8-Core Processor", "Ryzen 7 7800X3D"),
            ("AMD Ryzen 5 5600G with Radeon Graphics", "Ryzen 5 5600G"),
            ("Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz", "Core i7-9700K"),
            ("13th Gen Intel(R) Core(TM) i5-13600K", "Core i5-13600K"),
            ("AMD Radeon(TM) Graphics", "Radeon Graphics"),
            ("Intel(R) UHD Graphics 770", "UHD Graphics 770"),
            ("AMD Ryzen Threadripper PRO 5995WX 64-Cores", "Ryzen Threadripper PRO 5995WX"),
            ("Intel(R) Core(TM) Ultra 7 265K", "Core Ultra 7 265K"),
            ("NVIDIA GeForce RTX 3060 Laptop GPU", "RTX 3060 Laptop"),
            ("AMD Radeon RX 6600", "RX 6600"),
            ("GPU", "GPU"),
            ("", ""),
        ] {
            assert_eq!(short_name(full), short);
        }
    }
    #[test]
    fn a_volume_without_room() {
        let v = |(free, total): (u64, u64)| Volume { mount: r"D:\".into(), free: free << 30, total: total << 30, ..Default::default() };
        let of = [(105, 931), (74, 954), (150, 3725), (20, 931), (4, 118), (30, 118), (0, 0)].map(|x| v(x).room());
        assert_eq!(of, [State::Healthy, State::Attention, State::Healthy, State::Failing, State::Failing, State::Healthy, State::Unknown]);
        assert_eq!(v((1, 2)).letter(), "D:");
    }
    #[test]
    fn busiest_core_and_reopening() {
        let v = |l: &[(&str, f64)]| l.iter().map(|x| (x.0.to_string(), x.1)).collect::<Vec<_>>();
        assert_eq!(peak(&v(&[("0", 1.0), ("3", 9.0), ("_Total", 90.0)]), &v(&[("0", 2.0), ("3", 1.5), ("_Total", 9.0)])), Some(("3".into(), 10.5)));
        assert_eq!(peak(&[], &[]), None);
        assert_eq!((0..=130).filter(|n| reopen(*n)).collect::<Vec<_>>(), [5, 60, 120]);
    }
    #[test]
    fn main_gpu_is_the_dedicated_one() {
        let g = |n: &str, v| Gpu { name: n.into(), vram_total: v, ..Default::default() };
        let s = Snapshot { gpus: vec![g("igpu", None), g("card", Some(8 << 30))], ..Default::default() };
        assert_eq!(s.main_gpu().unwrap().name, "card");
        assert_eq!(Snapshot::default().kernel(), None);
    }
    #[test]
    fn advanced_sensors_fill_only_what_is_missing() {
        let d = |m: &str, temp| Drive { model: m.into(), temp, ..Default::default() };
        let mut s = Snapshot { cpu_clock: Some(3000.0), gpus: vec![Gpu { name: "RTX 5060".into(), temp: Some(40.0), ..Default::default() }], drives: vec![d("A", None), d("B", Some(30.0)), d("TWIN", None), d("TWIN", None)], ..Default::default() };
        let card = lhm::Card { name: "NVIDIA RTX 5060".into(), temp: Some(99.0), hotspot: Some(55.0), ..Default::default() };
        let disk = |name: &str, temp| lhm::Disk { name: name.into(), temp: Some(temp), life: Some(97), hours: Some(500), written: Some(9), ..Default::default() };
        let rail = |card: &str| lhm::Rail { card: card.into(), id: "PCIE".into(), volts: Some(12.0), ..Default::default() };
        s.add(Arc::new(Advanced { cpu_temp: Some(60.0), core_clocks: vec![("a".into(), 4000.0), ("b".into(), 4500.0)], cards: vec![card], disks: vec![disk("A", 35.0), disk("B", 90.0), disk("TWIN", 50.0)], rails: vec![rail("NVIDIA RTX 5060"), rail("another")], ..Default::default() }));
        assert_eq!((s.cpu_temp, s.cpu_clock, s.cpu_clock_max, s.gpus[0].temp, s.gpus[0].hotspot, s.gpus[0].rails.len()), (Some(60.0), Some(3000.0), Some(4500.0), Some(40.0), Some(55.0), 1));
        assert_eq!(s.drives.iter().map(|d| d.temp).collect::<Vec<_>>(), [Some(35.0), Some(30.0), None, None]);
        assert_eq!(s.drives.iter().map(|d| (d.life(), d.smart.as_ref().and_then(|s| s.hours))).collect::<Vec<_>>(), [(Some(97), Some(500)), (Some(97), Some(500)), (None, None), (None, None)]);
        assert_eq!(s.row()[Metric::CpuTemp as usize], Some(60.0));
        s.add(Arc::new(Advanced { cards: vec![lhm::Card { name: "NVIDIA RTX 5060".into(), hotspot: Some(12.0), ..Default::default() }], ..Default::default() }));
        assert_eq!(s.gpus[0].hotspot, None, "a hot spot colder than the core is not one");
    }
    #[test]
    fn heats_come_with_the_limits_of_each_part() {
        let mut s = Snapshot {
            cpu_name: "Ryzen".into(),
            cpu_temp: Some(61.0),
            gpus: vec![Gpu { name: "RTX".into(), temp: Some(90.0), hotspot: Some(101.0), warm: Some(89.0), hot: Some(91.0), ..Default::default() }],
            // its second thermometer reads 66 on a cool drive: it is not here
            drives: vec![Drive { model: "NVMe".into(), bus: "NVMe", temp: Some(44.0), temps: vec![44.0, 66.0], warm: Some(75.0), hot: Some(80.0), ..Default::default() }],
            ..Default::default()
        };
        s.advanced = Some(Arc::new(Advanced { board: vec![("VRM MOS".into(), 70.0), ("Temperature #3".into(), 119.0)], modules: vec![("DIMM #1".into(), 41.0)], cpu_limit: Some(100.0), ..Default::default() }));
        let l = s.heats();
        assert_eq!(l.iter().map(|h| (h.of, h.value, h.state())).collect::<Vec<_>>(), [(Of::Gpu, 101.0, State::Failing), (Of::Gpu, 90.0, State::Attention), (Of::Board, 70.0, State::Healthy), (Of::Cpu, 61.0, State::Healthy), (Of::Drive, 44.0, State::Healthy), (Of::Memory, 41.0, State::Healthy)]);
        assert_eq!((l[3].warm, l[3].hot, l[3].own, l[4].own, l[0].own), (90.0, 100.0, true, true, false));
        assert!(Snapshot::default().heats().is_empty());
    }
    /// Reads the real machine: values must be present and in range where Windows always has them.
    #[test]
    fn the_memory_of_nvidia_as_on_the_box() {
        let of = |name: &str, c| Gpu { name: name.into(), mem_clock: Some(c), ..Default::default() }.mem_rate();
        assert_eq!([of("NVIDIA GeForce RTX 5060", 14001.0), of("GeForce RTX 3090", 9751.0), of("GeForce GTX 670", 3004.0)], [Some(28.0), Some(19.5), Some(6.0)]);
        assert_eq!([of("AMD Radeon RX 7800 XT", 2425.0), of("NVIDIA", 0.0)], [None; 2]);
    }
    #[test]
    fn reads_this_pc() {
        let mut r = Reader::new();
        let first = r.read(true, 0);
        assert!(first.procs.len() > 10 && !first.procs_cpu, "one reading says nothing about the processor");
        let t = Instant::now();
        while r.watch.get().0.is_empty() && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        r.read(false, 0);
        std::thread::sleep(Duration::from_millis(1100));
        assert!(!r.read(true, 0).procs_cpu);
        // somebody has to use the processor in between, and on a PC with everything in use a reading may come too late to count
        let t = Instant::now();
        let s = loop {
            let busy = Instant::now();
            while busy.elapsed() < Duration::from_millis(300) {
                std::hint::spin_loop();
            }
            let s = r.read(true, 0);
            if s.procs_cpu && s.procs.iter().any(|p| p.cpu > 0.0) {
                break s;
            }
            assert!(t.elapsed() < Duration::from_secs(20), "{} {}", s.procs_cpu, s.procs.len());
        };
        println!("{s:#?}", s = Snapshot { procs: vec![], ..s.clone() });
        assert!(s.ram_total > 1 << 30 && s.ram_used < s.ram_total);
        assert!((0.0..=100.0).contains(&s.cpu_load.unwrap()));
        assert!(!s.volumes.is_empty() && s.procs.len() > 10);
        assert!((0.0..=100.0).contains(&s.disk_activity.unwrap()) && s.kernel_peak.as_ref().is_some_and(|p| p.1 >= s.kernel().unwrap() - 0.1) && s.cpu_clock.is_some_and(|c| c > 300.0) && s.cpu_clock_max.zip(s.cpu_clock).is_some_and(|(max, mean)| max >= mean - 10.0)); // two counters: with every core full they differ by about 1 MHz
        assert!(s.page_total == 0 || s.page_used.is_some_and(|u| u <= s.page_total));
        assert!((0.0..=100.0).contains(&s.kernel().unwrap()) && s.own_mem > 1 << 20 && s.own_cpu.is_some() && s.disk_read.is_some());
    }
}
