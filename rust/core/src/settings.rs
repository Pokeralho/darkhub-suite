//! Preferences of the native edition: one small JSON file, replaced atomically.
use crate::i18n::Lang;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub language: String,
    /// Tools opened lately, newest first, one entry for each time: what is used the most comes out of it.
    pub opened: Vec<String>,
    /// Tools the user keeps at hand, in their order.
    pub pins: Vec<String>,
    pub nav_collapsed: bool,
    /// Closing the window keeps DarkHub in the notification area. Up to 1.2.1 it was `close_to_tray`, off by itself and written so in
    /// every file, which says nothing about what the person wants: hence the other name.
    pub stay_in_tray: bool,
    /// The person was told, the first time, where DarkHub went.
    pub tray_told: bool,
    /// Where the window was: left, top, right, bottom, in pixels.
    pub window: Option<[i32; 4]>,
    pub maximized: bool,
    /// The first opening was seen.
    pub welcomed: bool,
    /// Time of the last crash the user was told about, in seconds.
    pub crash_seen: u64,
    /// What was chosen in the installer and still has to be passed on to its page (`choices`). It waits for `welcomed`.
    pub pending: std::collections::BTreeMap<String, bool>,
    /// The person already answered about the desktop: in the installer, in the invitation, or by turning it on.
    pub invited: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { language: if Lang::of_windows() == Lang::Pt { "pt-BR" } else { "en-US" }.into(), opened: vec![], pins: vec![], nav_collapsed: false, welcomed: false, stay_in_tray: true, tray_told: false, window: None, maximized: false, crash_seen: 0, pending: Default::default(), invited: false }
    }
}

/// A test leaves the files of the person alone, in any profile: cargo runs it from `out` (`deps` in older ones), as `name-<16 digits>`.
/// The ones for the VM work on a whole DarkHub. A copy of a test with another name once wrote over the choices of a person: while
/// developing, only the programs themselves get the real folder.
static TEST: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| {
    let exe = std::env::current_exe().ok()?;
    let test = ["deps", "out"].iter().any(|d| exe.parent().is_some_and(|p| p.ends_with(d))) && of_cargo(&exe);
    if !(test || cfg!(debug_assertions) && !ours(&exe)) || std::path::Path::new(r"C:\dh\vm-ok").exists() {
        return None;
    }
    let dir = std::env::temp_dir().join("DarkHub-tests").join(exe.file_stem()?);
    let _ = std::fs::remove_dir_all(&dir); // of the last time
    Some(dir)
});

/// One of the programs, and not a test of one of them.
fn ours(exe: &std::path::Path) -> bool {
    let name = exe.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    ["darkhub", "darkhubdesk", "darkhubfiles", "darkhub-setup", "darkos-setup"].contains(&&*name)
}

fn of_cargo(exe: &std::path::Path) -> bool {
    exe.file_stem().and_then(|s| s.to_str()?.rsplit_once('-')).is_some_and(|(_, x)| x.len() == 16 && x.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A test of any part of DarkHub, on the PC of a person.
pub fn testing() -> bool {
    TEST.is_some()
}
pub fn data_dir() -> PathBuf {
    if let Some(d) = &*TEST {
        return d.clone();
    }
    std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join("DarkHub Native")
}

/// Files that are there but could not be read: saving would replace what they hold (undo records, for one).
static UNREAD: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(vec![]);

/// `None` when there is no file. An antivirus or a backup program may hold it for a moment.
pub fn read(f: &std::path::Path) -> std::io::Result<Option<Vec<u8>>> {
    for n in 0.. {
        match std::fs::read(f) {
            Ok(b) => return Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) if n == 10 => return Err(e),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
    unreachable!()
}

/// Without the three bytes that some editors put first in a text file.
pub fn no_bom(b: &[u8]) -> &[u8] {
    b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b)
}

/// Reads `<name>.json` of the data folder. Missing: the default. Broken: kept aside as `.broken` so nothing is lost, and what
/// of it still makes sense stays.
pub fn load<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    // a change on its way to the disk is newer than the file
    if let Some(v) = later(name).and_then(|b| serde_json::from_slice(&b).ok()) {
        return v;
    }
    let f = data_dir().join(format!("{name}.json"));
    let b = read(&f);
    let mut unread = UNREAD.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    unread.retain(|x| *x != f);
    let b = match b {
        Ok(Some(b)) => b,
        Ok(None) => return T::default(),
        Err(_) => {
            unread.push(f);
            return T::default();
        }
    };
    serde_json::from_slice(no_bom(&b)).unwrap_or_else(|_| {
        let good = mend(no_bom(&b));
        if std::fs::rename(&f, f.with_extension("broken")).is_err() {
            unread.push(f); // it could not go aside, and saving would replace it
        } else if let Some((_, v)) = &good && let Ok(b) = serde_json::to_vec_pretty(v) {
            let _ = write_atomic(&f, &b);
        }
        good.map(|g| g.0).unwrap_or_default()
    })
}
/// The entries that can be read, when only some cannot: a newer DarkHub was here and the person went back to this one.
fn mend<T: serde::de::DeserializeOwned>(b: &[u8]) -> Option<(T, serde_json::Value)> {
    use serde_json::{Map, Value};
    let mut v: Value = serde_json::from_slice(b).ok()?;
    let good = |v: Value| serde_json::from_value::<T>(v).is_ok();
    let left = match &mut v {
        Value::Object(m) => {
            m.retain(|k, x| good(Map::from_iter([(k.clone(), x.clone())]).into()));
            m.len()
        }
        Value::Array(l) => {
            l.retain(|x| good(vec![x.clone()].into()));
            l.len()
        }
        _ => 0,
    };
    (left > 0).then(|| Some((serde_json::from_value(v.clone()).ok()?, v)))?
}

/// The language of the app, for what has no window at hand. Not through `load`: the app keeps the settings that it read when
/// it opened, and if that reading failed, one that works now would let it save the defaults over the person's.
pub fn lang() -> Lang {
    later("settings").or_else(|| read(&data_dir().join("settings.json")).ok().flatten()).and_then(|b| serde_json::from_slice::<Settings>(no_bom(&b)).ok()).unwrap_or_default().lang()
}

/// Saved and not on the disk yet.
static LATER: std::sync::Mutex<std::collections::BTreeMap<String, Vec<u8>>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
fn later(name: &str) -> Option<Vec<u8>> {
    LATER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(name).cloned()
}
/// One writer at a time, so that the last value is the one that stays.
static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Replaces `<name>.json` in one step. It waits for the disk: from the window's thread use `save_later`.
pub fn save<T: Serialize>(name: &str, value: &T) -> std::io::Result<()> {
    let b = serde_json::to_vec_pretty(value)?;
    let _one = WRITER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    LATER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(name.into(), b.clone());
    write(name, &b)
}
/// Until it is on the disk, who reads finds it in `LATER`.
fn write(name: &str, b: &[u8]) -> std::io::Result<()> {
    let r = put(name, b);
    let mut l = LATER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if l.get(name).is_some_and(|x| x == b) {
        l.remove(name); // another change may have come meanwhile
    }
    r
}

/// The same on another thread. For what is not worth an error: a preference that was not saved applies until the app closes.
pub fn save_later<T: Serialize>(name: &str, value: &T) {
    let Ok(b) = serde_json::to_vec_pretty(value) else { return };
    LATER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(name.into(), b);
    std::thread::spawn(flush);
}

/// Writes what `save_later` still has. The app calls it before it leaves.
pub fn flush() {
    let _one = WRITER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    loop {
        let next = LATER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).first_key_value().map(|(n, b)| (n.clone(), b.clone()));
        let Some((name, b)) = next else { return };
        let _ = write(&name, &b);
    }
}

fn put(name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let f = data_dir().join(format!("{name}.json"));
    if UNREAD.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&f) {
        return Err(std::io::Error::other(format!("{} could not be read, so it was not replaced", f.display())));
    }
    write_atomic(&f, bytes)
}

pub fn write_atomic(file: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    // DarkHub, its desktop and its explorer share files: two that write at once must not share this one
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let tmp = file.with_added_extension(format!("{}-{}.tmp", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let written = std::fs::File::create(&tmp).and_then(|mut o| {
        std::io::Write::write_all(&mut o, bytes)?;
        o.sync_all() // a power cut after the rename must not leave an empty file
    }).and_then(|()| {
        for _ in 0..10 {
            match std::fs::rename(&tmp, file) {
                // denied, or in use: an antivirus or a backup program may hold the old one for a moment
                Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => std::thread::sleep(std::time::Duration::from_millis(50)),
                r => return r,
            }
        }
        std::fs::rename(&tmp, file)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(tmp); // on a full disk what fitted would only take more room
    }
    written
}

/// The Electron edition's data, to import from. Read only, always.
pub fn electron_dir() -> PathBuf {
    std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from).join("darkhub-suite")
}

/// The Electron edition's setup is registered in Windows. Its data may be there without it.
pub fn electron_installed() -> bool {
    use winreg::enums::*;
    winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\3eea02c0-2d23-57c5-afc2-9067f1c4c03c", KEY_READ | KEY_WOW64_64KEY).is_ok()
}

impl Settings {
    pub fn lang(&self) -> Lang {
        if self.language.starts_with("pt") { Lang::Pt } else { Lang::En }
    }
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;
    #[test]
    fn the_x_keeps_darkhub_near_the_clock_also_after_an_update() {
        let old: super::Settings = serde_json::from_str(r#"{"language":"pt-BR","close_to_tray":false}"#).unwrap();
        assert!(old.stay_in_tray && !old.tray_told);
        assert!(!serde_json::from_str::<super::Settings>(r#"{"stay_in_tray":false}"#).unwrap().stay_in_tray);
    }
    #[test]
    fn a_file_in_use_is_not_an_empty_one() {
        let f = std::env::temp_dir().join(format!("dh-settings-{}.json", std::process::id()));
        assert!(super::read(&f).unwrap().is_none());
        super::write_atomic(&f, b"1").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        assert!(super::read(&f).is_err());
        drop(held);
        assert_eq!(super::read(&f).unwrap().unwrap(), b"1");
        std::fs::remove_file(f).unwrap();
    }
    fn file(name: &str) -> std::path::PathBuf {
        std::fs::create_dir_all(super::data_dir()).unwrap();
        super::data_dir().join(format!("{name}.json"))
    }
    #[test]
    fn a_change_waits_for_who_reads_the_file() {
        let f = file("t-held");
        super::write_atomic(&f, b"1").unwrap();
        // an antivirus or a backup: others may read, not replace
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&f).unwrap();
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            drop(held);
        });
        super::write_atomic(&f, b"2").unwrap();
        t.join().unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"2");
    }
    #[test]
    fn two_that_write_at_once_do_not_mix() {
        let f = file("t-two");
        let all: Vec<_> = (0..4u8).map(|n| {
            let f = f.clone();
            std::thread::spawn(move || (0..40).for_each(|_| _ = super::write_atomic(&f, &vec![b'a' + n; 1000 * (n as usize + 1)])))
        }).collect();
        while !all.iter().all(|t| t.is_finished()) {
            if let Ok(b) = std::fs::read(&f) {
                assert!(b.len() == 1000 * (b[0] - b'a' + 1) as usize && b.iter().all(|c| *c == b[0]), "{} of {}", b.len(), b[0] as char);
            }
        }
        all.into_iter().for_each(|t| t.join().unwrap());
        let left = std::fs::read_dir(super::data_dir()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("t-two.json.")).count();
        assert_eq!(left, 0);
    }
    #[test]
    fn what_was_just_changed_is_what_is_read() {
        super::save("t-later", &0).unwrap();
        for n in 1..30 {
            super::save_later("t-later", &n);
            assert_eq!(super::load::<i32>("t-later"), n);
        }
        super::flush();
        assert_eq!(std::fs::read(file("t-later")).unwrap(), b"29");
    }
    #[test]
    fn a_damaged_file_that_cannot_go_aside_is_not_replaced() {
        let f = file("t-stuck");
        std::fs::write(&f, b"{\"language\": \"pt").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(3).open(&f).unwrap(); // read and write, not rename
        assert_eq!(super::load::<super::Settings>("t-stuck"), Default::default());
        drop(held);
        assert!(super::save("t-stuck", &super::Settings::default()).is_err());
        assert_eq!(std::fs::read(&f).unwrap(), b"{\"language\": \"pt");
        super::load::<super::Settings>("t-stuck");
        super::save("t-stuck", &super::Settings::default()).unwrap();
        assert!(f.with_extension("broken").is_file());
    }
    /// Of a newer DarkHub, after going back to this one.
    #[test]
    fn one_value_that_is_not_known_does_not_take_the_others() {
        let f = file("t-newer");
        std::fs::write(&f, r#"{"language":"en-US","pins":["ocr"],"window":{"screen":2},"new":[1]}"#).unwrap();
        for _ in 0..2 {
            let s = super::load::<super::Settings>("t-newer"); // the second time, without anybody saving
            assert_eq!((&*s.language, &*s.pins, s.window), ("en-US", &["ocr".to_string()][..], None));
        }
        assert!(std::fs::read_to_string(f.with_extension("broken")).unwrap().contains("screen"));
        std::fs::write(file("t-list"), "[1, \"two\", 3]").unwrap();
        assert_eq!(super::load::<Vec<i32>>("t-list"), [1, 3]);
    }
}

#[cfg(test)]
#[test]
fn tests_leave_the_files_of_the_person_alone() {
    assert!(data_dir().starts_with(std::env::temp_dir().join("DarkHub-tests")), "{:?}", data_dir());
    assert!([r"C:\out\DarkHub.exe", r"C:\out\DarkHub-Setup.exe"].iter().all(|e| !of_cargo(std::path::Path::new(e)) && ours(std::path::Path::new(e))));
    // a copy of a test, with the name that somebody gave it
    assert!([r"C:\tmp\t.exe", r"C:\tmp\dh_desk.exe", r"C:\tmp\DarkHub-0123456789abcdef.exe"].iter().all(|e| !ours(std::path::Path::new(e))));
}
