//! Copies of drivers: what the makers put in the store of Windows, out to a folder and back, and the last packages of
//! NVIDIA, for a way back without the internet.
use super::install::{NO_ROOM, TOO_MANY, add_driver, free, walk};
use super::plan::{Vendor, newer, signed_by_microsoft};
use super::store::{self, Entry};
use super::{CANCELLED, Status, alone, catalog, system32, windows_dir};
use crate::installer::{AdminDir, signatures, signers};
use crate::re;
use dh_core::{proc, sys};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::core::{HSTRING, PCWSTR, w};

/// A driver of a maker: one .inf and the files beside it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pack {
    pub file: PathBuf,
    /// "oem10.inf" in the store of Windows, or the maker's own name in a folder.
    pub inf: String,
    pub provider: String,
    pub class: String,
    pub version: String,
    pub date: String,
    pub size: u64,
    /// `None`: not checked yet.
    pub microsoft: Option<bool>,
}

/// Windows' own reader of .inf files, which also puts the names in.
fn read(file: &Path) -> Option<Pack> {
    let h = unsafe { SetupOpenInfFileW(&HSTRING::from(file), PCWSTR::null(), INF_STYLE_WIN4, None) };
    if h.is_null() || h as isize == -1 {
        return None;
    }
    let get = |key: &str| {
        let (mut b, mut n) = ([0u16; 512], 0);
        match unsafe { SetupGetLineTextW(None, Some(h), w!("Version"), &HSTRING::from(key), Some(&mut b), Some(&mut n)) } {
            Ok(()) => String::from_utf16_lossy(&b[..(n as usize).clamp(1, b.len()) - 1]),
            Err(_) => String::new(),
        }
    };
    let when = get("DriverVer");
    let (day, version) = when.split_once(',').unwrap_or((&when, ""));
    let p = Pack { file: file.into(), inf: file.file_name()?.to_string_lossy().into_owned(), provider: get("Provider"), class: get("Class"), version: version.trim().into(), date: catalog::date(day), ..Default::default() };
    unsafe { SetupCloseInfFile(h) };
    Some(p)
}
/// Everything beside this file.
fn size(file: &Path) -> u64 {
    let mut l = vec![];
    if let Some(d) = file.parent() {
        walk(d, &mut l);
    }
    l.iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum()
}

/// What the makers put on this PC, the biggest first. Without the signatures, which take longer.
pub fn packs() -> Vec<Pack> {
    let files = std::fs::read_dir(windows_dir().join("INF")).into_iter().flatten().flatten().map(|e| e.path());
    let mut l: Vec<Pack> = files.filter(|f| f.file_name().is_some_and(|n| re!(r"(?i)^oem\d+\.inf$").is_match(&n.to_string_lossy()))).filter_map(|f| {
        let mut b = [0u16; 512];
        let there = unsafe { SetupGetInfDriverStoreLocationW(&HSTRING::from(f.as_path()), None, PCWSTR::null(), &mut b, None) }.is_ok();
        let store = PathBuf::from(String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap_or(&[])));
        Some(Pack { size: if there { size(&store) } else { 0 }, ..read(&f)? })
    }).collect();
    l.sort_by(|a, b| (b.size, &a.inf).cmp(&(a.size, &b.inf)));
    l
}
/// Who signed them, from the catalogues Windows keeps.
pub fn check(l: &mut [Pack]) {
    let cats: Vec<PathBuf> = l.iter().map(|p| system32(r"CatRoot\{F750E6C3-38EE-11D1-85E5-00C04FC295EE}").join(Path::new(&p.inf).with_extension("cat"))).collect();
    for (p, s) in l.iter_mut().zip(signatures(&cats).unwrap_or_default()) {
        p.microsoft = Some(s.is_ok_and(|s| signed_by_microsoft(&s)));
    }
}

/// `pnputil` copies one driver out of the store. Nothing on this PC changes.
pub fn copy_out(inf: &str, to: &Path) -> Result<(), String> {
    let mut c = proc::hidden(system32("pnputil.exe"));
    c.arg("/export-driver").arg(inf).arg(to);
    proc::output(c, Duration::from_secs(1800)).map(|_| ())
}
/// Each driver to a folder of its own inside a new one in `to`. Gives back the new folder and what did not work.
/// Stopped halfway, nothing of it stays. `at`: how many are done.
pub fn export(l: &[Pack], to: &Path, stop: &AtomicBool, one: impl Fn(&str, &Path) -> Result<(), String>, at: impl Fn(usize)) -> Result<(PathBuf, Vec<String>), String> {
    let need: u64 = l.iter().map(|p| p.size).sum();
    if need > free(to) {
        return Err(format!("{NO_ROOM}{need}"));
    }
    let dir = to.join(format!("Drivers {}", chrono::Local::now().format("%Y-%m-%d %H.%M.%S")));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?; // new, so all that is in it came from here
    let mut bad = vec![];
    for (n, p) in l.iter().enumerate() {
        if stop.load(Relaxed) {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(CANCELLED.into());
        }
        at(n);
        let name = format!("{} {} ({})", p.provider, p.version, p.inf.trim_end_matches(".inf"));
        let place = dir.join(re!(r#"[<>:"/\\|?*\x00-\x1f]"#).replace_all(&name, "_").trim());
        let r = std::fs::create_dir(&place).map_err(|e| e.to_string()).and_then(|()| one(&p.inf, &place));
        if let Err(e) = r {
            bad.push(format!("{}: {}", p.inf, e.trim()));
            let _ = std::fs::remove_dir(&place); // only when nothing came
        }
    }
    if bad.len() < l.len() {
        return Ok((dir, bad));
    }
    let _ = std::fs::remove_dir(&dir);
    Err(bad.join("; "))
}

/// The drivers in a folder of copies: each .inf that has a catalogue beside it. None in a whole disk.
pub fn inside(dir: &Path) -> Vec<Pack> {
    let mut l = vec![];
    walk(dir, &mut l);
    if l.len() >= TOO_MANY {
        return vec![];
    }
    let ext = |f: &Path, e: &str| f.extension().is_some_and(|x| x.eq_ignore_ascii_case(e));
    let with: Vec<&Path> = l.iter().filter(|f| ext(f, "cat")).filter_map(|f| f.parent()).collect();
    let mut l: Vec<Pack> = l.iter().filter(|f| ext(f, "inf") && f.parent().is_some_and(|p| with.contains(&p))).filter_map(|f| Some(Pack { size: size(f), ..read(f)? })).collect();
    l.sort_by(|a, b| (&a.provider, &a.inf).cmp(&(&b.provider, &b.inf)));
    l
}
/// Puts drivers of a folder back. They are copied to where only administrators write before their signatures are checked.
/// Windows uses each one for the devices it is the best for.
pub fn restore(l: &[Pack], stop: &AtomicBool, at: impl Fn(usize)) -> Result<Vec<Entry>, String> {
    let _one = alone();
    let need: u64 = l.iter().map(|p| p.size * 2).sum();
    if need > free(&windows_dir()) {
        return Err(format!("{NO_ROOM}{need}"));
    }
    let dir = AdminDir::new()?;
    let mut out = vec![];
    for (n, p) in l.iter().enumerate() {
        if stop.load(Relaxed) {
            break;
        }
        at(n);
        let r = own_copy(p, &dir.0.join(n.to_string())).and_then(|inf| add_driver(&inf));
        let (result, detail) = r.map_or_else(|e| (Status::Failed, e), |s| (s, String::new()));
        out.push(Entry { at: chrono::Utc::now().timestamp_millis(), device: format!("{} ({})", p.provider, p.inf), from: String::new(), to: p.version.clone(), result, detail });
    }
    store::write(out.clone());
    Ok(out)
}
/// The .inf in its new place, with every catalogue of the package validly signed.
fn own_copy(p: &Pack, to: &Path) -> Result<PathBuf, String> {
    let from = p.file.parent().ok_or("--")?;
    let (mut files, mut cats) = (vec![], vec![]);
    walk(from, &mut files);
    for f in files {
        let place = to.join(f.strip_prefix(from).map_err(|e| e.to_string())?);
        std::fs::create_dir_all(place.parent().ok_or("--")?).map_err(|e| e.to_string())?;
        std::fs::copy(&f, &place).map_err(|e| e.to_string())?;
        if place.extension().is_some_and(|e| e.eq_ignore_ascii_case("cat")) {
            cats.push(place);
        }
    }
    if cats.is_empty() {
        return Err("no .cat".into());
    }
    signers(&cats)?;
    Ok(to.join(p.file.file_name().ok_or("--")?))
}

/// Where NVIDIA's package of this version is, or goes. `None`: the folder is not safe, or that is no version.
pub fn place(version: &str) -> Option<PathBuf> {
    re!(r"^\d+(\.\d+)+$").is_match(version).then(|| sys::admin_dir("Drivers").ok()).flatten().map(|d| d.join(format!("nvidia-{version}.exe")))
}
fn folder() -> PathBuf {
    std::env::var_os("ProgramData").map_or(PathBuf::from(r"C:\ProgramData"), PathBuf::from).join("DarkHub-Drivers")
}
/// The packages of NVIDIA that are here: version and size, the newest first.
pub fn kept() -> Vec<(String, u64)> {
    versions_in(&folder())
}
fn versions_in(dir: &Path) -> Vec<(String, u64)> {
    let mut l: Vec<(String, u64)> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        let v = super::plan::cap(re!(r"^nvidia-(\d+(?:\.\d+)+)\.exe$"), &name).to_string();
        (!v.is_empty()).then(|| Some((v, e.metadata().ok()?.len())))?
    }).collect();
    l.sort_by(|a, b| if newer(&a.0, &b.0) { std::cmp::Ordering::Less } else { std::cmp::Ordering::Greater });
    l
}
pub fn forget(version: &str) -> Result<(), String> {
    // it stays while its installer is open
    std::fs::remove_file(place(version).ok_or("--")?).map_err(|e| e.to_string())
}
/// Only the package in use stays, and the one before it.
pub fn tidy(now: &str, before: &str) {
    let all: Vec<String> = kept().into_iter().map(|k| k.0).collect();
    spare(&all, now, before).into_iter().for_each(|v| _ = forget(&v)); // what stays now goes the next time
}
fn spare(all: &[String], now: &str, before: &str) -> Vec<String> {
    let there = |v: &str| v != now && all.iter().any(|a| a == v);
    // the same one again: the way back is still the newest of the others
    let back = if there(before) { Some(before.to_string()) } else { all.iter().find(|a| *a != now && before == now).cloned() };
    all.iter().filter(|a| *a != now && back.as_ref() != Some(a)).cloned().collect()
}
/// Opens NVIDIA's own installer of a version that is here. The person goes on in its window: an older driver put on without
/// questions was never tried on a real PC.
pub fn go_back(version: &str, from: &str, device: &str) -> Result<(), String> {
    let _one = alone();
    let file = place(version).filter(|f| f.is_file()).ok_or("--")?;
    if !signers(std::slice::from_ref(&file))?.iter().all(|w| Vendor::Nvidia.signed_by(w)) {
        return Err("Authenticode".into());
    }
    std::process::Command::new(&file).spawn().map_err(|e| e.to_string())?;
    store::write(vec![Entry { at: chrono::Utc::now().timestamp_millis(), device: device.into(), from: from.into(), to: version.into(), result: Status::Opened, detail: String::new() }]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dh-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    const INF: &str = "[Version]\r\nSignature=\"$WINDOWS NT$\"\r\nClass=Net\r\nProvider=%Me%\r\nDriverVer=11/20/2016,19.51.15.3\r\nCatalogFile=x.cat\r\n[Strings]\r\nMe=\"Intel: test\"\r\n";
    #[test]
    fn reads_a_folder_of_copies() {
        let d = temp("packs");
        for (n, cat) in [("a", true), ("b", false)] {
            std::fs::create_dir_all(d.join(n)).unwrap();
            std::fs::write(d.join(n).join("x.inf"), INF).unwrap();
            std::fs::write(d.join(n).join("x.sys"), [0; 1000]).unwrap();
            if cat {
                std::fs::write(d.join(n).join("x.CAT"), "x").unwrap();
            }
        }
        std::fs::write(d.join("a").join("broken.inf"), [1, 2, 3]).unwrap();
        let l = inside(&d);
        let e = own_copy(&l[0], &d.join("copy"));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(l.iter().map(|p| (p.inf.as_str(), p.provider.as_str(), p.class.as_str(), p.version.as_str(), p.date.as_str())).collect::<Vec<_>>(), [("x.inf", "Intel: test", "Net", "19.51.15.3", "2016-11-20")], "the one without a catalogue is left out");
        assert!(l[0].size > 1000);
        assert!(e.unwrap_err().contains("Authenticode"), "a catalogue nobody signed");
    }
    #[test]
    fn copies_each_one_to_its_folder() {
        let d = temp("export");
        let p = |inf: &str, provider: &str| Pack { inf: inf.into(), provider: provider.into(), version: "1.0".into(), size: 10, ..Default::default() };
        let l = [p("oem1.inf", "Intel: net"), p("oem2.inf", "Bad"), p("oem3.inf", "AMD")];
        let seen = Mutex::new(vec![]);
        let one = |inf: &str, to: &Path| if inf == "oem2.inf" { Err("no\n".to_string()) } else { std::fs::write(to.join("x.inf"), inf).map_err(|e| e.to_string()) };
        let (to, bad) = export(&l, &d, &AtomicBool::new(false), one, |n| seen.lock().unwrap().push(n)).unwrap();
        let mut names: Vec<String> = std::fs::read_dir(&to).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        // the same second has the same name, and that folder is not a new one
        while to.ends_with(chrono::Local::now().format("Drivers %Y-%m-%d %H.%M.%S").to_string()) {
            std::thread::sleep(Duration::from_millis(50));
        }
        let halfway = AtomicBool::new(false);
        let stopped = export(&l, &d, &halfway, one, |n| halfway.store(n == 1, Relaxed));
        let huge = export(&[Pack { size: 1 << 60, ..p("oem1.inf", "x") }], &d, &AtomicBool::new(false), one, |_| {});
        let none = export(&l[1..2], &d, &AtomicBool::new(false), one, |_| {});
        let left: Vec<PathBuf> = std::fs::read_dir(&d).unwrap().flatten().map(|e| e.path()).collect();
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(left, [to], "what was stopped, and what had nothing, left nothing behind");
        assert_eq!((names, bad, seen.into_inner().unwrap()), (vec!["AMD 1.0 (oem3)".to_string(), "Intel_ net 1.0 (oem1)".into()], vec!["oem2.inf: no".to_string()], vec![0, 1, 2]));
        assert_eq!((stopped.unwrap_err(), none.unwrap_err()), (CANCELLED.into(), "oem2.inf: no".into()));
        assert!(huge.unwrap_err().starts_with(NO_ROOM));
    }
    #[test]
    fn the_way_back_stays() {
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let all = v(&["630.00", "621.47", "610.10"]);
        assert_eq!(spare(&all, "630.00", "621.47"), ["610.10"]);
        assert_eq!(spare(&all[1..], "621.47", "621.47"), v(&[]), "put on again: the older one is still the way back");
        assert_eq!(spare(&all, "630.00", "600.00"), ["621.47", "610.10"], "neither is what was in use before");
        assert!(place("../x").is_none() && place("").is_none());
        let d = temp("kept");
        for f in ["nvidia-99.10.exe", "nvidia-621.47.exe", "nvidia-621.47.exe.part", "x.exe", "nvidia-..exe"] {
            std::fs::write(d.join(f), "12345").unwrap();
        }
        let l = versions_in(&d);
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(l, [("621.47".to_string(), 5), ("99.10".to_string(), 5)]);
    }
    /// The drivers of this PC, only read.
    #[test]
    fn this_pc() {
        let t = std::time::Instant::now();
        let mut l = packs();
        let first = t.elapsed();
        check(&mut l);
        println!("{first:?} {:?} {} MB", t.elapsed(), l.iter().map(|p| p.size).sum::<u64>() >> 20);
        for p in &l {
            println!("{} {} {} {} {} {} MB {:?}", p.inf, p.provider, p.class, p.version, p.date, p.size >> 20, p.microsoft);
        }
        assert!(l.iter().all(|p| p.microsoft.is_some() && !p.provider.is_empty() && !p.version.is_empty()));
    }
    /// Out to a folder and back in.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_backup_and_restore() {
        sys::only_in_vm();
        let d = temp("vm-backup");
        let l = packs();
        println!("{l:#?}");
        let (to, bad) = export(&l, &d, &AtomicBool::new(false), copy_out, |_| {}).unwrap();
        let back = inside(&to);
        assert_eq!((bad.len(), back.len()), (0, l.len()));
        println!("{:#?}", restore(&back, &AtomicBool::new(false), |_| {}));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
