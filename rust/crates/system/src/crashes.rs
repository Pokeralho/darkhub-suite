//! What went wrong on this PC in the last month: blue screens, sudden ends, programs that closed. It only reads: the event log of
//! Windows and the files that a crash leaves behind. What the codes and the modules mean is in `crashes_words`.
use dh_core::{nav, settings, work};
use eframe::egui::{Context, ViewportId};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock, mpsc};
use std::time::{Duration, UNIX_EPOCH};
use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_TIMEOUT};
use windows::Win32::System::EventLog::*;
use windows::core::{HSTRING, PCWSTR, w};

/// Days that the page shows.
pub const DAYS: i64 = 30;
pub const MINUTE: i64 = 60_000;
pub const DAY: i64 = 24 * 60 * MINUTE;
/// Of one question to the log: a broken cable writes thousands, and the count past this says nothing new.
const MOST: usize = 2000;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum Kind {
    Blue,
    /// The PC went off or restarted without shutting down, and without a blue screen.
    Off,
    Hardware,
    Disk,
    Gpu,
    /// A driver stopped and Windows went on: only a file in LiveKernelReports tells.
    Stall,
    Program,
}

/// How the PC went off.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Off {
    /// No power, the reset button, or everything frozen: Windows cannot tell them apart.
    #[default]
    Cut,
    Button,
    Sleep,
    /// The processor told of an error of its own at the next start.
    Hardware,
}

/// One thing that happened, however many traces it left.
#[derive(Clone, Debug, PartialEq)]
pub struct Case {
    /// Milliseconds since 1970: when it happened, not when Windows wrote it down.
    pub at: i64,
    pub kind: Kind,
    /// The program, the disk ("0"), the volume ("C:") or the part that told of an error.
    pub what: String,
    /// Stop code, exception, or the number of the event of a disk.
    pub code: u32,
    pub params: Vec<u64>,
    /// The file where it broke: of a program, or the driver that Windows suspects.
    pub module: String,
    pub off: Off,
    /// It froze instead of closing by itself.
    pub hang: bool,
    /// Hardware: Windows could not correct it. Graphics: the card was really restarted.
    pub fatal: bool,
    /// Seconds that the PC had been on.
    pub up: Option<u64>,
    pub file: Option<PathBuf>,
}
impl Case {
    fn new(at: i64, kind: Kind) -> Self {
        Self { at, kind, what: String::new(), code: 0, params: vec![], module: String::new(), off: Off::Cut, hang: false, fatal: false, up: None, file: None }
    }
    /// Cases with the same key are one card.
    fn key(&self) -> (Kind, String, u32, Off) {
        match self.kind {
            Kind::Blue => (self.kind, self.module.to_lowercase(), self.code, Off::Cut),
            Kind::Off => (self.kind, String::new(), 0, self.off),
            Kind::Program => (self.kind, self.what.to_lowercase(), 0, Off::Cut),
            Kind::Hardware => (self.kind, self.what.clone(), self.fatal.into(), Off::Cut),
            Kind::Disk => (self.kind, self.what.clone(), 0, Off::Cut),
            Kind::Stall => (self.kind, String::new(), self.code, Off::Cut),
            Kind::Gpu => (self.kind, String::new(), self.fatal.into(), Off::Cut),
        }
    }
}

/// The same thing, as many times as it happened; the last one first.
#[derive(Clone, Debug, PartialEq)]
pub struct Group(pub Vec<Case>);
impl Group {
    pub fn last(&self) -> &Case {
        &self.0[0]
    }
    /// For the memory of the page: which one is open.
    pub fn id(&self) -> String {
        let (k, what, code, off) = self.last().key();
        format!("{k:?} {what} {code} {off:?}")
    }
    pub fn grave(&self) -> bool {
        match self.last().kind {
            Kind::Blue => true,
            Kind::Hardware => self.last().fatal,
            // 7: a block that cannot be read. 55: the files of the volume are damaged
            Kind::Disk => self.0.iter().any(|c| matches!(c.code, 7 | 55)),
            _ => false,
        }
    }
}

/// A file that a crash left.
#[derive(Clone, Debug, PartialEq)]
pub struct Dump {
    pub path: PathBuf,
    pub size: u64,
    pub at: i64,
    /// What its first page says; without the rights to open it, nothing.
    pub head: Option<Head>,
    /// From LiveKernelReports: Windows went on.
    pub live: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Head {
    pub code: u32,
    pub params: [u64; 4],
    pub at: i64,
}

#[derive(Default, Debug)]
pub struct Found {
    pub groups: Vec<Group>,
    pub dumps: Vec<Dump>,
    /// How far back the log of Windows goes, at most `DAYS`.
    pub days: i64,
    /// Windows keeps no file of a blue screen.
    pub no_dumps: bool,
    /// The folder of LiveKernelReports did not open.
    pub closed: bool,
}

// ---------- the log of Windows

#[derive(Default, Debug, Clone)]
pub struct Event {
    pub source: String,
    pub id: u32,
    pub level: u8,
    pub at: i64,
    /// In order; only new versions of Windows name them.
    data: Vec<(String, String)>,
    binary: Vec<u8>,
}
impl Event {
    /// By its name, or else by its place.
    fn get(&self, name: &str, place: usize) -> &str {
        let named = self.data.iter().find(|d| !name.is_empty() && d.0 == name);
        named.or_else(|| self.data.get(place).filter(|d| d.0.is_empty() || name.is_empty())).map_or("", |d| d.1.trim())
    }
    /// The XML that Windows writes for one event. The message in the language of the person is not in it.
    pub fn read(xml: &str) -> Option<Self> {
        static SOURCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<Provider[^>]*?\bName=['"]([^'"]*)"#).unwrap());
        static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<EventID[^>]*>(\d+)<").unwrap());
        static LEVEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<Level>(\d+)<").unwrap());
        static AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<TimeCreated[^>]*?\bSystemTime=['"]([^'"]*)"#).unwrap());
        static DATA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?s)<Data(?:\s+Name=['"]([^'"]*)['"])?\s*(?:/>|>(.*?)</Data>)"#).unwrap());
        static BINARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<Binary>([0-9A-Fa-f]*)<").unwrap());
        let one = |r: &Regex| r.captures(xml).map(|c| c.get(1).map_or("", |m| m.as_str()));
        Some(Self {
            source: one(&SOURCE)?.into(),
            id: one(&ID)?.parse().ok()?,
            level: one(&LEVEL).and_then(|l| l.parse().ok()).unwrap_or(0),
            at: chrono::DateTime::parse_from_rfc3339(one(&AT)?).ok()?.timestamp_millis(),
            data: DATA.captures_iter(xml).map(|c| (c.get(1).map_or("", |m| m.as_str()).into(), plain(c.get(2).map_or("", |m| m.as_str())))).collect(),
            binary: one(&BINARY).map_or(vec![], |h| h.as_bytes().chunks_exact(2).filter_map(|b| u8::from_str_radix(std::str::from_utf8(b).ok()?, 16).ok()).collect()),
        })
    }
}
fn plain(xml: &str) -> String {
    xml.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

struct Handle(EVT_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { EvtClose(self.0) };
    }
}

const SYSTEM: [&str; 3] = [
    // the PC itself. BugCheck and EventLog are the old names, which some versions still write
    "(Provider[@Name='Microsoft-Windows-WER-SystemErrorReporting' or @Name='BugCheck'] and (EventID=1001 or EventID=1019)) or (Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or (Provider[@Name='EventLog'] and EventID=6008)",
    "(Provider[@Name='Microsoft-Windows-WHEA-Logger'] and (Level=1 or Level=2 or Level=3)) or (Provider[@Name='Display'] and EventID=4101) or (Provider[@Name='nvlddmkm'] and (EventID=13 or EventID=14 or EventID=153)) or (Provider[@Name='amdwddmg' or @Name='amdkmdag'] and (Level=1 or Level=2))",
    "(Provider[@Name='disk' or @Name='Disk'] and (EventID=7 or EventID=11 or EventID=51 or EventID=153)) or (Provider[@Name='storahci' or @Name='stornvme'] and EventID=129) or (Provider[@Name='Ntfs' or @Name='Microsoft-Windows-Ntfs'] and EventID=55)",
];
const PROGRAMS: &str = "(Provider[@Name='Application Error'] and EventID=1000) or (Provider[@Name='Application Hang'] and EventID=1002)";

fn render(h: &Handle, text: &mut Vec<u16>) -> Option<Event> {
    for _ in 0..2 {
        let (mut used, mut parts) = (0u32, 0u32);
        if unsafe { EvtRender(None, h.0, EvtRenderEventXml.0 as u32, (text.len() * 2) as u32, Some(text.as_mut_ptr().cast()), &mut used, &mut parts) }.is_ok() {
            return Event::read(String::from_utf16_lossy(&text[..used as usize / 2]).trim_end_matches('\0'));
        }
        // too long for it: once more, with the room that it asks for
        text.resize((used as usize / 2 + 1).max(text.len()), 0);
    }
    None
}

/// The events of `log` that answer to `which`, newest first.
fn ask(log: &str, which: &str, most: usize) -> Result<Vec<Event>, String> {
    let q = Handle(unsafe { EvtQuery(None, &HSTRING::from(log), &HSTRING::from(which), (EvtQueryChannelPath.0 | EvtQueryReverseDirection.0) as u32) }.map_err(|e| e.message())?);
    let mut l = vec![];
    let mut text: Vec<u16> = vec![0; 8192];
    while l.len() < most {
        let (mut some, mut n) = ([0isize; 64], 0u32);
        match unsafe { EvtNext(q.0, &mut some, 5000, 0, &mut n) } {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_NO_MORE_ITEMS.to_hresult() => break,
            Err(e) if e.code() == ERROR_TIMEOUT.to_hresult() => return Err("timeout".into()),
            Err(e) => return Err(e.message()),
        }
        for h in some[..n as usize].iter().map(|h| Handle(EVT_HANDLE(*h))) {
            l.extend(render(&h, &mut text));
        }
    }
    l.truncate(most);
    Ok(l)
}
fn lately(which: &str) -> String {
    format!("*[System[TimeCreated[timediff(@SystemTime) <= {}] and ({which})]]", DAYS * DAY)
}
/// How many days back the log goes: a cleaner may have emptied it yesterday, and then nothing in it proves nothing.
fn reach(now: i64) -> Result<i64, String> {
    let q = Handle(unsafe { EvtQuery(None, w!("System"), PCWSTR::null(), EvtQueryChannelPath.0 as u32) }.map_err(|e| e.message())?);
    let (mut one, mut n) = ([0isize; 1], 0u32);
    if unsafe { EvtNext(q.0, &mut one, 5000, 0, &mut n) }.is_err() || n == 0 {
        return Ok(0);
    }
    let h = Handle(EVT_HANDLE(one[0]));
    let first = render(&h, &mut vec![0; 8192]);
    Ok(first.map_or(DAYS, |e| ((now - e.at) / DAY).clamp(0, DAYS)))
}

// ---------- the files

const PAGE: usize = 0x2000;
/// The first page of a dump of the kernel (DUMP_HEADER64): the stop code, what came with it and when.
fn head(b: &[u8]) -> Option<Head> {
    if b.len() < PAGE || !b.starts_with(b"PAGEDU64") {
        return None;
    }
    let long = |at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
    let code = u32::from_le_bytes(b[0x38..0x3c].try_into().unwrap());
    Some(Head { code, params: [0, 1, 2, 3].map(|n| long(0x40 + 8 * n)), at: filetime(long(0xfa8))? })
}
/// 100 ns since 1601 to milliseconds since 1970; nothing for a date that cannot be.
fn filetime(t: u64) -> Option<i64> {
    let ms = i64::try_from(t / 10_000).ok()? - 11_644_473_600_000;
    (ms > 0 && ms < 4_102_444_800_000).then_some(ms)
}
fn millis(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}
fn dump(path: PathBuf, live: bool) -> Option<Dump> {
    let m = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
    let mut b = vec![];
    let _ = std::fs::File::open(&path).and_then(|f| f.take(PAGE as u64).read_to_end(&mut b));
    Some(Dump { size: m.len(), at: millis(&m), head: head(&b), live, path })
}
/// The `.dmp` files of a folder, and of the ones in it when `below`. An error only when the folder is there and does not open.
fn folder(dir: &Path, live: bool, below: bool, out: &mut Vec<Dump>) -> std::io::Result<()> {
    let l = match std::fs::read_dir(dir) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for e in l.flatten() {
        let p = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            if below {
                let _ = folder(&p, live, false, out);
            }
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("dmp")) {
            out.extend(dump(p, live));
        }
    }
    Ok(())
}
/// Newest first, and whether a folder stayed closed.
fn files() -> (Vec<Dump>, bool) {
    let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()));
    let mut l = vec![];
    let small = folder(&windows.join("Minidump"), false, false, &mut l);
    let live = folder(&windows.join("LiveKernelReports"), true, true, &mut l);
    l.extend(dump(windows.join("MEMORY.DMP"), false));
    l.sort_by_key(|d| std::cmp::Reverse(d.at));
    (l, small.is_err() || live.is_err())
}

// ---------- from traces to what happened

/// "0x0000007e (0xffffffffc0000005, ...)": the code and what came with it.
fn stop(s: &str) -> (u32, Vec<u64>) {
    static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new("0[xX]([0-9a-fA-F]{1,16})").unwrap());
    let mut l = HEX.captures_iter(s).filter_map(|c| u64::from_str_radix(&c[1], 16).ok());
    (l.next().unwrap_or(0) as u32, l.take(4).collect())
}
fn hex(s: &str) -> u64 {
    u64::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16).unwrap_or(0)
}
/// The second date in the bytes of event 6008 is the last minute in which the PC was alive, in universal time. Its text comes in the
/// language of Windows, with marks that no reader of dates expects.
fn died(e: &Event) -> Option<i64> {
    let v: Vec<u32> = e.binary.get(16..32)?.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]).into()).collect();
    let d = chrono::NaiveDate::from_ymd_opt(v[0] as i32, v[1], v[3])?.and_hms_milli_opt(v[4], v[5], v[6], v[7])?.and_utc().timestamp_millis();
    (d <= e.at && e.at - d < 400 * DAY).then_some(d)
}
/// `\Device\Harddisk2\DR5` is disk 2.
fn number(device: &str) -> String {
    device.to_lowercase().split("harddisk").nth(1).map_or(String::new(), |r| r.chars().take_while(char::is_ascii_digit).collect())
}

/// One start of Windows after a bad end, and what it wrote about it.
#[derive(Default)]
struct Start {
    at: i64,
    case: Option<Case>,
    power: bool,
    last: bool,
    blue: bool,
}
fn off(e: &Event) -> Off {
    if e.get("PowerButtonTimestamp", 6).parse::<u64>().unwrap_or(0) != 0 || e.get("LongPowerButtonPressDetected", 15).eq_ignore_ascii_case("true") {
        Off::Button
    } else if e.get("SleepInProgress", 5).parse::<u32>().unwrap_or(0) != 0 {
        Off::Sleep
    } else {
        Off::Cut
    }
}
const POWER: &str = "Microsoft-Windows-Kernel-Power";
const WHEA: &str = "Microsoft-Windows-WHEA-Logger";

/// Blue screens and sudden ends: each one leaves up to four events and a file.
fn starts(l: &[Event], dumps: &[Dump]) -> Vec<Case> {
    let mut out: Vec<Start> = vec![];
    for e in l {
        let near = |s: &Start| (e.at - s.at).abs() < 3 * MINUTE;
        match (&*e.source, e.id) {
            (POWER, 41) => {
                let n = out.iter().rposition(|s| near(s) && !s.power).unwrap_or_else(|| { out.push(Start { at: e.at, case: Some(Case::new(e.at, Kind::Off)), ..Default::default() }); out.len() - 1 });
                let (s, code) = (&mut out[n], e.get("BugcheckCode", 0).parse().unwrap_or(0));
                s.power = true;
                let c = s.case.as_mut().unwrap();
                c.off = off(e);
                if code != 0 && c.kind == Kind::Off {
                    (c.kind, c.code) = (Kind::Blue, code);
                    c.params = (1..5).map(|n| hex(e.get(&format!("BugcheckParameter{n}"), n))).collect();
                }
            }
            ("EventLog", 6008) => {
                let n = out.iter().rposition(|s| near(s) && !s.last).unwrap_or_else(|| { out.push(Start { at: e.at, case: Some(Case::new(e.at, Kind::Off)), ..Default::default() }); out.len() - 1 });
                out[n].last = true;
                let c = out[n].case.as_mut().unwrap();
                c.at = died(e).unwrap_or(c.at);
                c.up = e.get("", 4).parse().ok();
            }
            (_, 1001) => {
                let (code, params) = stop(e.get("param1", 0));
                // writing a large file takes its time
                let same = out.iter().rposition(|s| !s.blue && (-3 * MINUTE..60 * MINUTE).contains(&(e.at - s.at)) && s.case.as_ref().is_some_and(|c| c.code == 0 || c.code == code));
                let n = same.unwrap_or_else(|| { out.push(Start { at: e.at, case: Some(Case::new(e.at, Kind::Blue)), ..Default::default() }); out.len() - 1 });
                out[n].blue = true;
                let c = out[n].case.as_mut().unwrap();
                (c.kind, c.code, c.params) = (Kind::Blue, code, params);
            }
            _ => {}
        }
    }
    for s in &mut out {
        let c = s.case.as_mut().unwrap();
        for e in l.iter().filter(|e| (-3 * MINUTE..60 * MINUTE).contains(&(e.at - s.at))) {
            if e.id == 1019 && c.kind == Kind::Blue && c.module.is_empty() {
                c.module = e.get("SuspectedDriver", 0).into();
            }
            if fatal(e) && c.kind == Kind::Off && c.off == Off::Cut && (e.at - s.at).abs() < 3 * MINUTE {
                c.off = Off::Hardware;
            }
        }
        if c.kind == Kind::Blue {
            // the small file before the large one, which only holds the last blue screen
            let mine = |d: &&Dump| !d.live && d.head.is_none_or(|h| h.code == c.code) && (-5 * MINUTE..60 * MINUTE).contains(&(d.at - s.at));
            if let Some(d) = dumps.iter().filter(mine).min_by_key(|d| d.size) {
                c.at = d.head.map_or(c.at, |h| h.at);
                c.file = Some(d.path.clone());
            }
        }
    }
    out.into_iter().filter_map(|s| s.case).collect()
}

fn fatal(e: &Event) -> bool {
    e.source == WHEA && (1..=2).contains(&e.level)
}
fn part(e: &Event) -> &'static str {
    match e.id {
        16 | 17 => "pci",
        18 | 19 | 20 => "cpu",
        46 | 47 => "memory",
        _ => "",
    }
}
/// Reports of LiveKernelReports about the graphics card.
const SCREEN: [u32; 7] = [0x117, 0x141, 0x142, 0x193, 0x1a8, 0x1b0, 0x1b8];

/// All that happened after `from`, in groups, the newest first.
pub fn sort(mut events: Vec<Event>, dumps: &[Dump], from: i64) -> Vec<Group> {
    events.sort_by_key(|e| e.at);
    let mut l = starts(&events, dumps);
    let boots: Vec<i64> = events.iter().filter(|e| e.source == POWER || e.source == "EventLog").map(|e| e.at).collect();
    let screen = |at: i64, module: &str, reset: bool, file: Option<PathBuf>, l: &mut Vec<Case>| match l.iter_mut().find(|c| c.kind == Kind::Gpu && (c.at - at).abs() < 2 * MINUTE) {
        // the driver writes several lines each time
        Some(c) => (c.file, c.fatal) = (c.file.take().or(file), c.fatal || reset),
        None => l.push(Case { module: module.into(), file, fatal: reset, ..Case::new(at, Kind::Gpu) }),
    };
    for e in &events {
        let c = |kind| Case::new(e.at, kind);
        match (&*e.source, e.id) {
            (WHEA, _) => {
                // told at the start after a sudden end: it is the reason of that one
                if !(fatal(e) && boots.iter().any(|b| (b - e.at).abs() < 3 * MINUTE)) {
                    l.push(Case { what: part(e).into(), fatal: fatal(e), code: e.id, ..c(Kind::Hardware) });
                }
            }
            ("Display", _) => screen(e.at, e.get("", 0), true, None, &mut l),
            // it writes the same number for a program of the card that failed ("Error occurred on GPUID") and for a restart ("Reset TDR")
            ("nvlddmkm", _) => screen(e.at, &e.source, e.data.iter().any(|d| d.1.contains("TDR")), None, &mut l),
            ("amdwddmg" | "amdkmdag", _) => screen(e.at, &e.source, true, None, &mut l),
            ("disk" | "Disk", id) => l.push(Case { what: number(e.get("", 0)), code: id, ..c(Kind::Disk) }),
            // the driver knows its port and not the number of the disk
            ("storahci" | "stornvme", id) => l.push(Case { what: format!("port {}", if e.source == "storahci" { "SATA" } else { "NVMe" }), code: id, ..c(Kind::Disk) }),
            ("Ntfs" | "Microsoft-Windows-Ntfs", id) => {
                let v = [e.get("DriveName", 0), e.get("DeviceName", 1)].into_iter().find(|v| v.len() == 2 && v.ends_with(':')).unwrap_or("");
                l.push(Case { what: format!("volume {v}").trim().into(), code: id, ..c(Kind::Disk) });
            }
            ("Application Error", _) => l.push(Case { what: e.get("AppName", 0).into(), module: e.get("ModuleName", 3).into(), code: hex(e.get("ExceptionCode", 6)) as u32, ..c(Kind::Program) }),
            ("Application Hang", _) => l.push(Case { what: e.get("AppName", 0).into(), hang: true, ..c(Kind::Program) }),
            _ => {}
        }
    }
    for d in dumps.iter().filter(|d| d.at >= from) {
        let (code, at) = d.head.map_or((0, d.at), |h| (h.code, h.at));
        if d.live {
            let from = d.path.parent().and_then(Path::file_name).map_or(String::new(), |n| n.to_string_lossy().into_owned());
            if SCREEN.contains(&code) || code == 0 && from.eq_ignore_ascii_case("WATCHDOG") {
                screen(at, "", true, Some(d.path.clone()), &mut l);
            } else {
                l.push(Case { code, params: d.head.map_or(vec![], |h| h.params.into()), what: from, file: Some(d.path.clone()), ..Case::new(at, Kind::Stall) });
            }
        } else if let Some(h) = d.head.filter(|h| !l.iter().any(|c| c.kind == Kind::Blue && c.code == h.code && (c.at - h.at).abs() < 90 * MINUTE)) {
            // the log was emptied after it
            l.push(Case { code: h.code, params: h.params.into(), file: Some(d.path.clone()), ..Case::new(h.at, Kind::Blue) });
        }
    }
    group(l)
}
fn group(mut l: Vec<Case>) -> Vec<Group> {
    l.sort_by_key(|c| std::cmp::Reverse(c.at));
    let mut out: Vec<Group> = vec![];
    let mut place = std::collections::HashMap::new();
    for c in l {
        let n = *place.entry(c.key()).or_insert(out.len());
        match out.get_mut(n) {
            Some(g) => g.0.push(c),
            None => out.push(Group(vec![c])),
        }
    }
    out
}

/// Reads it all. Some tenths of a second.
fn look() -> Result<Found, String> {
    let now = crate::now();
    let mut l = vec![];
    for q in SYSTEM {
        l.extend(ask("System", &lately(q), MOST)?);
    }
    l.extend(ask("Application", &lately(PROGRAMS), MOST)?);
    let (dumps, closed) = files();
    let kept = dh_optimizer::win::dword(r"HKLM\SYSTEM\CurrentControlSet\Control\CrashControl", "CrashDumpEnabled");
    Ok(Found { groups: sort(l, &dumps, now - DAYS * DAY), dumps, days: reach(now)?, no_dumps: kept == Some(0), closed })
}

// ---------- one reader for the page, the menu and the home page

/// When the person last saw the page, in milliseconds.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Seen {
    at: i64,
}
const SEEN: &str = "crashes";

#[derive(Default, Clone)]
pub struct Now {
    pub found: Option<Arc<Found>>,
    pub error: Option<String>,
    pub busy: bool,
    /// What came after this is new to the person.
    pub seen: i64,
}
static NOW: Mutex<Now> = Mutex::new(Now { found: None, error: None, busy: false, seen: i64::MAX });
static WAKE: OnceLock<mpsc::Sender<()>> = OnceLock::new();

fn lock() -> MutexGuard<'static, Now> {
    NOW.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn now() -> Now {
    lock().clone()
}
/// Reads again.
pub fn again() {
    if let Some(w) = WAKE.get() {
        lock().busy = true;
        let _ = w.send(()); // the thread lives as long as the app
    }
}
/// The person is looking at the page: nothing on it is new next time.
pub fn saw() {
    let at = crate::now();
    lock().seen = at;
    if cfg!(test) {
        return;
    }
    settings::save_later(SEEN, &Seen { at });
    nav::unnote(SEEN);
}
/// How many things came after the last visit, and whether one of them is a blue screen.
pub fn new(n: &Now) -> (usize, bool) {
    let l = || n.found.iter().flat_map(|f| &f.groups).filter(|g| g.last().at > n.seen);
    (l().map(|g| g.0.iter().filter(|c| c.at > n.seen).count()).sum(), l().any(|g| g.last().kind == Kind::Blue))
}

unsafe extern "system" fn heard(_: EVT_SUBSCRIBE_NOTIFY_ACTION, _: *const core::ffi::c_void, _: EVT_HANDLE) -> u32 {
    if let Some(w) = WAKE.get() {
        let _ = w.send(());
    }
    0
}

/// The reader, once: it reads now, when asked, and when a program breaks while DarkHub is open.
pub fn start(ctx: &Context) {
    let mut first = None;
    WAKE.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        first = Some(rx);
        tx
    });
    let Some(rx) = first else { return };
    lock().busy = true;
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        work::quiet();
        // who never opened the page is told of the last week, not of the whole month
        let seen = settings::load::<Seen>(SEEN).at;
        lock().seen = if seen == 0 { crate::now() - 7 * DAY } else { seen };
        // without it the page still reads when it opens
        let _ears = unsafe { EvtSubscribe(None, None, w!("Application"), &HSTRING::from(format!("*[System[{PROGRAMS}]]")), None, None, Some(heard), EvtSubscribeToFutureEvents.0 as u32) }.map(Handle);
        loop {
            let r = std::panic::catch_unwind(look).unwrap_or_else(|_| Err(String::new()));
            let n = {
                let mut n = lock();
                n.busy = false;
                match r {
                    Ok(f) => (n.found, n.error) = (Some(Arc::new(f)), None),
                    Err(e) => n.error = Some(e),
                }
                n.clone()
            };
            tell(&n);
            ctx.request_repaint_of(ViewportId::ROOT);
            if rx.recv().is_err() {
                return;
            }
            // a program that breaks writes more than one line, and one that breaks in a loop writes many
            std::thread::sleep(Duration::from_millis(400));
            while rx.try_recv().is_ok() {}
            lock().busy = true;
        }
    });
}
/// Only a blue screen is worth a line on the home page.
fn tell(n: &Now) {
    let Some(c) = n.found.iter().flat_map(|f| &f.groups).map(Group::last).find(|c| c.kind == Kind::Blue && c.at > n.seen) else { return nav::unnote(SEEN) };
    let text = |l| {
        let t = dh_core::i18n::I18n::new(l);
        format!("{} {}", t.tx("O PC teve uma tela azul", "The PC had a blue screen"), crate::security::look::ago(&t, c.at))
    };
    nav::note(nav::Note { id: SEEN, icon: "Shatter", text: [text(dh_core::i18n::Lang::Pt), text(dh_core::i18n::Lang::En)], page: "crashes", tab: String::new(), bad: true });
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use dh_core::i18n::{I18n, Lang};

    /// An event as `EvtRender` writes it. `data`: with "name=value" named, without the name as older versions of Windows write it.
    pub fn xml(source: &str, id: u32, level: u8, at: &str, data: &[&str], binary: &str) -> String {
        let data: String = data.iter().map(|d| match d.split_once('=') {
            Some((n, v)) => format!("<Data Name='{n}'>{v}</Data>"),
            None if d.is_empty() => "<Data/>".into(),
            None => format!("<Data>{d}</Data>"),
        }).collect();
        format!("<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='{source}' Guid='{{x}}' EventSourceName='y'/><EventID Qualifiers='16384'>{id}</EventID><Version>0</Version><Level>{level}</Level><Task>0</Task><TimeCreated SystemTime='{at}'/><Computer>PC-DE-ALGUEM</Computer></System><EventData>{data}<Binary>{binary}</Binary></EventData></Event>")
    }
    fn e(source: &str, id: u32, level: u8, at: &str, data: &[&str]) -> Event {
        Event::read(&xml(source, id, level, at, data, "")).unwrap()
    }
    fn ms(at: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(at).unwrap().timestamp_millis()
    }
    const BUG: &str = "Microsoft-Windows-WER-SystemErrorReporting";
    fn power(at: &str, code: &str, button: &str) -> Event {
        e(POWER, 41, 1, at, &[&format!("BugcheckCode={code}"), "BugcheckParameter1=0xffffffffc0000005", "BugcheckParameter2=0x1", "BugcheckParameter3=0x0", "BugcheckParameter4=0x0", "SleepInProgress=0", "PowerButtonTimestamp=0", "BootAppStatus=0", &format!("LongPowerButtonPressDetected={button}")])
    }

    #[test]
    fn an_event_is_read_by_name_or_by_place() {
        let new = e("Application Error", 1000, 2, "2026-12-20T10:00:00.1234567Z", &["AppName=a &amp; b.exe", "AppVersion=1.0", "AppTimeStamp=0", "ModuleName=ntdll.dll", "ModuleVersion=1", "ModuleTimeStamp=0", "ExceptionCode=c0000005"]);
        let old = e("Application Error", 1000, 2, "2026-12-20T10:00:00Z", &["a.exe", "1.0", "", "ntdll.dll", "1", "0", "c0000005"]);
        assert_eq!((new.get("AppName", 0), new.get("ModuleName", 3), new.level), ("a & b.exe", "ntdll.dll", 2));
        assert_eq!((old.get("AppName", 0), old.get("ModuleName", 3), old.get("ExceptionCode", 6)), ("a.exe", "ntdll.dll", "c0000005"));
        assert_eq!(new.at, ms("2026-12-20T10:00:00.123Z"));
        assert_eq!(new.get("Missing", 1), "", "a named field is not taken for another one");
        assert!(Event::read("<Event/>").is_none() && Event::read("").is_none());
    }

    #[test]
    fn a_blue_screen_and_its_four_traces_are_one() {
        // as this PC wrote it: the last sign of life in the bytes, 41 with the same code, 1001 a little later
        let dead = "EA070C0003001000010000002E007C00EA070C0003001000040000002E007C003C0000003C000000";
        let l = vec![
            Event::read(&xml("EventLog", 6008, 2, "2026-12-16T04:03:10Z", &["01:00:46", "16/12/2026", "", "", "7200", "", ""], dead)).unwrap(),
            power("2026-12-16T04:03:02Z", "126", "false"),
            e(BUG, 1001, 2, "2026-12-16T04:03:40Z", &["param1=0x0000007e (0xffffffffc0000005, 0xfffff8024b1c09d9, 0xffffe68d99c36958, 0xffffe68d99c36170)", r"param2=C:\Windows\MEMORY.DMP", "param3=guid"]),
            e(BUG, 1019, 2, "2026-12-16T04:03:40Z", &["SuspectedDriver=ndis.sys"]),
        ];
        let small = Dump { path: r"C:\Windows\Minidump\121626-1.dmp".into(), size: 5, at: ms("2026-12-16T04:02:50Z"), head: None, live: false };
        let large = Dump { path: r"C:\Windows\MEMORY.DMP".into(), size: 500, ..small.clone() };
        let g = sort(l, &[large, small.clone()], 0);
        assert_eq!(g.len(), 1, "{g:?}");
        let c = g[0].last();
        assert_eq!((c.kind, c.code, &*c.module, c.params.len(), c.up), (Kind::Blue, 0x7e, "ndis.sys", 4, Some(7200)));
        assert_eq!((c.at, c.file.as_ref()), (ms("2026-12-16T04:00:46.124Z"), Some(&small.path)));
        assert!(g[0].grave());
    }

    #[test]
    fn without_a_code_the_pc_only_went_off() {
        let l = vec![power("2026-12-01T10:00:00Z", "0", "false"), power("2026-12-02T10:00:00Z", "0", "true"), power("2026-12-03T10:00:00Z", "0", "false"), e(WHEA, 18, 2, "2026-12-03T10:00:05Z", &["ErrorSource=3", "ApicId=0"])];
        let g = sort(l, &[], 0);
        assert_eq!(g.iter().map(|g| (g.last().kind, g.last().off, g.0.len())).collect::<Vec<_>>(), [(Kind::Off, Off::Hardware, 1), (Kind::Off, Off::Button, 1), (Kind::Off, Off::Cut, 1)]);
        assert!(!g.iter().any(Group::grave));
        // the old event alone, of a PC that does not write 41
        let g = sort(vec![e("EventLog", 6008, 2, "2026-12-16T04:03:10Z", &["1:00", "x", "", "", "60", "", ""])], &[], 0);
        assert_eq!((g.len(), g[0].last().kind, g[0].last().up), (1, Kind::Off, Some(60)));
    }

    #[test]
    fn two_bad_starts_in_a_row_are_two() {
        let g = sort(vec![power("2026-12-01T10:00:00Z", "0", "false"), power("2026-12-01T10:02:00Z", "0", "false")], &[], 0);
        assert_eq!((g.len(), g[0].0.len()), (1, 2));
    }

    #[test]
    fn repeated_lines_of_the_graphics_driver_are_one_reset() {
        let l = vec![
            e("nvlddmkm", 153, 2, "2026-12-10T10:00:00Z", &[r"\Device\Video3", "Error occurred on GPUID: 100"]),
            e("nvlddmkm", 153, 2, "2026-12-10T10:00:02Z", &[r"\Device\Video3", "Error occurred on GPUID: 100"]),
            e("Display", 4101, 3, "2026-12-10T10:00:03Z", &["nvlddmkm", ""]),
            e("Display", 4101, 3, "2026-12-11T10:00:03Z", &["amdwddmg", ""]),
        ];
        let live = Dump { path: r"C:\Windows\LiveKernelReports\WATCHDOG\WATCHDOG-1.dmp".into(), size: 1, at: ms("2026-12-10T10:00:20Z"), head: Some(Head { code: 0x141, params: [0; 4], at: ms("2026-12-10T10:00:04Z") }), live: true };
        let g = sort(l, &[live.clone()], 0);
        assert_eq!((g.len(), g[0].0.len(), g[0].last().kind), (1, 2, Kind::Gpu));
        assert_eq!(g[0].0[1].file, Some(live.path));
        assert!(g[0].last().fatal);
        // the same number for less: nothing says that the card restarted
        let n = |at: &str, text: &str| e("nvlddmkm", 153, 2, at, &[r"\Device\Video3", text]);
        let g = sort(vec![n("2026-12-10T10:00:00Z", "Error occurred on GPUID: 100"), n("2026-12-11T10:00:00Z", "Reset TDR occurred on GPUID:100")], &[], 0);
        assert_eq!(g.iter().map(|g| g.last().fatal).collect::<Vec<_>>(), [true, false]);
    }

    #[test]
    fn programs_come_together_with_their_count() {
        let a = |at: &str, app: &str, module: &str, code: &str| e("Application Error", 1000, 2, at, &[app, "1", "0", module, "1", "0", code]);
        let l = vec![a("2026-12-01T10:00:00Z", "Game.exe", "nvwgf2umx.dll", "c0000005"), a("2026-12-02T10:00:00Z", "game.EXE", "nvwgf2umx.dll", "c0000005"), e("Application Hang", 1002, 2, "2026-12-03T10:00:00Z", &["AppName=Game.exe", "AppVersion=1"]), a("2026-12-01T09:00:00Z", "other.exe", "", "zz")];
        let g = sort(l, &[], 0);
        assert_eq!(g.iter().map(|g| (g.last().what.to_lowercase(), g.0.len())).collect::<Vec<_>>(), [("game.exe".to_string(), 3), ("other.exe".into(), 1)]);
        assert!(g[0].last().hang && g[0].0[1].code == 0xC000_0005);
    }

    #[test]
    fn disks_and_volumes_by_what_they_are() {
        let l = vec![
            e("disk", 153, 3, "2026-12-01T10:00:00Z", &[r"\Device\Harddisk12\DR0", "0x1", "0", r"\Device\0000003f"]),
            e("Disk", 7, 2, "2026-12-02T10:00:00Z", &[r"\Device\Harddisk12\DR0"]),
            e("Ntfs", 55, 2, "2026-12-03T10:00:00Z", &["DriveName=D:", r"DeviceName=\Device\HarddiskVolume5"]),
            e(WHEA, 17, 3, "2026-12-03T10:00:00Z", &["ErrorSource=4"]),
            e("storahci", 129, 3, "2026-12-04T10:00:00Z", &[r"\Device\RaidPort0"]),
            e("storahci", 129, 3, "2026-12-04T11:00:00Z", &[r"\Device\RaidPort0"]),
        ];
        let g = sort(l, &[], 0);
        assert_eq!(g.iter().map(|g| (&*g.last().what, g.0.len(), g.grave())).collect::<Vec<_>>(), [("port SATA", 2, false), ("volume D:", 1, true), ("pci", 1, false), ("12", 2, true)]);
    }

    /// The first page of a dump as Windows writes it, with only what is read here.
    fn page(code: u32, at: &str) -> Vec<u8> {
        let mut b = vec![0u8; PAGE];
        b[..8].copy_from_slice(b"PAGEDU64");
        b[0x38..0x3c].copy_from_slice(&code.to_le_bytes());
        b[0x40..0x48].copy_from_slice(&0xffff_ffff_c000_0005u64.to_le_bytes());
        b[0xfa8..0xfb0].copy_from_slice(&(((ms(at) + 11_644_473_600_000) * 10_000) as u64).to_le_bytes());
        b
    }
    #[test]
    fn the_first_page_of_a_dump_tells_the_code_and_the_time() {
        let at = "2026-12-16T04:00:46Z";
        let h = head(&page(0x133, at)).unwrap();
        assert_eq!((h.code, h.params[0], h.at), (0x133, 0xffff_ffff_c000_0005, ms(at)));
        assert!(head(b"PAGEDU64").is_none() && head(&[0; PAGE]).is_none());
        let mut bad = page(1, at);
        bad[0xfa8..0xfb0].fill(0xff);
        assert!(head(&bad).is_none(), "a date that cannot be");
    }
    #[test]
    fn a_dump_tells_of_a_blue_screen_that_the_log_forgot() {
        let dir = std::env::temp_dir().join(format!("dh-crashes-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("WATCHDOG")).unwrap();
        std::fs::write(dir.join("1.dmp"), page(0x133, "2026-12-16T04:00:46Z")).unwrap();
        std::fs::write(dir.join("WATCHDOG").join("2.DMP"), b"short").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        let (mut l, mut flat) = (vec![], vec![]);
        folder(&dir, false, true, &mut l).unwrap();
        folder(&dir, false, false, &mut flat).unwrap();
        assert!(folder(&dir.join("missing"), false, false, &mut flat).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((l.len(), flat.len()), (2, 1));
        let g = sort(vec![], &l, 0);
        assert_eq!((g.len(), g[0].last().code, g[0].last().at), (1, 0x133, ms("2026-12-16T04:00:46Z")));
    }

    #[test]
    fn what_came_after_the_last_visit_is_new() {
        let g = sort(vec![power("2026-12-01T10:00:00Z", "0", "false"), power("2026-12-02T10:00:00Z", "0", "false"), power("2026-12-03T10:00:00Z", "59", "false")], &[], 0);
        let mut n = Now { found: Some(Arc::new(Found { groups: g, ..Default::default() })), seen: ms("2026-12-01T12:00:00Z"), ..Default::default() };
        assert_eq!(new(&n), (2, true));
        n.seen = ms("2026-12-04T12:00:00Z");
        assert_eq!(new(&n), (0, false));
    }

    /// The real log of this PC, only read: the questions are ones that Windows understands, and every answer has words.
    #[test]
    fn this_pc_answers() {
        let began = std::time::Instant::now();
        let f = look().unwrap();
        println!("{} groups, {} files, {} days, {:?}", f.groups.len(), f.dumps.len(), f.days, began.elapsed());
        for l in [Lang::Pt, Lang::En] {
            let t = I18n::new(l);
            let r = crate::crashes_words::report(&t, &f, &[("Windows", "11".into())]);
            println!("{r}");
            for k in ["USERNAME", "COMPUTERNAME"] {
                let name = std::env::var(k).unwrap_or_default();
                assert!(name.len() < 3 || !r.split(|c: char| !c.is_alphanumeric()).any(|w| w.eq_ignore_ascii_case(&name)), "{k} is in the report");
            }
            assert!(!r.contains(r":\"), "no folder in the report");
        }
        assert!(ask("DarkHub-has-no-such-log", "*", 1).is_err());
    }
}
