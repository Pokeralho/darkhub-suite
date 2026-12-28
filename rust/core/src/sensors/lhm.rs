//! Advanced sensors: the shipped DarkHub.HwSensors.exe (LibreHardwareMonitor with the PawnIO driver) as a child
//! process, one JSON line per second. What the library invents without the driver is dropped here.
use crate::{proc, settings, sys};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub kind: String,
    pub name: String,
    pub value: f32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Hardware {
    pub kind: String,
    pub name: String,
    pub sensors: Vec<Reading>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub name: String,
    pub temp: Option<f32>,
    pub hotspot: Option<f32>,
    pub memory: Option<f32>,
    pub power: Option<f32>,
    pub fan_rpm: Option<f32>,
    pub fan_pct: Option<f32>,
    pub load: Option<f32>,
    pub clock: Option<f32>,
    pub mem_clock: Option<f32>,
    pub vram_used: Option<u64>,
}

/// What the library knows about a drive, also about many behind a USB adapter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    pub name: String,
    pub temp: Option<f32>,
    /// What is left, in %.
    pub life: Option<u8>,
    pub hours: Option<u64>,
    pub cycles: Option<u64>,
    /// Bytes since it was new.
    pub read: Option<u64>,
    pub written: Option<u64>,
}
/// Power that enters a graphics card through one connector: `id` as in the texts `rails.*`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rail {
    pub card: String,
    pub id: String,
    pub watts: Option<f32>,
    pub volts: Option<f32>,
    pub amps: Option<f32>,
}
impl Rail {
    /// A 12 V input under this is outside what a power supply may give.
    pub fn low(&self) -> bool {
        self.volts.is_some_and(|v| (6.0..11.4).contains(&v))
    }
}

/// One sample. Names and values of parts are pairs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Advanced {
    pub pawnio: bool,
    /// The driver answers: processor and motherboard readings are real.
    pub ring0: bool,
    pub cpu_temp: Option<f32>,
    pub cpu_power: Option<f32>,
    /// Temperature at which this processor starts to protect itself. Only Intel reports it.
    pub cpu_limit: Option<f32>,
    pub core_temps: Vec<(String, f32)>,
    pub core_clocks: Vec<(String, f32)>,
    pub cards: Vec<Card>,
    pub disks: Vec<Disk>,
    pub rails: Vec<Rail>,
    /// Temperatures of the memory modules, and of the motherboard with the names that it gives them.
    pub modules: Vec<(String, f32)>,
    pub board: Vec<(String, f32)>,
    pub fans: Vec<(String, f32)>,
    pub volts: Vec<(String, f32)>,
    /// Every sensor of every part.
    pub all: Vec<Hardware>,
}

/// `Core #3`, `CPU Core #3`, `P-Core #3`; with `ccd`, also `CCD1 (Tdie)` and `CCD #1`.
fn is_core(name: &str, ccd: bool) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let core = ["CPU ", "P-", "E-"].iter().find_map(|p| name.strip_prefix(p)).unwrap_or(name);
    core.strip_prefix("Core #").is_some_and(digits) || (ccd && (name.strip_prefix("CCD #").is_some_and(digits) || name.strip_prefix("CCD").and_then(|n| n.strip_suffix(" (Tdie)")).is_some_and(digits)))
}

/// "Warning Temperature", "Thermal Sensor High Limit", "Temperature Sensor Resolution": numbers about a thermometer, not readings.
fn is_reading(name: &str) -> bool {
    !["Warning", "Critical", "Limit", "Resolution", "Distance"].iter().any(|w| name.contains(w))
}

pub fn summarize(v: &Value) -> Advanced {
    let text = |v: &Value| v.as_str().unwrap_or("").trim().to_string();
    let pawnio = v["pawnio"].as_bool() == Some(true);
    let ring0 = pawnio && v["admin"].as_bool() != Some(false);
    let mut out = Advanced { pawnio, ring0, ..Default::default() };
    for hw in v["hw"].as_array().into_iter().flatten() {
        let (kind, name) = (text(&hw["kind"]), text(&hw["name"]));
        // without ring 0 the library answers with placeholders (0 W, a fixed voltage)
        if !ring0 && kind == "SuperIO" {
            continue;
        }
        let sensors: Vec<Reading> = hw["s"].as_array().into_iter().flatten().filter_map(|s| {
            let r = Reading { kind: text(&s[0]), name: text(&s[1]), value: s[2].as_f64().filter(|v| v.is_finite())? as f32 };
            // a probe that is not there answers 0, 255 or something below zero; a margin can really be 0
            let there = r.kind != "Temperature" || r.value > 0.0 && r.value <= 130.0 || r.value == 0.0 && r.name.contains("Distance");
            let real = there && (ring0 || kind != "Cpu" || !matches!(r.kind.as_str(), "Temperature" | "Power" | "Clock" | "Voltage" | "Current" | "Factor"));
            real.then_some(r)
        }).collect();
        let find = |k: &str, ok: &dyn Fn(&str) -> bool| sensors.iter().find(|s| s.kind == k && ok(&s.name)).map(|s| s.value);
        let of = |k: &'static str| sensors.iter().filter(move |s| s.kind == k);
        let warm = |v: &f32| *v > 0.0 && *v < 125.0;
        let some = |v: &f32| *v > 0.0;
        if kind == "Cpu" && ring0 {
            // "Distance to TjMax" is a margin, not a temperature
            out.cpu_temp = find("Temperature", &|n| matches!(n, "Core (Tctl/Tdie)" | "CPU Package" | "Core (Tctl)" | "Package")).filter(warm);
            out.cpu_power = find("Power", &|n| matches!(n, "Package" | "CPU Package")).filter(some);
            out.core_temps = of("Temperature").filter(|s| is_core(&s.name, true) && warm(&s.value)).map(|s| (s.name.clone(), s.value)).collect();
            out.cpu_limit = of("Temperature").filter_map(|s| {
                let core = s.name.strip_suffix(" Distance to TjMax")?;
                Some(s.value + find("Temperature", &|n| n == core)?)
            }).reduce(f32::max).filter(|v| (70.0..=115.0).contains(v));
            // the "(Effective)" clock counts sleep time, so an idle core reads a few MHz
            out.core_clocks = of("Clock").filter(|s| is_core(&s.name, false) && s.value > 0.0).map(|s| (s.name.clone(), s.value)).collect();
        } else if kind.starts_with("Gpu") {
            let t = |ok: &dyn Fn(&str) -> bool| find("Temperature", ok).filter(warm);
            out.cards.push(Card {
                name: name.clone(),
                temp: t(&|n| n == "GPU Core"),
                hotspot: t(&|n| n.contains("Hot Spot") || n.contains("HotSpot")),
                memory: t(&|n| matches!(n, "GPU Memory" | "GPU Memory Junction")),
                power: find("Power", &|n| matches!(n, "GPU Package" | "GPU Power" | "GPU Core")).filter(some),
                fan_rpm: find("Fan", &|n| n.contains("GPU Fan")),
                fan_pct: find("Control", &|n| n.starts_with("GPU Fan")),
                load: find("Load", &|n| n == "GPU Core"),
                clock: find("Clock", &|n| n == "GPU Core").filter(some),
                mem_clock: find("Clock", &|n| n == "GPU Memory").filter(some),
                vram_used: find("SmallData", &|n| n == "GPU Memory Used").or(find("SmallData", &|n| n == "D3D Dedicated Memory Used")).filter(some).map(|mb| (f64::from(mb) * 1048576.0) as u64),
            });
        } else if kind == "Storage" {
            // hours and counts stay at 0, and life at -1, when the drive does not say
            let count = |n: &str| find("Factor", &|x| x == n).filter(|v| *v > 0.0).map(|v| v as u64);
            let bytes = |n: &str| find("Data", &|x| x == n).filter(|v| *v > 0.0).map(|v| (f64::from(v) * 1_073_741_824.0) as u64);
            let life = find("Level", &|n| n == "Life").filter(|v| (0.0..=100.0).contains(v)).map(|v| v as u8);
            out.disks.push(Disk { name: name.clone(), temp: find("Temperature", &is_reading).filter(|v| *v > 0.0 && *v < 120.0), life, hours: count("Power On Hours"), cycles: count("Power On Count"), read: bytes("Data Read"), written: bytes("Data Written") });
        } else if kind == "Memory" {
            out.modules.extend(of("Temperature").filter(|s| is_reading(&s.name) && (5.0..=110.0).contains(&s.value)).map(|s| (if s.name.contains("DIMM") { s.name.clone() } else { format!("{name} {}", s.name) }, s.value)));
        }
        if matches!(kind.as_str(), "SuperIO" | "Motherboard" | "EmbeddedController") {
            out.board.extend(of("Temperature").filter(|s| is_reading(&s.name) && (5.0..=110.0).contains(&s.value)).map(|s| (s.name.clone(), s.value)));
        }
        if kind == "SuperIO" {
            out.fans.extend(of("Fan").filter(|s| s.value > 0.0).map(|s| (s.name.clone(), s.value)));
            out.volts.extend(of("Voltage").filter(|s| s.value > 0.1 && s.value < 30.0).map(|s| (s.name.clone(), s.value)));
        }
        if !sensors.is_empty() {
            out.all.push(Hardware { kind, name, sensors });
        }
    }
    for g in v["nvrails"].as_array().into_iter().flatten() {
        out.rails.extend(g["rails"].as_array().into_iter().flatten().map(|r| {
            let n = |k: &str| r[k].as_f64().map(|v| v as f32);
            Rail { card: text(&g["name"]), id: text(&r["id"]), watts: n("w"), volts: n("v"), amps: n("a") }
        }));
    }
    out
}

#[derive(Default, Debug)]
struct State {
    last: Option<(Instant, Arc<Advanced>)>,
    error: Option<String>,
}

/// On by default; turning it off is remembered.
#[derive(Clone, Default)]
pub struct Client {
    on: Arc<AtomicBool>,
    /// Ends the running helper so that it starts again (after the driver is installed).
    stop: Arc<AtomicBool>,
    /// Process number of the running helper, 0 without one.
    helper: Arc<AtomicU32>,
    /// Milliseconds between two of its readings.
    every: Arc<AtomicU32>,
    state: Arc<Mutex<State>>,
}

const SETTING: &str = "hwsensors";
const FRESH: Duration = Duration::from_secs(10);

impl Client {
    pub fn start() -> Self {
        let on = settings::load::<Value>(SETTING)["enabled"].as_bool().or_else(|| {
            let old = std::fs::read(settings::electron_dir().join("hwsensors.json")).ok()?;
            serde_json::from_slice::<Value>(&old).ok()?["enabled"].as_bool()
        });
        let c = Self { on: Arc::new(AtomicBool::new(on.unwrap_or(true))), ..Default::default() };
        let me = c.clone();
        std::thread::Builder::new().name("advanced sensors".into()).spawn(move || me.supervise()).expect("the thread starts");
        c
    }
    /// Without a helper, for a picture that stands still.
    pub fn still(on: bool) -> Self {
        Self { on: Arc::new(AtomicBool::new(on)), ..Default::default() }
    }
    pub fn enabled(&self) -> bool {
        self.on.load(Relaxed)
    }
    pub fn set_enabled(&self, on: bool) {
        settings::save_later(SETTING, &serde_json::json!({ "enabled": on }));
        self.on.store(on, Relaxed);
        self.restart(); // also when it is on again: the failures counted before do not count any more
    }
    pub fn restart(&self) {
        self.lock().error = None; // who asked sees it trying, and not the failure of before
        self.stop.store(true, Relaxed);
    }
    pub fn helper(&self) -> u32 {
        self.helper.load(Relaxed)
    }
    pub(super) fn pace(&self, every: Duration) {
        self.every.store(every.as_millis() as u32, Relaxed);
    }
    /// The latest sample, if it is not old.
    pub fn sample(&self) -> Option<Arc<Advanced>> {
        self.lock().last.as_ref().filter(|l| l.0.elapsed() < FRESH).map(|l| l.1.clone())
    }
    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn supervise(self) {
        std::thread::sleep(Duration::from_millis(1500)); // the window comes first: starting it reads a lot from the disk
        let mut failures = 0;
        loop {
            // a helper that keeps failing is not started forever: only when the user turns it off and on
            if !self.enabled() || failures >= 3 {
                if !self.enabled() {
                    failures = 0;
                    *self.lock() = State::default();
                }
                if self.stop.swap(false, Relaxed) {
                    failures = 0;
                }
                std::thread::sleep(Duration::from_millis(300));
                continue;
            }
            self.stop.store(false, Relaxed);
            let started = Instant::now();
            let why = match checked_exe() {
                Err(e) => {
                    failures = 3;
                    e
                }
                Ok(exe) => {
                    let mut good = false;
                    let why = self.read_from(&exe, &mut good);
                    failures = if good && started.elapsed() > Duration::from_secs(60) { 0 } else { failures + 1 };
                    let Some(why) = why else {
                        failures = 0;
                        continue;
                    };
                    why
                }
            };
            self.lock().error = Some(why);
            std::thread::sleep(Duration::from_secs(5));
        }
    }

    /// Reads until it ends or `stop` is set (`None`). `proc::run` closes stdin, and this helper ends when that happens.
    fn read_from(&self, exe: &std::path::Path, good: &mut bool) -> Option<String> {
        use std::io::{BufRead, Read, Write};
        use std::process::Stdio;
        use std::sync::mpsc::{RecvTimeoutError, channel};
        let every = || self.every.load(Relaxed).max(1000);
        let mut said = every();
        // lean: without what only the Electron edition reads, and it lets the disks sleep
        let mut child = match proc::hidden(exe).args([&said.to_string(), "lean"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
            Ok(c) => c,
            Err(e) => return Some(e.to_string()),
        };
        let _group = proc::Group::new(&child);
        self.helper.store(child.id(), Relaxed);
        let mut open = child.stdin.take();
        let (tx, rx) = channel();
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || std::io::BufReader::new(out).lines().map_while(Result::ok).try_for_each(|l| tx.send(l)));
        }
        let errors = child.stderr.take().map(|mut e| std::thread::spawn(move || {
            let mut s = vec![];
            let _ = e.by_ref().take(4096).read_to_end(&mut s);
            let _ = std::io::copy(&mut e, &mut std::io::sink()); // a full pipe would block it
            String::from_utf8_lossy(&s).lines().next().unwrap_or("").trim().to_string()
        }));
        let (mut last, mut turn) = (Instant::now(), Instant::now());
        let end = loop {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(l) => {
                    last = Instant::now();
                    if let Some(v) = serde_json::from_str::<Value>(&l).ok().filter(|v| v["type"] == "lhm") {
                        *good = true;
                        *self.lock() = State { last: Some((Instant::now(), Arc::new(summarize(&v)))), error: None };
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break Some("DarkHub.HwSensors.exe"),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.stop.load(Relaxed) {
                break None;
            }
            // a turn takes 200 ms: after a long one the PC was asleep, and so was the helper
            if turn.elapsed() > Duration::from_secs(5) {
                last = Instant::now();
            }
            turn = Instant::now();
            if said != every() {
                said = every();
                _ = open.as_mut().map(|i| writeln!(i, "{said}"));
            }
            if last.elapsed() > Duration::from_secs(30) {
                break Some("DarkHub.HwSensors.exe: timeout");
            }
        };
        self.helper.store(0, Relaxed);
        let _ = child.kill();
        let code = child.wait().ok().and_then(|s| s.code());
        let said = errors.and_then(|e| e.join().ok()).unwrap_or_default();
        end.map(|e| format!("{e} ({}) {said}", code.map_or("--".into(), |c| c.to_string())).trim().to_string())
    }
}

/// The helper runs with the rights of the app and loads a dozen libraries: a release only starts the shipped ones.
pub fn checked_exe() -> Result<std::path::PathBuf, String> {
    let exe = sys::bundled("electron/services/hwsensors/DarkHub.HwSensors.exe").ok_or("DarkHub.HwSensors.exe")?;
    if cfg!(debug_assertions) {
        return Ok(exe);
    }
    let list = sys::bundled("electron/services/integrity.json").and_then(|p| std::fs::read(p).ok()).ok_or("integrity.json")?;
    let list: Value = serde_json::from_slice(&list).map_err(|e| e.to_string())?;
    let dir = exe.parent().and_then(|p| p.parent()).ok_or("hwsensors")?;
    let mut n = 0;
    for (name, sha) in list["files"].as_object().into_iter().flatten().filter(|f| f.0.starts_with("hwsensors/")) {
        n += 1;
        let got = crate::web::sha256_file(&dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
        if !sha.as_str().is_some_and(|s| s.eq_ignore_ascii_case(&got)) {
            return Err(format!("{name}: SHA-256"));
        }
    }
    if n == 0 { Err("integrity.json".into()) } else { Ok(exe) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(pawnio: bool, admin: bool) -> Value {
        json!({ "type": "lhm", "pawnio": pawnio, "admin": admin, "hw": [
            { "kind": "Cpu", "name": "Ryzen", "s": [["Load", "CPU Total", 12.5], ["Temperature", "Core (Tctl/Tdie)", 61.25], ["Temperature", "CCD1 (Tdie)", 58], ["Power", "Package", 45], ["Clock", "Core #1", 4400], ["Clock", "Core #1 (Effective)", 30]] },
            { "kind": "GpuNvidia", "name": "RTX", "s": [["Temperature", "GPU Core", 47], ["Temperature", "GPU Memory Junction", 56], ["Power", "GPU Package", 22.5], ["Fan", "GPU Fan", 0], ["SmallData", "GPU Memory Used", 1024], ["Temperature", "GPU Hot Spot", 255]] },
            { "kind": "Storage", "name": "SSD", "s": [["Temperature", "Warning Temperature", 70], ["Temperature", "Temperature", 38], ["Level", "Life", 97], ["Data", "Data Written", 2], ["Factor", "Power On Hours", 0], ["Factor", "Power On Count", 12]] },
            { "kind": "Memory", "name": "Total Memory", "s": [["Temperature", "DIMM #1", 41.5], ["Temperature", "Thermal Sensor High Limit", 55]] },
            { "kind": "SuperIO", "name": "ITE", "s": [["Fan", "Fan #1", 900], ["Fan", "Fan #2", 0], ["Voltage", "+12V", 12.1], ["Voltage", "Vx", 0.02], ["Temperature", "VRM MOS", 52], ["Temperature", "Temperature #3", -55]] },
        ], "nvrails": [{ "name": "RTX", "state": "ok", "boardW": 31.1, "rails": [{ "id": "PCIE", "w": 12.6, "v": 12.3, "a": 1.0 }, { "id": "16PIN0", "v": 11.2 }] }] })
    }

    #[test]
    fn real_readings_with_the_driver() {
        let a = summarize(&sample(true, true));
        assert_eq!((a.ring0, a.cpu_temp, a.cpu_power), (true, Some(61.25), Some(45.0)));
        assert_eq!((a.core_temps, a.core_clocks), (vec![("CCD1 (Tdie)".into(), 58.0)], vec![("Core #1".into(), 4400.0)]));
        assert_eq!((a.fans, a.volts, a.modules, a.board), (vec![("Fan #1".into(), 900.0)], vec![("+12V".into(), 12.1)], vec![("DIMM #1".into(), 41.5)], vec![("VRM MOS".into(), 52.0)]));
        assert_eq!(a.disks, [Disk { name: "SSD".into(), temp: Some(38.0), life: Some(97), hours: None, cycles: Some(12), read: None, written: Some(2 << 30) }]);
        assert_eq!(a.rails.iter().map(|r| (r.id.as_str(), r.watts, r.low())).collect::<Vec<_>>(), [("PCIE", Some(12.6), false), ("16PIN0", None, true)]);
        let g = &a.cards[0];
        assert_eq!((g.temp, g.hotspot, g.memory, g.vram_used), (Some(47.0), None, Some(56.0), Some(1 << 30)), "255 is not a temperature");
        assert!(a.all.iter().flat_map(|h| &h.sensors).all(|s| s.kind != "Temperature" || (0.0..=130.0).contains(&s.value)), "and it is not on the list of all sensors");
    }
    #[test]
    fn limit_of_an_intel_processor() {
        let v = json!({ "pawnio": true, "hw": [{ "kind": "Cpu", "s": [["Temperature", "P-Core #1", 60], ["Temperature", "P-Core #1 Distance to TjMax", 40], ["Temperature", "E-Core #2 Distance to TjMax", 9]] }] });
        assert_eq!(summarize(&v).cpu_limit, Some(100.0));
        assert_eq!(summarize(&sample(true, true)).cpu_limit, None);
    }
    /// The library sends a life of -1 when the drive gives a number that makes no sense.
    #[test]
    fn a_drive_without_a_real_life() {
        let v = json!({ "hw": [{ "kind": "Storage", "name": "X", "s": [["Level", "Life", -1], ["Temperature", "Composite Temperature", 0]] }] });
        assert_eq!(summarize(&v).disks, [Disk { name: "X".into(), ..Default::default() }]);
    }
    #[test]
    fn placeholders_are_dropped_without_it() {
        for (pawnio, admin) in [(false, true), (true, false)] {
            let a = summarize(&sample(pawnio, admin));
            assert_eq!((a.ring0, a.cpu_temp, a.cpu_power, a.fans.len(), a.volts.len()), (false, None, None, 0, 0));
            assert_eq!(a.all.iter().map(|h| (h.kind.as_str(), h.sensors.len())).collect::<Vec<_>>(), [("Cpu", 1), ("GpuNvidia", 5), ("Storage", 6), ("Memory", 2)]);
        }
        assert_eq!(summarize(&json!({})), Advanced::default());
        assert_eq!(summarize(&json!({ "hw": [{ "s": [1, "x", ["Load"]] }] })), Advanced::default());
    }
    /// The shipped helper on this PC.
    #[test]
    fn helper_answers_and_stops() {
        let c = Client { on: Arc::new(AtomicBool::new(true)), ..Default::default() };
        let me = c.clone();
        let t = std::thread::spawn(move || {
            let mut good = false;
            let r = me.read_from(&checked_exe().unwrap(), &mut good);
            (good, r)
        });
        let start = Instant::now();
        while c.sample().is_none() && start.elapsed() < Duration::from_secs(40) {
            std::thread::sleep(Duration::from_millis(100));
        }
        let a = c.sample().expect("a sample");
        println!("{:?} {:?} {}", a.cpu_temp, a.cards, a.all.len());
        assert!(!a.all.is_empty() && a.ring0 == (a.pawnio && sys::elevated()));
        c.restart();
        assert_eq!(t.join().unwrap(), (true, None));
    }
    #[test]
    fn core_names() {
        for n in ["Core #1", "CPU Core #12", "P-Core #3", "E-Core #1", "CCD1 (Tdie)", "CCD #2"] {
            assert!(is_core(n, true), "{n}");
        }
        for n in ["Core #1 Distance to TjMax", "Core #", "Core Max", "CCD (Tdie)", "CCDs Average (Tdie)"] {
            assert!(!is_core(n, true), "{n}");
        }
        assert!(!is_core("CCD #2", false));
    }
}
