//! Preferences of the native edition: one small JSON file, replaced atomically.
use crate::i18n::Lang;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub language: String,
    pub nav_closed: Vec<String>,
    pub nav_collapsed: bool,
    /// Closing the window keeps DarkHub in the notification area.
    pub close_to_tray: bool,
    /// Where the window was: left, top, right, bottom, in pixels.
    pub window: Option<[i32; 4]>,
    pub maximized: bool,
    /// The Electron edition started with Windows as administrator and this one does not yet: say it on the home page.
    pub admin_tip: bool,
    /// Time of the last crash the user was told about, in seconds.
    pub crash_seen: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self { language: if Lang::of_windows() == Lang::Pt { "pt-BR" } else { "en-US" }.into(), nav_closed: vec![], nav_collapsed: false, close_to_tray: false, window: None, maximized: false, admin_tip: false, crash_seen: 0 }
    }
}

pub fn data_dir() -> PathBuf {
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

/// Reads `<name>.json` of the data folder. Missing: the default. Broken: kept aside as `.broken` so nothing is lost, then the default.
pub fn load<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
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
    serde_json::from_slice(&b).unwrap_or_else(|_| {
        let _ = std::fs::rename(&f, f.with_extension("broken"));
        T::default()
    })
}

/// Replaces `<name>.json` in one step.
pub fn save<T: Serialize>(name: &str, value: &T) -> std::io::Result<()> {
    let f = data_dir().join(format!("{name}.json"));
    if UNREAD.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&f) {
        return Err(std::io::Error::other(format!("{} could not be read, so it was not replaced", f.display())));
    }
    write_atomic(&f, &serde_json::to_vec_pretty(value)?)
}

pub fn write_atomic(file: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = file.with_added_extension("tmp");
    let mut o = std::fs::File::create(&tmp)?;
    std::io::Write::write_all(&mut o, bytes)?;
    o.sync_all()?; // a power cut after the rename must not leave an empty file
    drop(o);
    std::fs::rename(tmp, file)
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
}
