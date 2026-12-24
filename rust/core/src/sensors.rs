//! One background thread reads everything once a second. What the hardware does not report is `None`, never 0.
pub mod lhm;
use crate::history::{History, Metric, Row};
use lhm::Advanced;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::{CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System, UpdateKind};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::IO::DeviceIoControl;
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
}

#[derive(Clone, Default, Debug)]
pub struct Drive {
    pub model: String,
    pub bus: &'static str,
    pub size: Option<u64>,
    /// NVMe: percentage of the rated life already used (can pass 100).
    pub used: Option<u8>,
    pub temp: Option<f32>,
}

#[derive(Clone, Default, Debug)]
pub struct Volume {
    pub mount: String,
    pub label: String,
    pub fs: String,
    pub total: u64,
    pub free: u64,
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
    pub cpu_clock: Option<f32>,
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

impl Snapshot {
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
        // the fastest core; the performance counter is an average over all of them
        self.cpu_clock = a.core_clocks.iter().map(|c| c.1).reduce(f32::max).or(self.cpu_clock);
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
            (g.hotspot, g.mem_temp, g.fan_rpm) = (c.hotspot, c.memory, c.fan_rpm);
        }
        for i in 0..self.drives.len() {
            let name = self.drives[i].model.clone();
            let same = |m: &str| m.contains(&name) || name.contains(m);
            // equal models cannot be told apart here: better no reading than the neighbour's
            if self.drives[i].temp.is_none() && self.drives.iter().filter(|d| d.model == name).count() == 1 {
                let mut hits = a.disks.iter().filter(|d| same(&d.0));
                self.drives[i].temp = hits.next().map(|d| d.1).filter(|_| hits.next().is_none());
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
    /// clears it and the page asks again when it is drawn, so a minimised window stops the listing.
    pub want_procs: Arc<AtomicBool>,
    pub advanced: lhm::Client,
}

type Observer = Box<dyn FnMut(&Snapshot) + Send>;
static OBSERVERS: Mutex<Vec<Observer>> = Mutex::new(Vec::new());
/// Calls `f` with every sample, on the sensor thread, whatever page is open. For alerts and recordings: keep it short.
pub fn observe(f: impl FnMut(&Snapshot) + Send + 'static) {
    OBSERVERS.lock().unwrap_or_else(|e| e.into_inner()).push(Box::new(f));
}

impl Sensors {
    pub fn start(repaint: impl Fn() + Send + 'static) -> Self {
        let s = Self { shared: Default::default(), want_procs: Default::default(), advanced: lhm::Client::start() };
        let (shared, want, advanced) = (s.shared.clone(), s.want_procs.clone(), s.advanced.clone());
        std::thread::Builder::new().name("sensors".into()).spawn(move || {
            let mut r = Reader::new();
            let start = Instant::now();
            let mut left = 0; // one slow frame must not empty the list
            loop {
                let t = Instant::now();
                left = if want.swap(false, Relaxed) { 3 } else { i32::max(left - 1, 0) };
                let mut snap = r.read(left > 0, advanced.helper());
                if let Some(a) = advanced.sample() {
                    snap.add(a);
                }
                for f in OBSERVERS.lock().unwrap_or_else(|e| e.into_inner()).iter_mut() {
                    f(&snap);
                }
                {
                    let mut g = shared.lock().unwrap_or_else(|e| e.into_inner());
                    g.1.push(start.elapsed().as_secs_f64(), snap.row());
                    g.0 = snap;
                }
                repaint();
                std::thread::sleep(Duration::from_secs(1).saturating_sub(t.elapsed()));
            }
        }).expect("the sensor thread starts");
        s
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
    tick: u64,
    drives: Vec<Drive>,
    volumes: Vec<Volume>,
}

impl Reader {
    fn new() -> Self {
        let sys = System::new_with_specifics(RefreshKind::nothing().with_cpu(CpuRefreshKind::everything()).with_memory(MemoryRefreshKind::everything()));
        let base = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").and_then(|k| k.get_value::<u32, _>("~MHz")).ok().map(|v| v as f32);
        let mut r = Self { sys, nvml: None, pdh: None, adapters: vec![], dxgi: None, lost: 0, base, net: None, own: None, tick: 0, drives: vec![], volumes: vec![] };
        r.open_cards();
        r
    }

    /// Also after the graphics driver was replaced or restarted: the old connections never answer again.
    fn open_cards(&mut self) {
        self.nvml = None; // closes it: opening twice gives back the dead one
        self.nvml = nvml_wrapper::Nvml::init().ok();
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
        // temperatures and free space move slowly
        if self.tick % 5 == 0 {
            self.drives = drives();
            self.volumes = volumes();
        }
        self.tick += 1;
        let first = self.tick == 1; // rates need two samples
        let (net_down, net_up) = self.net_rate();
        let pdh = self.pdh.as_ref().filter(|p| p.collect() && !first);
        let engines = pdh.map(Pdh::gpu_load).unwrap_or_default();
        let gpus = self.gpus(&engines);
        let silent = self.adapters.iter().any(|a| a.0.contains("NVIDIA")) && !gpus.iter().any(|g| !g.driver.is_empty() && (g.temp.is_some() || g.vram_used.is_some()));
        self.lost = if silent { self.lost.saturating_add(1) } else { 0 };
        let (busy, own_mem) = own_use(helper);
        let own_cpu = self.own.replace((Instant::now(), busy)).map(|(at, was)| (busy - was).max(0.0) as f32 / at.elapsed().as_secs_f32().max(0.001) / self.sys.cpus().len().max(1) as f32 * 100.0);
        let cpus = self.sys.cpus();
        let mut s = Snapshot {
            ready: !first,
            cpu_name: cpus.first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
            cores_physical: System::physical_core_count(),
            cpu_load: (!first).then(|| self.sys.global_cpu_usage()),
            cores: cpus.iter().map(|c| c.cpu_usage()).collect(),
            // the performance counter says how far above or below the nominal clock the CPU runs
            cpu_clock: pdh.and_then(|p| p.value(p.perf)).zip(self.base.or(cpus.first().map(|c| c.frequency() as f32))).map(|(pct, base)| pct as f32 / 100.0 * base),
            ram_used: self.sys.used_memory(),
            ram_total: self.sys.total_memory(),
            page_used: pdh.and_then(|p| p.value(p.page)).map(|pct| (pct / 100.0 * self.sys.total_swap() as f64) as u64),
            page_total: self.sys.total_swap(),
            gpus,
            drives: self.drives.clone(),
            volumes: self.volumes.clone(),
            disk_activity: pdh.and_then(|p| p.each(p.disk_idle).into_iter().filter(|d| d.0 != "_Total").map(|d| (100.0 - d.1 as f32).clamp(0.0, 100.0)).reduce(f32::max)),
            disk_read: pdh.and_then(|p| p.value(p.disk_read)),
            disk_write: pdh.and_then(|p| p.value(p.disk_write)),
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
        if procs {
            self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cpu().with_memory().with_exe(UpdateKind::Never));
            let n = s.cores.len().max(1) as f32;
            s.procs = self.sys.processes().values().map(|p| Proc { pid: p.pid().as_u32(), name: p.name().to_string_lossy().into_owned(), cpu: p.cpu_usage() / n, mem: p.memory() }).collect();
        }
        s
    }

    fn gpus(&self, engines: &HashMap<u64, f32>) -> Vec<Gpu> {
        use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
        let mut nv: Vec<Gpu> = vec![];
        if let Some(n) = &self.nvml {
            let driver = n.sys_driver_version().unwrap_or_default();
            for i in 0..n.device_count().unwrap_or(0) {
                let Ok(d) = n.device_by_index(i) else { continue };
                let mem = d.memory_info().ok();
                nv.push(Gpu {
                    name: d.name().unwrap_or_default(),
                    load: d.utilization_rates().ok().map(|u| u.gpu as f32),
                    temp: d.temperature(TemperatureSensor::Gpu).ok().map(|t| t as f32),
                    clock: d.clock_info(Clock::Graphics).ok().map(|c| c as f32),
                    mem_clock: d.clock_info(Clock::Memory).ok().map(|c| c as f32),
                    power: d.power_usage().ok().map(|w| w as f32 / 1000.0),
                    power_limit: d.enforced_power_limit().ok().map(|w| w as f32 / 1000.0),
                    fan: d.fan_speed(0).ok().map(|f| f as f32),
                    vram_used: mem.as_ref().map(|m| m.used),
                    vram_total: mem.as_ref().map(|m| m.total),
                    driver: driver.clone(),
                    ..Default::default()
                });
            }
        }
        // AMD, Intel and anything NVML did not list: name and memory from DXGI, load from Windows' own counters
        let mut left: Vec<&(String, u64, u64)> = self.adapters.iter().collect();
        for g in &nv {
            if let Some(i) = left.iter().position(|a| a.0.contains(&g.name) || g.name.contains(&a.0)) {
                left.remove(i);
            }
        }
        nv.extend(left.into_iter().map(|(name, vram, luid)| Gpu { name: name.clone(), vram_total: (*vram > 0).then_some(*vram), load: engines.get(luid).copied(), ..Default::default() }));
        nv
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

fn volumes() -> Vec<Volume> {
    sysinfo::Disks::new_with_refreshed_list().iter().map(|d| Volume { mount: d.mount_point().to_string_lossy().into_owned(), label: d.name().to_string_lossy().into_owned(), fs: d.file_system().to_string_lossy().into_owned(), total: d.total_space(), free: d.available_space() }).collect()
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const IOCTL_DISK_GET_DRIVE_GEOMETRY_EX: u32 = 0x0007_00A0;

/// Physical drives. The handle asks for no access rights, so this works without administrator and cannot write.
fn drives() -> Vec<Drive> {
    let mut out = vec![];
    for n in 0..32 {
        let path = HSTRING::from(format!("\\\\.\\PhysicalDrive{n}"));
        let Ok(h) = (unsafe { CreateFileW(&path, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }) else { continue };
        let h = Handle(h);
        let mut d = Drive { model: format!("Disk {n}"), bus: "", ..Default::default() };
        // StorageDeviceProperty (0)
        if let Some(b) = query(&h, 0) {
            let u32_at = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize;
            let text = |o: usize| if o == 0 || o >= b.len() { String::new() } else { b[o..].iter().take_while(|c| **c != 0).map(|c| *c as char).collect::<String>().trim().to_string() };
            let name = format!("{} {}", text(u32_at(12)), text(u32_at(16)));
            if !name.trim().is_empty() {
                d.model = name.trim().to_string();
            }
            d.bus = match u32_at(28) { 3 => "ATA", 7 => "USB", 8 => "RAID", 10 => "SAS", 11 => "SATA", 12 => "SD", 14 | 15 => "Virtual", 17 => "NVMe", _ => "" };
        }
        // StorageDeviceTemperatureProperty (52): header 16 bytes, then one entry per sensor with the reading at +2
        if let Some(b) = query(&h, 52) {
            let count = u16::from_le_bytes([b[12], b[13]]) as usize;
            d.temp = (0..count.min(8)).filter_map(|i| {
                let o = 24 + i * 16 + 2;
                let t = i16::from_le_bytes([*b.get(o)?, *b.get(o + 1)?]);
                (1..120).contains(&t).then_some(f32::from(t))
            }).reduce(f32::max);
        }
        if let Some((t, used)) = (d.bus == "NVMe").then(|| nvme_health(&h)).flatten() {
            d.temp = d.temp.or(Some(t));
            d.used = Some(used);
        }
        let mut geo = [0u8; 256];
        let mut got = 0;
        if unsafe { DeviceIoControl(h.0, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, None, 0, Some(geo.as_mut_ptr().cast()), 256, Some(&mut got), None) }.is_ok() && got >= 32 {
            d.size = Some(u64::from_le_bytes(geo[24..32].try_into().unwrap()));
        }
        out.push(d);
    }
    out
}

/// NVMe SMART / Health log (page 2): temperature in Celsius and the share of the rated life already used.
fn nvme_health(h: &Handle) -> Option<(f32, u8)> {
    const DATA: usize = 48; // 8-byte descriptor + 40-byte STORAGE_PROTOCOL_SPECIFIC_DATA
    let mut b = [0u8; DATA + 512];
    // StorageDeviceProtocolSpecificProperty, standard query, NVMe, log page, page 2, sub value 0, offset, length
    for (i, v) in [50u32, 0, 3, 2, 2, 0, 40, 512].iter().enumerate() {
        b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    let mut got = 0;
    let len = b.len() as u32;
    let p = b.as_mut_ptr();
    unsafe { DeviceIoControl(h.0, IOCTL_STORAGE_QUERY_PROPERTY, Some(p.cast_const().cast()), len, Some(p.cast()), len, Some(&mut got), None) }.ok()?;
    if (got as usize) < b.len() {
        return None;
    }
    parse_nvme_health(&b[DATA..])
}

fn parse_nvme_health(log: &[u8]) -> Option<(f32, u8)> {
    let kelvin = i32::from(u16::from_le_bytes([log[1], log[2]]));
    let c = kelvin - 273;
    (1..120).contains(&c).then_some((c as f32, log[5]))
}

fn query(h: &Handle, property: u32) -> Option<Vec<u8>> {
    let mut q = [0u8; 12];
    q[..4].copy_from_slice(&property.to_le_bytes());
    let mut b = vec![0u8; 1024];
    let mut got = 0;
    unsafe { DeviceIoControl(h.0, IOCTL_STORAGE_QUERY_PROPERTY, Some(q.as_ptr().cast()), 12, Some(b.as_mut_ptr().cast()), 1024, Some(&mut got), None) }.ok()?;
    (got >= 32).then_some(b)
}

/// Windows performance counters, by their English names so they work in every language.
struct Pdh {
    q: PDH_HQUERY,
    disk_idle: PDH_HCOUNTER,
    disk_read: PDH_HCOUNTER,
    disk_write: PDH_HCOUNTER,
    dpc: PDH_HCOUNTER,
    isr: PDH_HCOUNTER,
    core_dpc: PDH_HCOUNTER,
    core_isr: PDH_HCOUNTER,
    page: PDH_HCOUNTER,
    dpcs: PDH_HCOUNTER,
    interrupts: PDH_HCOUNTER,
    perf: PDH_HCOUNTER,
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
                disk_idle: add(r"\PhysicalDisk(*)\% Idle Time"),
                disk_read: add(r"\PhysicalDisk(_Total)\Disk Read Bytes/sec"),
                disk_write: add(r"\PhysicalDisk(_Total)\Disk Write Bytes/sec"),
                dpc: add(r"\Processor(_Total)\% DPC Time"),
                isr: add(r"\Processor(_Total)\% Interrupt Time"),
                core_dpc: add(r"\Processor(*)\% DPC Time"),
                core_isr: add(r"\Processor(*)\% Interrupt Time"),
                page: add(r"\Paging File(_Total)\% Usage"),
                dpcs: add(r"\Processor(_Total)\DPCs Queued/sec"),
                interrupts: add(r"\Processor(_Total)\Interrupts/sec"),
                perf: add(r"\Processor Information(_Total)\% Processor Performance"),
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
    fn engine_names() {
        let (l, e) = parse_engine("pid_1234_luid_0x00000001_0x0000C2B8_phys_0_eng_0_engtype_3D").unwrap();
        assert_eq!((l, e.as_str()), (0x1_0000_C2B8, "0_eng_0_engtype_3D"));
        assert!(parse_engine("x").is_none());
    }
    #[test]
    fn busiest_core_and_reopening() {
        let v = |l: &[(&str, f64)]| l.iter().map(|x| (x.0.to_string(), x.1)).collect::<Vec<_>>();
        assert_eq!(peak(&v(&[("0", 1.0), ("3", 9.0), ("_Total", 90.0)]), &v(&[("0", 2.0), ("3", 1.5), ("_Total", 9.0)])), Some(("3".into(), 10.5)));
        assert_eq!(peak(&[], &[]), None);
        assert_eq!((0..=130).filter(|n| reopen(*n)).collect::<Vec<_>>(), [5, 60, 120]);
    }
    #[test]
    fn nvme_log() {
        let mut l = [0u8; 512];
        assert_eq!(parse_nvme_health(&l), None);
        l[1..3].copy_from_slice(&315u16.to_le_bytes());
        l[5] = 7;
        assert_eq!(parse_nvme_health(&l), Some((42.0, 7)));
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
        s.add(Arc::new(Advanced { cpu_temp: Some(60.0), core_clocks: vec![("a".into(), 4000.0), ("b".into(), 4500.0)], cards: vec![card], disks: vec![("A".into(), 35.0), ("B".into(), 90.0), ("TWIN".into(), 50.0)], ..Default::default() }));
        assert_eq!((s.cpu_temp, s.cpu_clock, s.gpus[0].temp, s.gpus[0].hotspot), (Some(60.0), Some(4500.0), Some(40.0), Some(55.0)));
        assert_eq!(s.drives.iter().map(|d| d.temp).collect::<Vec<_>>(), [Some(35.0), Some(30.0), None, None]);
        assert_eq!(s.row()[Metric::CpuTemp as usize], Some(60.0));
    }
    /// Reads the real machine: values must be present and in range where Windows always has them.
    #[test]
    fn reads_this_pc() {
        let mut r = Reader::new();
        r.read(false, 0);
        std::thread::sleep(Duration::from_millis(1100));
        let s = r.read(true, 0);
        println!("{s:#?}", s = Snapshot { procs: vec![], ..s.clone() });
        assert!(s.ram_total > 1 << 30 && s.ram_used < s.ram_total);
        assert!((0.0..=100.0).contains(&s.cpu_load.unwrap()));
        assert!(!s.volumes.is_empty() && s.procs.len() > 10);
        assert!((0.0..=100.0).contains(&s.disk_activity.unwrap()) && s.kernel_peak.as_ref().is_some_and(|p| p.1 >= s.kernel().unwrap() - 0.1) && s.cpu_clock.is_some_and(|c| c > 300.0));
        assert!(s.page_total == 0 || s.page_used.is_some_and(|u| u <= s.page_total));
        assert!((0.0..=100.0).contains(&s.kernel().unwrap()) && s.own_mem > 1 << 20 && s.own_cpu.is_some() && s.disk_read.is_some());
    }
}
