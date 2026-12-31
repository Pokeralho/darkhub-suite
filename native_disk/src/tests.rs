//! Every test runs against synthetic image files in the temp folder. Nothing touches a real disk.
use crate::carve::{self, CarveOpts};
use crate::copy::{self, Region};
use crate::device::{read_sectors, BlockDevice, FileDevice, Target};
use crate::parts;
use crate::repair;
use crate::util::Progress;
use crate::{guard_write, refuse_efi};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

/// A path in a folder of its own, which goes away with it, also when the test fails.
struct Tmp(PathBuf);
impl std::ops::Deref for Tmp {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}
impl AsRef<std::path::Path> for Tmp {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = self.0.parent().map(fs::remove_dir_all);
    }
}

fn tmp(name: &str) -> Tmp {
    let d = std::env::temp_dir().join(format!("dh_disk_test_{}_{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    fs::create_dir_all(&d).unwrap();
    Tmp(d.join(name))
}

const BASIC: [u8; 16] = [0xA2, 0xA0, 0xD0, 0xEB, 0xE5, 0xB9, 0x33, 0x44, 0x87, 0xC0, 0x68, 0xB6, 0xB7, 0x26, 0x99, 0xC7];

fn gpt_header(ss: usize, my: u64, alt: u64, entries_lba: u64, last_usable: u64, entries_crc: u32) -> Vec<u8> {
    let mut h = vec![0u8; ss];
    h[0..8].copy_from_slice(b"EFI PART");
    h[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    h[12..16].copy_from_slice(&92u32.to_le_bytes());
    h[24..32].copy_from_slice(&my.to_le_bytes());
    h[32..40].copy_from_slice(&alt.to_le_bytes());
    h[40..48].copy_from_slice(&(if ss == 4096 { 6u64 } else { 34u64 }).to_le_bytes());
    h[48..56].copy_from_slice(&last_usable.to_le_bytes());
    h[56..72].copy_from_slice(&[7u8; 16]);
    h[72..80].copy_from_slice(&entries_lba.to_le_bytes());
    h[80..84].copy_from_slice(&128u32.to_le_bytes());
    h[84..88].copy_from_slice(&128u32.to_le_bytes());
    h[88..92].copy_from_slice(&entries_crc.to_le_bytes());
    let crc = parts::header_crc(&h, 92);
    h[16..20].copy_from_slice(&crc.to_le_bytes());
    h
}

fn ntfs_vbr(ss: usize, start: u64, sectors: u64) -> Vec<u8> {
    let mut s = vec![0u8; ss];
    s[0..3].copy_from_slice(&[0xEB, 0x52, 0x90]);
    s[3..11].copy_from_slice(b"NTFS    ");
    s[11..13].copy_from_slice(&(ss as u16).to_le_bytes());
    s[0x1C..0x20].copy_from_slice(&(start as u32).to_le_bytes());
    s[0x28..0x30].copy_from_slice(&(sectors - 1).to_le_bytes());
    s[510] = 0x55;
    s[511] = 0xAA;
    s
}

/// GPT disk with one NTFS partition [first, last].
fn build_gpt(path: &PathBuf, ss: usize, total: u64, first: u64, last: u64) -> Vec<u8> {
    let mut entries = vec![0u8; 128 * 128];
    entries[0..16].copy_from_slice(&BASIC);
    entries[16..32].copy_from_slice(&[9u8; 16]);
    entries[32..40].copy_from_slice(&first.to_le_bytes());
    entries[40..48].copy_from_slice(&last.to_le_bytes());
    for (i, c) in "DADOS".encode_utf16().enumerate() {
        entries[56 + i * 2..58 + i * 2].copy_from_slice(&c.to_le_bytes());
    }
    let crc = crc32fast::hash(&entries);
    let es = (entries.len() / ss) as u64;
    let mut img = vec![0u8; total as usize * ss];
    let mut mbr = parts::build_mbr(&[], &[parts::MbrEntry { slot: 1, boot: false, ptype: 0xEE, lba_start: 1, sectors: (total - 1) as u32 }]);
    mbr.resize(ss, 0);
    img[..ss].copy_from_slice(&mbr);
    let last_usable = total - 2 - es;
    img[ss..2 * ss].copy_from_slice(&gpt_header(ss, 1, total - 1, 2, last_usable, crc));
    img[2 * ss..2 * ss + entries.len()].copy_from_slice(&entries);
    let bl = total - 1 - es;
    img[bl as usize * ss..bl as usize * ss + entries.len()].copy_from_slice(&entries);
    img[(total - 1) as usize * ss..].copy_from_slice(&gpt_header(ss, total - 1, 1, bl, last_usable, crc));
    if first <= last && last < total {
        let n = last - first + 1;
        img[first as usize * ss..(first as usize + 1) * ss].copy_from_slice(&ntfs_vbr(ss, first, n));
        img[(first + n - 1) as usize * ss..(first + n) as usize * ss].copy_from_slice(&ntfs_vbr(ss, first, n));
    }
    fs::write(path, &img).unwrap();
    img
}

fn open(p: &PathBuf, write: bool, ss: u32) -> FileDevice {
    FileDevice::open(p.to_str().unwrap(), write, ss).unwrap()
}

#[test]
fn inspect_reads_gpt_and_ntfs() {
    let p = tmp("d.raw");
    build_gpt(&p, 512, 8192, 2048, 6143);
    let mut d = open(&p, false, 512);
    let v = parts::inspect(&mut d).unwrap();
    assert_eq!(v["scheme"], "gpt");
    assert_eq!(v["gpt"]["primary"]["valid"], true);
    assert_eq!(v["gpt"]["backup"]["valid"], true);
    let part = v["layout"].as_array().unwrap().iter().find(|x| x["fs"] == "NTFS").unwrap();
    assert_eq!(part["start_lba"], 2048);
    assert_eq!(part["kind"], "ntfs");
    assert_eq!(part["name"], "DADOS");
    assert!(v["problems"].as_array().unwrap().is_empty());
}

#[test]
fn restores_wiped_primary_gpt_and_protective_mbr() {
    for ss in [512usize, 4096] {
        let p = tmp("w.raw");
        let total = if ss == 512 { 8192 } else { 2048 };
        let orig = build_gpt(&p, ss, total, if ss == 512 { 2048 } else { 256 }, total - 100);
        // Wiper: zero LBA 0..33 (512) / 0..5 (4K).
        let wipe = if ss == 512 { 34 } else { 6 } * ss;
        let mut img = orig.clone();
        img[..wipe].fill(0);
        fs::write(&p, &img).unwrap();

        let mut d = open(&p, false, ss as u32);
        let plan = repair::plan_restore_gpt(&mut d, "auto").unwrap();
        assert_eq!(plan.writes[0].lba, 0, "protective MBR first");
        drop(d);
        let mut w = open(&p, true, ss as u32);
        let bk = tmp("bk.bin");
        repair::apply(&mut w, &plan, bk.to_str().unwrap()).unwrap();
        let v = parts::inspect(&mut w).unwrap();
        assert_eq!(v["gpt"]["primary"]["valid"], true, "ss={ss}");
        assert_eq!(v["scheme"], "gpt");
        let after = fs::read(&p).unwrap();
        assert_eq!(after[ss..2 * ss], orig[ss..2 * ss], "primary header identical to the original (ss={ss})");

        // The backup file puts the wiped sectors back.
        let backup = repair::load_backup(bk.to_str().unwrap()).unwrap();
        assert_eq!(backup.sector_size as usize, ss);
        assert_eq!(backup.disk_size, (total as usize * ss) as u64);
        assert!(backup.writes.iter().all(|x| x.data.iter().all(|&b| b == 0)));
        // Taken from a wiped disk (no identity): restoring onto the same disk passes the size check.
        backup.check_target(&mut w).unwrap();
    }
}

#[test]
fn backup_refuses_other_disk() {
    let a = tmp("a.raw");
    build_gpt(&a, 512, 8192, 2048, 6143);
    let bk = tmp("t.dhbk");
    {
        let mut d = open(&a, false, 512);
        repair::save_backup(&mut d, &[(0, 34)], bk.to_str().unwrap()).unwrap();
    }
    let backup = repair::load_backup(bk.to_str().unwrap()).unwrap();
    assert!(backup.identity.is_some(), "GPT GUID stored");
    backup.check_target(&mut open(&a, false, 512)).unwrap();
    // Different size.
    let b = tmp("b.raw");
    build_gpt(&b, 512, 16384, 2048, 6143);
    assert_eq!(backup.check_target(&mut open(&b, false, 512)).unwrap_err().code, "disk_mismatch");
    // Same size, different GPT disk GUID.
    let c = tmp("c.raw");
    let mut img = build_gpt(&c, 512, 8192, 2048, 6143);
    img[512 + 56] ^= 0xFF;
    fs::write(&c, &img).unwrap();
    assert_eq!(backup.check_target(&mut open(&c, false, 512)).unwrap_err().code, "disk_mismatch");
    // v1 files (no identity) still load.
    let mut raw = fs::read(&bk).unwrap();
    raw[..8].copy_from_slice(b"DHDKBK01");
    raw.drain(24..44);
    let v1 = tmp("v1.dhbk");
    fs::write(&v1, &raw).unwrap();
    let old = repair::load_backup(v1.to_str().unwrap()).unwrap();
    assert!(old.identity.is_none());
    assert_eq!(old.writes.len(), 1);
    old.check_target(&mut open(&c, false, 512)).unwrap();
}

#[test]
fn rebuilds_backup_gpt_from_primary() {
    let p = tmp("b.raw");
    let orig = build_gpt(&p, 512, 8192, 2048, 6143);
    let mut img = orig.clone();
    let n = img.len();
    img[n - 512..].fill(0);
    fs::write(&p, &img).unwrap();
    let mut d = open(&p, true, 512);
    let plan = repair::plan_restore_gpt(&mut d, "auto").unwrap();
    repair::apply(&mut d, &plan, tmp("bk").to_str().unwrap()).unwrap();
    assert_eq!(fs::read(&p).unwrap(), orig);
}

#[test]
fn dry_run_plan_does_not_write() {
    let p = tmp("dr.raw");
    let orig = build_gpt(&p, 512, 8192, 2048, 6143);
    let mut img = orig.clone();
    img[512..1024].fill(0);
    fs::write(&p, &img).unwrap();
    let mut d = open(&p, false, 512);
    let plan = repair::plan_restore_gpt(&mut d, "auto").unwrap();
    let diff = plan.describe(&mut d).unwrap();
    assert!(diff["writes"].as_array().unwrap().iter().any(|w| w["lba"] == 1 && w["changed_bytes"].as_u64().unwrap() > 0));
    assert_eq!(fs::read(&p).unwrap(), img);
}

#[test]
fn scan_finds_ntfs_from_backup_boot_sector_and_rebuilds_mbr() {
    let p = tmp("v.raw");
    let total = 16384u64;
    let mut img = vec![0u8; total as usize * 512];
    // Volume at 2048 (4096 sectors) whose first sector was wiped: only the backup at the end remains.
    let a = ntfs_vbr(512, 2048, 4096);
    img[(2048 + 4095) * 512..(2048 + 4096) * 512].copy_from_slice(&a);
    // Intact volume at 8192.
    let b = ntfs_vbr(512, 8192, 4096);
    img[8192 * 512..8193 * 512].copy_from_slice(&b);
    fs::write(&p, &img).unwrap();
    let mut d = open(&p, true, 512);
    let found = repair::scan_vbrs(&mut d, None, &mut Progress::silent()).unwrap();
    assert_eq!(found.len(), 2);
    assert_eq!(found[0]["start_lba"], 2048);
    assert_eq!(found[0]["sources"][0], "backup");
    assert_eq!(found[1]["start_lba"], 8192);
    let plan = repair::plan_rebuild_mbr(&mut d, &found, false).unwrap();
    repair::apply(&mut d, &plan, tmp("bk").to_str().unwrap()).unwrap();
    let mbr = parts::parse_mbr(&read_sectors(&mut d, 0, 1).unwrap());
    assert!(mbr.signature_ok);
    assert_eq!(mbr.entries.len(), 2);
    assert_eq!((mbr.entries[0].lba_start, mbr.entries[0].sectors, mbr.entries[0].ptype), (2048, 4096, 0x07));
    assert_ne!(mbr.disk_signature, 0);
}

#[test]
fn clone_to_larger_image_moves_gpt_backup_and_verifies() {
    let s = tmp("src.raw");
    build_gpt(&s, 512, 8192, 2048, 6143);
    let t = tmp("dst.raw");
    fs::write(&t, vec![0xAAu8; 16384 * 512]).unwrap();
    let mut src = open(&s, false, 512);
    let mut dst = open(&t, true, 512);
    let len = src.size();
    let r = copy::copy_region(&mut src, Region { offset: 0, len }, &mut dst, 0, 1 << 20, &mut Progress::silent()).unwrap();
    assert!(!r.cancelled);
    let (h, _, _) = copy::hash_region(&mut dst, Region { offset: 0, len }, 1 << 20, "v", &mut Progress::silent()).unwrap();
    assert_eq!(h, r.source_sha256);
    let plan = repair::plan_fix_gpt_after_grow(&mut dst).unwrap();
    assert!(!plan.writes.is_empty());
    for w in &plan.writes {
        dst.write_at(w.lba * 512, &w.data).unwrap();
    }
    let v = parts::inspect(&mut dst).unwrap();
    assert_eq!(v["gpt"]["primary"]["valid"], true);
    assert_eq!(v["gpt"]["backup"]["valid"], true);
    assert_eq!(v["gpt"]["backup"]["lba"], 16383);
    assert_eq!(v["gpt"]["primary"]["last_usable"], 16383 - 33);
}

#[test]
fn partition_region_and_image_roundtrip() {
    let s = tmp("p.raw");
    build_gpt(&s, 512, 8192, 2048, 6143);
    let mut src = open(&s, false, 512);
    let (_, parts) = parts::partitions(&mut src).unwrap();
    let p = &parts[0];
    let reg = Region { offset: p.start_lba * 512, len: p.sectors * 512 };
    let img = tmp("part.img");
    let mut out = FileDevice::create(img.to_str().unwrap(), reg.len, 512).unwrap();
    let r = copy::copy_region(&mut src, reg, &mut out, 0, 1 << 20, &mut Progress::silent()).unwrap();
    assert_eq!(r.bytes, 4096 * 512);
    let data = fs::read(&img).unwrap();
    assert_eq!(&data[3..11], b"NTFS    ");
}

#[test]
fn guard_refuses_system_disk_and_unconfirmed_writes() {
    assert_eq!(guard_write(&Target::Disk(1), Some(1), &[1]).unwrap_err().code, "system_disk");
    assert_eq!(guard_write(&Target::Disk(2), None, &[1]).unwrap_err().code, "confirm_required");
    assert_eq!(guard_write(&Target::Disk(2), Some(3), &[1]).unwrap_err().code, "confirm_required");
    assert!(guard_write(&Target::Disk(2), Some(2), &[1]).is_ok());
    assert!(guard_write(&Target::Image("x.raw".into()), None, &[0]).is_ok());
    assert_eq!(Target::parse(r"\\.\PhysicalDrive3"), Target::Disk(3));
    assert_eq!(Target::parse("disk:0"), Target::Disk(0));
}

#[test]
fn copies_are_refused_on_disks_with_an_efi_partition() {
    let p = tmp("efi.raw");
    let verdict = |img: &[u8]| {
        fs::write(&p, img).unwrap();
        refuse_efi(&mut open(&p, false, 512), 5).err().map(|e| e.code.to_string())
    };
    let data = build_gpt(&p, 512, 8192, 2048, 6143);
    assert_eq!(verdict(&data), None);
    assert_eq!(verdict(&vec![0u8; 8192 * 512]), None);
    // the type changes in one copy only, so its CRC is wrong as well: still refused
    const ESP: [u8; 16] = [0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11, 0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B];
    for lba in [2, 8191 - 32] {
        let mut d = data.clone();
        d[lba * 512..lba * 512 + 16].copy_from_slice(&ESP);
        assert_eq!(verdict(&d).as_deref(), Some("efi_disk"), "{lba}");
    }
    let mut d = data.clone();
    d[512..1024].fill(0);
    d[8191 * 512..].fill(0);
    assert_eq!(verdict(&d).as_deref(), Some("efi_unknown"));
    let mbr = |ptype| {
        let mut d = vec![0u8; 8192 * 512];
        d[..512].copy_from_slice(&parts::build_mbr(&[], &[parts::MbrEntry { slot: 1, boot: false, ptype, lba_start: 2048, sectors: 4096 }]));
        d
    };
    assert_eq!(verdict(&mbr(0x07)), None);
    assert_eq!(verdict(&mbr(0xEF)).as_deref(), Some("efi_disk"));
}

#[test]
fn target_parse_normalises_win32_device_prefixes() {
    for s in [r"\\?\PhysicalDrive0", r"\\.\PHYSICALDRIVE0", r"//./physicaldrive0", r"\??\PhysicalDrive0", r"\\?\GLOBALROOT\Device\Harddisk0\Partition0", " disk:0 "] {
        assert_eq!(Target::parse(s), Target::Disk(0), "{s}");
    }
    assert_eq!(Target::parse(r"\\?\physicaldrive12"), Target::Disk(12));
    // Volumes / other devices are not disks: they stay Image and must be refused for writing.
    for s in [r"\\.\C:", r"\\?\c:\", r"\\?\Volume{0b1c2d3e-0000-0000-0000-100000000000}", r"\\?\Volume{0b1c2d3e-0000-0000-0000-100000000000}\", r"\\?\GLOBALROOT\Device\HarddiskVolume3", r"\\.\Tape0", r"//?/globalroot/device/harddisk0/partition1", r"\\?\PhysicalDriveX"] {
        assert!(matches!(Target::parse(s), Target::Image(_)), "{s}");
        assert!(crate::device::is_raw_device_path(s), "{s}");
        assert_eq!(guard_write(&Target::parse(s), Some(0), &[]).unwrap_err().code, "bad_target", "{s}");
        assert!(FileDevice::open(s, true, 512).is_err(), "{s}");
        assert!(FileDevice::create(s, 512, 512).is_err(), "{s}");
    }
    // Long-path spellings of ordinary files stay allowed.
    for s in [r"\\?\C:\imgs\disk.img", r"\\?\Volume{0b1c2d3e-0000-0000-0000-100000000000}\a.img", r"\\?\UNC\srv\share\a.img", r"D:\x.img", "x.raw"] {
        assert!(!crate::device::is_raw_device_path(s), "{s}");
    }
}

#[test]
fn file_device_refuses_non_regular_files() {
    let d = tmp("dir");
    fs::create_dir_all(&d).unwrap();
    assert!(FileDevice::open(d.to_str().unwrap(), false, 512).is_err());
    assert!(FileDevice::open("NUL", true, 512).is_err());
}

#[test]
fn exfat_vbr_rejects_invalid_shifts() {
    let mut s = vec![0u8; 512];
    s[3..11].copy_from_slice(b"EXFAT   ");
    s[510] = 0x55;
    s[511] = 0xAA;
    s[0x48..0x50].copy_from_slice(&1000u64.to_le_bytes());
    s[108] = 12;
    s[109] = 3;
    assert_eq!(parts::detect_vbr(&s, 0, 512).unwrap().sectors, 8000);
    for (bps, spc) in [(63u8, 0u8), (64, 0), (8, 0), (13, 0), (12, 14), (255, 255)] {
        s[108] = bps;
        s[109] = spc;
        assert!(parts::detect_vbr(&s, 0, 512).is_none(), "shift {bps}/{spc}");
    }
    // Huge size field must not overflow.
    s[108] = 12;
    s[109] = 0;
    s[0x48..0x50].copy_from_slice(&u64::MAX.to_le_bytes());
    assert_eq!(parts::detect_vbr(&s, 0, 512).unwrap().sectors, u64::MAX);
}

#[test]
fn carve_measure_survives_wrapping_mp4_and_ff_runs() {
    crate::util::reset_cancel();
    let p = tmp("hostile.img");
    let mut img = vec![0u8; 1 << 20];
    // ftyp box, then a box with a 64-bit size that would wrap `p` back to 0.
    let mut mp4 = Vec::new();
    mp4.extend_from_slice(&20u32.to_be_bytes());
    mp4.extend_from_slice(b"ftypisom\0\0\0\0isom");
    mp4.extend_from_slice(&1u32.to_be_bytes());
    mp4.extend_from_slice(b"mdat");
    mp4.extend_from_slice(&(u64::MAX - 19).to_be_bytes());
    img[..mp4.len()].copy_from_slice(&mp4);
    // JPEG header followed by erased-flash 0xFF bytes up to the end of the image.
    let j = 4096;
    img[j..j + 3].copy_from_slice(&[0xFF, 0xD8, 0xFF]);
    img[j + 3..].fill(0xFF);
    fs::write(&p, &img).unwrap();
    let mut dev = open(&p, false, 512);
    let mut src = carve::Src::new(&mut dev);
    let mp4_sig = carve::SIGS.iter().find(|s| s.ext == "mp4").unwrap();
    let jpg_sig = carve::SIGS.iter().find(|s| s.ext == "jpg").unwrap();
    // Terminates; the ftyp box alone (20 bytes) is what remains measurable.
    let r = carve::measure(&mut src, mp4_sig, 0, u64::MAX);
    assert!(r.is_none() || r.unwrap().0 <= img.len() as u64);
    assert!(carve::measure(&mut src, jpg_sig, j as u64, 64 * 1024).is_none());
}

/// The family of MP4 says in its first box what it is: a photo is not saved as a video, nor a video of an old phone left out.
#[test]
fn carve_tells_the_family_of_mp4() {
    crate::util::reset_cancel();
    let p = tmp("brands.img");
    let mut img = vec![0u8; 64 * 1024];
    let brands = [(b"isom", "mp4"), (b"qt  ", "mov"), (b"heic", "heic"), (b"avif", "avif"), (b"3gp5", "3gp"), (b"3g2a", "3gp"), (b"M4A ", "m4a")];
    for (i, (b, _)) in brands.iter().enumerate() {
        let f = [&16u32.to_be_bytes()[..], b"ftyp", *b, &[0; 4], &24u32.to_be_bytes(), b"mdat", &[7; 16]].concat();
        img[i * 4096..][..f.len()].copy_from_slice(&f);
    }
    fs::write(&p, &img).unwrap();
    let mut dev = open(&p, false, 512);
    let mut src = carve::Src::new(&mut dev);
    let sig = carve::SIGS.iter().find(|s| s.ext == "mp4").unwrap();
    for (i, (_, ext)) in brands.iter().enumerate() {
        assert_eq!(carve::measure(&mut src, sig, i as u64 * 4096, u64::MAX), Some((40, ext.to_string())));
    }
}

fn jpeg() -> Vec<u8> {
    let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
    j.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    j.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 1, 1, 0, 0, 0x3F, 0]);
    j.extend_from_slice(&[0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD3, 0x56, 0x78]); // stuffed byte + RST marker
    j.extend_from_slice(&[0xFF, 0xD9]);
    j
}

fn png() -> Vec<u8> {
    let mut p = b"\x89PNG\r\n\x1A\n".to_vec();
    let chunk = |p: &mut Vec<u8>, t: &[u8], d: &[u8]| {
        p.extend_from_slice(&(d.len() as u32).to_be_bytes());
        p.extend_from_slice(t);
        p.extend_from_slice(d);
        p.extend_from_slice(&crc32fast::hash(&[t, d].concat()).to_be_bytes());
    };
    chunk(&mut p, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0]);
    chunk(&mut p, b"IDAT", &[1, 2, 3, 4, 5]);
    chunk(&mut p, b"IEND", &[]);
    p
}

fn zip_docx() -> Vec<u8> {
    let name = b"word/document.xml";
    let body = b"<w:document/>";
    let mut z = Vec::new();
    z.extend_from_slice(b"PK\x03\x04");
    z.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    z.extend_from_slice(&crc32fast::hash(body).to_le_bytes());
    z.extend_from_slice(&(body.len() as u32).to_le_bytes());
    z.extend_from_slice(&(body.len() as u32).to_le_bytes());
    z.extend_from_slice(&(name.len() as u16).to_le_bytes());
    z.extend_from_slice(&0u16.to_le_bytes());
    z.extend_from_slice(name);
    z.extend_from_slice(body);
    let cd_off = z.len() as u32;
    let mut cd = b"PK\x01\x02".to_vec();
    cd.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    cd.extend_from_slice(&crc32fast::hash(body).to_le_bytes());
    cd.extend_from_slice(&(body.len() as u32).to_le_bytes());
    cd.extend_from_slice(&(body.len() as u32).to_le_bytes());
    cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
    cd.extend_from_slice(&[0; 12]);
    cd.extend_from_slice(&0u32.to_le_bytes());
    cd.extend_from_slice(name);
    z.extend_from_slice(&cd);
    z.extend_from_slice(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
    z.extend_from_slice(&(cd.len() as u32).to_le_bytes());
    z.extend_from_slice(&cd_off.to_le_bytes());
    z.extend_from_slice(&0u16.to_le_bytes());
    z
}

fn sqlite() -> Vec<u8> {
    let mut s = vec![0u8; 3 * 1024];
    s[..16].copy_from_slice(b"SQLite format 3\0");
    s[16..18].copy_from_slice(&1024u16.to_be_bytes());
    s[28..32].copy_from_slice(&3u32.to_be_bytes());
    s
}

fn pdf() -> Vec<u8> {
    b"%PDF-1.4\n1 0 obj<<>>endobj\ntrailer<<>>\n%%EOF\n2 0 obj<<>>endobj\n%%EOF\n".to_vec()
}

#[test]
fn carves_planted_files_with_exact_sizes() {
    crate::util::reset_cancel();
    let p = tmp("c.raw");
    let mut img = vec![0u8; 4 << 20];
    let files: Vec<(&str, Vec<u8>, usize)> = vec![
        ("jpg", jpeg(), 0x10000),
        ("png", png(), 0x30000),
        ("docx", zip_docx(), 0x50000),
        ("sqlite", sqlite(), 0x70000),
        ("pdf", pdf(), 0x90000),
        ("jpg", jpeg(), (8 << 20) - 1000), // will be past the end: ignored
    ];
    for (_, data, at) in &files {
        if at + data.len() <= img.len() {
            img[*at..at + data.len()].copy_from_slice(data);
        }
    }
    fs::write(&p, &img).unwrap();
    let out = tmp("out");
    let opts = CarveOpts { types: vec![], max_bytes: None, start: 0, end: None, max_files: 100, skip_embedded: true, sector_override: None };
    let r = carve::carve(&Target::Image(p.to_str().unwrap().into()), out.to_str().unwrap(), &opts, &mut Progress::silent()).unwrap();
    assert_eq!(r["total_files"], 5, "{r}");
    for (ext, data, at) in files.iter().take(5) {
        let f = r["files"].as_array().unwrap().iter().find(|f| f["offset"] == *at as u64).unwrap_or_else(|| panic!("{ext} not found: {r}"));
        assert_eq!(f["type"], *ext);
        assert_eq!(f["size"], data.len() as u64, "{ext}");
        assert_eq!(fs::read(f["path"].as_str().unwrap()).unwrap(), *data);
    }
}

#[test]
fn surface_test_maps_whole_image() {
    let p = tmp("s.raw");
    fs::write(&p, vec![0u8; 3 << 20]).unwrap();
    let mut d = open(&p, false, 512);
    let v = copy::surface_test(&mut d, Region { offset: 0, len: 3 << 20 }, 1 << 20, 10, &mut Progress::silent()).unwrap();
    assert_eq!(v["blocks"], 3);
    assert_eq!(v["bad"], 0);
    assert_eq!(v["complete"], true);
    assert_eq!(v["map"].as_str().unwrap().len(), 10);
}

#[cfg(windows)]
#[test]
fn disks_of_path_resolves_local_and_refuses_unknown() {
    // Read-only queries: a local temp folder (and a not-yet-created child) maps to at least one disk.
    let t = std::env::temp_dir();
    let d = crate::win::disks_of_path(t.to_str().unwrap());
    assert!(d.as_ref().is_some_and(|v| !v.is_empty()), "temp dir: {d:?}");
    let child = t.join("dh_not_created_yet").join("out");
    assert_eq!(crate::win::disks_of_path(child.to_str().unwrap()), d);
    // A network path that cannot be resolved is undeterminable (callers refuse).
    assert_eq!(crate::win::disks_of_path(r"\\dh-no-such-host\share\out"), None);
}

/// Sector `bad` cannot be read; from `gone` on, nothing answers any more.
struct Faulty {
    data: Vec<u8>,
    bad: u64,
    gone: u64,
}
impl BlockDevice for Faulty {
    fn size(&self) -> u64 {
        self.data.len() as u64
    }
    fn sector_size(&self) -> u32 {
        512
    }
    fn read_at(&mut self, off: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        let (a, b) = (off / 512, (off + buf.len() as u64).div_ceil(512));
        if b > self.gone {
            return Err(std::io::Error::from_raw_os_error(1117)); // the same code a bad sector gives
        }
        if (a..b).contains(&self.bad) {
            return Err(std::io::Error::from_raw_os_error(23));
        }
        let n = buf.len().min(self.data.len() - off as usize);
        buf[..n].copy_from_slice(&self.data[off as usize..off as usize + n]);
        Ok(n)
    }
    fn write_at(&mut self, _: u64, _: &[u8]) -> std::io::Result<()> {
        unreachable!()
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
    fn identity(&self) -> Option<String> {
        Some("M|S|1".into())
    }
    fn alive(&mut self) -> bool {
        self.gone > self.size() / 512
    }
}

#[test]
fn a_bad_sector_is_zeroed_and_a_missing_disk_stops_the_copy() {
    let p = tmp("f.raw");
    let data = build_gpt(&p, 512, 8192, 2048, 6143);
    let len = data.len() as u64;
    let copy = |bad, gone| {
        let mut src = Faulty { data: data.clone(), bad, gone };
        let mut dst = FileDevice::create(tmp("o.img").to_str().unwrap(), len, 512).unwrap();
        copy::copy_region(&mut src, Region { offset: 0, len }, &mut dst, 0, 1 << 20, &mut Progress::silent())
    };
    assert_eq!(copy(3000, u64::MAX).unwrap().stats.bad_sectors, [3000]);
    assert_eq!(copy(u64::MAX, 5000).err().unwrap().code, "device_gone");

    // the first sector of the disk or of a partition does not hide the rest
    for bad in [0, 2048] {
        let v = parts::inspect(&mut Faulty { data: data.clone(), bad, gone: u64::MAX }).unwrap();
        assert_eq!((v["scheme"].as_str(), v["unreadable"].as_u64() > Some(0)), (Some("gpt"), true), "{bad}");
        assert!(!v["problems"].as_array().unwrap().is_empty());
    }
    let mut d = Faulty { data, bad: 1, gone: u64::MAX };
    assert!(refuse_efi(&mut d, 5).is_err(), "an unreadable table is not a yes");
    assert!(crate::check_id(Some("M|S|1"), &d).is_ok() && crate::check_id(None, &d).is_ok());
    assert_eq!(crate::check_id(Some("M|S|2"), &d).unwrap_err().code, "disk_changed");
    assert_eq!(guard_write(&Target::Disk(2), Some(2), &[]).unwrap_err().code, "system_unknown");
}

fn cmd(args: &[&str]) -> serde_json::Value {
    crate::execute(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), std::sync::Arc::new(|_| {})).1
}

#[test]
fn an_mbr_copy_does_not_bring_back_the_old_gpt() {
    let (s, t) = (tmp("mbr.raw"), tmp("old.raw"));
    let mut img = vec![0u8; 4096 * 512];
    img[..512].copy_from_slice(&parts::build_mbr(&[], &[parts::MbrEntry { slot: 1, boot: true, ptype: 7, lba_start: 2048, sectors: 1024 }]));
    fs::write(&s, &img).unwrap();
    let mut old = build_gpt(&t, 512, 8192, 2048, 6143);
    // even before the copy cleans it, the table in use is the MBR
    old[..1024].copy_from_slice(&img[..1024]);
    fs::write(&t, &old).unwrap();
    let v = cmd(&["inspect", t.to_str().unwrap()]);
    assert_eq!((v["scheme"].as_str(), v["problems"].as_array().unwrap().len()), (Some("mbr"), 0));
    assert_eq!(cmd(&["restore-gpt", t.to_str().unwrap(), "--dry-run"])["code"], "mbr_in_use");
    let r = cmd(&["clone", "--source", s.to_str().unwrap(), "--target", t.to_str().unwrap(), "--verify"]);
    assert_eq!((r["ok"].as_bool(), r["verified"].as_bool()), (Some(true), Some(true)), "{r}");
    assert_eq!(cmd(&["inspect", t.to_str().unwrap()])["gpt"]["backup"]["present"], false);
}

#[test]
fn an_image_of_a_4k_disk_is_read_as_such() {
    let p = tmp("4k.img");
    let mut img = build_gpt(&p, 4096, 2048, 256, 1900);
    let v = cmd(&["inspect", p.to_str().unwrap()]);
    assert_eq!((v["sector_size"].as_u64(), v["scheme"].as_str()), (Some(4096), Some("gpt")));
    // the first copy of the table lost, a partition on its own, and an ordinary disk
    img[..6 * 4096].fill(0);
    fs::write(&p, &img).unwrap();
    assert_eq!(cmd(&["inspect", p.to_str().unwrap()])["sector_size"], 4096);
    fs::write(&p, [ntfs_vbr(4096, 0, 8), vec![0; 7 * 4096]].concat()).unwrap();
    assert_eq!(cmd(&["inspect", p.to_str().unwrap()])["sector_size"], 4096);
    build_gpt(&p, 512, 8192, 2048, 6143);
    assert_eq!(cmd(&["inspect", p.to_str().unwrap()])["sector_size"], 512);
}

#[test]
fn only_the_reviewed_plan_is_written() {
    let p = tmp("plan.raw");
    let t = p.to_str().unwrap();
    let mut img = build_gpt(&p, 512, 8192, 2048, 6143);
    assert_eq!(cmd(&["rebuild-mbr", t, "--dry-run"])["code"], "gpt_valid");
    img[512..1024].fill(0);
    fs::write(&p, &img).unwrap();
    let plan = cmd(&["restore-gpt", t, "--dry-run"]);
    let digest = plan["plan"]["digest"].as_str().unwrap().to_string();
    let bk = tmp("b.dhbk");
    let write = || cmd(&["restore-gpt", t, "--backup", bk.to_str().unwrap(), "--plan-digest", &digest]);
    let mut other = img.clone();
    other[600] = 1; // a sector of the plan changed after the review
    fs::write(&p, &other).unwrap();
    assert_eq!(write()["code"], "plan_changed");
    assert_eq!((fs::read(&p).unwrap(), bk.exists()), (other, false));
    fs::write(&p, &img).unwrap();
    assert_eq!(write()["ok"], true);

    // the volumes of a finished scan stand for a new one
    fs::write(&p, vec![0u8; 8192 * 512]).unwrap();
    let v = r#"[{"fs":"NTFS","start_lba":2048,"sectors":4096}]"#;
    let r = cmd(&["rebuild-mbr", t, "--dry-run", "--volumes", v]);
    assert_eq!(r["plan"]["writes"][0]["lba"], 0, "{r}");
}

#[test]
fn a_new_image_that_does_not_fit_keeps_the_old_one() {
    let p = tmp("keep.img");
    fs::write(&p, b"old image").unwrap();
    assert!(FileDevice::create(p.to_str().unwrap(), 1 << 60, 512).is_err());
    assert_eq!(fs::read(&p).unwrap(), b"old image");
}

/// The same through the command: it is told that nothing was written, so nobody throws the older image away.
#[test]
fn no_room_for_an_image_is_not_a_copy_cut_in_half() {
    let (a, b) = (tmp("a.img"), tmp("b.img"));
    // sparse: 15 TB that take no room, and that no disk here has
    let src = fs::File::create(&a).unwrap();
    let mut ret = 0u32;
    let ok = unsafe {
        use std::os::windows::io::AsRawHandle;
        windows_sys::Win32::System::IO::DeviceIoControl(src.as_raw_handle() as _, 0x000900C4, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut ret, std::ptr::null_mut())
    };
    if ok == 0 || src.set_len(15 << 40).is_err() {
        return println!("NOT TESTED: this disk has no sparse files of this size");
    }
    drop(src);
    fs::write(&b, b"old image").unwrap();
    let r = cmd(&["clone", "--source", a.to_str().unwrap(), "--target", b.to_str().unwrap(), "--create", "--overwrite"]);
    assert_eq!((r["ok"].as_bool(), r["code"].as_str()), (Some(false), Some("no_room")), "{r}");
    assert_eq!(fs::read(&b).unwrap(), b"old image");
}

/// A disk pulled out in the middle of the search is not a disk with nothing on it.
#[test]
fn a_disk_that_goes_away_is_not_an_empty_one() {
    crate::util::reset_cancel();
    let data = vec![0u8; 16384 * 512];
    let scan = |bad, gone| repair::scan_vbrs(&mut Faulty { data: data.clone(), bad, gone }, None, &mut Progress::silent());
    assert_eq!(scan(u64::MAX, 5000).err().map(|f| f.code), Some("device_gone"));
    assert_eq!(scan(2048, u64::MAX).unwrap().len(), 0, "one sector that cannot be read stops nothing");
}

#[test]
fn a_full_destination_has_its_own_code() {
    let code = |n| crate::util::Fail::from(std::io::Error::from_raw_os_error(n)).code;
    assert_eq!([112, 39, 223, 23].map(code), ["disk_full", "disk_full", "disk_full", "io_error"]);
}

/// An image that did not fit leaves nothing behind, and one that stopped halfway keeps only what was read.
#[test]
fn an_image_takes_no_more_room_than_what_it_has() {
    crate::util::reset_cancel();
    let p = tmp("none.img");
    assert!(FileDevice::create(p.to_str().unwrap(), 1 << 60, 512).is_err());
    assert!(!p.exists(), "an empty file with the name of an image");

    let len = 4 << 20;
    let mut src = Faulty { data: vec![7; len as usize], bad: u64::MAX, gone: 4096 };
    let mut dst = FileDevice::create(p.to_str().unwrap(), len, 512).unwrap();
    assert_eq!(copy::copy_region(&mut src, Region { offset: 0, len }, &mut dst, 0, 1 << 20, &mut Progress::silent()).err().unwrap().code, "device_gone");
    dst.keep_written();
    drop(dst);
    assert_eq!(fs::metadata(&p).unwrap().len(), 2 << 20);
}

/// What a cancelled image left is not a disk: nothing is erased to receive half of it.
#[test]
fn half_an_image_is_not_restored() {
    let (whole, half, to) = (tmp("whole.raw"), tmp("half.raw"), tmp("to.raw"));
    let img = build_gpt(&whole, 512, 8192, 2048, 6143);
    fs::write(&half, &img[..2 << 20]).unwrap();
    fs::write(&to, vec![9u8; 8 << 20]).unwrap();
    let go = |from: &Tmp| cmd(&["clone", "--source", from.to_str().unwrap(), "--target", to.to_str().unwrap()]);
    for dry in [true, false] {
        let mut l = vec!["clone", "--source", half.to_str().unwrap(), "--target", to.to_str().unwrap()];
        l.extend(dry.then_some("--dry-run"));
        assert_eq!(cmd(&l)["code"], "image_cut");
    }
    assert_eq!(go(&half)["code"], "image_cut");
    assert!(fs::read(&to).unwrap().iter().all(|b| *b == 9), "nothing was written");
    // a stick without a table
    let n = 4096u64;
    let mut stick = vec![0u8; n as usize * 512];
    stick[..512].copy_from_slice(&ntfs_vbr(512, 0, n));
    stick[446..510].fill(0xB4); // the boot code of a real one fills the place of the table
    fs::write(&half, &stick[..1 << 20]).unwrap();
    assert_eq!(go(&half)["code"], "image_cut");
    fs::write(&half, &stick).unwrap();
    assert_eq!((go(&half)["ok"].as_bool(), go(&whole)["ok"].as_bool()), (Some(true), Some(true)));
}

/// The file of the image would be erased by its own restore. Refused before anything is asked; nothing here writes to a disk.
#[cfg(windows)]
#[test]
fn an_image_is_not_restored_over_the_disk_it_is_on() {
    let p = tmp("inside.img");
    fs::write(&p, vec![0u8; 1 << 20]).unwrap();
    let d = crate::win::disks_of_path(p.to_str().unwrap()).unwrap()[0];
    let t = Target::Disk(d);
    assert_eq!(crate::image_inside(&Target::Image(p.to_str().unwrap().into()), &t).unwrap_err().code, "image_inside");
    assert!(crate::image_inside(&Target::Image(p.to_str().unwrap().into()), &Target::Disk(9999)).is_ok());
    assert!(crate::image_inside(&Target::Disk(3), &t).is_ok());
}

/// A backup file that somebody changed never makes the sums wrap around the end of the disk.
#[test]
fn a_forged_backup_is_refused() {
    let p = tmp("disk.raw");
    build_gpt(&p, 512, 8192, 2048, 6143);
    let t = p.to_str().unwrap();
    let bk = tmp("t.dhbk");
    assert_eq!(cmd(&["backup-table", t, "--out", bk.to_str().unwrap()])["ok"], true);
    let mut b = fs::read(&bk).unwrap();
    b[44..52].copy_from_slice(&(u64::MAX / 512 + 1).to_le_bytes());
    fs::write(&bk, &b).unwrap();
    let r = cmd(&["restore-backup", t, "--from", bk.to_str().unwrap(), "--dry-run"]);
    assert_eq!(r["code"], "layout", "{r}");
}

/// The checksums of a table say that nobody damaged it, not that its numbers make sense.
#[test]
fn a_table_with_absurd_numbers_does_not_bring_the_page_down() {
    let p = tmp("absurd.raw");
    for (first, last) in [(0, u64::MAX), (u64::MAX - 1, u64::MAX), (6000, 2048), (1 << 60, u64::MAX)] {
        build_gpt(&p, 512, 8192, first, last);
        let t = p.to_str().unwrap();
        let v = cmd(&["inspect", t]);
        assert_eq!((v["ok"].as_bool(), v["scheme"].as_str()), (Some(true), Some("gpt")), "{first} {last}: {v}");
        assert_eq!(cmd(&["hash", t, "--part", "1"])["ok"], false);
    }
}
