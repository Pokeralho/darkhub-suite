//! The drives of the PC: what each one is, its partitions, its health, heat and speed, asked straight from Windows' storage driver.
//! The handles ask for no rights, so nothing here can write. None stays open: that would get in the way of "safely remove".
use crate::i18n::I18n;
use crate::proc;
use crate::sensors::Volume;
use crate::theme::P;
use eframe::egui::Color32;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::GetDevicePowerState;
use windows::core::HSTRING;

/// What a partition is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Role {
    Esp,
    Msr,
    Recovery,
    Basic,
    Dynamic,
    Spaces,
    Linux,
    Extended,
    #[default]
    Unknown,
}
impl Role {
    pub fn id(self) -> &'static str {
        match self {
            Role::Esp => "esp",
            Role::Msr => "msr",
            Role::Recovery => "recovery",
            Role::Basic => "basic",
            Role::Dynamic => "dynamic",
            Role::Spaces => "spaces",
            Role::Linux => "linux",
            Role::Extended => "extended",
            Role::Unknown => "unknown",
        }
    }
    /// By its type in the partition table: GPT writes a GUID there, MBR a number.
    pub fn of(gpt: Option<&str>, mbr: Option<u64>) -> Self {
        if let Some(g) = gpt.filter(|g| !g.is_empty()) {
            return match g.trim_matches(['{', '}']).to_lowercase().as_str() {
                "c12a7328-f81f-11d2-ba4b-00a0c93ec93b" => Role::Esp,
                "e3c9e316-0b5c-4db8-817d-f92df00215ae" => Role::Msr,
                "de94bba4-06d1-4d40-a16a-bfd50179d6ac" => Role::Recovery,
                "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7" => Role::Basic,
                "5808c8aa-7e8f-42e0-85d2-e1e90434cfb3" | "af9b60a0-1431-4f62-bc68-3311714a69ad" => Role::Dynamic,
                "e75caf8f-f680-4cee-afa3-b001e56efc2d" => Role::Spaces,
                "0fc63daf-8483-4772-8e79-3d69d8477de4" | "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f" | "e6d6d379-f507-44c2-a23c-238f2a3df928" | "4f68bce3-e8cd-4db1-96e7-fbcaf984b709" => Role::Linux,
                _ => Role::Unknown,
            };
        }
        match mbr {
            None => Role::Unknown,
            Some(5 | 15) => Role::Extended,
            Some(66) => Role::Dynamic,
            Some(39) => Role::Recovery,
            Some(131 | 130 | 142) => Role::Linux,
            Some(239) => Role::Esp,
            Some(_) => Role::Basic,
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Part {
    /// As Windows counts them; not the place in the table that the disk engine uses. The start is what both agree on.
    pub number: u32,
    pub offset: u64,
    pub size: u64,
    pub role: Role,
    /// The Windows that is running is here.
    pub windows: bool,
    /// MBR: the one that an old PC starts from.
    pub active: bool,
    /// Its name in a GPT table.
    pub name: String,
    pub letter: Option<char>,
    pub label: String,
    pub fs: String,
    pub free: Option<u64>,
}

/// What a drive says about its own health; `None` is what it does not say.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Smart {
    /// It answered about its health, and not only with a counter or two.
    pub told: bool,
    /// SATA: the drive itself says that it is failing.
    pub failing: bool,
    /// NVMe, by bit: 0 no spare blocks, 1 too hot, 2 not reliable, 3 read only, 4 its protection against power loss.
    pub critical: u8,
    /// NVMe: spare blocks left and the least there should be, in %.
    pub spare: Option<(u8, u8)>,
    pub hours: Option<u64>,
    pub cycles: Option<u64>,
    /// Bytes since it was new.
    pub read: Option<u64>,
    pub written: Option<u64>,
    /// Times the power went away without a warning.
    pub unsafe_off: Option<u64>,
    /// NVMe: data that could not be read back.
    pub errors: Option<u64>,
    /// Sectors replaced, in doubt and lost.
    pub moved: Option<u64>,
    pub waiting: Option<u64>,
    pub lost: Option<u64>,
    /// Errors on the way between the drive and the PC. The count never goes down, so it only informs.
    pub cable: Option<u64>,
    /// SATA: number, value, worst value and raw counter of every line of the table.
    pub table: Vec<(u8, u8, u8, u64)>,
}

#[derive(Clone, Default, Debug)]
pub struct Drive {
    pub model: String,
    pub bus: &'static str,
    pub size: Option<u64>,
    /// Percentage of the rated life already used (can pass 100).
    pub used: Option<u8>,
    /// The temperature that its own limits are about.
    pub temp: Option<f32>,
    /// N of `\\.\PhysicalDriveN`.
    pub number: u32,
    pub serial: String,
    pub firmware: String,
    /// `None`: it does not say.
    pub ssd: Option<bool>,
    /// "GPT", "MBR", "RAW" without a table, "" when it could not be read.
    pub table: &'static str,
    pub parts: Vec<Part>,
    /// The thermometers inside it. One may be much hotter than `temp` on a cool drive.
    pub temps: Vec<f32>,
    /// Its own limits: when it asks for care and when it protects itself.
    pub warm: Option<f32>,
    pub hot: Option<f32>,
    pub smart: Option<Smart>,
    /// Its health was asked about; before that nothing can be said.
    pub asked: bool,
    /// What Windows says of a drive that says nothing itself.
    pub word: Option<State>,
    /// Bytes per second, and the share of the time it was at work, in %.
    pub read: Option<f64>,
    pub write: Option<f64>,
    pub busy: Option<f32>,
}

/// How a drive is, from the least to the most urgent.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum State {
    #[default]
    Unknown,
    Healthy,
    Attention,
    Failing,
}
impl State {
    pub fn word(self, t: &I18n) -> &'static str {
        match self {
            State::Unknown => t.tx("Sem leitura", "No reading"),
            State::Healthy => t.tx("Saudável", "Healthy"),
            State::Attention => t.tx("Atenção", "Attention"),
            State::Failing => t.tx("Com falha", "Failing"),
        }
    }
    pub fn color(self) -> Color32 {
        match self {
            State::Unknown => P.soft,
            State::Healthy => P.ok,
            State::Attention => P.warn,
            State::Failing => P.bad,
        }
    }
}

/// Why a drive is in its state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    Failing,
    Spare,
    Reliability,
    ReadOnly,
    Hot,
    PowerLoss,
    Worn(u8),
    Moved(u64),
    Waiting(u64),
    Lost(u64),
    WindowsBad,
    WindowsWarn,
    Usb,
    Raid,
    Silent,
}
impl Why {
    fn state(self) -> State {
        match self {
            Why::Failing | Why::Spare | Why::Reliability | Why::ReadOnly | Why::WindowsBad => State::Failing,
            Why::Hot | Why::PowerLoss | Why::Worn(_) | Why::Moved(_) | Why::Waiting(_) | Why::Lost(_) | Why::WindowsWarn => State::Attention,
            Why::Usb | Why::Raid | Why::Silent => State::Unknown,
        }
    }
    pub fn text(self, t: &I18n) -> String {
        let (s, n) = match self {
            Why::Failing => (t.tx("O disco avisa que está falhando", "The drive says it is failing"), 0),
            Why::Spare => (t.tx("Os blocos de reserva acabaram", "It ran out of spare blocks"), 0),
            Why::Reliability => (t.tx("O disco diz que não é confiável", "The drive is no longer reliable"), 0),
            Why::ReadOnly => (t.tx("O disco só pode ser lido agora", "The drive can only be read now"), 0),
            Why::Hot => (t.tx("O disco está quente demais", "The drive is too hot"), 0),
            Why::PowerLoss => (t.tx("Sem proteção contra queda de luz", "No protection against power loss"), 0),
            Why::Worn(n) => (t.tx("{n}% da vida útil já foi usada", "{n}% of its rated life is used"), n.into()),
            Why::Moved(1) => (t.tx("1 setor ruim já trocado", "1 bad sector replaced"), 1),
            Why::Moved(n) => (t.tx("{n} setores ruins já trocados", "{n} bad sectors replaced"), n),
            Why::Waiting(1) => (t.tx("1 setor difícil de ler", "1 sector hard to read"), 1),
            Why::Waiting(n) => (t.tx("{n} setores difíceis de ler", "{n} sectors hard to read"), n),
            Why::Lost(1) => (t.tx("1 setor não pôde ser lido", "1 sector could not be read"), 1),
            Why::Lost(n) => (t.tx("{n} setores não puderam ser lidos", "{n} sectors could not be read"), n),
            Why::WindowsBad => (t.tx("O Windows acusa defeito nele", "Windows says it is broken"), 0),
            Why::WindowsWarn => (t.tx("O Windows pede atenção a ele", "Windows asks for attention"), 0),
            Why::Usb => (t.tx("O adaptador esconde a saúde", "The adapter hides its health"), 0),
            Why::Raid => (t.tx("O RAID esconde a saúde", "The RAID hides its health"), 0),
            Why::Silent => (t.tx("Este disco não informa a saúde", "It does not report its health"), 0),
        };
        s.replace("{n}", &t.num(n as f64, 0))
    }
}

impl Drive {
    /// The Windows that is running is on it.
    pub fn windows(&self) -> bool {
        self.parts.iter().any(|p| p.windows)
    }
    pub fn efi(&self) -> bool {
        self.parts.iter().any(|p| p.role == Role::Esp)
    }
    /// "C:  D:"
    pub fn letters(&self) -> String {
        self.parts.iter().filter_map(|p| p.letter).map(|l| format!("{l}:")).collect::<Vec<_>>().join("  ")
    }
    /// How much of its rated life is left, in %.
    pub fn life(&self) -> Option<u8> {
        self.used.map(|u| 100u8.saturating_sub(u))
    }
    pub fn own_limits(&self) -> bool {
        self.warm.is_some() || self.hot.is_some()
    }
    /// Amber and red: its own limits or, without them, the usual ones for its kind.
    pub fn limits(&self) -> (f32, f32) {
        let (warm, hot): (f32, f32) = match (self.bus, self.ssd) {
            ("NVMe", _) => (70.0, 80.0),
            (_, Some(false)) => (50.0, 60.0),
            _ => (60.0, 70.0),
        };
        match (self.warm, self.hot) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, hot.max(w + 5.0)),
            (None, Some(h)) => (warm.min(h - 5.0), h),
            _ => (warm, hot),
        }
    }
    /// Its state and what decided it, the most urgent first. Nobody else decides whether a drive is well.
    pub fn state(&self) -> (State, Vec<Why>) {
        let mut l = vec![];
        let mut add = |on: bool, w: Why| if on { l.push(w) };
        let told = self.used.is_some() || self.smart.as_ref().is_some_and(|s| s.told);
        if let Some(s) = &self.smart {
            let bit = |n: u8| s.critical & 1 << n != 0;
            add(s.failing, Why::Failing);
            add(bit(0) || s.spare.is_some_and(|(left, least)| left < least), Why::Spare);
            add(bit(2), Why::Reliability);
            add(bit(3), Why::ReadOnly);
            add(bit(1), Why::Hot);
            add(bit(4), Why::PowerLoss);
            // an SSD replaces blocks all its life, and its makers count other things under these numbers
            if self.ssd == Some(false) {
                for (n, w) in [(s.lost, Why::Lost as fn(u64) -> Why), (s.waiting, Why::Waiting), (s.moved, Why::Moved)] {
                    add(n.is_some_and(|n| n > 0), w(n.unwrap_or(0)));
                }
            }
        }
        add(self.used.is_some_and(|u| u >= 90), Why::Worn(self.used.unwrap_or(0)));
        if !told && l.is_empty() {
            let silent = match self.bus {
                "USB" => Why::Usb,
                "RAID" => Why::Raid,
                _ => Why::Silent,
            };
            match self.word {
                Some(State::Failing) => l.push(Why::WindowsBad),
                Some(State::Attention) => l.push(Why::WindowsWarn),
                Some(State::Healthy) => return (State::Healthy, l),
                _ => l.push(silent),
            }
        }
        (l.iter().map(|w| w.state()).max().unwrap_or(State::Healthy), l)
    }
}

/// The one that needs the user the most, when there is one.
pub fn worst(drives: &[Drive]) -> Option<(&Drive, State, Why)> {
    drives.iter().filter_map(|d| {
        let (s, why) = d.state();
        (s >= State::Attention).then(|| (d, s, why[0]))
    }).max_by_key(|x| x.1)
}

// ---------------------------------------------------------------- asking Windows

struct Device(HANDLE);
impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: opened by `open`, and closed only here
        let _ = unsafe { CloseHandle(self.0) };
    }
}

const QUERY: u32 = 0x002D_1400;
const PREDICT_FAILURE: u32 = 0x002D_1100;
const GEOMETRY: u32 = 0x0007_00A0;
const LAYOUT: u32 = 0x0007_0050;
const PERFORMANCE: u32 = 0x0007_0020;
const EXTENTS: u32 = 0x0056_0000;

impl Device {
    fn open(path: &str) -> Option<Self> {
        let path = HSTRING::from(path);
        // SAFETY: a plain call; 0 = no right to read or write
        unsafe { CreateFileW(&path, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) }.ok().map(Self)
    }
    fn drive(n: u32) -> Option<Self> {
        Self::open(&format!(r"\\.\PhysicalDrive{n}"))
    }
    /// Is it awake? Asking this wakes nothing.
    fn on(&self) -> bool {
        let mut on = windows::core::BOOL(1);
        // SAFETY: a plain call on a handle that is open; what gives no answer counts as awake
        !unsafe { GetDevicePowerState(self.0, &mut on) }.as_bool() || on.as_bool()
    }
    /// The answer, as long as it is. `room` is the most that can come.
    fn ask(&self, code: u32, question: &[u8], room: usize) -> Option<Vec<u8>> {
        let mut b = vec![0u8; room];
        let mut got = 0;
        // SAFETY: both buffers live through the call, with their real sizes
        unsafe { DeviceIoControl(self.0, code, (!question.is_empty()).then(|| question.as_ptr().cast()), question.len() as u32, Some(b.as_mut_ptr().cast()), room as u32, Some(&mut got), None) }.ok()?;
        b.truncate(got as usize);
        Some(b)
    }
    fn property(&self, id: u32) -> Option<Vec<u8>> {
        let mut q = [0u8; 12];
        q[..4].copy_from_slice(&id.to_le_bytes());
        self.ask(QUERY, &q, 1024)
    }
    /// A page of an NVMe drive. `kind`: 1 what it is, 2 a log.
    fn nvme(&self, property: u32, kind: u32, page: u32, len: usize) -> Option<Vec<u8>> {
        const HEAD: usize = 48; // the question and STORAGE_PROTOCOL_SPECIFIC_DATA
        let mut q = vec![0u8; HEAD + len];
        for (i, v) in [property, 0, 3, kind, page, 0, 40, len as u32].iter().enumerate() {
            q[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        let b = self.ask(QUERY, &q, q.len())?;
        (b.len() == q.len()).then(|| b[HEAD..].to_vec())
    }
}

/// A little-endian number; 0 past the end of the answer.
fn num(b: &[u8], at: usize, len: usize) -> u64 {
    b.get(at..at + len).map_or(0, |b| b.iter().rev().fold(0, |v, x| v << 8 | u64::from(*x)))
}
fn celsius(kelvin: u64) -> Option<f32> {
    kelvin.checked_sub(273).filter(|c| (1..120).contains(c)).map(|c| c as f32)
}

/// Model, serial number, firmware and bus.
fn identity(b: &[u8]) -> (String, String, String, &'static str) {
    let text = |at: usize| match num(b, at, 4) as usize {
        0 => String::new(),
        at => b.get(at..).unwrap_or(&[]).iter().take_while(|c| **c != 0).map(|c| *c as char).collect::<String>().trim().to_string(),
    };
    let bus = match num(b, 28, 4) {
        1 => "SCSI",
        3 => "ATA",
        7 => "USB",
        8 => "RAID",
        9 => "iSCSI",
        10 => "SAS",
        11 => "SATA",
        12 => "SD",
        13 => "MMC",
        14 | 15 => "Virtual",
        16 => "Storage Spaces",
        17 => "NVMe",
        19 => "UFS",
        _ => "",
    };
    (format!("{} {}", text(12), text(16)).trim().to_string(), text(24), text(20), bus)
}

/// The partition table as Windows sees it, in the order of the disk.
fn layout(b: &[u8]) -> (&'static str, Vec<Part>) {
    const ENTRY: usize = 144;
    let gpt = match num(b, 0, 4) {
        0 => false,
        1 => true,
        _ => return ("RAW", vec![]),
    };
    let guid = |b: &[u8]| {
        let tail = |r: std::ops::Range<usize>| b.get(r).unwrap_or(&[]).iter().map(|x| format!("{x:02x}")).collect::<String>();
        format!("{:08x}-{:04x}-{:04x}-{}-{}", num(b, 0, 4), num(b, 4, 2), num(b, 6, 2), tail(8..10), tail(10..16))
    };
    let mut l: Vec<Part> = b.get(48..).unwrap_or(&[]).chunks_exact(ENTRY).take(num(b, 4, 4) as usize).filter(|e| num(e, 24, 4) > 0 && num(e, 16, 8) > 0).map(|e| Part {
        number: num(e, 24, 4) as u32,
        offset: num(e, 8, 8),
        size: num(e, 16, 8),
        role: if gpt { Role::of(Some(&guid(&e[32..48])), None) } else { Role::of(None, Some(num(e, 32, 1))) },
        active: !gpt && e[33] != 0,
        name: if gpt { String::from_utf16_lossy(&e[72..144].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect::<Vec<_>>()) } else { String::new() },
        ..Default::default()
    }).collect();
    l.sort_by_key(|p| p.offset);
    (if gpt { "GPT" } else { "MBR" }, l)
}

/// Where each volume with a letter lies: letter, then disk and start of every piece of it.
fn places(volumes: &[Volume]) -> Vec<(char, usize, Vec<(u32, u64)>)> {
    volumes.iter().enumerate().filter_map(|(n, v)| {
        let l = v.mount.strip_suffix(":\\")?.chars().next()?.to_ascii_uppercase();
        let b = Device::open(&format!(r"\\.\{l}:"))?.ask(EXTENTS, &[], 8 + 24 * 32)?;
        Some((l, n, b.get(8..)?.chunks_exact(24).take(num(&b, 0, 4) as usize).map(|e| (num(e, 0, 4) as u32, num(e, 8, 8))).collect()))
    }).collect()
}

/// Gives the partitions of drive `n` their letters. A volume in several pieces has its letter on all of them, but its free
/// space belongs to none.
fn name(parts: &mut [Part], n: u32, places: &[(char, usize, Vec<(u32, u64)>)], volumes: &[Volume], windows: Option<char>) {
    for p in parts {
        let Some((l, v, pieces)) = places.iter().find(|x| x.2.iter().any(|(d, at)| *d == n && (p.offset..p.offset + p.size).contains(at))) else { continue };
        let v = &volumes[*v];
        p.letter = Some(*l);
        p.windows = windows == Some(*l);
        (p.label, p.fs) = (v.label.clone(), v.fs.clone());
        p.free = (pieces.len() == 1).then_some(v.free);
    }
}

/// Health log of an NVMe drive: its temperature, the thermometers inside, the life used and the rest.
fn nvme_log(b: &[u8]) -> Option<(f32, Vec<f32>, u8, Smart)> {
    let temp = celsius(num(b, 1, 2))?; // an empty answer has none
    let count = |at| Some(num(b, at, 8));
    let data = |at| Some(num(b, at, 8).saturating_mul(512_000));
    let s = Smart {
        told: true,
        critical: b[0],
        spare: Some((b[3], b[4])),
        read: data(32),
        written: data(48),
        cycles: count(112),
        hours: count(128).filter(|h| *h > 0),
        unsafe_off: count(144),
        errors: count(160),
        ..Default::default()
    };
    Some((temp, (0..8).filter_map(|i| celsius(num(b, 200 + 2 * i, 2))).collect(), b[5], s))
}

/// What a SATA drive says: whether it is failing, then its table of counters.
fn sata_table(b: &[u8]) -> Option<(Option<f32>, Smart)> {
    let table: Vec<_> = b.get(6..)?.chunks_exact(12).take(30).filter(|e| e[0] != 0).map(|e| (e[0], e[3], e[4], num(e, 5, 6))).collect();
    let failing = num(b, 0, 4) != 0;
    if table.is_empty() && !failing {
        return None;
    }
    // makers use the upper bytes for other things
    let get = |id: u8| table.iter().find(|r| r.0 == id).map(|r| r.3 & 0xFFFF_FFFF);
    let temp = get(194).or_else(|| get(190)).map(|v| (v & 0xFF) as f32).filter(|v| (1.0..120.0).contains(v));
    let s = Smart { told: true, failing, hours: get(9).filter(|h| (1..=200_000).contains(h)), cycles: get(12), moved: get(5), waiting: get(197), lost: get(198), cable: get(199), ..Default::default() };
    Some((temp, Smart { table, ..s }))
}

/// StorageDeviceTemperatureProperty: the first thermometer is the one the limits are about.
fn thermometer(b: &[u8]) -> Option<(Vec<f32>, Option<f32>, Option<f32>)> {
    let c = |at| Some(num(b, at, 2) as u16 as i16).filter(|c| (1..120).contains(c)).map(f32::from);
    let l: Vec<f32> = (0..num(b, 12, 2).min(8) as usize).filter_map(|i| c(24 + i * 16 + 2)).collect();
    (!l.is_empty()).then(|| (l, c(10), c(8)))
}

/// What does not change while a drive is plugged in, and how many times in a row each question got no answer: some adapters take
/// long to refuse, so after three times they are left in peace.
#[derive(Default)]
struct Known {
    id: String,
    limits: Option<(Option<f32>, Option<f32>)>,
    no: [u8; 3],
    /// What it said last, and when.
    said: Option<(Instant, Drive)>,
}
/// Does what was said `age` ago still do? A drive that sleeps is not asked: it would wake up.
fn enough(age: Option<Duration>, every: Duration, on: bool, now: bool) -> bool {
    !on || !now && age.is_some_and(|a| a < every)
}
impl Known {
    fn ask<T>(&mut self, n: usize, f: impl FnOnce() -> Option<T>) -> Option<T> {
        let r = if self.no[n] < 3 { f() } else { None };
        self.no[n] = if r.is_some() { 0 } else { (self.no[n] + 1).min(3) };
        r
    }
}

impl Drive {
    fn id(&self) -> String {
        format!("{}|{}|{:?}", self.model, self.serial, self.size)
    }
    /// What it is and how it is divided. Without media it has no size, and is not a drive. `was`: the last time.
    fn read(n: u32, was: &[Self]) -> Option<Self> {
        let h = Device::drive(n)?;
        if !h.on() && let Some(d) = was.iter().find(|d| d.number == n) {
            return Some(d.clone()); // asleep, and nothing changes on it
        }
        let size = h.ask(GEOMETRY, &[], 256).filter(|b| b.len() >= 32).map(|b| num(&b, 24, 8)).filter(|s| *s > 0)?;
        let mut d = Drive { number: n, size: Some(size), ..Default::default() };
        if let Some(b) = h.property(0) {
            (d.model, d.serial, d.firmware, d.bus) = identity(&b);
        }
        if d.model.is_empty() {
            d.model = format!("Disk {n}");
        }
        // StorageDeviceSeekPenaltyProperty: what has no arm to move is an SSD
        d.ssd = h.property(7).filter(|b| b.len() >= 9).map(|b| b[8] == 0);
        if let Some(b) = h.ask(LAYOUT, &[], 48 + 144 * 256) {
            (d.table, d.parts) = layout(&b);
        }
        Some(d)
    }
    /// `now`: also what was asked a moment ago.
    fn examine(&mut self, k: &mut Known, now: bool) {
        self.asked = true;
        if k.id != self.id() {
            *k = Known { id: self.id(), ..Default::default() };
        }
        let Some(h) = Device::drive(self.number) else { return };
        // only the log of an NVMe drive is free: a SATA one stops its work to answer
        let every = if self.bus == "NVMe" || k.limits.is_some() { Duration::ZERO } else { SATA };
        let on = h.on();
        if enough(k.said.as_ref().map(|s| s.0.elapsed()), every, on, now) {
            if let Some((_, d)) = &k.said {
                (self.used, self.smart, self.warm, self.hot) = (d.used, d.smart.clone(), d.warm, d.hot);
                (self.temp, self.temps) = if on { (d.temp, d.temps.clone()) } else { (None, vec![]) };
            }
            return;
        }
        // behind a RAID controller it may be either
        if matches!(self.bus, "NVMe" | "RAID" | "") && let Some((temp, temps, used, smart)) = k.ask(0, || nvme_log(&h.nvme(50, 2, 2, 512)?)) {
            (self.temp, self.temps, self.used, self.smart) = (Some(temp), temps, Some(used), Some(smart));
            // two numbers of the identity page, also in kelvin
            let own = k.limits.get_or_insert_with(|| h.nvme(49, 1, 1, 4096).or_else(|| h.nvme(50, 1, 1, 4096)).map_or((None, None), |b| (celsius(num(&b, 266, 2)), celsius(num(&b, 268, 2)))));
            (self.warm, self.hot) = *own;
        } else if self.bus != "NVMe" && let Some((temp, smart)) = k.ask(1, || sata_table(&h.ask(PREDICT_FAILURE, &[], 516)?)) {
            (self.temp, self.smart) = (temp, Some(smart));
        }
        if self.temp.is_none() && let Some((l, warm, hot)) = k.ask(2, || thermometer(&h.property(52)?)) {
            (self.temp, self.temps) = (l.first().copied(), l);
            (self.warm, self.hot) = (self.warm.or(warm), self.hot.or(hot));
        }
        if self.warm.zip(self.hot).is_some_and(|(w, h)| w >= h) {
            self.warm = None;
        }
        if self.temp.is_some() || self.smart.is_some() {
            k.said = Some((Instant::now(), self.clone()));
        }
    }
}

fn volumes() -> Vec<Volume> {
    let mut l: Vec<Volume> = sysinfo::Disks::new_with_refreshed_list().iter().map(|d| Volume { mount: d.mount_point().to_string_lossy().into_owned(), label: d.name().to_string_lossy().into_owned(), fs: d.file_system().to_string_lossy().into_owned(), total: d.total_space(), free: d.available_space() }).collect();
    l.sort_by(|a, b| a.mount.cmp(&b.mount));
    l
}
/// The disk of Windows first, then by number: every page shows them in this order.
fn list(volumes: &[Volume], was: &[Drive]) -> Vec<Drive> {
    let places = places(volumes);
    let windows = std::env::var("SystemDrive").ok().and_then(|s| s.chars().next()).map(|c| c.to_ascii_uppercase());
    let mut l: Vec<Drive> = (0..32).filter_map(|n| Drive::read(n, was)).map(|mut d| {
        // a stick without a table is one volume from its first sector
        if d.parts.is_empty() && places.iter().any(|x| x.2.contains(&(d.number, 0))) {
            d.parts = vec![Part { size: d.size.unwrap_or(0), role: Role::Basic, ..Default::default() }];
        }
        name(&mut d.parts, d.number, &places, volumes, windows);
        d
    }).collect();
    l.sort_by_key(|d| (!d.windows(), d.number));
    l
}

/// Every drive now, with its health. It may take a while: for threads that can wait; pages have `Snapshot::drives`.
pub fn drives() -> Vec<Drive> {
    let mut l = list(&volumes(), &[]);
    l.iter_mut().for_each(|d| d.examine(&mut Known::default(), true));
    l
}

// ---------------------------------------------------------------- following them

const EVERY: Duration = Duration::from_secs(5);
/// How often a drive that is not NVMe is asked how it is.
const SATA: Duration = Duration::from_secs(60);
/// An older reading of heat is not the present.
const FRESH: Duration = Duration::from_secs(10);

/// Something changed on a disk: do not wait for the next pass.
pub fn again() {
    AGAIN.store(true, Relaxed);
}
static AGAIN: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Seen {
    at: Option<Instant>,
    drives: Vec<Drive>,
    volumes: Vec<Volume>,
}
/// Looks at drives and volumes every five seconds, on a thread of its own: one that does not answer must not stop the other
/// sensors. The thread ends when this is dropped.
pub(crate) struct Watch(Arc<Mutex<Seen>>);
impl Watch {
    pub fn start() -> Self {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let weak = Arc::downgrade(&seen);
        std::thread::Builder::new().name("drives".into()).spawn(move || {
            let put = |f: &dyn Fn(&mut Seen)| weak.upgrade().map(|s| f(&mut s.lock().unwrap_or_else(|e| e.into_inner()))).is_some();
            let (mut known, words, mut first, mut now) = (HashMap::<u32, Known>::new(), Words::default(), true, false);
            let mut l: Vec<Drive> = vec![];
            loop {
                let volumes = volumes();
                put(&|s| s.volumes = volumes.clone());
                l = list(&volumes, &l);
                if std::mem::take(&mut first) {
                    put(&|s| s.drives = l.clone()); // a disk that has to wake up does not hold back the others
                }
                known.retain(|n, _| l.iter().any(|d| d.number == *n));
                for d in &mut l {
                    d.examine(known.entry(d.number).or_default(), now);
                }
                words.add(&mut l);
                if !put(&|s| (s.drives, s.at) = (l.clone(), Some(Instant::now()))) {
                    return;
                }
                let t = Instant::now();
                now = false;
                while t.elapsed() < EVERY && !now {
                    now = AGAIN.swap(false, Relaxed);
                    std::thread::sleep(Duration::from_millis(100));
                    if weak.strong_count() == 0 {
                        return;
                    }
                }
            }
        }).expect("the thread starts");
        Self(seen)
    }
    pub fn get(&self) -> (Vec<Drive>, Vec<Volume>) {
        let s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut l = s.drives.clone();
        if s.at.is_some_and(|t| t.elapsed() > FRESH) {
            l.iter_mut().for_each(|d| (d.temp, d.temps) = (None, vec![]));
        }
        (l, s.volumes.clone())
    }
}

/// Windows' own word on the drives that say nothing. It takes seconds to come, so each drive is asked about once.
#[derive(Default, Clone)]
struct Words(Arc<Mutex<HashMap<String, Option<State>>>>);
impl Words {
    fn add(&self, l: &mut [Drive]) {
        let mut known = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut new = vec![];
        for d in l.iter_mut().filter(|d| d.state().0 == State::Unknown) {
            match known.get(&d.id()) {
                Some(w) => d.word = *w,
                None => {
                    known.insert(d.id(), None);
                    new.push((d.number, d.id()));
                }
            }
        }
        if new.is_empty() {
            return;
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let Ok(s) = proc::ps("Get-PhysicalDisk | ForEach-Object { '{0} {1}' -f $_.DeviceId, [int]$_.HealthStatus }", Duration::from_secs(60)) else { return };
            let said = said(&s);
            let mut known = me.0.lock().unwrap_or_else(|e| e.into_inner());
            for (n, id) in new {
                known.insert(id, said.get(&n).copied());
            }
        });
    }
}
/// Lines of a drive number and Windows' code for its health.
fn said(s: &str) -> HashMap<u32, State> {
    s.lines().filter_map(|l| {
        let (n, word) = l.trim().split_once(' ')?;
        let w = match word.trim() {
            "0" => State::Healthy,
            "1" => State::Attention,
            "2" => State::Failing,
            _ => return None,
        };
        Some((n.parse().ok()?, w))
    }).collect()
}

/// What each drive read and wrote since the last call.
#[derive(Default)]
pub(crate) struct Speeds(HashMap<u32, [u64; 4]>);
impl Speeds {
    pub fn read(&mut self, drives: &mut [Drive]) {
        let mut now = HashMap::new();
        for d in drives {
            let Some(b) = Device::drive(d.number).and_then(|h| h.ask(PERFORMANCE, &[], 88)) else { continue };
            let c = [0, 8, 32, 56].map(|at| num(&b, at, 8));
            if let Some((read, write, busy)) = self.0.get(&d.number).and_then(|was| rates(*was, c)) {
                (d.read, d.write, d.busy) = (Some(read), Some(write), Some(busy));
            }
            now.insert(d.number, c);
        }
        self.0 = now;
    }
}
/// Bytes read, bytes written, time without work and time, both in 100 ns. Numbers that go down belong to another drive.
fn rates(was: [u64; 4], now: [u64; 4]) -> Option<(f64, f64, f32)> {
    let d: Vec<f64> = was.iter().zip(now).map(|(a, b)| b.checked_sub(*a).map(|v| v as f64)).collect::<Option<_>>()?;
    let s = d[3] / 1e7;
    (s > 0.0).then(|| (d[0] / s, d[1] / s, (100.0 - d[2] / d[3] * 100.0).clamp(0.0, 100.0) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;

    /// The log of the NVMe drive of the PC where this was written, as it answered.
    fn kingston() -> Vec<u8> {
        let mut b = vec![0u8; 512];
        b[1..3].copy_from_slice(&317u16.to_le_bytes());
        (b[3], b[4], b[5]) = (100, 10, 18);
        for (at, v) in [(32, 119_922_000u64), (48, 139_492_187), (112, 586), (128, 5881), (144, 126)] {
            b[at..at + 8].copy_from_slice(&v.to_le_bytes());
        }
        b[200..202].copy_from_slice(&317u16.to_le_bytes());
        b[202..204].copy_from_slice(&339u16.to_le_bytes());
        b
    }
    fn table(failing: u32, rows: &[(u8, u64)]) -> Vec<u8> {
        let mut b = vec![0u8; 516];
        b[..4].copy_from_slice(&failing.to_le_bytes());
        for (i, (id, raw)) in rows.iter().enumerate() {
            let at = 6 + i * 12;
            b[at] = *id;
            (b[at + 3], b[at + 4]) = (100, 99);
            b[at + 5..at + 11].copy_from_slice(&raw.to_le_bytes()[..6]);
        }
        b
    }
    fn nvme(b: &[u8]) -> Drive {
        let (temp, temps, used, smart) = nvme_log(b).unwrap();
        Drive { bus: "NVMe", ssd: Some(true), temp: Some(temp), temps, used: Some(used), smart: Some(smart), warm: Some(75.0), hot: Some(80.0), ..Default::default() }
    }
    fn sata(b: &[u8], ssd: bool) -> Drive {
        let (temp, smart) = sata_table(b).unwrap();
        Drive { bus: "SATA", ssd: Some(ssd), temp, smart: Some(smart), ..Default::default() }
    }

    #[test]
    fn a_sata_drive_is_asked_once_a_minute_and_never_asleep() {
        let ask = |age: Option<u64>, every, on, now| !enough(age.map(Duration::from_secs), every, on, now);
        assert_eq!([None, Some(5), Some(59), Some(60)].map(|a| ask(a, SATA, true, false)), [true, false, false, true]);
        assert!(ask(Some(5), SATA, true, true), "who asks for a new reading gets it");
        assert!(ask(Some(5), Duration::ZERO, true, false), "an NVMe drive is always asked");
        assert!([None, Some(5), Some(600)].iter().all(|a| !ask(*a, SATA, false, true)), "nothing wakes it up");
    }
    #[test]
    fn a_healthy_nvme_drive() {
        let d = nvme(&kingston());
        let s = d.smart.clone().unwrap();
        assert_eq!((d.temp, d.temps.clone(), d.life(), s.hours, s.cycles, s.unsafe_off), (Some(44.0), vec![44.0, 66.0], Some(82), Some(5881), Some(586), Some(126)));
        assert_eq!((s.written.unwrap() / 1_000_000_000, s.read.unwrap() / 1_000_000_000), (71_419, 61_400));
        assert_eq!((d.state(), d.limits(), d.own_limits()), ((State::Healthy, vec![]), (75.0, 80.0), true));
        assert!(nvme_log(&[0; 512]).is_none(), "an empty answer is no answer");
    }
    #[test]
    fn a_worn_or_failing_nvme_drive() {
        let mut b = kingston();
        b[5] = 93;
        assert_eq!(nvme(&b).state(), (State::Attention, vec![Why::Worn(93)]));
        b[5] = 130;
        assert_eq!((nvme(&b).life(), nvme(&b).state().0), (Some(0), State::Attention));
        for (bit, want) in [(0, (State::Failing, Why::Spare)), (1, (State::Attention, Why::Hot)), (2, (State::Failing, Why::Reliability)), (3, (State::Failing, Why::ReadOnly)), (4, (State::Attention, Why::PowerLoss))] {
            let mut b = kingston();
            b[0] = 1 << bit;
            let (s, why) = nvme(&b).state();
            assert_eq!((s, why[0]), want);
        }
        let mut b = kingston();
        b[3] = 9; // under the least there should be
        assert_eq!(nvme(&b).state().0, State::Failing);
    }
    #[test]
    fn sata_drives_by_their_table() {
        // a cheap SSD: it replaces blocks all its life, and that is no defect
        let ssd = sata(&table(0, &[(5, 3), (9, 12_912), (12, 1592), (194, 0x0000_0029_0029), (197, 8), (199, 2)]), true);
        assert_eq!((ssd.temp, ssd.state().0, ssd.life(), ssd.limits()), (Some(41.0), State::Healthy, None, (60.0, 70.0)));
        assert_eq!(ssd.smart.as_ref().map(|s| (s.hours, s.cycles, s.cable, s.table.len())), Some((Some(12_912), Some(1592), Some(2), 6)));
        // the same numbers on a hard disk are a warning
        let hdd = sata(&table(0, &[(5, 12), (9, 41_000), (190, 38), (197, 1), (198, 0)]), false);
        assert_eq!((hdd.temp, hdd.state()), (Some(38.0), (State::Attention, vec![Why::Waiting(1), Why::Moved(12)])));
        let failing = sata(&table(1, &[(5, 2100), (9, 0)]), false);
        assert_eq!((failing.state().0, failing.state().1[0], failing.smart.as_ref().unwrap().hours), (State::Failing, Why::Failing, None), "0 hours is no reading");
        assert!(sata_table(&table(0, &[])).is_none());
        // some drives count other things in the upper bytes, and one with an absurd number says nothing
        assert_eq!(sata(&table(0, &[(9, 0x1234_0000_0064)]), true).smart.unwrap().hours, Some(100));
        assert_eq!(sata(&table(0, &[(9, 9_000_000)]), true).smart.unwrap().hours, None);
    }
    #[test]
    fn a_drive_that_says_nothing() {
        let d = |bus, word| Drive { bus, word, ..Default::default() };
        assert_eq!(d("USB", None).state(), (State::Unknown, vec![Why::Usb]));
        assert_eq!(d("RAID", None).state(), (State::Unknown, vec![Why::Raid]));
        assert_eq!(d("SATA", None).state(), (State::Unknown, vec![Why::Silent]));
        assert_eq!(d("USB", Some(State::Healthy)).state(), (State::Healthy, vec![]));
        assert_eq!(d("USB", Some(State::Attention)).state(), (State::Attention, vec![Why::WindowsWarn]));
        assert_eq!(d("SAS", Some(State::Failing)).state(), (State::Failing, vec![Why::WindowsBad]));
        // what the drive itself says goes before the word of Windows
        assert_eq!(Drive { word: Some(State::Failing), ..nvme(&kingston()) }.state().0, State::Healthy);
        // a counter alone is not health
        assert_eq!(Drive { bus: "USB", smart: Some(Smart { hours: Some(10), ..Default::default() }), ..Default::default() }.state().0, State::Unknown);
        assert_eq!(said("0 0\r\n1 1\n 2 2 \n3 5\nx 0"), HashMap::from([(0, State::Healthy), (1, State::Attention), (2, State::Failing)]));
    }
    #[test]
    fn the_most_urgent_one_and_every_reason_has_words() {
        let bad = Drive { number: 3, ..sata(&table(1, &[(5, 1)]), false) };
        let all = [nvme(&kingston()), sata(&table(0, &[(5, 1)]), false), bad];
        assert_eq!(worst(&all).map(|(d, s, w)| (d.number, s, w)), Some((3, State::Failing, Why::Failing)));
        assert!(worst(&all[..1]).is_none());
        let whys = [Why::Failing, Why::Spare, Why::Reliability, Why::ReadOnly, Why::Hot, Why::PowerLoss, Why::Worn(91), Why::Moved(1), Why::Moved(2400), Why::Waiting(1), Why::Waiting(2), Why::Lost(1), Why::Lost(2), Why::WindowsBad, Why::WindowsWarn, Why::Usb, Why::Raid, Why::Silent];
        for t in [I18n::new(Lang::Pt), I18n::new(Lang::En)] {
            assert!(whys.iter().all(|w| w.text(&t).len() > 10 && !w.text(&t).contains('{')));
        }
        assert_eq!(Why::Moved(2400).text(&I18n::new(Lang::Pt)), "2.400 setores ruins já trocados");
    }
    #[test]
    fn limits_of_each_kind() {
        let d = |bus, ssd, warm, hot| Drive { bus, ssd, warm, hot, ..Default::default() }.limits();
        assert_eq!((d("NVMe", Some(true), None, None), d("SATA", Some(false), None, None), d("USB", None, None, None)), ((70.0, 80.0), (50.0, 60.0), (60.0, 70.0)));
        assert_eq!((d("NVMe", None, Some(85.0), None), d("NVMe", None, None, Some(65.0))), ((85.0, 90.0), (60.0, 65.0)));
    }
    #[test]
    fn partition_tables() {
        let entry = |at: u64, size: u64, number: u32| {
            let mut e = vec![0u8; 144];
            e[8..16].copy_from_slice(&at.to_le_bytes());
            e[16..24].copy_from_slice(&size.to_le_bytes());
            e[24..28].copy_from_slice(&number.to_le_bytes());
            e
        };
        let head = |style: u32, count: u32| [style.to_le_bytes(), count.to_le_bytes()].concat().into_iter().chain([0; 40]).collect::<Vec<u8>>();
        let mut data = entry(1 << 30, 5 << 30, 2);
        data[32..48].copy_from_slice(&[0xa2, 0xa0, 0xd0, 0xeb, 0xe5, 0xb9, 0x33, 0x44, 0x87, 0xc0, 0x68, 0xb6, 0xb7, 0x26, 0x99, 0xc7]);
        for (i, c) in "Dados".encode_utf16().enumerate() {
            data[72 + i * 2..74 + i * 2].copy_from_slice(&c.to_le_bytes());
        }
        let mut efi = entry(1 << 20, 100 << 20, 1);
        efi[32..48].copy_from_slice(&[0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b]);
        let (kind, mut l) = layout(&[head(1, 3), data, efi, entry(0, 0, 0)].concat());
        assert_eq!((kind, l.iter().map(|p| (p.number, p.role, p.name.as_str())).collect::<Vec<_>>()), ("GPT", vec![(1, Role::Esp, ""), (2, Role::Basic, "Dados")]));
        // letters come by the place on the disk, never by the number
        let v = [Volume { mount: "D:\\".into(), label: "Jogos".into(), fs: "NTFS".into(), total: 5 << 30, free: 1 << 30 }];
        name(&mut l, 1, &[('D', 0, vec![(1, 1 << 30)])], &v, Some('D'));
        assert_eq!((l[0].letter, l[1].letter, l[1].windows, l[1].free, l[1].label.as_str()), (None, Some('D'), true, Some(1 << 30), "Jogos"));
        let mut other = l.clone();
        other.iter_mut().for_each(|p| (p.letter, p.free) = (None, None));
        name(&mut other, 0, &[('D', 0, vec![(1, 1 << 30)])], &v, None);
        assert!(other.iter().all(|p| p.letter.is_none()), "another disk");
        name(&mut other, 1, &[('D', 0, vec![(1, 1 << 30), (2, 0)])], &v, None);
        assert_eq!((other[1].letter, other[1].free), (Some('D'), None), "in two pieces");

        let (mut active, mut extended) = (entry(1 << 20, 1 << 30, 1), entry(2 << 30, 1 << 30, 0));
        (active[32], active[33], extended[32]) = (7, 1, 15);
        let (kind, l) = layout(&[head(0, 4), active, extended].concat());
        assert_eq!((kind, l.len(), l[0].role, l[0].active), ("MBR", 1, Role::Basic, true));
        assert_eq!((layout(&head(2, 0)), layout(&[])), (("RAW", vec![]), ("MBR", vec![])));
        assert_eq!((Role::of(Some("{FFFF}"), None), Role::of(None, Some(66)), Role::of(None, None)), (Role::Unknown, Role::Dynamic, Role::Unknown));
    }
    #[test]
    fn speeds_between_two_answers() {
        // half a second, 3 MB read, 1 MB written, idle for a quarter of the time
        assert_eq!(rates([0, 0, 0, 0], [3_000_000, 1_000_000, 1_250_000, 5_000_000]), Some((6e6, 2e6, 75.0)));
        assert_eq!((rates([9, 0, 0, 0], [1, 0, 0, 10]), rates([0; 4], [0; 4])), (None, None));
    }
    #[test]
    fn a_question_that_is_refused_is_not_repeated_forever() {
        let (mut k, mut asked) = (Known::default(), 0);
        for _ in 0..9 {
            k.ask(0, || { asked += 1; None::<()> });
        }
        k.ask(1, || Some(()));
        assert_eq!((asked, k.no), (3, [3, 0, 0]));
        assert_eq!(thermometer(&{ let mut b = vec![0u8; 40]; (b[8], b[10], b[12], b[26]) = (80, 70, 1, 44); b }), Some((vec![44.0], Some(70.0), Some(80.0))));
        assert!(thermometer(&[0; 40]).is_none());
    }
    /// The real drives, against what Windows' own commands say of them.
    #[test]
    fn drives_of_this_pc() {
        let l = drives();
        println!("{l:#?}");
        assert!(!l.is_empty() && l.iter().any(|d| d.windows() && d.letters().contains("C:")));
        let v: serde_json::Value = serde_json::from_str(&proc::ps("@{ d = @(Get-Disk | ForEach-Object { @{ n = $_.Number; m = $_.FriendlyName; s = $_.Size } }); p = @(Get-Partition | ForEach-Object { @{ d = $_.DiskNumber; n = $_.PartitionNumber; o = $_.Offset; s = $_.Size; l = [string]$_.DriveLetter } }) } | ConvertTo-Json -Depth 3", Duration::from_secs(90)).unwrap()).unwrap();
        // a card reader with nothing in it has no size, and is no drive yet
        for d in v["d"].as_array().unwrap().iter().filter(|d| d["s"].as_u64() > Some(0)) {
            let own = l.iter().find(|x| u64::from(x.number) == d["n"]).unwrap();
            assert!(own.model.contains(d["m"].as_str().unwrap().trim()) && own.size.unwrap() >= d["s"].as_u64().unwrap(), "{own:?} {d}");
        }
        let own: usize = l.iter().map(|d| d.parts.len()).sum();
        assert_eq!(own, v["p"].as_array().unwrap().len());
        for p in v["p"].as_array().unwrap() {
            let d = l.iter().find(|x| u64::from(x.number) == p["d"]).unwrap();
            let o = d.parts.iter().find(|x| x.offset == p["o"].as_u64().unwrap()).unwrap();
            assert_eq!((u64::from(o.number), o.size, o.letter), (p["n"].as_u64().unwrap(), p["s"].as_u64().unwrap(), p["l"].as_str().and_then(|s| s.chars().next()).filter(char::is_ascii_alphabetic)));
        }
        let mut s = Speeds::default();
        let mut now = l.clone();
        s.read(&mut now);
        assert!(now.iter().all(|d| d.read.is_none()), "one answer is no speed");
        std::thread::sleep(Duration::from_millis(300));
        s.read(&mut now);
        assert!(now.iter().any(|d| d.read.is_some_and(|r| r >= 0.0) && d.busy.is_some_and(|b| (0.0..=100.0).contains(&b))));
    }
    #[test]
    fn the_thread_brings_them_and_ends() {
        let w = Watch::start();
        let t = Instant::now();
        while !(w.get().0.iter().any(|d| d.asked) && !w.get().1.is_empty()) {
            assert!(t.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
        }
        println!("{:?}", t.elapsed());
        let weak = Arc::downgrade(&w.0);
        drop(w);
        assert!(weak.upgrade().is_none());
    }
}
