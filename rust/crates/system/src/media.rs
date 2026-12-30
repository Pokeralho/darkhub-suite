//! The DarkOS release on its site, and writing its ISO to a USB drive.
use dh_core::{proc, sys, web};
use regex::Regex;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub const PAGE: &str = "https://darkos.darkhub.ink/releases/";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub iso: String,
    pub url: String,
    pub sha256: String,
    pub version: String,
    pub build: String,
    pub date: String,
}

fn parse(page: &str) -> Option<Release> {
    let one = |re: &str| Regex::new(re).expect("fixed").captures(page).map(|c| c[1].to_string());
    let iso = one(r#"href="(?:https://darkos\.darkhub\.ink)?(?:\.\./|/)?files/(DarkOS_[A-Za-z0-9_.-]+\.iso)""#)?;
    let build = Regex::new(r"_(\d{5}\.\d+)_").expect("fixed").captures(&iso).map(|c| c[1].to_string()).unwrap_or_default();
    Some(Release {
        url: format!("https://darkos.darkhub.ink/files/{iso}"),
        version: one(r"DarkOS\s+\S+\s+v(\d+(?:\.\d+)*)").unwrap_or_default(),
        date: one(r"v\d+(?:\.\d+)*\s+(\d{1,2}\s+\S+\s+\d{4})").unwrap_or_default(),
        sha256: String::new(),
        build,
        iso,
    })
}

fn hash(text: &str) -> Option<String> {
    text.split_whitespace().next().filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).map(str::to_lowercase)
}

/// The newest release. Without its published SHA-256 there is no release: nothing could be checked.
pub fn latest() -> Result<Release, String> {
    let r = parse(&web::get_text(PAGE)?).ok_or("no ISO on the page")?;
    let sha256 = hash(&web::get_text(&format!("{}.sha256", r.url))?).ok_or("no SHA-256")?;
    Ok(Release { sha256, ..r })
}

/// Is `new` a later build than `old`? ("26300.9550")
pub fn newer(new: &str, old: &str) -> bool {
    let n = |s: &str| s.split('.').map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    !new.is_empty() && !old.is_empty() && n(new) > n(old)
}

/// This Windows: "26300.9550".
pub fn build() -> Option<String> {
    let k = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").ok()?;
    Some(format!("{}.{}", k.get_value::<String, _>("CurrentBuildNumber").ok()?, k.get_value::<u32, _>("UBR").ok()?))
}

pub fn downloads() -> PathBuf {
    crate::realtime::downloads().map_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Downloads"), PathBuf::from)
}

/// DarkOS ISOs in Downloads, newest first.
pub fn isos() -> Vec<PathBuf> {
    let mut l: Vec<_> = std::fs::read_dir(downloads()).into_iter().flatten().flatten().filter(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n.starts_with("darkos") && n.ends_with(".iso")
    }).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    l.sort();
    l.into_iter().rev().map(|x| x.1).collect()
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Drive {
    pub number: u32,
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub letters: String,
}

enum Said {
    Disk(Drive),
    Step(String),
    Progress(f32),
    Ok(String),
    Error(String),
}

fn said(l: &str) -> Option<Said> {
    let mut p = l.trim_end().strip_prefix("DKUSB|")?.splitn(2, '|');
    let (kind, rest) = (p.next()?, p.next().unwrap_or(""));
    // JSON can have a bar in the name of the drive; the other lines are "a|b"
    let (a, b) = rest.split_once('|').unwrap_or((rest, ""));
    Some(match kind {
        "disk" => Said::Disk(serde_json::from_str(rest.trim_end_matches('|')).ok()?),
        "step" => Said::Step(a.into()),
        "progress" => Said::Progress(a.parse::<f32>().ok()?.clamp(0.0, 100.0) / 100.0),
        "ok" => Said::Ok(a.into()),
        "error" => Said::Error(if b.is_empty() { a.into() } else { format!("{a}|{b}") }),
        _ => return None,
    })
}

fn run(args: &[&str], minutes: u64, mut each: impl FnMut(Said)) -> Result<(), String> {
    let script = sys::bundled("electron/services/darkos/usb-media.ps1").ok_or("usb-media.ps1")?;
    let mut c = proc::powershell();
    c.arg("-File").arg(script).args(args);
    let mut told = false;
    let r = proc::run(c, None, Duration::from_secs(minutes * 60), &AtomicBool::new(false), |l| said(&l).into_iter().for_each(|s| {
        told |= matches!(s, Said::Error(_));
        each(s);
    }));
    ended(r, told)
}
/// `told`: the script itself said what went wrong, and who called has it.
fn ended(r: Result<proc::Ran, proc::Stop>, told: bool) -> Result<(), String> {
    match r {
        Ok(r) if r.code == Some(0) || told => Ok(()),
        Ok(r) => Err(r.stderr.lines().map(str::trim).find(|l| !l.is_empty()).map_or_else(|| format!("exit {}", r.code.unwrap_or(-1)), |l| l.chars().take(300).collect())),
        Err(proc::Stop::Silent(e) | proc::Stop::NotStarted(e)) => Err(e),
        Err(proc::Stop::Cancelled) => Err("cancelled".into()),
    }
}

pub fn drives() -> Result<Vec<Drive>, String> {
    let mut l = vec![];
    run(&["-Action", "list"], 2, |s| if let Said::Disk(d) = s { l.push(d) })?;
    l.retain(|d| d.size >= 7_500_000_000);
    Ok(l)
}

/// Is this file on that drive? Erasing it would take the file away before it was read.
pub fn holds(d: &Drive, file: &Path) -> bool {
    let real = std::fs::canonicalize(file).unwrap_or_else(|_| file.into());
    let s = real.to_string_lossy().trim_start_matches(r"\\?\").to_uppercase();
    let mut c = s.chars();
    matches!((c.next(), c.next()), (Some(l), Some(':')) if d.letters.to_uppercase().split(|x: char| !x.is_ascii_alphabetic()).any(|x| x == l.to_string()))
}

/// Erases the drive and writes the ISO. The script checks again that it is the same USB drive before touching it.
pub fn write(d: &Drive, iso: &Path, mut step: impl FnMut(&str, Option<f32>)) -> Result<String, String> {
    if !sys::elevated() {
        return Err("admin".into());
    }
    let _busy = dh_core::proc::Busy::long("a gravação do pendrive do DarkOS", "the writing of the DarkOS USB drive");
    let (mut done, mut err) = (None, None);
    if holds(d, iso) {
        return Err("iso-inside".into());
    }
    // between the choice and the click it may have been changed for another one with the same number and size
    if !drives()?.contains(d) {
        return Err("changed".into());
    }
    let iso = iso.to_str().ok_or("iso-missing")?;
    run(&["-Action", "write", "-DiskNumber", &d.number.to_string(), "-ExpectedSize", &d.size.to_string(), "-IsoPath", iso], 60, |s| match s {
        Said::Step(s) => step(&s, None),
        Said::Progress(f) => step("", Some(f)),
        Said::Ok(x) => done = Some(x),
        Said::Error(e) => err = Some(e),
        Said::Disk(_) => {}
    })?;
    match (done, err) {
        (_, Some(e)) => Err(e),
        (Some(d), None) => Ok(d),
        _ => Err("failed".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The script's own words are not told twice, and without them the reason is the first line of the error.
    #[test]
    fn a_failure_gives_its_reason() {
        let ran = |code, err: &str| Ok(proc::Ran { code: Some(code), stderr: err.into() });
        assert_eq!((ended(ran(0, "x"), false), ended(ran(1, "x"), true)), (Ok(()), Ok(())));
        assert_eq!(ended(ran(1, "\n  no space\nat line 1"), false), Err("no space".into()));
        assert_eq!((ended(ran(3, ""), false), ended(Err(proc::Stop::Cancelled), false)), (Err("exit 3".into()), Err("cancelled".into())));
    }
    #[test]
    fn release_page() {
        let r = parse(r#"<h2>DarkOS Eclipse v1.2 12 dez 2026</h2><a href="../files/DarkOS_26300.9550_x64.iso">x</a>"#).unwrap();
        assert_eq!((r.build.as_str(), r.version.as_str(), r.date.as_str()), ("26300.9550", "1.2", "12 dez 2026"));
        assert!(parse(r#"<a href="https://evil.net/files/DarkOS_1.iso">"#).is_none());
        assert!(newer("26300.9600", "26300.955") && !newer("26300.9550", "26300.9550") && newer("26400.1", "26300.9999") && !newer("", "1"));
        assert!(hash("abc x.iso").is_none() && hash(&format!("{}  x.iso", "A".repeat(64))).is_some());
    }
    #[test]
    fn an_iso_on_the_drive_to_erase_is_seen() {
        let d = |l: &str| Drive { number: 1, name: "x".into(), size: 8_000_000_000, letters: l.into() };
        let iso = Path::new(r"q:\Isos\DarkOS.iso");
        assert!(holds(&d("Q"), iso) && holds(&d("E,Q"), iso) && holds(&d("E: Q:"), iso));
        assert!(!holds(&d("E,F"), iso) && !holds(&d(""), iso) && !holds(&d("Q"), Path::new(r"\\server\q\DarkOS.iso")));
        // a file of this PC, by its real place
        let f = std::env::temp_dir();
        assert!(holds(&d(&f.to_string_lossy()[..1]), &f));
    }
    #[test]
    fn usb_lines() {
        assert!(matches!(said(r#"DKUSB|disk|{"number":2,"name":"A|B","size":8000000000,"bus":"USB","style":"MBR","letters":"E"}|"#), Some(Said::Disk(d)) if d.number == 2 && d.name == "A|B"));
        assert!(matches!(said("DKUSB|progress|42|x.wim\r"), Some(Said::Progress(f)) if f == 0.42));
        assert!(matches!(said("DKUSB|error|failed|diskpart: x"), Some(Said::Error(e)) if e == "failed|diskpart: x"));
        assert!(said("noise").is_none());
    }
    #[test]
    fn listing_drives_works() {
        drives().unwrap();
    }
}
