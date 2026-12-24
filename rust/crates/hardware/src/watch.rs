//! What goes on with the monitor closed: temperature alerts and recording every reading to a spreadsheet.
//! Runs on the sensor thread, once per sample.
use dh_core::history::Metric;
use dh_core::sensors::Snapshot;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Alerts {
    pub on: bool,
    /// `None`: that alert is off.
    pub cpu: Option<u32>,
    pub gpu: Option<u32>,
    pub disk: Option<u32>,
}
impl Default for Alerts {
    fn default() -> Self {
        Self { on: false, cpu: Some(90), gpu: Some(85), disk: Some(65) }
    }
}
impl Alerts {
    pub const CPU: std::ops::RangeInclusive<u32> = 50..=110;
    pub const GPU: std::ops::RangeInclusive<u32> = 50..=110;
    pub const DISK: std::ops::RangeInclusive<u32> = 35..=90;
    fn valid(mut self) -> Self {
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
        Self { on: v["alerts"]["enabled"].as_bool() == Some(true), cpu: limit("cpuTemp", d.cpu), gpu: limit("gpuTemp", d.gpu), disk: limit("diskTemp", d.disk) }.valid()
    }
}

/// Fires when a temperature stays at the limit for 10 s (one hot sample is normal), and again only after it fell 5
/// degrees below it, or every 10 minutes while it stays hot.
#[derive(Default)]
struct Watcher([(Option<f64>, Option<f64>); 3]);
impl Watcher {
    /// `at` in seconds. Returns which one (0 processor, 1 graphics, 2 drive), the reading and the limit.
    fn check(&mut self, at: f64, readings: [Option<f32>; 3], a: &Alerts) -> Vec<(usize, f32, u32)> {
        if !a.on {
            self.0 = Default::default();
            return vec![];
        }
        let mut out = vec![];
        for (i, limit) in [a.cpu, a.gpu, a.disk].into_iter().enumerate() {
            let (since, fired) = &mut self.0[i];
            let (Some(l), Some(v)) = (limit, readings[i]) else {
                *since = None;
                continue;
            };
            if v < l as f32 {
                *since = None;
                if v <= l as f32 - 5.0 {
                    *fired = None;
                }
                continue;
            }
            if at - *since.get_or_insert(at) >= 10.0 && fired.is_none_or(|f| at - f >= 600.0) {
                *fired = Some(at);
                out.push((i, v, l));
            }
        }
        out
    }
}

pub struct Recording {
    pub file: PathBuf,
    pub rows: u64,
    started: Instant,
    out: File,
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
    pub error: Option<String>,
    /// Lowest and highest of every advanced sensor since the app opened or the user reset them.
    pub extremes: std::collections::HashMap<String, (f32, f32)>,
    /// DPCs per second of the last minute.
    pub dpcs: std::collections::VecDeque<Option<f32>>,
}
static STATE: Mutex<Option<State>> = Mutex::new(None);

/// The state, under its lock: keep it short, the sensor thread waits for it.
pub fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_default())
}

/// Called once when the app opens. Also watches the stress test, which must stop when hot with any page open.
pub fn start() {
    let a = Alerts::load();
    with(|s| s.alerts = Some(a));
    let began = Instant::now();
    dh_core::sensors::observe(move |snap| {
        if !snap.ready {
            return;
        }
        crate::stress::current(|x| {
            if let Some(x) = x {
                x.watch(snap.cpu_temp, snap.cpu_clock, snap.advanced.as_ref().and_then(|a| a.cpu_limit));
            }
        });
        let fired = with(|s| {
            s.record(snap);
            s.dpcs.push_back(snap.dpcs);
            if s.dpcs.len() > 60 {
                s.dpcs.pop_front();
            }
            for (k, v) in flat(snap) {
                let e = s.extremes.entry(k).or_insert((v, v));
                *e = (e.0.min(v), e.1.max(v));
            }
            let a = s.alerts.clone().unwrap_or_default();
            let r = snap.row();
            s.watcher.check(began.elapsed().as_secs_f64(), [Metric::CpuTemp, Metric::GpuTemp, Metric::DiskTemp].map(|m| r[m as usize]), &a)
        });
        if fired.is_empty() {
            return;
        }
        // the language of now, not the one the alerts were saved in
        let english = dh_core::settings::load::<dh_core::settings::Settings>("settings").lang() == dh_core::i18n::Lang::En;
        let drive = snap.drives.iter().filter(|d| d.temp.is_some()).max_by(|a, b| a.temp.unwrap_or(0.0).total_cmp(&b.temp.unwrap_or(0.0))).map_or("", |d| &d.model);
        for (title, body) in fired.into_iter().map(|f| message(f, drive, english)) {
            dh_core::sys::notify(title, &body, true);
        }
    });
}

fn message((i, v, l): (usize, f32, u32), drive: &str, english: bool) -> (&'static str, String) {
    let who = if i == 2 && !drive.is_empty() { format!("{drive}: ") } else { String::new() };
    if english {
        (["DarkHub: hot CPU", "DarkHub: hot GPU", "DarkHub: hot drive"][i], format!("{who}{v:.0} °C, above your limit of {l} °C for 10 seconds."))
    } else {
        (["DarkHub: CPU quente", "DarkHub: GPU quente", "DarkHub: disco quente"][i], format!("{who}{v:.0} °C, acima do seu limite de {l} °C há 10 segundos."))
    }
}

impl State {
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
        match File::create(&file) {
            Ok(out) => self.recording = Some(Recording { file, rows: 0, started: Instant::now(), out, columns: None, english }),
            Err(e) => self.error = Some(e.to_string()),
        }
    }
    pub fn stop_recording(&mut self) {
        self.last_file = self.recording.take().map(|r| r.file);
    }
    fn record(&mut self, s: &Snapshot) {
        let Some(r) = &mut self.recording else { return };
        if r.columns.is_none() && s.advanced.is_none() && r.started.elapsed() < Duration::from_secs(8) {
            return; // the advanced sensors take a few seconds: without waiting, their columns would be missing
        }
        if let Err(e) = r.write(s, chrono::Local::now().naive_local()) {
            // disk full, drive removed: the recording ends and the screen says so
            self.error = Some(e.to_string());
            self.stop_recording();
        }
    }
}

impl Recording {
    fn write(&mut self, s: &Snapshot, now: chrono::NaiveDateTime) -> std::io::Result<()> {
        let sep = if self.english { "," } else { ";" };
        let quote = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        // Excel in Portuguese expects ; and a decimal comma
        let num = |v: Option<f32>| v.map_or(String::new(), |v| {
            let n = format!("{:.3}", v);
            let n = n.trim_end_matches('0').trim_end_matches('.');
            if self.english { n.into() } else { n.replace('.', ",") }
        });
        let readings = flat(s);
        let mut line = String::new();
        if self.columns.is_none() {
            let cols: Vec<String> = readings.iter().map(|r| r.0.clone()).collect();
            let main = Metric::ALL.map(|m| quote(&format!("{} ({})", m.key().rsplit('.').next().unwrap_or(""), m.unit())));
            line = format!("\u{feff}{}\r\n", [vec![quote("time")], main.to_vec(), cols.iter().map(|c| quote(c)).collect()].concat().join(sep));
            self.columns = Some(cols);
        }
        let by: std::collections::HashMap<&str, f32> = readings.iter().map(|r| (r.0.as_str(), r.1)).collect();
        let advanced = self.columns.iter().flatten().map(|c| num(by.get(c.as_str()).copied()));
        let cells: Vec<String> = [quote(&now.format("%Y-%m-%d %H:%M:%S").to_string())].into_iter().chain(s.row().map(num)).chain(advanced).collect();
        line += &(cells.join(sep) + "\r\n");
        self.out.write_all(line.as_bytes())?;
        self.rows += 1;
        Ok(())
    }
}

/// Every advanced sensor as `part | type | name`; repeated names get a number.
pub fn flat(s: &Snapshot) -> Vec<(String, f32)> {
    let mut seen = std::collections::HashMap::new();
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
    fn alerts_wait_rearm_and_repeat() {
        let a = Alerts { on: true, ..Default::default() };
        let mut w = Watcher::default();
        let mut at = |s: f64, v: Option<f32>| w.check(s, [v, None, None], &a).len();
        assert_eq!((at(0.0, Some(95.0)), at(9.0, Some(95.0)), at(10.0, Some(91.0)), at(11.0, Some(95.0))), (0, 0, 1, 0));
        assert_eq!((at(12.0, Some(87.0)), at(13.0, Some(95.0)), at(30.0, Some(95.0))), (0, 0, 0), "87 is not 5 degrees below");
        assert_eq!((at(40.0, Some(85.0)), at(41.0, Some(90.0)), at(51.0, Some(90.0))), (0, 0, 1));
        assert_eq!((at(500.0, Some(95.0)), at(651.0, Some(95.0))), (0, 1), "every 10 minutes while hot");
        assert_eq!((at(700.0, None), at(705.0, Some(99.0)), at(710.0, Some(99.0))), (0, 0, 0), "a missing reading starts over");
        assert!(Watcher::default().check(99.0, [Some(200.0); 3], &Alerts::default()).is_empty());
        assert_eq!(message((0, 91.4, 90), "WD Blue", false).1, "91 °C, acima do seu limite de 90 °C há 10 segundos.");
        assert_eq!(message((2, 70.0, 65), "WD Blue", true).1, "WD Blue: 70 °C, above your limit of 65 °C for 10 seconds.");
    }
    #[test]
    fn reads_the_old_settings() {
        let v = serde_json::json!({ "alerts": { "enabled": true, "limits": { "cpuTemp": 300, "gpuTemp": null } } });
        assert_eq!(Alerts::from_electron(&v), Alerts { on: true, cpu: Some(110), gpu: None, disk: Some(65) });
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
            let rec = s.recording.as_mut().unwrap();
            rec.write(&Snapshot { cpu_load: Some(12.3456), advanced: hw(1.5), ..Default::default() }, time).unwrap();
            rec.write(&Snapshot::default(), time).unwrap();
            s.stop_recording();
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
        assert!(s.recording.is_none() && s.error.is_some());
    }
}
