//! What goes on with the monitor closed: temperature alerts and recording every reading to a spreadsheet.
//! Runs on the sensor thread, once per sample.
use dh_core::history::Metric;
use dh_core::sensors::{Heat, Snapshot};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Alerts {
    pub on: bool,
    /// `None`: that alert is off.
    pub cpu: Option<u32>,
    pub gpu: Option<u32>,
    pub disk: Option<u32>,
    /// Each drive is judged by its own limit, and `disk` only says whether it warns. `None`: saved before this existed.
    #[serde(default)]
    pub disk_own: Option<bool>,
}
impl Default for Alerts {
    fn default() -> Self {
        Self { on: false, cpu: Some(90), gpu: Some(85), disk: Some(Self::DISK_USUAL), disk_own: Some(true) }
    }
}
impl Alerts {
    pub const CPU: std::ops::RangeInclusive<u32> = 50..=110;
    pub const GPU: std::ops::RangeInclusive<u32> = 50..=110;
    pub const DISK: std::ops::RangeInclusive<u32> = 35..=90;
    pub const DISK_USUAL: u32 = 65;
    fn valid(mut self) -> Self {
        // a number that nobody changed was never a choice
        self.disk_own.get_or_insert(self.disk.is_none_or(|v| v == Self::DISK_USUAL));
        for (v, r) in [(&mut self.cpu, Self::CPU), (&mut self.gpu, Self::GPU), (&mut self.disk, Self::DISK)] {
            *v = v.map(|v| v.clamp(*r.start(), *r.end()));
        }
        self
    }
    fn load() -> Self {
        if dh_core::settings::data_dir().join("sensor-alerts.json").exists() {
            return dh_core::settings::load::<Self>("sensor-alerts").valid();
        }
        let old = std::fs::read(dh_core::settings::electron_dir().join("sensor-alerts.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        old.map(|v| Self::from_electron(&v)).unwrap_or_default()
    }
    fn from_electron(v: &serde_json::Value) -> Self {
        let l = &v["alerts"]["limits"];
        // missing = the default; null = turned off
        let limit = |k: &str, d: Option<u32>| match l.get(k) {
            None => d,
            Some(v) => v.as_f64().map(|v| v.clamp(0.0, 1000.0).round() as u32),
        };
        let d = Self::default();
        Self { on: v["alerts"]["enabled"].as_bool() == Some(true), cpu: limit("cpuTemp", d.cpu), gpu: limit("gpuTemp", d.gpu), disk: limit("diskTemp", d.disk), disk_own: None }.valid()
    }
}

/// A temperature and the limit it is held to now.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    /// 0 processor, 1 graphics, 2 drive.
    kind: usize,
    name: String,
    value: f32,
    limit: f32,
    own: bool,
}
fn seen(s: &Snapshot, a: &Alerts) -> Vec<Seen> {
    let one = |kind, name: &str, value: Option<f32>, limit: Option<u32>| Some(Seen { kind, name: name.into(), value: value?, limit: limit? as f32, own: false });
    let mut l: Vec<Seen> = [one(0, "", s.cpu_temp, a.cpu), one(1, "", s.main_gpu().and_then(|g| g.temp), a.gpu)].into_iter().flatten().collect();
    let own = a.disk_own == Some(true);
    l.extend(s.drives.iter().filter_map(|d| one(2, &s.drive_name(d), d.temp, a.disk).map(|x| if own { Seen { limit: d.limits().0, own, ..x } } else { x })));
    l
}

/// Fires when a temperature stays at the limit for 10 s (one hot sample is normal), and again only after it fell 5
/// degrees below it, or every 10 minutes while it stays hot.
#[derive(Default)]
struct Watcher(HashMap<(usize, String), (Option<f64>, Option<f64>)>);
impl Watcher {
    /// `at` in seconds. What to warn about now.
    fn check(&mut self, at: f64, now: Vec<Seen>) -> Vec<Seen> {
        for (k, w) in &mut self.0 {
            if !now.iter().any(|s| (s.kind, &s.name) == (k.0, &k.1)) {
                w.0 = None; // a missing reading starts over
            }
        }
        now.into_iter().filter(|s| {
            let (since, fired) = self.0.entry((s.kind, s.name.clone())).or_default();
            if s.value < s.limit {
                *since = None;
                if s.value <= s.limit - 5.0 {
                    *fired = None;
                }
                return false;
            }
            let warn = at - *since.get_or_insert(at) >= 10.0 && fired.is_none_or(|f| at - f >= 600.0);
            if warn {
                *fired = Some(at);
            }
            warn
        }).collect()
    }
}

pub struct Recording {
    pub file: PathBuf,
    pub rows: u64,
    table: Arc<Mutex<Table>>,
}
/// The file of a recording. It is written outside the lock of the state: a slow disk must not hold a page.
struct Table {
    file: PathBuf,
    started: Instant,
    out: Option<File>,
    /// The advanced columns, fixed when the first row is written.
    columns: Option<Vec<String>>,
    english: bool,
}

#[derive(Default)]
pub struct State {
    alerts: Option<Alerts>,
    watcher: Watcher,
    pub recording: Option<Recording>,
    pub last_file: Option<PathBuf>,
    /// The measurement that is being made, and the ones that were kept, newest first.
    pub session: Option<crate::session::Going>,
    pub sessions: Vec<crate::session::Session>,
    pub error: Option<String>,
    /// Lowest and highest of every advanced sensor since the app opened or the user reset them.
    pub extremes: HashMap<String, (f32, f32)>,
    /// The same of the temperatures of `Snapshot::heats`.
    pub heats: HashMap<String, (f32, f32)>,
    /// DPCs per second of the last minute.
    pub dpcs: std::collections::VecDeque<(Instant, Option<f32>)>,
}
static STATE: Mutex<Option<State>> = Mutex::new(None);

/// The state, under its lock: keep it short, the sensor thread waits for it.
pub fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_default())
}

/// Which temperature of `State::heats` it is.
pub fn heat_id(h: &Heat) -> String {
    format!("{}|{}", h.name, h.spot.map_or("", |s| s[1]))
}

/// Called once when the app opens. Also watches the stress test, which must stop when hot with any page open.
pub fn start() {
    let (a, kept) = (Alerts::load(), crate::session::load());
    with(|s| (s.alerts, s.sessions) = (Some(a), kept));
    let began = Instant::now();
    dh_core::sensors::observe(move |snap| {
        if !snap.ready {
            return;
        }
        crate::stress::current(|x| {
            if let Some(x) = x {
                x.watch(snap.cpu_temp, snap.cpu_clock_max.or(snap.cpu_clock), crate::stress::stop_at(snap.advanced.as_ref().and_then(|a| a.cpu_limit), &snap.cpu_name).0);
            }
        });
        if let Some(table) = with(|s| s.recording.as_ref().map(|r| r.table.clone())) {
            let wrote = table.lock().unwrap_or_else(|e| e.into_inner()).write(snap, chrono::Local::now().naive_local());
            with(|s| s.wrote(&table, wrote));
        }
        if with(|s| s.quiet()) && !crate::stress::current(|x| x.as_mut().is_some_and(|x| x.running())) {
            dh_core::sensors::may_rest();
        }
        // the names are made before the lock is taken: there are hundreds of them
        let (all, heats) = (flat(snap), snap.heats());
        let fired = with(|s| {
            if let Some(g) = &mut s.session {
                g.add(snap.row());
            }
            s.dpcs.push_back((Instant::now(), snap.dpcs));
            if s.dpcs.len() > 64 {
                s.dpcs.pop_front();
            }
            let wider = |m: &mut HashMap<String, (f32, f32)>, k, v: f32| {
                let e = m.entry(k).or_insert((v, v));
                *e = (e.0.min(v), e.1.max(v));
            };
            for (k, v) in all {
                wider(&mut s.extremes, k, v);
            }
            for h in heats {
                wider(&mut s.heats, heat_id(&h), h.value);
            }
            let now = s.alerts.as_ref().filter(|a| a.on).map(|a| seen(snap, a)).unwrap_or_default();
            s.watcher.check(began.elapsed().as_secs_f64(), now)
        });
        if fired.is_empty() {
            return;
        }
        // the language of now, not the one the alerts were saved in
        let english = dh_core::settings::lang() == dh_core::i18n::Lang::En;
        for (title, body) in fired.iter().map(|f| message(f, english)) {
            dh_core::sys::notify(title, &body, true);
        }
    });
}

fn message(Seen { kind, name, value, limit, own }: &Seen, english: bool) -> (&'static str, String) {
    let who = if name.is_empty() { String::new() } else { format!("{name}: ") };
    if english {
        let limit = if *own { format!("the limit of this drive ({limit:.0} °C)") } else { format!("your limit of {limit:.0} °C") };
        (["DarkHub: hot CPU", "DarkHub: hot GPU", "DarkHub: hot drive"][*kind], format!("{who}{value:.0} °C, above {limit} for 10 seconds."))
    } else {
        let limit = if *own { format!("do limite deste disco ({limit:.0} °C)") } else { format!("do seu limite de {limit:.0} °C") };
        (["DarkHub: CPU quente", "DarkHub: GPU quente", "DarkHub: disco quente"][*kind], format!("{who}{value:.0} °C, acima {limit} há 10 segundos."))
    }
}

impl State {
    /// Nothing here needs a reading every second.
    fn quiet(&self) -> bool {
        self.recording.is_none() && self.session.is_none() && !self.alerts.as_ref().is_some_and(|a| a.on)
    }
    pub fn alerts(&self) -> Alerts {
        self.alerts.clone().unwrap_or_default()
    }
    pub fn set_alerts(&mut self, a: Alerts) -> std::io::Result<()> {
        let a = a.valid();
        dh_core::settings::save("sensor-alerts", &a)?;
        self.alerts = Some(a);
        Ok(())
    }
    pub fn start_recording(&mut self, file: PathBuf, english: bool) {
        self.error = None;
        let table = Table { file: file.clone(), started: Instant::now(), out: None, columns: None, english };
        self.recording = Some(Recording { file, rows: 0, table: Arc::new(Mutex::new(table)) });
    }
    pub fn stop_recording(&mut self) {
        self.last_file = self.recording.take().map(|r| r.file);
    }
    /// What came of a row of `table`, which may have been stopped while it was written.
    fn wrote(&mut self, table: &Arc<Mutex<Table>>, row: std::io::Result<bool>) {
        let Some(r) = self.recording.as_mut().filter(|r| Arc::ptr_eq(&r.table, table)) else { return };
        match row {
            Ok(written) => r.rows += u64::from(written),
            Err(e) => {
                // disk full, drive removed: the recording ends and the screen says so
                self.error = Some(e.to_string());
                self.stop_recording();
            }
        }
    }
}

impl Table {
    /// One row. False: none yet, the advanced sensors take a few seconds and without waiting their columns would be missing.
    fn write(&mut self, s: &Snapshot, now: chrono::NaiveDateTime) -> std::io::Result<bool> {
        if self.out.is_none() {
            self.out = Some(File::create(&self.file)?);
        }
        if self.columns.is_none() && s.advanced.is_none() && self.started.elapsed() < Duration::from_secs(8) {
            return Ok(false);
        }
        let sep = if self.english { "," } else { ";" };
        let num = |v| number(v, self.english);
        let readings = flat(s);
        let mut line = String::new();
        if self.columns.is_none() {
            let cols: Vec<String> = readings.iter().map(|r| r.0.clone()).collect();
            let main = Metric::ALL.map(|m| quote(&format!("{} ({})", m.key().rsplit('.').next().unwrap_or(""), m.unit())));
            line = format!("\u{feff}{}\r\n", [vec![quote("time")], main.to_vec(), cols.iter().map(|c| quote(c)).collect()].concat().join(sep));
            self.columns = Some(cols);
        }
        let by: HashMap<&str, f32> = readings.iter().map(|r| (r.0.as_str(), r.1)).collect();
        let advanced = self.columns.iter().flatten().map(|c| num(by.get(c.as_str()).copied()));
        let cells: Vec<String> = [quote(&now.format("%Y-%m-%d %H:%M:%S").to_string())].into_iter().chain(s.row().map(num)).chain(advanced).collect();
        line += &(cells.join(sep) + "\r\n");
        self.out.iter_mut().try_for_each(|f| f.write_all(line.as_bytes()))?;
        Ok(true)
    }
}

/// A text in a cell of a spreadsheet.
pub fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
/// A number in one: Excel in Portuguese expects ; between the cells and a decimal comma.
pub fn number(v: Option<f32>, english: bool) -> String {
    v.map_or(String::new(), |v| {
        let n = format!("{v:.3}");
        let n = n.trim_end_matches('0').trim_end_matches('.');
        if english { n.into() } else { n.replace('.', ",") }
    })
}

/// Every advanced sensor as `part | type | name`; repeated names get a number.
pub fn flat(s: &Snapshot) -> Vec<(String, f32)> {
    let mut seen = HashMap::new();
    s.advanced.iter().flat_map(|a| &a.all).flat_map(|h| h.sensors.iter().map(move |r| (format!("{} | {} | {}", h.name, r.kind, r.name), r.value))).map(|(k, v)| {
        let n = seen.entry(k.clone()).or_insert(0);
        *n += 1;
        (if *n > 1 { format!("{k} ({n})") } else { k }, v)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::sensors::lhm::{Advanced, Hardware, Reading};

    #[test]
    fn readings_may_slow_down_only_with_nothing_going_on() {
        let alerts = |on| Some(Alerts { on, ..Default::default() });
        assert!(State::default().quiet() && State { alerts: alerts(false), ..Default::default() }.quiet());
        assert!(!State { alerts: alerts(true), ..Default::default() }.quiet());
        assert!(!State { session: Some(Default::default()), ..Default::default() }.quiet());
        let mut s = State::default();
        s.start_recording("nothing is written before a reading".into(), true);
        assert!(!s.quiet());
        s.stop_recording();
        assert!(s.quiet());
    }
    #[test]
    fn alerts_wait_rearm_and_repeat() {
        let x = |kind, name: &str, value, limit, own| Seen { kind, name: name.into(), value, limit, own };
        let mut w = Watcher::default();
        let mut at = |s: f64, v: Option<f32>| w.check(s, v.map(|v| x(0, "", v, 90.0, false)).into_iter().collect()).len();
        assert_eq!((at(0.0, Some(95.0)), at(9.0, Some(95.0)), at(10.0, Some(91.0)), at(11.0, Some(95.0))), (0, 0, 1, 0));
        assert_eq!((at(12.0, Some(87.0)), at(13.0, Some(95.0)), at(30.0, Some(95.0))), (0, 0, 0), "87 is not 5 degrees below");
        assert_eq!((at(40.0, Some(85.0)), at(41.0, Some(90.0)), at(51.0, Some(90.0))), (0, 0, 1));
        assert_eq!((at(500.0, Some(95.0)), at(651.0, Some(95.0))), (0, 1), "every 10 minutes while hot");
        assert_eq!((at(700.0, None), at(705.0, Some(99.0)), at(710.0, Some(99.0))), (0, 0, 0), "a missing reading starts over");
        assert_eq!(message(&x(0, "", 91.4, 90.0, false), false).1, "91 °C, acima do seu limite de 90 °C há 10 segundos.");
        assert_eq!(message(&x(2, "WD Blue", 70.0, 65.0, false), true).1, "WD Blue: 70 °C, above your limit of 65 °C for 10 seconds.");
        assert_eq!(message(&x(2, "WD Blue", 76.0, 75.0, true), false).1, "WD Blue: 76 °C, acima do limite deste disco (75 °C) há 10 segundos.");
    }
    /// One drive that is always warm must not hide another one that gets hot.
    #[test]
    fn each_drive_has_its_own_limit() {
        use dh_core::sensors::Drive;
        let d = |model: &str, bus, temp, warm| Drive { model: model.into(), bus, temp: Some(temp), warm, ..Default::default() };
        let s = Snapshot { drives: vec![d("A", "NVMe", 72.0, Some(82.0)), d("B", "SATA", 63.0, None)], ..Default::default() };
        let a = Alerts { on: true, ..Default::default() };
        let mut w = Watcher::default();
        assert!(w.check(0.0, seen(&s, &a)).is_empty());
        assert_eq!(w.check(10.0, seen(&s, &a)).iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["B"]);
        let one = Alerts { disk: Some(70), disk_own: Some(false), ..a.clone() };
        assert_eq!(seen(&s, &one).iter().map(|x| (x.limit, x.own)).collect::<Vec<_>>(), [(70.0, false); 2]);
        assert!(seen(&s, &Alerts { disk: None, ..a.clone() }).is_empty());
        // of two equal drives the cool one does not silence the other
        let s = Snapshot { drives: vec![Drive { number: 0, ..d("A", "SATA", 70.0, None) }, Drive { number: 1, ..d("A", "SATA", 30.0, None) }], ..Default::default() };
        let mut w = Watcher::default();
        assert!(w.check(0.0, seen(&s, &a)).is_empty());
        assert_eq!(w.check(10.0, seen(&s, &a)).iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["A (0)"]);
    }
    #[test]
    fn reads_the_old_settings() {
        let v = serde_json::json!({ "alerts": { "enabled": true, "limits": { "cpuTemp": 300, "gpuTemp": null } } });
        assert_eq!(Alerts::from_electron(&v), Alerts { on: true, cpu: Some(110), gpu: None, disk: Some(65), disk_own: Some(true) });
        // what this app saved before each drive had its own limit
        let own = |s: &str| serde_json::from_str::<Alerts>(s).unwrap().valid().disk_own;
        assert_eq!((own(r#"{"on":true,"disk":65}"#), own(r#"{"on":true,"disk":55}"#), own(r#"{"disk":65,"disk_own":false}"#)), (Some(true), Some(false), Some(false)));
    }
    #[test]
    fn spreadsheet() {
        let r = |n: &str, value| Reading { kind: "Load".into(), name: n.into(), value };
        let hw = |v| Some(std::sync::Arc::new(Advanced { all: vec![Hardware { kind: "Cpu".into(), name: "A \"B\"".into(), sensors: vec![r("x", v), r("x", 2.0)] }], ..Default::default() }));
        let dir = std::env::temp_dir().join(format!("dh-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let time = chrono::NaiveDate::from_ymd_opt(2026, 1, 2).unwrap().and_hms_opt(3, 4, 5).unwrap();
        for (english, sep, value) in [(false, ";", "12,346"), (true, ",", "12.346")] {
            let file = dir.join("a.csv");
            let mut s = State::default();
            s.start_recording(file.clone(), english);
            let table = s.recording.as_ref().unwrap().table.clone();
            for (snap, written) in [(Snapshot::default(), false), (Snapshot { cpu_load: Some(12.3456), advanced: hw(1.5), ..Default::default() }, true), (Snapshot::default(), true)] {
                let r = table.lock().unwrap().write(&snap, time);
                assert_eq!(r.as_ref().ok(), Some(&written));
                s.wrote(&table, r);
            }
            assert_eq!(s.recording.as_ref().unwrap().rows, 2);
            s.stop_recording();
            s.wrote(&table, Err(std::io::ErrorKind::Other.into()));
            assert!(s.error.is_none(), "a row that ended after the recording says nothing");
            drop(table);
            let text = std::fs::read_to_string(&file).unwrap();
            let lines: Vec<&str> = text.split("\r\n").collect();
            assert!(lines[0].starts_with(&format!("\u{feff}\"time\"{sep}\"gpuTemp (°C)\"")));
            assert!(lines[0].ends_with(&format!("\"A \"\"B\"\" | Load | x\"{sep}\"A \"\"B\"\" | Load | x (2)\"")));
            assert!(lines[1].starts_with("\"2026-01-02 03:04:05\"") && lines[1].contains(&format!("{sep}{value}{sep}")));
            assert_eq!(lines[1].matches(sep).count(), Metric::ALL.len() + 2);
            assert_eq!(lines[2].matches(sep).count(), Metric::ALL.len() + 2, "the columns never change");
            assert_eq!(s.last_file.as_deref(), Some(file.as_path()));
        }
        std::fs::remove_dir_all(&dir).unwrap();
        let mut s = State::default();
        s.start_recording(dir.join("no-folder").join("a.csv"), true);
        let table = s.recording.as_ref().unwrap().table.clone();
        let r = table.lock().unwrap().write(&Snapshot::default(), time);
        s.wrote(&table, r);
        assert!(s.recording.is_none() && s.error.is_some());
    }
}
