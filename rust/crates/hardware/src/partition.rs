//! Partitioning (Disk Studio). The rules are pure functions carried over one by one from `partitionPolicy.js`: what
//! could not be read counts as "no". Flow: `plan` reads everything and previews; `apply` takes that plan and the disk
//! name the user typed, reads everything again, and hands one operation to `partition-ops.ps1`, which checks the
//! target once more on its own. Partition numbers are the ones Windows uses, not the engine's slots.
use crate::disk;
use base64::Engine;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
const TIB: u64 = 1 << 40;
pub const MIN_PARTITION: u64 = 16 * MIB;
/// Windows may round a size to its own alignment; a difference under this is not a failure.
const TOLERANCE: u64 = 2 * MIB;
/// Smaller gaps are alignment leftovers, not usable free space.
const MIN_FREE: u64 = 8 * MIB;
const PLAN_TTL: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fs {
    Ntfs,
    ExFat,
    Fat32,
}
impl Fs {
    pub const ALL: [Fs; 3] = [Fs::Ntfs, Fs::ExFat, Fs::Fat32];
    pub fn name(self) -> &'static str {
        match self {
            Fs::Ntfs => "NTFS",
            Fs::ExFat => "exFAT",
            Fs::Fat32 => "FAT32",
        }
    }
    pub fn max_label(self) -> usize {
        match self {
            Fs::Ntfs => 32,
            Fs::ExFat => 15,
            Fs::Fat32 => 11,
        }
    }
    fn max_size(self) -> Option<u64> {
        (self == Fs::Fat32).then_some(32 * GIB)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Esp,
    Msr,
    Recovery,
    Basic,
    Dynamic,
    Spaces,
    Linux,
    Extended,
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
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BitLocker {
    NoVolume,
    Off,
    On,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// `None`: predicted, does not exist yet.
    pub number: Option<u32>,
    pub offset: u64,
    pub size: u64,
    pub guid: String,
    pub logical: bool,
    pub role: Role,
    pub letter: Option<char>,
    pub is_boot: bool,
    pub is_system: bool,
    pub fs: Option<String>,
    pub label: String,
    pub free: Option<u64>,
    pub volume: Option<String>,
    pub bitlocker: BitLocker,
    pub pagefile: bool,
    pub windows: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    pub offset: u64,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub number: u32,
    pub name: String,
    pub serial: String,
    pub unique_id: String,
    pub guid: String,
    pub bus: String,
    pub style: String,
    pub size: u64,
    pub sector: u64,
    pub is_boot: bool,
    pub is_system: bool,
    pub offline: bool,
    pub read_only: bool,
    pub clustered: bool,
    /// Its partition list could not be read: shown, but no free space and no changes.
    pub unread: bool,
    pub parts: Vec<Part>,
    pub free: Vec<Gap>,
}
impl Disk {
    /// Holds Windows or a boot partition: the screen offers nothing at all.
    pub fn view_only(&self) -> bool {
        self.is_boot || self.is_system || self.parts.iter().any(|p| p.role == Role::Esp)
    }
}

pub struct Listing {
    pub elevated: bool,
    pub used_letters: Vec<char>,
    pub disks: Vec<Disk>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    Init,
    Create { offset: u64, size: u64, fs: Fs, label: String, letter: Option<char> },
    Delete { part: u32 },
    Resize { part: u32, size: u64 },
    Format { part: u32, fs: Fs, label: String, full: bool },
    Letter { part: u32, letter: char },
}
#[derive(Clone, Debug, PartialEq)]
pub struct Req {
    pub disk: u32,
    pub op: Op,
}
impl Req {
    pub fn part(&self) -> Option<u32> {
        match self.op {
            Op::Init | Op::Create { .. } => None,
            Op::Delete { part } | Op::Resize { part, .. } | Op::Format { part, .. } | Op::Letter { part, .. } => Some(part),
        }
    }
    pub fn valid(mut self) -> Result<Req, &'static str> {
        let aligned = |v: u64| v > 0 && v % MIB == 0;
        let letter_ok = |c: char| ('D'..='Z').contains(&c);
        let clean = |l: &mut String, fs: Fs| {
            *l = l.trim().to_string();
            l.encode_utf16().count() <= fs.max_label() && !l.chars().any(|c| (c as u32) < 32 || r#""*/:<>?\|"#.contains(c))
        };
        if self.disk > 63 {
            return Err("disk");
        }
        if self.part().is_some_and(|p| !(1..=128).contains(&p)) {
            return Err("partition");
        }
        match &mut self.op {
            Op::Create { offset, size, .. } if !aligned(*offset) || !aligned(*size) => return Err("size"),
            Op::Create { letter: Some(l), .. } | Op::Letter { letter: l, .. } if !letter_ok(*l) => return Err("letter"),
            Op::Resize { size, .. } if !aligned(*size) => return Err("size"),
            _ => {}
        }
        if let Op::Create { label, fs, .. } | Op::Format { label, fs, .. } = &mut self.op {
            if !clean(label, *fs) {
                return Err("label");
            }
        }
        Ok(self)
    }
}

#[derive(Clone, Default, Debug)]
pub struct Inspect {
    pub scheme: String,
    pub any_gpt: bool,
    /// (offset, file system) seen by reading the disk itself.
    pub layout: Vec<(u64, String)>,
}

#[derive(Clone, Default, Debug)]
pub struct Context {
    pub elevated: bool,
    pub job_busy: bool,
    pub engine_system: Option<Vec<u32>>,
    pub app_letters: Vec<char>,
    pub used_letters: Vec<char>,
    pub inspect: Option<Inspect>,
    /// Volume path (lower case) -> nothing has it open.
    pub locks: HashMap<String, bool>,
    pub limits: Option<(u64, u64)>,
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Verdict {
    pub blockers: Vec<&'static str>,
    pub warnings: Vec<&'static str>,
    pub data_loss: bool,
}

/// Reasons the whole disk is off limits.
fn disk_blockers(d: &Disk, c: &Context) -> Vec<&'static str> {
    let any = |f: fn(&Part) -> bool| d.parts.iter().any(f);
    [
        (!c.elevated, "not_elevated"),
        (c.job_busy, "job_running"),
        (c.engine_system.is_none(), "engine_unavailable"),
        (d.is_boot || d.is_system || c.engine_system.as_ref().is_some_and(|s| s.contains(&d.number)) || any(|p| p.is_boot || p.is_system || p.windows), "system_disk"),
        (any(|p| p.role == Role::Esp), "efi_disk"),
        (any(|p| matches!(p.role, Role::Dynamic | Role::Spaces)), "unsupported_disk"),
        (d.offline, "disk_offline"),
        (d.read_only, "disk_readonly"),
        (d.unread, "partitions_unread"),
        (d.clustered, "disk_clustered"),
        (d.name.is_empty(), "disk_unnamed"),
    ]
    .into_iter()
    .filter_map(|(on, code)| on.then_some(code))
    .collect()
}

fn in_use(p: &Part, c: &Context) -> bool {
    p.volume.as_ref().is_none_or(|v| c.locks.get(&v.to_lowercase()) != Some(&true))
}

/// What may happen for one request. `c` is read just before this call.
pub fn evaluate(req: &Req, d: &Disk, c: &Context) -> Verdict {
    let mut b = disk_blockers(d, c);
    let mut w = vec![];
    let mut data_loss = false;
    let mut no = |on: bool, code: &'static str| {
        if on && !b.contains(&code) {
            b.push(code);
        }
    };
    let part = req.part().and_then(|n| d.parts.iter().find(|p| p.number == Some(n)));
    if req.part().is_some() {
        let Some(p) = part else {
            no(true, "no_partition");
            return Verdict { blockers: b, warnings: w, data_loss };
        };
        let allowed = p.role == Role::Basic || (p.role == Role::Linux && matches!(req.op, Op::Delete { .. }));
        no(!allowed, "protected_partition");
        no(p.is_boot || p.is_system || p.windows, "system_partition");
        no(p.pagefile, "pagefile");
        no(p.letter.is_some_and(|l| c.app_letters.contains(&l)), "app_volume");
    }
    match (&req.op, part) {
        (Op::Init, _) => {
            no(d.style != "RAW" || !d.parts.is_empty(), "already_initialized");
            match &c.inspect {
                None => no(true, "inspect_failed"),
                Some(i) => no(i.scheme != "none" || i.any_gpt, "table_recoverable"),
            }
        }
        (Op::Create { offset, size, fs, letter, .. }, _) => {
            let end = offset.saturating_add(*size);
            no(d.style == "RAW", "not_initialized");
            no(!d.free.iter().any(|g| *offset >= g.offset && end <= g.offset + g.size), "outside_free_space");
            no(*size < MIN_PARTITION, "too_small");
            no(fs.max_size().is_some_and(|m| *size > m), "fat32_too_big");
            if d.style == "MBR" {
                no(d.parts.iter().filter(|p| !p.logical).count() >= 4, "mbr_full");
                no(end > 2 * TIB, "mbr_limit");
            }
            no(letter.is_some_and(|l| c.used_letters.contains(&l)), "letter_taken");
            w.push("create_two_steps");
        }
        (Op::Delete { .. }, Some(p)) => {
            data_loss = true;
            no(p.offset == 0, "no_table"); // a stick with no partition table: Windows answers "Not Supported"
            no(p.role == Role::Basic && p.volume.is_some() && in_use(p, c), "volume_in_use");
            if p.role == Role::Linux {
                w.push("linux_partition");
            }
            if matches!(p.bitlocker, BitLocker::On | BitLocker::Unknown) {
                w.push("bitlocker_delete");
            }
            if p.logical {
                w.push("logical_no_backup");
            }
            w.push("delete_erases");
        }
        (Op::Format { fs, .. }, Some(p)) => {
            data_loss = true;
            no(p.volume.is_none(), "no_volume");
            no(p.volume.is_some() && in_use(p, c), "volume_in_use");
            no(matches!(p.bitlocker, BitLocker::On | BitLocker::Unknown), "bitlocker");
            no(fs.max_size().is_some_and(|m| p.size > m), "fat32_too_big");
            w.push("format_erases");
        }
        (Op::Resize { size, .. }, Some(p)) => {
            no(p.fs.as_deref() != Some("NTFS"), "resize_ntfs_only");
            no(matches!(p.bitlocker, BitLocker::On | BitLocker::Unknown), "bitlocker");
            match c.limits {
                None => no(true, "limits_unknown"),
                Some((min, max)) => {
                    no(*size == p.size, "same_size");
                    no(*size < min, "below_minimum");
                    no(*size > max, "above_maximum");
                    if *size > p.size {
                        let end = p.offset + p.size;
                        let next = d.free.iter().find(|g| g.offset >= end && g.offset - end < MIB);
                        no(next.is_none_or(|g| size - p.size > g.size + (g.offset - end)), "no_space_after");
                    }
                }
            }
            w.push("power_loss");
        }
        (Op::Letter { letter, .. }, Some(p)) => {
            no(p.volume.is_none(), "no_volume");
            let same = p.letter == Some(*letter);
            no(same, "same_letter");
            no(!same && c.used_letters.contains(letter), "letter_taken");
            if p.letter.is_some() {
                w.push("letter_paths");
            }
        }
        (_, None) => {} // answered above
    }
    Verdict { blockers: b, warnings: w, data_loss }
}

/// Free gaps, from the end of the first MiB to the last usable byte.
pub fn free_gaps(parts: &[Part], size: u64, style: &str) -> Vec<Gap> {
    let end = if style == "GPT" { size.saturating_sub(MIB) } else { size };
    let mut sorted: Vec<_> = parts.iter().map(|p| (p.offset, p.size)).collect();
    sorted.sort_unstable();
    let mut cursor = MIB;
    let mut out = vec![];
    for (offset, len) in sorted {
        if offset > cursor {
            out.push(Gap { offset: cursor, size: offset - cursor });
        }
        cursor = cursor.max(offset + len);
    }
    if end > cursor {
        out.push(Gap { offset: cursor, size: end - cursor });
    }
    out.retain(|g| g.size >= MIN_FREE);
    out
}

/// A free gap cut to whole MiB, which is what Windows accepts without rounding.
pub fn align(g: Gap) -> Gap {
    let offset = g.offset.div_ceil(MIB) * MIB;
    Gap { offset, size: (g.offset + g.size).saturating_sub(offset) / MIB * MIB }
}

/// The disk as it should look afterwards.
pub fn predict(req: &Req, d: &Disk) -> Disk {
    let mut d = d.clone();
    let at = req.part().and_then(|n| d.parts.iter().position(|p| p.number == Some(n)));
    match (&req.op, at) {
        (Op::Init, _) => d.style = "GPT".into(),
        (Op::Create { offset, size, fs, label, letter }, _) => d.parts.push(Part {
            number: None, offset: *offset, size: *size, guid: String::new(), logical: false, role: Role::Basic, letter: *letter, is_boot: false, is_system: false,
            fs: Some(fs.name().into()), label: label.clone(), free: None, volume: None, bitlocker: BitLocker::Off, pagefile: false, windows: false,
        }),
        (Op::Delete { .. }, Some(i)) => {
            d.parts.remove(i);
        }
        (Op::Resize { size, .. }, Some(i)) => {
            d.parts[i].size = *size;
            d.parts[i].free = None;
        }
        (Op::Format { fs, label, .. }, Some(i)) => {
            d.parts[i].fs = Some(fs.name().into());
            d.parts[i].label = label.clone();
            d.parts[i].free = None;
        }
        (Op::Letter { letter, .. }, Some(i)) => d.parts[i].letter = Some(*letter),
        (_, None) => {}
    }
    d.parts.sort_by_key(|p| p.offset);
    d.free = free_gaps(&d.parts, d.size, &d.style);
    d
}

/// Differences between what was predicted and what the disk shows now. Empty: the operation did what it said.
pub fn verify(req: &Req, want: &Disk, got: &Disk) -> Vec<String> {
    if req.op == Op::Init {
        return if got.style == "GPT" { vec![] } else { vec!["style".into()] };
    }
    // the nearest: a logical partition may start 64 KB after its extended one
    let at = |l: &'_ [Part], offset: u64| l.iter().enumerate().map(|(i, p)| (p.offset.abs_diff(offset), i)).filter(|d| d.0 < TOLERANCE).min().map(|d| d.1);
    let mut out = vec![];
    for w in &want.parts {
        let Some(g) = at(&got.parts, w.offset).map(|i| &got.parts[i]) else {
            out.push(format!("missing:{}", w.offset));
            continue;
        };
        if g.size.abs_diff(w.size) >= TOLERANCE {
            out.push(format!("size:{}", w.offset));
        }
        let changed = w.number.is_none() || w.number == req.part();
        if changed && !matches!(req.op, Op::Delete { .. }) {
            if w.fs.is_some() && g.fs != w.fs {
                out.push(format!("fs:{}", w.offset));
            }
            if w.letter.is_some() && g.letter != w.letter {
                out.push(format!("letter:{}", w.offset));
            }
        }
    }
    out.extend(got.parts.iter().filter(|g| at(&want.parts, g.offset).is_none()).map(|g| format!("extra:{}", g.offset)));
    out
}

// ---------------------------------------------------------------- reading

fn role(gpt: Option<&str>, mbr: Option<u64>) -> Role {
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

/// ConversionStatus 0 = fully decrypted. A suspended volume has ProtectionStatus 0 but is still encrypted.
fn bitlocker_state(row: Option<&Value>) -> BitLocker {
    match row {
        None => BitLocker::Unknown,
        Some(r) if num(&r["conversion"]) == Some(0) && num(&r["protection"]) == Some(0) => BitLocker::Off,
        Some(_) => BitLocker::On,
    }
}

/// PowerShell writes one-item lists as the item, and big numbers as floats.
fn list(v: &Value) -> Vec<&Value> {
    match v {
        Value::Null => vec![],
        Value::Array(a) => a.iter().filter(|v| !v.is_null()).collect(),
        v => vec![v],
    }
}
fn num(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
}
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().into(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}
fn letter(v: &Value) -> Option<char> {
    let s = text(v);
    let mut c = s.chars();
    c.next().map(|c| c.to_ascii_uppercase()).filter(|l| l.is_ascii_uppercase() && c.next().is_none())
}

/// Rows of `LIST_SCRIPT` -> disks with their partitions, in disk-number order.
pub fn shape(raw: &Value) -> Listing {
    let volumes = list(&raw["volumes"]);
    let enc: HashMap<String, &Value> = list(&raw["encryption"]).into_iter().map(|e| (text(&e["path"]).to_lowercase(), e)).collect();
    let pagefiles: Vec<char> = list(&raw["pagefiles"]).into_iter().filter_map(letter).collect();
    let system = letter(&raw["systemDrive"]);
    let failed: Vec<u64> = list(&raw["partitionsFailed"]).into_iter().filter_map(num).collect();
    let on = |v: &Value| v.as_bool() == Some(true);
    let mut disks: Vec<Disk> = list(&raw["disks"]).into_iter().filter_map(|d| {
        let number = num(&d["number"])?;
        let mut parts: Vec<Part> = list(&raw["partitions"]).into_iter().filter(|p| num(&p["disk"]) == Some(number)).filter_map(|p| {
            let volume = list(&p["accessPaths"]).into_iter().map(text).find(|a| a.to_lowercase().starts_with(r"\\?\volume{"));
            let vol = volume.as_ref().and_then(|v| volumes.iter().find(|x| text(&x["path"]).eq_ignore_ascii_case(v)));
            let l = letter(&p["letter"]);
            Some(Part {
                number: Some(num(&p["number"])? as u32),
                offset: num(&p["offset"])?,
                size: num(&p["size"])?,
                guid: text(&p["guid"]),
                logical: false,
                role: role(p["gptType"].as_str(), num(&p["mbrType"])),
                letter: l,
                is_boot: on(&p["isBoot"]),
                is_system: on(&p["isSystem"]),
                fs: vol.map(|v| text(&v["fs"])).filter(|s| !s.is_empty()),
                label: vol.map(|v| text(&v["label"])).unwrap_or_default(),
                free: vol.and_then(|v| num(&v["free"])),
                bitlocker: match vol {
                    None => BitLocker::NoVolume,
                    Some(v) if on(&raw["encryptionRead"]) => bitlocker_state(enc.get(&text(&v["path"]).to_lowercase()).copied()),
                    Some(_) => BitLocker::Unknown,
                },
                volume,
                pagefile: l.is_some_and(|l| pagefiles.contains(&l)),
                windows: l.is_some() && l == system,
            })
        }).collect();
        parts.sort_by_key(|p| p.offset);
        // by place: what Get-Partition calls "Logical" is only the FAT16 type (6), wherever it is
        let inside: Vec<_> = parts.iter().filter(|p| p.role == Role::Extended).map(|p| p.offset..p.offset + p.size).collect();
        for p in parts.iter_mut().filter(|p| p.role != Role::Extended) {
            p.logical = inside.iter().any(|e| e.contains(&p.offset));
        }
        let (style, size, unread) = (text(&d["style"]), num(&d["size"])?, failed.contains(&number));
        Some(Disk {
            number: number as u32,
            name: text(&d["name"]),
            serial: text(&d["serial"]),
            unique_id: text(&d["uniqueId"]),
            guid: text(&d["guid"]),
            bus: text(&d["bus"]),
            size,
            sector: num(&d["sectorSize"]).filter(|s| *s > 0).unwrap_or(512),
            is_boot: on(&d["isBoot"]),
            is_system: on(&d["isSystem"]),
            offline: on(&d["isOffline"]),
            read_only: on(&d["isReadOnly"]),
            clustered: on(&d["isClustered"]),
            unread,
            free: if unread { vec![] } else { free_gaps(&parts, size, &style) },
            parts,
            style,
        })
    }).collect();
    disks.sort_by_key(|d| d.number);
    Listing { elevated: on(&raw["elevated"]), used_letters: list(&raw["usedLetters"]).into_iter().filter_map(letter).collect(), disks }
}

/// The first sector settles what WMI could not: a BitLocker volume starts with -FVE-FS-.
fn settle_bitlocker(d: &mut Disk, seen: &[(u64, String)]) {
    for p in &mut d.parts {
        match seen.iter().find(|s| s.0 == p.offset) {
            Some(s) if s.1 == "BitLocker" => p.bitlocker = BitLocker::On,
            Some(_) if p.bitlocker == BitLocker::Unknown => p.bitlocker = BitLocker::Off,
            _ => {}
        }
    }
}

/// Everything that identifies the disk and its layout: a plan is void as soon as this changes.
fn fingerprint(d: &Disk) -> String {
    let parts: Vec<_> = d.parts.iter().map(|p| (p.number, p.offset, p.size, &p.guid, p.letter, &p.fs, &p.label)).collect();
    format!("{:?}", (d.number, &d.name, &d.serial, &d.unique_id, &d.guid, d.size, &d.style, parts))
}

/// No input reaches this script, and it only reads. BitLocker comes from WMI because the cmdlet is missing from some builds.
const LIST_SCRIPT: &str = r"
$global:ErrorActionPreference = 'Stop'
$id = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
$enc = @(); $encRead = $false
try {
  $enc = @(Get-CimInstance -Namespace 'root\cimv2\security\microsoftvolumeencryption' -ClassName Win32_EncryptableVolume | ForEach-Object {
    [pscustomobject]@{ path = $_.DeviceID; protection = $_.ProtectionStatus; conversion = $_.ConversionStatus }
  })
  $encRead = $true
} catch { }
$pf = @()
try { $pf = @(Get-CimInstance Win32_PageFileUsage | ForEach-Object { ([string]$_.Name).Substring(0, 1) }) } catch { }
# letters of the session plus persistent network drives, which an elevated process does not see as mounted
$used = @([IO.DriveInfo]::GetDrives() | ForEach-Object { $_.Name.Substring(0, 1) })
try { $used += @(Get-ChildItem 'HKCU:\Network' -ErrorAction Stop | ForEach-Object { $_.PSChildName }) } catch { }
# one disk whose partitions cannot be read (card reader without media) must not hide the others
$disks = @(Get-Disk)
$partFailed = @()
$parts = @(foreach ($d in $disks) {
  try { Get-Partition -DiskNumber $d.Number -ErrorAction Stop }
  catch { if ($_.CategoryInfo.Category -ne 'ObjectNotFound') { $partFailed += [int]$d.Number } }
})
$vols = @(Get-Volume -ErrorAction SilentlyContinue)
[pscustomobject]@{
  usedLetters = $used
  elevated = $id.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
  systemDrive = ([string]$env:SystemDrive).Substring(0, 1)
  encryptionRead = $encRead
  encryption = $enc
  pagefiles = $pf
  partitionsFailed = $partFailed
  disks = @($disks | ForEach-Object {
    [pscustomobject]@{
      number = [int]$_.Number; name = $_.FriendlyName; serial = $_.SerialNumber; uniqueId = $_.UniqueId; guid = $_.Guid; bus = [string]$_.BusType
      style = [string]$_.PartitionStyle; size = [uint64]$_.Size; sectorSize = [int]$_.LogicalSectorSize
      isBoot = [bool]$_.IsBoot; isSystem = [bool]$_.IsSystem; isOffline = [bool]$_.IsOffline
      isReadOnly = [bool]$_.IsReadOnly; isClustered = [bool]$_.IsClustered
    }
  })
  partitions = @($parts | ForEach-Object {
    [pscustomobject]@{
      disk = [int]$_.DiskNumber; number = [int]$_.PartitionNumber; offset = [uint64]$_.Offset; size = [uint64]$_.Size
      letter = [string]$_.DriveLetter; gptType = $_.GptType; mbrType = $_.MbrType; accessPaths = @($_.AccessPaths)
      guid = $_.Guid
      isBoot = [bool]$_.IsBoot; isSystem = [bool]$_.IsSystem
    }
  })
  volumes = @($vols | ForEach-Object {
    [pscustomobject]@{ path = $_.Path; fs = [string]$_.FileSystemType; label = $_.FileSystemLabel; free = [uint64]$_.SizeRemaining }
  })
} | ConvertTo-Json -Compress -Depth 4";

// ---------------------------------------------------------------- plan and apply

/// Everything outside the rules, so the whole flow is tested without a disk.
pub trait Io {
    fn list(&self) -> Result<Listing, String>;
    fn system_disks(&self) -> Option<Vec<u32>>;
    fn inspect(&self, disk: u32) -> Option<Inspect>;
    /// File system of the volume that starts at `offset`, for disks without a partition table.
    fn first_sector(&self, disk: &Disk, offset: u64) -> Option<String>;
    fn locks(&self, disk: u32) -> HashMap<String, bool>;
    fn limits(&self, disk: u32, part: u32) -> Option<(u64, u64)>;
    fn busy(&self) -> bool;
    fn backup(&self, disk: u32) -> Result<String, String>;
    /// Runs `partition-ops.ps1` with this payload.
    fn run(&self, payload: &Value) -> Value;
}

pub struct Plan {
    pub req: Req,
    pub before: Disk,
    pub after: Disk,
    pub verdict: Verdict,
    print: String,
    expires: Instant,
}

#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// `None`: done and checked on the disk. Otherwise the reason (`rescue.part.err.*`).
    pub error: Option<&'static str>,
    pub detail: String,
    pub blockers: Vec<&'static str>,
    pub backup: Option<String>,
    /// Nothing reached the disk.
    pub untouched: bool,
}

fn read(io: &dyn Io, req: &Req) -> Result<(Disk, Context), (&'static str, String)> {
    let l = io.list().map_err(|e| ("failed", e))?;
    let mut d = l.disks.into_iter().find(|d| d.number == req.disk).ok_or(("no_disk", String::new()))?;
    let inspect = io.inspect(req.disk);
    settle_bitlocker(&mut d, inspect.as_ref().map_or(&[], |i| &i.layout));
    let unsettled: Vec<_> = d.parts.iter().filter(|p| p.bitlocker == BitLocker::Unknown).filter_map(|p| Some((p.offset, io.first_sector(&d, p.offset)?))).collect();
    settle_bitlocker(&mut d, &unsettled);
    let c = Context {
        elevated: l.elevated,
        job_busy: io.busy(),
        engine_system: io.system_disks(),
        app_letters: app_letters(),
        used_letters: l.used_letters,
        locks: io.locks(req.disk),
        limits: if let Op::Resize { part, .. } = req.op { io.limits(req.disk, part) } else { None },
        inspect,
    };
    Ok((d, c))
}

/// Drives the app runs from or keeps data on.
fn app_letters() -> Vec<char> {
    [std::env::current_exe().ok(), Some(dh_core::settings::data_dir()), Some(disk::backup_dir("disk:0"))].into_iter().flatten().filter_map(|p| p.to_string_lossy().chars().next()).map(|c| c.to_ascii_uppercase()).filter(char::is_ascii_uppercase).collect()
}

/// Writes nothing. Fails with the code of `rescue.part.err.*` and the detail.
pub fn plan(io: &dyn Io, req: Req) -> Result<Plan, (&'static str, String)> {
    let req = req.valid().map_err(|e| ("bad_op", e.to_string()))?;
    let (d, c) = read(io, &req)?;
    Ok(Plan { verdict: evaluate(&req, &d, &c), after: predict(&req, &d), print: fingerprint(&d), before: d, req, expires: Instant::now() + PLAN_TTL })
}

/// Runs a plan once. `typed` must be the disk's exact name; `ack` is required when data is lost.
/// The caller already holds the job slot, so `Io::busy` is only about other work.
pub fn apply(io: &dyn Io, plan: Plan, typed: &str, ack: bool) -> Outcome {
    let stop = |code, detail: String| Outcome { error: Some(code), detail, untouched: true, ..Default::default() };
    if plan.expires <= Instant::now() {
        return stop("plan_expired", String::new());
    }
    let req = &plan.req;
    let (d, c) = match read(io, req) {
        Ok(x) => x,
        Err((code, e)) => return stop(code, e),
    };
    if fingerprint(&d) != plan.print {
        return stop("disk_changed", String::new());
    }
    if typed != d.name {
        return stop("confirm_name", String::new());
    }
    if plan.verdict.data_loss && !ack {
        return stop("confirm_ack", String::new());
    }
    let blockers = evaluate(req, &d, &c).blockers;
    if !blockers.is_empty() {
        return Outcome { blockers, ..stop("blocked", String::new()) };
    }
    let mut backup = None;
    if matches!(req.op, Op::Create { .. } | Op::Delete { .. } | Op::Resize { .. }) {
        match io.backup(req.disk) {
            Ok(f) => backup = Some(f),
            Err(e) => return stop("backup_failed", e),
        }
    }
    let r = io.run(&payload(req, &d));
    let now = io.list().ok().and_then(|l| l.disks.into_iter().find(|d| d.number == req.disk));
    let wrong = now.as_ref().map_or(vec!["unread".into()], |n| verify(req, &predict(req, &d), n));
    if r["ok"].as_bool() != Some(true) {
        let code = match r["code"].as_str() {
            Some("disk_changed") => "disk_changed",
            Some("system_disk") => "system_disk",
            Some("disk_readonly") => "disk_readonly",
            Some("limits_changed") => "limits_changed",
            Some("create_partial") => "create_partial",
            Some("bad_op") => "bad_op",
            _ => "failed",
        };
        return Outcome { error: Some(code), detail: text(&r["detail"]), backup, untouched: r["written"].as_bool() == Some(false), ..Default::default() };
    }
    Outcome { error: (!wrong.is_empty()).then_some("verify_failed"), detail: wrong.join(", "), backup, ..Default::default() }
}

fn payload(req: &Req, d: &Disk) -> Value {
    let mut p = json!({
        "disk": { "number": d.number, "name": d.name, "serial": d.serial, "size": d.size },
        "layout": d.parts.iter().map(|p| json!({ "number": p.number, "offset": p.offset, "size": p.size })).collect::<Vec<_>>(),
        "partition": req.part(),
    });
    let more = match &req.op {
        Op::Init => json!({ "op": "init" }),
        Op::Create { offset, size, fs, label, letter } => json!({ "op": "create", "offset": offset, "size": size, "fs": fs.name(), "label": label, "letter": letter }),
        Op::Delete { .. } => json!({ "op": "delete" }),
        Op::Resize { size, .. } => json!({ "op": "resize", "newSize": size }),
        Op::Format { fs, label, full, .. } => json!({ "op": "format", "fs": fs.name(), "label": label, "full": full }),
        Op::Letter { letter, .. } => json!({ "op": "letter", "letter": letter }),
    };
    if let (Some(p), Value::Object(m)) = (p.as_object_mut(), more) {
        p.extend(m);
    }
    p
}

/// This PC.
pub struct Windows;

impl Windows {
    pub fn limits_of(&self, disk: u32, part: u32) -> Result<(u64, u64), String> {
        let r = self.run(&json!({ "op": "limits", "disk": { "number": disk }, "partition": part }));
        num(&r["min"]).zip(num(&r["max"])).filter(|l| r["ok"].as_bool() == Some(true) && l.1 > 0).ok_or_else(|| text(&r["detail"]))
    }
}

impl Io for Windows {
    fn list(&self) -> Result<Listing, String> {
        let s = dh_core::proc::ps(LIST_SCRIPT, Duration::from_secs(60))?;
        serde_json::from_str(&s).map(|v| shape(&v)).map_err(|e| e.to_string())
    }
    fn system_disks(&self) -> Option<Vec<u32>> {
        let v = disk::engine(&["list-drives"]);
        // no system disk at all means it could not be determined
        v["system_disks"].as_array().map(|a| a.iter().filter_map(|n| n.as_u64().map(|n| n as u32)).collect()).filter(|v: &Vec<u32>| !v.is_empty())
    }
    fn inspect(&self, n: u32) -> Option<Inspect> {
        let v = disk::engine(&["inspect", &format!("disk:{n}")]);
        // a table with unreadable sectors looks like no table at all
        (v["ok"].as_bool() == Some(true) && v["unreadable"].as_u64() == Some(0)).then(|| Inspect {
            scheme: text(&v["scheme"]),
            any_gpt: ["primary", "backup"].iter().any(|k| v["gpt"][k]["present"].as_bool() == Some(true)),
            layout: list(&v["layout"]).into_iter().filter_map(|i| Some((num(&i["offset"])?, text(&i["fs"])))).collect(),
        })
    }
    fn first_sector(&self, d: &Disk, offset: u64) -> Option<String> {
        let v = disk::engine(&["read-sector", &format!("disk:{}", d.number), "--lba", &(offset / d.sector).to_string()]);
        (v["ok"].as_bool() == Some(true)).then(|| if text(&v["decoded"]["oem_id"]) == "-FVE-FS-" { "BitLocker".into() } else { "other".into() })
    }
    fn locks(&self, n: u32) -> HashMap<String, bool> {
        let v = disk::engine(&["probe-lock", &format!("disk:{n}")]);
        list(&v["volumes"]).into_iter().map(|v| (format!("{}\\", text(&v["volume"]).trim_end_matches('\\')).to_lowercase(), v["lockable"].as_bool() == Some(true))).collect()
    }
    fn limits(&self, disk: u32, part: u32) -> Option<(u64, u64)> {
        self.limits_of(disk, part).ok()
    }
    fn busy(&self) -> bool {
        disk::busy_with().is_some_and(|k| k != "partition")
    }
    fn backup(&self, n: u32) -> Result<String, String> {
        let target = format!("disk:{n}");
        let v = disk::engine(&["backup-table", &target, "--out", &disk::backup_path(&target, "tabela").map_err(|e| e.to_string())?]);
        v["out"].as_str().map(String::from).ok_or_else(|| text(&v["error"]))
    }
    /// No time limit and not tied to this app's life: stopping PowerShell in the middle of a resize is worse than waiting.
    fn run(&self, payload: &Value) -> Value {
        const OPS: &str = include_str!("../../../../electron/services/recovery/partition-ops.ps1");
        let failed = |written: Value, e: String| json!({ "ok": false, "code": "failed", "written": written, "detail": e });
        let b64 = base64::engine::general_purpose::STANDARD.encode(payload.to_string());
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let mut c = dh_core::proc::hidden(format!(r"{root}\System32\WindowsPowerShell\v1.0\powershell.exe"));
        // The script is ASCII and arrives through stdin: there is no file another program could change. The Storage
        // cmdlets only see the global preference: without it a failure goes on as an empty answer.
        c.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &format!("$global:ErrorActionPreference='Stop';& ([ScriptBlock]::Create([Console]::In.ReadToEnd())) -Payload '{b64}'")]);
        c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let mut child = match c.spawn() {
            Ok(c) => c,
            Err(e) => return failed(json!(false), e.to_string()),
        };
        if let Some(mut i) = child.stdin.take() {
            use std::io::Write;
            if let Err(e) = i.write_all(OPS.as_bytes()) {
                return failed(Value::Null, e.to_string());
            }
        }
        let o = match child.wait_with_output() {
            Ok(o) => o,
            Err(e) => return failed(Value::Null, e.to_string()),
        };
        String::from_utf8_lossy(&o.stdout).lines().find_map(|l| serde_json::from_str(l.strip_prefix("DKPART|")?).ok()).unwrap_or_else(|| failed(Value::Null, String::from_utf8_lossy(&o.stderr).trim().into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const VOL: &str = r"\\?\Volume{aaaa}\";
    fn part() -> Part {
        Part { number: Some(1), offset: MIB, size: 10 * GIB, guid: "{p}".into(), logical: false, role: Role::Basic, letter: Some('E'), is_boot: false, is_system: false, fs: Some("NTFS".into()), label: "Dados".into(), free: Some(GIB), volume: Some(VOL.into()), bitlocker: BitLocker::Off, pagefile: false, windows: false }
    }
    fn disk() -> Disk {
        Disk { number: 2, name: "USB Disk".into(), serial: "S1".into(), unique_id: "U".into(), guid: "{d}".into(), bus: "USB".into(), style: "GPT".into(), size: 100 * GIB, sector: 512, is_boot: false, is_system: false, offline: false, read_only: false, clustered: false, unread: false, parts: vec![part()], free: vec![Gap { offset: MIB + 10 * GIB, size: 80 * GIB }] }
    }
    fn with(f: impl FnOnce(&mut Part)) -> Disk {
        let mut d = disk();
        f(&mut d.parts[0]);
        d
    }
    fn dd(f: impl FnOnce(&mut Disk)) -> Disk {
        let mut d = disk();
        f(&mut d);
        d
    }
    fn ctx() -> Context {
        Context { elevated: true, job_busy: false, engine_system: Some(vec![0, 1]), app_letters: vec!['C'], used_letters: vec!['C', 'E'], inspect: Some(Inspect { scheme: "gpt".into(), ..Default::default() }), locks: [(VOL.to_lowercase(), true)].into(), limits: Some((GIB, 90 * GIB)) }
    }
    fn cc(f: impl FnOnce(&mut Context)) -> Context {
        let mut c = ctx();
        f(&mut c);
        c
    }
    fn req(op: Op) -> Req {
        Req { disk: 2, op }
    }
    fn del() -> Req {
        req(Op::Delete { part: 1 })
    }
    fn resize(size: u64) -> Req {
        req(Op::Resize { part: 1, size })
    }
    fn format(fs: Fs) -> Req {
        req(Op::Format { part: 1, fs, label: String::new(), full: false })
    }
    fn change(letter: char) -> Req {
        req(Op::Letter { part: 1, letter })
    }
    #[track_caller]
    fn blocked(r: &Req, d: &Disk, c: &Context, code: &str) {
        let b = evaluate(r, d, c).blockers;
        assert!(b.contains(&code), "{code} not in {b:?}");
    }
    #[track_caller]
    fn allowed(r: &Req, d: &Disk, c: &Context) {
        assert_eq!(evaluate(r, d, c).blockers, Vec::<&str>::new());
    }

    #[test]
    fn requests_are_validated() {
        assert_eq!(del().valid(), Ok(del()));
        let f = |label: &str, fs| req(Op::Format { part: 1, fs, label: label.into(), full: false }).valid();
        assert!(Req { disk: 64, op: Op::Init }.valid().is_err());
        assert!(req(Op::Delete { part: 0 }).valid().is_err() && req(Op::Delete { part: 129 }).valid().is_err());
        assert!(change('C').valid().is_err() && change('1').valid().is_err() && change('Z').valid().is_ok());
        assert!(f("a\"; Remove-Item", Fs::Ntfs).is_err() && f("a\nb", Fs::Ntfs).is_err());
        assert!(f("123456789012", Fs::Fat32).is_err() && f("12345678901", Fs::Fat32).is_ok());
        assert!(resize(MIB + 1).valid().is_err() && resize(0).valid().is_err());
        assert!(req(Op::Create { offset: 100, size: GIB, fs: Fs::Ntfs, label: String::new(), letter: None }).valid().is_err());
    }

    #[test]
    fn whole_disk_rules() {
        allowed(&del(), &disk(), &ctx());
        let esp = Part { number: Some(2), offset: 20 * GIB, role: Role::Esp, letter: None, ..part() };
        for (code, d) in [
            ("system_disk", dd(|d| d.is_boot = true)),
            ("system_disk", dd(|d| d.is_system = true)),
            ("system_disk", dd(|d| d.number = 1)),
            ("system_disk", with(|p| p.windows = true)),
            ("system_disk", with(|p| p.is_boot = true)),
            ("system_disk", with(|p| p.is_system = true)),
            ("disk_offline", dd(|d| d.offline = true)),
            ("disk_readonly", dd(|d| d.read_only = true)),
            ("disk_clustered", dd(|d| d.clustered = true)),
            ("partitions_unread", dd(|d| d.unread = true)),
            ("disk_unnamed", dd(|d| d.name.clear())),
            ("unsupported_disk", with(|p| p.role = Role::Dynamic)),
            ("unsupported_disk", with(|p| p.role = Role::Spaces)),
        ] {
            blocked(&del(), &d, &ctx(), code);
        }
        // a disk with an EFI partition is read-only, also in its data partitions and free space
        let efi = dd(|d| d.parts.push(esp));
        assert!(efi.view_only());
        for r in [del(), format(Fs::Ntfs), change('Z'), resize(5 * GIB), Req { disk: 2, op: Op::Init }, req(Op::Create { offset: 30 * GIB, size: GIB, fs: Fs::Ntfs, label: String::new(), letter: None })] {
            blocked(&r, &efi, &ctx(), "efi_disk");
        }
        blocked(&del(), &disk(), &cc(|c| c.engine_system = None), "engine_unavailable");
        blocked(&del(), &disk(), &cc(|c| c.elevated = false), "not_elevated");
        blocked(&del(), &disk(), &cc(|c| c.job_busy = true), "job_running");
        // nothing known at all: nothing allowed
        assert!(evaluate(&del(), &disk(), &Context::default()).blockers.len() >= 3);
    }

    #[test]
    fn partition_rules() {
        for r in [Role::Esp, Role::Msr, Role::Recovery, Role::Unknown, Role::Extended] {
            blocked(&del(), &with(|p| p.role = r), &ctx(), "protected_partition");
        }
        let linux = with(|p| (p.role, p.volume, p.letter, p.bitlocker) = (Role::Linux, None, None, BitLocker::NoVolume));
        allowed(&del(), &linux, &ctx());
        assert!(evaluate(&del(), &linux, &ctx()).warnings.contains(&"linux_partition"));
        blocked(&resize(5 * GIB), &linux, &ctx(), "protected_partition");
        blocked(&del(), &with(|p| p.pagefile = true), &ctx(), "pagefile");
        blocked(&del(), &disk(), &cc(|c| c.app_letters = vec!['E']), "app_volume");
        blocked(&del(), &disk(), &cc(|c| c.locks.clear()), "volume_in_use");
        blocked(&format(Fs::Ntfs), &disk(), &cc(|c| c.locks = [(VOL.to_lowercase(), false)].into()), "volume_in_use");
        blocked(&del(), &with(|p| p.offset = 0), &ctx(), "no_table");
        blocked(&req(Op::Delete { part: 9 }), &disk(), &ctx(), "no_partition");
        blocked(&format(Fs::Ntfs), &with(|p| p.volume = None), &ctx(), "no_volume");
        blocked(&format(Fs::Fat32), &with(|p| p.size = 33 * GIB), &ctx(), "fat32_too_big");
        assert!(evaluate(&del(), &with(|p| p.logical = true), &ctx()).warnings.contains(&"logical_no_backup"));
        assert!(evaluate(&del(), &disk(), &ctx()).data_loss && evaluate(&format(Fs::ExFat), &disk(), &ctx()).data_loss);
        assert!(!evaluate(&resize(5 * GIB), &disk(), &ctx()).data_loss && !evaluate(&change('F'), &disk(), &ctx()).data_loss);
    }

    #[test]
    fn bitlocker_blocks_what_it_must() {
        for b in [BitLocker::On, BitLocker::Unknown] {
            let d = with(|p| p.bitlocker = b);
            blocked(&format(Fs::Ntfs), &d, &ctx(), "bitlocker");
            blocked(&resize(5 * GIB), &d, &ctx(), "bitlocker");
            allowed(&del(), &d, &ctx());
            assert!(evaluate(&del(), &d, &ctx()).warnings.contains(&"bitlocker_delete"));
        }
        let settle = |was, seen: &[(u64, String)]| {
            let mut d = with(|p| p.bitlocker = was);
            settle_bitlocker(&mut d, seen);
            d.parts[0].bitlocker
        };
        assert_eq!(settle(BitLocker::Unknown, &[(MIB, "NTFS".into())]), BitLocker::Off);
        assert_eq!(settle(BitLocker::Unknown, &[(MIB, "BitLocker".into())]), BitLocker::On);
        assert_eq!(settle(BitLocker::Off, &[(MIB, "BitLocker".into())]), BitLocker::On);
        assert_eq!(settle(BitLocker::Unknown, &[]), BitLocker::Unknown);
    }

    #[test]
    fn create_and_resize_limits() {
        let free = MIB + 10 * GIB;
        let create = |offset, size, fs, letter| req(Op::Create { offset, size, fs, label: String::new(), letter });
        allowed(&create(free, GIB, Fs::Ntfs, None), &disk(), &ctx());
        blocked(&create(MIB, GIB, Fs::Ntfs, None), &disk(), &ctx(), "outside_free_space");
        blocked(&create(free, 81 * GIB, Fs::Ntfs, None), &disk(), &ctx(), "outside_free_space");
        blocked(&create(free, u64::MAX / MIB * MIB, Fs::Ntfs, None), &disk(), &ctx(), "outside_free_space");
        blocked(&create(free, 8 * MIB, Fs::Ntfs, None), &disk(), &ctx(), "too_small");
        blocked(&create(free, 33 * GIB, Fs::Fat32, None), &disk(), &ctx(), "fat32_too_big");
        blocked(&create(free, GIB, Fs::Ntfs, Some('E')), &disk(), &ctx(), "letter_taken");
        blocked(&create(free, GIB, Fs::Ntfs, None), &dd(|d| (d.style, d.parts) = ("RAW".into(), vec![])), &ctx(), "not_initialized");
        let four = dd(|d| {
            d.style = "MBR".into();
            d.parts = (1..5).map(|n| Part { number: Some(n), offset: u64::from(n) * GIB, size: MIB, ..part() }).collect();
        });
        blocked(&create(free, GIB, Fs::Ntfs, None), &four, &ctx(), "mbr_full");
        let big = dd(|d| (d.style, d.size, d.free) = ("MBR".into(), 4096 * GIB, vec![Gap { offset: 2047 * GIB, size: 100 * GIB }]));
        blocked(&create(2047 * GIB, 2 * GIB, Fs::Ntfs, None), &big, &ctx(), "mbr_limit");

        allowed(&resize(5 * GIB), &disk(), &ctx());
        allowed(&resize(20 * GIB), &disk(), &ctx());
        blocked(&resize(GIB / 2), &disk(), &ctx(), "below_minimum");
        blocked(&resize(95 * GIB), &disk(), &ctx(), "above_maximum");
        blocked(&resize(10 * GIB), &disk(), &ctx(), "same_size");
        blocked(&resize(5 * GIB), &disk(), &cc(|c| c.limits = None), "limits_unknown");
        blocked(&resize(5 * GIB), &with(|p| p.fs = Some("exFAT".into())), &ctx(), "resize_ntfs_only");
        blocked(&resize(20 * GIB), &dd(|d| d.free.clear()), &ctx(), "no_space_after");
        blocked(&resize(20 * GIB), &dd(|d| d.free = vec![Gap { offset: 50 * GIB, size: 40 * GIB }]), &ctx(), "no_space_after");

        allowed(&change('F'), &disk(), &ctx());
        blocked(&change('C'), &disk(), &ctx(), "letter_taken");
        blocked(&change('E'), &disk(), &ctx(), "same_letter");
        assert!(evaluate(&change('F'), &disk(), &ctx()).warnings.contains(&"letter_paths"));
    }

    #[test]
    fn only_a_blank_disk_is_initialised() {
        let blank = dd(|d| (d.style, d.parts, d.free) = ("RAW".into(), vec![], vec![]));
        let init = req(Op::Init);
        let seen = |scheme: &str, any_gpt| cc(|c| c.inspect = Some(Inspect { scheme: scheme.into(), any_gpt, layout: vec![] }));
        allowed(&init, &blank, &seen("none", false));
        blocked(&init, &disk(), &ctx(), "already_initialized");
        blocked(&init, &blank, &cc(|c| c.inspect = None), "inspect_failed");
        blocked(&init, &blank, &seen("none", true), "table_recoverable");
        blocked(&init, &blank, &seen("mbr", false), "table_recoverable");
    }

    #[test]
    fn predicts_and_verifies() {
        assert!(predict(&del(), &disk()).parts.is_empty());
        assert_eq!(predict(&resize(5 * GIB), &disk()).parts[0].size, 5 * GIB);
        assert_eq!(predict(&change('F'), &disk()).parts[0].letter, Some('F'));
        let c = predict(&req(Op::Create { offset: 20 * GIB, size: GIB, fs: Fs::ExFat, label: "X".into(), letter: Some('G') }), &disk());
        assert_eq!((c.parts.len(), c.free.len()), (2, 2));

        let r = resize(5 * GIB);
        let want = predict(&r, &disk());
        assert!(verify(&r, &want, &with(|p| p.size = 5 * GIB - MIB)).is_empty());
        assert_eq!(verify(&r, &want, &disk()), [format!("size:{MIB}")]);
        assert_eq!(verify(&del(), &predict(&del(), &disk()), &disk()), [format!("extra:{MIB}")]);
        let f = format(Fs::ExFat);
        assert_eq!(verify(&f, &predict(&f, &disk()), &disk()), [format!("fs:{MIB}")]);
    }

    #[test]
    fn reads_the_listing() {
        const BASIC: &str = "{ebd0a0a2-b9e5-4433-87c0-68b6b72699c7}";
        let raw = json!({
            "elevated": true, "systemDrive": "C", "encryptionRead": true, "pagefiles": "E", "usedLetters": ["C", "e"], "partitionsFailed": 3,
            "encryption": { "path": VOL.to_uppercase(), "protection": 0, "conversion": 1 },
            "disks": [
                { "number": 2, "name": " USB Disk ", "style": "GPT", "size": 1000 * MIB, "sectorSize": 512 },
                { "number": 3, "name": "Leitor", "style": "RAW", "size": 100.0 * MIB as f64 },
                { "number": 1, "name": "NVMe", "style": "GPT", "size": 2000 * MIB, "isBoot": true }],
            "partitions": [
                { "disk": 2, "number": 1, "offset": MIB, "size": 500 * MIB, "letter": "E", "gptType": BASIC, "accessPaths": ["E:\\", VOL] },
                { "disk": 1, "number": 2, "offset": MIB, "size": 1000 * MIB, "letter": "C", "gptType": BASIC, "accessPaths": "C:\\", "isBoot": true }],
            "volumes": { "path": VOL, "fs": "NTFS", "label": "Dados", "free": 10 * MIB },
        });
        let l = shape(&raw);
        assert_eq!((l.elevated, l.used_letters.as_slice(), l.disks.iter().map(|d| d.number).collect::<Vec<_>>()), (true, &['C', 'E'][..], vec![1, 2, 3]));
        let p = &l.disks[1].parts[0];
        assert_eq!((l.disks[1].name.as_str(), p.role, p.bitlocker, p.pagefile, p.windows, p.free), ("USB Disk", Role::Basic, BitLocker::On, true, false, Some(10 * MIB)));
        assert_eq!(l.disks[1].free, [Gap { offset: 501 * MIB, size: 498 * MIB }]);
        assert!(l.disks[0].parts[0].windows && l.disks[0].parts[0].bitlocker == BitLocker::NoVolume);
        assert!(l.disks[2].unread && l.disks[2].free.is_empty());
        let mut unread = raw.clone();
        unread["encryptionRead"] = json!(false);
        assert_eq!(shape(&unread).disks[1].parts[0].bitlocker, BitLocker::Unknown);
        assert_eq!(role(Some("{C12A7328-F81F-11D2-BA4B-00A0C93EC93B}"), None), Role::Esp);
        assert_eq!((role(Some("{0}"), Some(7)), role(None, Some(7)), role(None, Some(15)), role(None, None)), (Role::Unknown, Role::Basic, Role::Extended, Role::Unknown));
        // it reads, and nothing else
        for verb in ["New-", "Remove-", "Resize-", "Format-", "Set-", "Clear-", "Initialize-", "Update-", "Add-"] {
            assert!(!LIST_SCRIPT.contains(verb));
        }
    }

    #[test]
    fn gaps_drop_alignment_leftovers() {
        let p = |offset, size| Part { offset, size, ..part() };
        assert_eq!(free_gaps(&[p(MIB, 100 * MIB), p(300 * MIB, 100 * MIB)], 1000 * MIB, "GPT"), [Gap { offset: 101 * MIB, size: 199 * MIB }, Gap { offset: 400 * MIB, size: 599 * MIB }]);
        assert!(free_gaps(&[p(MIB, 1000 * MIB - MIN_FREE)], 1000 * MIB, "GPT").is_empty());
        assert_eq!(free_gaps(&[], 1000 * MIB, "MBR"), [Gap { offset: MIB, size: 999 * MIB }]);
        assert!(free_gaps(&[], 0, "GPT").is_empty());
        assert_eq!(align(Gap { offset: MIB + 1, size: 10 * MIB }), Gap { offset: 2 * MIB, size: 9 * MIB });
    }

    /// Every outside call replaced: nothing here reaches PowerShell, the engine or a disk.
    struct Fake {
        now: RefCell<Disk>,
        after: Option<Disk>,
        answer: Value,
        backup_fails: bool,
        sent: RefCell<Vec<Value>>,
    }
    impl Fake {
        fn new(after: Disk) -> Self {
            Self { now: disk().into(), after: Some(after), answer: json!({ "ok": true, "written": true }), backup_fails: false, sent: RefCell::default() }
        }
    }
    impl Io for Fake {
        fn list(&self) -> Result<Listing, String> {
            Ok(Listing { elevated: true, used_letters: vec!['C', 'E'], disks: vec![self.now.borrow().clone()] })
        }
        fn system_disks(&self) -> Option<Vec<u32>> {
            Some(vec![0, 1])
        }
        fn inspect(&self, _: u32) -> Option<Inspect> {
            ctx().inspect
        }
        fn first_sector(&self, _: &Disk, _: u64) -> Option<String> {
            None
        }
        fn locks(&self, _: u32) -> HashMap<String, bool> {
            ctx().locks
        }
        fn limits(&self, _: u32, _: u32) -> Option<(u64, u64)> {
            ctx().limits
        }
        fn busy(&self) -> bool {
            false
        }
        fn backup(&self, _: u32) -> Result<String, String> {
            if self.backup_fails { Err("cheio".into()) } else { Ok("x.dhbk".into()) }
        }
        fn run(&self, p: &Value) -> Value {
            self.sent.borrow_mut().push(p.clone());
            if let Some(a) = &self.after {
                *self.now.borrow_mut() = a.clone();
            }
            self.answer.clone()
        }
    }
    fn gone() -> Disk {
        predict(&del(), &disk())
    }

    #[test]
    fn runs_only_what_was_previewed_and_confirmed() {
        let io = Fake::new(gone());
        let o = apply(&io, plan(&io, del()).unwrap(), "USB Disk", true);
        assert_eq!(o, Outcome { backup: Some("x.dhbk".into()), ..Default::default() });
        let sent = io.sent.borrow();
        assert_eq!((sent.len(), sent[0]["op"].as_str(), sent[0]["partition"].as_u64(), sent[0]["disk"]["serial"].as_str(), sent[0]["layout"][0]["offset"].as_u64()), (1, Some("delete"), Some(1), Some("S1"), Some(MIB)));

        let refuse = |io: Fake, typed: &str, ack: bool, code: &str, mid: Option<Disk>| {
            let p = plan(&io, del()).unwrap();
            if let Some(d) = mid {
                *io.now.borrow_mut() = d;
            }
            let o = apply(&io, p, typed, ack);
            assert_eq!((o.error, o.untouched), (Some(code), true));
            assert!(io.sent.borrow().is_empty(), "nothing may reach the disk");
        };
        refuse(Fake::new(gone()), "usb disk", true, "confirm_name", None);
        refuse(Fake::new(gone()), "USB Disk", false, "confirm_ack", None);
        refuse(Fake::new(gone()), "USB Disk", true, "disk_changed", Some(with(|p| p.size = 11 * GIB)));
        refuse(Fake::new(gone()), "USB Disk", true, "disk_changed", Some(dd(|d| d.serial = "S2".into())));
        refuse(Fake::new(gone()), "USB Disk", true, "blocked", Some(dd(|d| d.is_boot = true)));
        refuse(Fake { backup_fails: true, ..Fake::new(gone()) }, "USB Disk", true, "backup_failed", None);
        let io = Fake::new(gone());
        let late = Plan { expires: Instant::now(), ..plan(&io, del()).unwrap() };
        assert_eq!(apply(&io, late, "USB Disk", true).error, Some("plan_expired"));
        assert!(io.sent.borrow().is_empty());
    }

    #[test]
    fn success_is_checked_on_the_disk() {
        let io = Fake { after: None, ..Fake::new(gone()) };
        assert_eq!(apply(&io, plan(&io, del()).unwrap(), "USB Disk", true).error, Some("verify_failed"));
        let io = Fake { answer: json!({ "ok": false, "code": "system_disk", "written": false }), after: None, ..Fake::new(gone()) };
        let o = apply(&io, plan(&io, del()).unwrap(), "USB Disk", true);
        assert_eq!((o.error, o.untouched), (Some("system_disk"), true));
    }

    /// Reads the disks of this PC. The script that writes is only asked something it must refuse.
    #[test]
    fn this_pc() {
        let l = Windows.list().unwrap();
        println!("{:?}", l.disks.iter().map(|d| (d.number, &d.name, &d.style, d.size, d.parts.len(), d.free.len())).collect::<Vec<_>>());
        let sys = l.disks.iter().find(|d| d.parts.iter().any(|p| p.windows)).expect("Windows is on some disk");
        let p = sys.parts.iter().find(|p| p.windows).unwrap();
        for op in [Op::Delete { part: p.number.unwrap() }, Op::Format { part: p.number.unwrap(), fs: Fs::Ntfs, label: String::new(), full: false }] {
            assert!(evaluate(&Req { disk: sys.number, op }, sys, &ctx()).blockers.contains(&"system_disk"));
        }
        let r = Windows.run(&json!({ "op": "limits", "disk": { "number": 9999 }, "partition": 1 }));
        assert_eq!((r["ok"].as_bool(), r["code"].as_str()), (Some(false), Some("failed")), "{r}");
    }

    /// PowerShell as the second witness, never the reader under test.
    fn ask(script: &str) -> String {
        dh_core::proc::ps(script, Duration::from_secs(240)).unwrap_or_else(|e| format!("ERR {e}")).trim().replace("\r\n", "\n")
    }
    fn go(disk: u32, op: Op) -> Outcome {
        let p = plan(&Windows, Req { disk, op: op.clone() }).unwrap();
        let at = Instant::now();
        println!("{op:?} blockers {:?}", p.verdict.blockers);
        let name = p.before.name.clone();
        let o = apply(&Windows, p, &name, true);
        println!("   -> {:?} {} {:?} {:.0?}", o.error, o.detail, o.blockers, at.elapsed());
        o
    }
    #[track_caller]
    fn done(disk: u32, op: Op) {
        let o = go(disk, op);
        assert!(o.error.is_none() && o.backup.as_ref().is_none_or(|b| std::path::Path::new(b).is_file()), "{o:?}");
    }
    #[track_caller]
    fn refused(disk: u32, op: Op, code: &str) {
        let o = go(disk, op);
        assert!(o.error == Some("blocked") && o.untouched && o.blockers.contains(&code), "{code}: {o:?}");
    }
    fn new_part(offset: u64, mb: u64, fs: Fs, letter: Option<char>) -> Op {
        Op::Create { offset, size: mb * MIB, fs, label: "Dados".into(), letter }
    }
    /// The two blank disks of the lab: 6 GB SATA and 2 GB USB.
    fn blank(gb: u64) -> u32 {
        let l = Windows.list().unwrap();
        let d = l.disks.iter().find(|d| !d.view_only() && d.size.div_ceil(GIB) == gb && d.name.contains("QEMU")).expect("lab disk");
        d.number
    }

    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_partition_life() {
        dh_core::sys::only_in_vm();
        let n = blank(6);
        ask(&format!("if((Get-Disk {n}).PartitionStyle -ne 'RAW'){{Clear-Disk {n} -RemoveData -RemoveOEM -Confirm:$false}}"));
        done(n, Op::Init);
        assert_eq!(ask(&format!("(Get-Disk {n}).PartitionStyle")), "GPT");
        refused(n, Op::Init, "already_initialized");
        let gap = |i: usize| align(Windows.list().unwrap().disks.iter().find(|d| d.number == n).unwrap().free[i]).offset;
        done(n, new_part(gap(0), 1000, Fs::Ntfs, Some('T')));
        done(n, new_part(gap(0), 500, Fs::ExFat, None));
        done(n, new_part(gap(0), 500, Fs::Fat32, Some('R')));
        println!("{}", ask(&format!("Get-Partition -DiskNumber {n} | %{{$v=$_|Get-Volume -EA 0; \"$($_.PartitionNumber) $($_.DriveLetter) $($_.Offset) $($_.Size) $($v.FileSystem) $($v.FileSystemLabel)\"}}")));
        assert!(ask("chkdsk T: | Out-Null; $LASTEXITCODE") == "0" && ask("chkdsk R: | Out-Null; $LASTEXITCODE") == "0");
        let t = l_part(n, 'T');
        refused(n, Op::Create { offset: gap(0), size: 100 * MIB, fs: Fs::Ntfs, label: String::new(), letter: Some('T') }, "letter_taken");
        refused(n, Op::Resize { part: t, size: 1200 * MIB }, "above_maximum");

        // a file must survive shrinking, growing back and a new letter
        std::fs::write(r"T:\keep.bin", vec![0x5a; 30 << 20]).unwrap();
        done(n, Op::Resize { part: t, size: 600 * MIB });
        assert_eq!(ask("(Get-Partition -DriveLetter T).Size"), (600 * MIB).to_string());
        done(n, Op::Resize { part: t, size: 1000 * MIB });
        done(n, Op::Letter { part: t, letter: 'U' });
        assert!(std::fs::read(r"U:\keep.bin").unwrap() == vec![0x5a; 30 << 20] && ask("chkdsk U: | Out-Null; $LASTEXITCODE") == "0");

        // something open there: nothing is erased
        let open = std::fs::File::open(r"U:\keep.bin").unwrap();
        refused(n, Op::Format { part: t, fs: Fs::ExFat, label: String::new(), full: false }, "volume_in_use");
        refused(n, Op::Delete { part: t }, "volume_in_use");
        drop(open);
        done(n, Op::Format { part: t, fs: Fs::ExFat, label: "NOVO".into(), full: false });
        assert_eq!(ask("$v=Get-Volume U; \"$($v.FileSystem) $($v.FileSystemLabel)\""), "exFAT NOVO");
        assert!(!std::path::Path::new(r"U:\keep.bin").exists());
        let r = l_part(n, 'R');
        done(n, Op::Format { part: r, fs: Fs::Ntfs, label: "Cheia".into(), full: true });
    }
    /// What the test above left: three volumes.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_partition_life_then_delete() {
        dh_core::sys::only_in_vm();
        let n = blank(6);
        for _ in 0..3 {
            let first = Windows.list().unwrap().disks.into_iter().find(|d| d.number == n).unwrap().parts.into_iter().find(|p| p.role == Role::Basic).unwrap();
            done(n, Op::Delete { part: first.number.unwrap() });
        }
        assert_eq!(ask(&format!("@(Get-Partition -DiskNumber {n} -EA 0 | ? Type -ne Reserved).Count")), "0");
    }
    fn l_part(disk: u32, letter: char) -> u32 {
        Windows.list().unwrap().disks.into_iter().find(|d| d.number == disk).unwrap().parts.into_iter().find(|p| p.letter == Some(letter)).unwrap().number.unwrap()
    }

    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_partition_usb_mbr() {
        dh_core::sys::only_in_vm();
        let n = blank(2);
        // a stick with no table at all: Windows shows one volume over everything, which can only be formatted
        let zero = format!("\"select disk {n}`r`nclean\" | diskpart | Out-Null; $f=New-Object IO.FileStream('\\\\.\\PhysicalDrive{n}','Open','ReadWrite','ReadWrite'); $f.Write((New-Object byte[] 1048576),0,1048576); $f.Flush(); $f.Dispose(); Update-HostStorageCache; Start-Sleep 3; Get-Partition -DiskNumber {n} | % {{ \"$($_.PartitionNumber) $($_.Offset)\" }}");
        assert_eq!(ask(&zero), "1 0");
        refused(n, Op::Delete { part: 1 }, "no_table");
        done(n, Op::Format { part: 1, fs: Fs::Fat32, label: "PEN".into(), full: false });
        assert_eq!(ask(&format!("$v=Get-Partition -DiskNumber {n} | Get-Volume; \"$($v.FileSystem) $($v.FileSystemLabel)\"")), "FAT32 PEN");

        ask(&format!("\"select disk {n}`r`nclean`r`ncreate partition primary size=300`r`ncreate partition extended size=700`r`ncreate partition logical size=300\" | diskpart"));
        let read = || Windows.list().unwrap().disks.into_iter().find(|d| d.number == n).unwrap();
        println!("{:?}", read().parts.iter().map(|p| (p.number, p.offset, p.size, p.logical, p.role)).collect::<Vec<_>>());
        assert_eq!(read().parts.iter().map(|p| p.logical).collect::<Vec<_>>(), [false, false, true]);
        for (mb, fs) in [(200, Fs::ExFat), (200, Fs::Ntfs)] {
            done(n, new_part(align(read().free[0]).offset, mb, fs, None));
        }
        refused(n, new_part(align(read().free[0]).offset, 200, Fs::Ntfs, None), "mbr_full");
        let logical = read().parts.iter().find(|p| p.logical).unwrap().number.unwrap();
        done(n, Op::Format { part: logical, fs: Fs::Ntfs, label: String::new(), full: false });
        assert!(plan(&Windows, Req { disk: n, op: Op::Delete { part: logical } }).unwrap().verdict.warnings.contains(&"logical_no_backup"));
        done(n, Op::Delete { part: logical });
        println!("{}", ask(&format!("Get-Partition -DiskNumber {n} | ft -auto PartitionNumber,DriveLetter,Offset,Size,Type | Out-String")));
    }

    #[test]
    fn logical_is_what_lies_inside_the_extended() {
        let p = |n: u32, offset: u64, mbr: u32| json!({ "disk": 1, "number": n, "offset": offset * MIB, "size": 10 * MIB, "mbrType": mbr });
        let mut ext = p(0, 20, 5);
        ext["size"] = json!(30 * MIB);
        let l = shape(&json!({ "disks": { "number": 1, "size": GIB, "style": "MBR" }, "partitions": [p(1, 1, 6), ext, p(2, 21, 7)] }));
        assert_eq!(l.disks[0].parts.iter().map(|p| p.logical).collect::<Vec<_>>(), [false, false, true]);
        let mut near = l.disks[0].clone();
        near.parts[2].offset = near.parts[1].offset + 65536;
        assert!(verify(&Req { disk: 1, op: Op::Delete { part: 9 } }, &near, &near).is_empty());
    }

    /// The Windows disk: every operation refused by the rules, and by the script when the rules are skipped.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_partition_windows_disk_is_refused() {
        dh_core::sys::only_in_vm();
        let count = || ask("Get-Partition -DiskNumber 0 | %{\"$($_.PartitionNumber) $($_.Offset) $($_.Size) $($_.DriveLetter)\"}");
        let before = count();
        let l = Windows.list().unwrap();
        let sys = l.disks.iter().find(|d| d.parts.iter().any(|p| p.windows)).unwrap();
        assert!(sys.view_only());
        for p in &sys.parts {
            let part = p.number.unwrap();
            for op in [Op::Delete { part }, Op::Format { part, fs: Fs::Ntfs, label: String::new(), full: false }, Op::Resize { part, size: 100 * MIB }, Op::Letter { part, letter: 'Q' }] {
                refused(sys.number, op.clone(), "system_disk");
                let r = Windows.run(&payload(&Req { disk: sys.number, op }, sys));
                assert_eq!((r["code"].as_str(), r["written"].as_bool()), (Some("system_disk"), Some(false)), "{r}");
            }
        }
        assert_eq!(count(), before);
    }
}
