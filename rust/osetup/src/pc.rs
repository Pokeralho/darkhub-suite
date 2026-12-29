//! What this PC has: its disks, asked of Windows without changing anything, and whether DarkOS can run on it.
use crate::disk::{Disk, Kind, Part};
use std::ffi::c_void;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::SystemInformation::{FirmwareTypeUefi, GetFirmwareType, GetPhysicallyInstalledSystemMemory};
use windows::core::{GUID, HSTRING};

struct Device(HANDLE);
impl Drop for Device {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}
impl Device {
    fn open(path: &str, read: bool) -> Option<Self> {
        unsafe { CreateFileW(&HSTRING::from(path), if read { GENERIC_READ.0 } else { 0 }, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) }.ok().map(Self)
    }
    /// The answer, in memory aligned for any of the structures.
    fn ask(&self, code: u32, input: &[u8]) -> Option<Vec<u64>> {
        let mut out = vec![0u64; 8192];
        let mut got = 0;
        unsafe { DeviceIoControl(self.0, code, (!input.is_empty()).then_some(input.as_ptr().cast::<c_void>()), input.len() as u32, Some(out.as_mut_ptr().cast()), 65536, Some(&mut got), None) }.ok()?;
        (got > 0).then_some(out)
    }
}

const EFI: GUID = GUID::from_u128(0xc12a7328_f81f_11d2_ba4b_00a0c93ec93b);
const MSR: GUID = GUID::from_u128(0xe3c9e316_0b5c_4db8_817d_f92df00215ae);
const RECOVERY: GUID = GUID::from_u128(0xde94bba4_06d1_4d40_a16a_bfd50179d6ac);
const DATA: GUID = GUID::from_u128(0xebd0a0a2_b9e5_4433_87c0_68b6b72699c7);

fn text(all: &[u8], at: u32) -> String {
    if at == 0 || at as usize >= all.len() {
        return String::new();
    }
    let s = &all[at as usize..];
    String::from_utf8_lossy(&s[..s.iter().position(|b| *b == 0).unwrap_or(0).min(100)]).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A volume that Windows gave us: where it is and what is in it.
struct Volume {
    disk: u32,
    at: u64,
    path: String,
}
fn volumes() -> Vec<Volume> {
    let mut all = vec![];
    let mut name = [0u16; 260];
    let Ok(h) = (unsafe { FindFirstVolumeW(&mut name) }) else { return all };
    loop {
        let path = String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(0)]);
        if let Some(out) = Device::open(path.trim_end_matches('\\'), false).and_then(|d| d.ask(IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[])) {
            let e = unsafe { &*out.as_ptr().cast::<VOLUME_DISK_EXTENTS>() };
            if e.NumberOfDiskExtents == 1 {
                all.push(Volume { disk: e.Extents[0].DiskNumber, at: e.Extents[0].StartingOffset as u64, path });
            }
        }
        if unsafe { FindNextVolumeW(h, &mut name) }.is_err() {
            break;
        }
    }
    let _ = unsafe { FindVolumeClose(h) };
    all
}
/// The disk that a drive letter is on; None for a CD.
pub fn disk_of(letter: char) -> Option<u32> {
    let out = Device::open(&format!(r"\\.\{letter}:"), false)?.ask(IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[])?;
    let e = unsafe { &*out.as_ptr().cast::<VOLUME_DISK_EXTENTS>() };
    (e.NumberOfDiskExtents > 0).then(|| e.Extents[0].DiskNumber)
}

fn fill(p: &mut Part, path: &str) {
    let (mut label, mut fs) = ([0u16; 64], [0u16; 32]);
    let word = |s: &[u16]| String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(0)]);
    let root = HSTRING::from(path);
    if unsafe { GetVolumeInformationW(&root, Some(&mut label), None, None, None, Some(&mut fs)) }.is_err() {
        return;
    }
    (p.label, p.fs) = (word(&label), word(&fs));
    let (mut all, mut free) = (0, 0);
    if unsafe { GetDiskFreeSpaceExW(&root, None, Some(&mut all), Some(&mut free)) }.is_ok() {
        p.used = Some(all.saturating_sub(free));
    }
    p.windows = std::path::Path::new(&format!(r"{path}Windows\System32\config\SYSTEM")).exists();
}

/// `skip`: the disk of the installation media.
pub fn disks(skip: Option<u32>) -> Vec<Disk> {
    let volumes = volumes();
    (0..32).filter(|n| Some(*n) != skip).filter_map(|n| disk(n, &volumes)).collect()
}
pub fn disk_now(n: u32) -> Option<Disk> {
    disk(n, &volumes())
}

fn disk(n: u32, volumes: &[Volume]) -> Option<Disk> {
    let d = Device::open(&format!(r"\\.\PhysicalDrive{n}"), true)?;
    let out = d.ask(IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[])?;
    let size = unsafe { &*out.as_ptr().cast::<DISK_GEOMETRY_EX>() }.DiskSize as u64;
    if size == 0 {
        return None; // a card reader without a card
    }
    let (mut name, mut serial, mut usb) = (String::new(), String::new(), false);
    // PropertyId 0, QueryType 0: the description of the device
    if let Some(out) = d.ask(IOCTL_STORAGE_QUERY_PROPERTY, &[0; 12]) {
        let x = unsafe { &*out.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>() };
        let all = unsafe { std::slice::from_raw_parts(out.as_ptr().cast::<u8>(), (x.Size as usize).min(out.len() * 8)) };
        name = [text(all, x.VendorIdOffset), text(all, x.ProductIdOffset)].join(" ").trim().to_string();
        serial = text(all, x.SerialNumberOffset);
        usb = x.BusType == BusTypeUsb;
    }
    let (mut gpt, mut parts) = (None, vec![]);
    if let Some(out) = d.ask(IOCTL_DISK_GET_DRIVE_LAYOUT_EX, &[]) {
        let l = unsafe { &*out.as_ptr().cast::<DRIVE_LAYOUT_INFORMATION_EX>() };
        gpt = match l.PartitionStyle {
            s if s == PARTITION_STYLE_GPT.0 as u32 => Some(true),
            s if s == PARTITION_STYLE_MBR.0 as u32 && l.PartitionCount > 0 => Some(false),
            _ => None,
        };
        let list = unsafe { std::slice::from_raw_parts(l.PartitionEntry.as_ptr(), (l.PartitionCount as usize).min(128)) };
        for e in list.iter().filter(|e| e.PartitionLength > 0 && e.PartitionNumber > 0) {
            let kind = if gpt == Some(true) {
                match unsafe { e.Anonymous.Gpt.PartitionType } {
                    EFI => Kind::Efi,
                    MSR => Kind::Msr,
                    RECOVERY => Kind::Recovery,
                    DATA => Kind::Data,
                    _ => Kind::Other,
                }
            } else {
                match unsafe { e.Anonymous.Mbr.PartitionType } {
                    0x27 => Kind::Recovery,
                    0x07 | 0x0b | 0x0c => Kind::Data,
                    _ => Kind::Other,
                }
            };
            let mut p = Part { n: e.PartitionNumber, at: e.StartingOffset as u64, size: e.PartitionLength as u64, kind, fs: String::new(), label: String::new(), used: None, windows: false, locked: false, floor: 0 };
            if kind == Kind::Data {
                p.locked = first_sector(&d, p.at).is_some_and(|b| &b[3..11] == b"-FVE-FS-");
                if !p.locked && let Some(v) = volumes.iter().find(|v| v.disk == n && v.at == p.at) {
                    fill(&mut p, &v.path);
                }
            }
            parts.push(p);
        }
        parts.sort_by_key(|p| p.at);
    }
    Some(Disk { n, name: if name.is_empty() { format!("Disco {n}") } else { name }, serial, size, gpt, usb, parts })
}
fn first_sector(d: &Device, at: u64) -> Option<Vec<u8>> {
    let mut b = vec![0u8; 4096]; // a whole sector on any disk
    let mut got = 0;
    unsafe {
        SetFilePointerEx(d.0, at as i64, None, FILE_BEGIN).ok()?;
        ReadFile(d.0, Some(&mut b), Some(&mut got), None).ok()?;
    }
    (got >= 512).then_some(b)
}

pub fn uefi() -> bool {
    let mut t = Default::default();
    unsafe { GetFirmwareType(&mut t) }.is_ok() && t == FirmwareTypeUefi
}
pub fn memory() -> u64 {
    let mut kb = 0;
    let _ = unsafe { GetPhysicallyInstalledSystemMemory(&mut kb) };
    kb * 1024
}
/// Windows 11 has instructions that older processors do not know: there it does not even start.
pub fn processor_is_enough() -> bool {
    std::is_x86_feature_detected!("sse4.2") && std::is_x86_feature_detected!("popcnt")
}
/// Drive letters nobody has, from the end of the alphabet: the media keeps its own.
pub fn free_letters() -> Vec<char> {
    let used = unsafe { GetLogicalDrives() };
    ('G'..='W').rev().filter(|c| used >> (*c as u32 - 'A' as u32) & 1 == 0).collect()
}
