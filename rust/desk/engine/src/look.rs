//! The settings of Windows that a theme suggests: dark mode, accent colour, pointers and sounds. Each one is written where
//! Windows itself writes it, only when the person turned it on, and after what was there is kept on the disk.
use crate::{Fail, Home, R, Theme};
use desk_model::colour::{abgr, argb};
use desk_model::files::{self, Look};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;
use winreg::enums::*;
use winreg::{RegKey, RegValue};

/// What is owed to Windows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Debt {
    pub picture: Option<crate::picture::Before>,
    /// The last one that was given back: Windows takes its time to put it there.
    pub last: Option<crate::picture::Before>,
    pub look: BTreeMap<String, Vec<Was>>,
    /// Windows of other programs have our colours.
    pub frames: bool,
}
impl Debt {
    pub fn file(home: &Home) -> PathBuf {
        home.dir().join("undo.json")
    }
    pub fn load(home: &Home) -> Self {
        files::load(&Self::file(home)).unwrap_or_default()
    }
    pub fn save(&self, home: &Home) -> R<()> {
        Ok(files::save(&Self::file(home), self)?)
    }
}
/// One value as it was, and what was written over it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Was {
    key: String,
    name: String,
    /// `None`: it was not there.
    old: Option<(u32, Vec<u8>)>,
    new: (u32, Vec<u8>),
}

const PERSONAL: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const DWM: &str = r"Software\Microsoft\Windows\DWM";
const ACCENT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
const DESKTOP: &str = r"Control Panel\Desktop";
const CURSORS: &str = r"Control Panel\Cursors";
/// The name Windows has for each pointer, and the file of the theme.
const POINTERS: [(&str, &str); 13] = [
    ("Arrow", "arrow"), ("Help", "help"), ("AppStarting", "starting"), ("Wait", "wait"), ("Crosshair", "cross"), ("IBeam", "text"), ("No", "no"),
    ("SizeNS", "size-ns"), ("SizeWE", "size-we"), ("SizeNWSE", "size-nwse"), ("SizeNESW", "size-nesw"), ("SizeAll", "move"), ("Hand", "hand"),
];
const EVENTS: [(&str, &str); 8] = [
    (".Default", "beep"), ("SystemAsterisk", "notice"), ("Notification.Default", "notice"), ("SystemExclamation", "warn"), ("SystemHand", "error"), ("SystemQuestion", "ask"), ("DeviceConnect", "plug"), ("DeviceDisconnect", "unplug"),
];

type New = (String, &'static str, (u32, Vec<u8>));
fn number(n: u32) -> (u32, Vec<u8>) {
    (REG_DWORD as u32, n.to_le_bytes().into())
}
fn text(s: &str) -> (u32, Vec<u8>) {
    (REG_SZ as u32, s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())
}

/// The registry of the person, or a corner of it that a test made.
pub struct Root(pub String);
impl Root {
    pub fn get(&self, key: &str, name: &str) -> Option<(u32, Vec<u8>)> {
        let v = RegKey::predef(HKEY_CURRENT_USER).open_subkey(format!("{}{key}", self.0)).ok()?.get_raw_value(name).ok()?;
        Some((v.vtype as u32, v.bytes.to_vec()))
    }
    pub fn names(&self, key: &str) -> Vec<String> {
        let k = RegKey::predef(HKEY_CURRENT_USER).open_subkey(format!("{}{key}", self.0));
        k.map(|k| k.enum_values().flatten().map(|v| v.0).collect()).unwrap_or_default()
    }
    pub fn set(&self, key: &str, name: &str, v: Option<&(u32, Vec<u8>)>) -> R<()> {
        let (k, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(format!("{}{key}", self.0))?;
        match v {
            Some((kind, b)) => k.set_raw_value(name, &RegValue { vtype: kind_of(*kind), bytes: b.as_slice().into() })?,
            None => match k.delete_value(name) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            },
        }
        Ok(())
    }
}
fn kind_of(n: u32) -> RegType {
    [REG_NONE, REG_SZ, REG_EXPAND_SZ, REG_BINARY, REG_DWORD, REG_DWORD_BIG_ENDIAN, REG_LINK, REG_MULTI_SZ, REG_RESOURCE_LIST, REG_FULL_RESOURCE_DESCRIPTOR, REG_RESOURCE_REQUIREMENTS_LIST, REG_QWORD].into_iter().find(|k| k.clone() as u32 == n).unwrap_or(REG_BINARY)
}

/// What the theme writes for one of the four. The first value says whether it is still ours.
fn wanted(what: &str, t: &Theme, copies: &Path) -> R<Vec<New>> {
    let v = |key: &str, name, val| (key.to_string(), name, val);
    let look = &t.t.windows_look;
    // from a folder that stays when DarkHub is updated
    let bring = |folder: &str, file: String| -> R<String> {
        let to = copies.join(&t.t.id).join(&file);
        std::fs::create_dir_all(to.parent().ok_or("no folder")?)?;
        std::fs::copy(t.dir.join(folder).join(&file), &to).map_err(|e| Fail(format!("{file}: {e}")))?;
        Ok(to.to_string_lossy().into_owned())
    };
    Ok(match what {
        "dark" if !look.mode.is_empty() => {
            let light = number(u32::from(look.mode == "light"));
            vec![v(PERSONAL, "AppsUseLightTheme", light.clone()), v(PERSONAL, "SystemUsesLightTheme", light)]
        }
        "accent" => match t.t.colour(&look.accent) {
            Some(c) => {
                let (rgb, all) = (c.srgb(), c.accent());
                let nth = |n: usize| [all[n * 4], all[n * 4 + 1], all[n * 4 + 2]];
                vec![
                    v(DWM, "AccentColor", number(abgr(rgb))), v(DWM, "ColorizationColor", number(argb(rgb, 0xC4))), v(DWM, "ColorizationAfterglow", number(argb(rgb, 0xC4))),
                    v(ACCENT, "AccentPalette", (REG_BINARY as u32, all.into())), v(ACCENT, "AccentColorMenu", number(abgr(rgb))), v(ACCENT, "StartColorMenu", number(abgr(nth(4)))),
                    // or Windows would take the colour from the picture again
                    v(DESKTOP, "AutoColorization", number(0)),
                ]
            }
            None => vec![],
        },
        "cursors" if !look.cursors.is_empty() => {
            let mut all = vec![v(CURSORS, "", text("DarkHub"))];
            for (name, file) in POINTERS {
                all.push(v(CURSORS, name, text(&bring(&look.cursors, format!("{file}.cur"))?)));
            }
            all
        }
        "sounds" if !look.sounds.is_empty() => EVENTS.iter().map(|(name, file)| Ok(v(&format!(r"AppEvents\Schemes\Apps\.Default\{name}\.Current"), "", text(&bring(&look.sounds, format!("{file}.wav"))?)))).collect::<R<_>>()?,
        _ => vec![],
    })
}

/// Turns on and off what the person chose. What was there is on the disk before anything is written.
pub fn sync(home: &Home, root: &Root, t: &Theme, look: &Look) -> R<()> {
    let mut debt = Debt::load(home);
    let mut told = vec![];
    for (what, on) in [("dark", look.dark), ("accent", look.accent), ("cursors", look.cursors), ("sounds", look.sounds)] {
        let new = if on { wanted(what, t, &home.dir().join("look"))? } else { vec![] };
        let was = debt.look.get(what);
        if was.map_or(new.is_empty(), |w| w.len() == new.len() && w.iter().zip(&new).all(|(w, n)| (&w.key, w.name.as_str(), &w.new) == (&n.0, n.1, &n.2))) {
            continue; // as it was asked; if the person changed it in Windows since, it is theirs
        }
        back_one(&mut debt, root, what)?;
        if !new.is_empty() {
            debt.look.insert(what.into(), new.iter().map(|(key, name, new)| Was { old: root.get(key, name), key: key.clone(), name: (*name).into(), new: new.clone() }).collect());
        }
        debt.save(home)?;
        for (key, name, v) in &new {
            root.set(key, name, Some(v))?;
        }
        told.push(what);
    }
    if root.0.is_empty() {
        tell(&told);
    }
    Ok(())
}
/// Leaves alone what the person changed in Windows after us.
fn back_one(debt: &mut Debt, root: &Root, what: &str) -> R<()> {
    let Some(all) = debt.look.get(what) else { return Ok(()) };
    if all.first().is_some_and(|w| root.get(&w.key, &w.name).as_ref() == Some(&w.new)) {
        for w in all {
            root.set(&w.key, &w.name, w.old.as_ref())?;
        }
    }
    debt.look.remove(what);
    Ok(())
}
pub fn back(home: &Home, root: &Root) -> R<()> {
    let mut debt = Debt::load(home);
    let all: Vec<String> = debt.look.keys().cloned().collect();
    for what in &all {
        back_one(&mut debt, root, what)?;
        debt.save(home)?;
    }
    if root.0.is_empty() {
        tell(&all.iter().map(String::as_str).collect::<Vec<_>>());
    }
    Ok(())
}
/// Windows reads most of this only when somebody says that it changed.
fn tell(what: &[&str]) {
    unsafe {
        if what.contains(&"cursors") {
            let _ = SystemParametersInfoW(SPI_SETCURSORS, 0, None, SPIF_SENDCHANGE);
        }
        if what.contains(&"dark") || what.contains(&"accent") {
            for words in [w!("ImmersiveColorSet"), w!("WindowsThemeElement")] {
                let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(words.as_ptr() as isize), SMTO_ABORTIFHUNG, 300, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "writes the registry: only in the VM"]
    fn vm_what_is_written_comes_back_and_what_the_person_changed_stays() {
        crate::win::only_in_vm();
        let id = std::process::id();
        let d = std::env::temp_dir().join(format!("desk-look-{id}"));
        let home = Home { data: d.clone() };
        let base = format!(r"Software\DarkHubNativeTest{id}look");
        let root = Root(format!(r"{base}\"));
        let t = home.theme("pokeralho.eclipse").unwrap();
        root.set(PERSONAL, "AppsUseLightTheme", Some(&number(1))).unwrap();
        root.set(CURSORS, "", Some(&text("Windows Default"))).unwrap();
        root.set(CURSORS, "Arrow", Some(&(REG_EXPAND_SZ as u32, text(r"%SystemRoot%\cursors\aero_arrow.cur").1))).unwrap();
        let old = root.get(CURSORS, "Arrow");
        let all = Look { dark: true, accent: true, cursors: true, sounds: true };
        sync(&home, &root, &t, &all).unwrap();
        assert_eq!(root.get(PERSONAL, "AppsUseLightTheme"), Some(number(0)));
        assert_eq!(root.get(DWM, "AccentColor"), Some(number(abgr(t.t.colour("corona").unwrap().srgb()))));
        let arrow = String::from_utf16_lossy(&root.get(CURSORS, "Arrow").unwrap().1.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>());
        assert!(Path::new(arrow.trim_end_matches('\0')).is_file(), "{arrow}");
        // again changes nothing, and does not take ours for the one before
        let debt = Debt::load(&home);
        sync(&home, &root, &t, &all).unwrap();
        assert_eq!(debt, Debt::load(&home));
        // the person picks another accent in Windows
        root.set(DWM, "AccentColor", Some(&number(7))).unwrap();
        sync(&home, &root, &t, &Look { sounds: false, ..all }).unwrap();
        assert_eq!(root.get(r"AppEvents\Schemes\Apps\.Default\SystemHand\.Current", ""), None);
        back(&home, &root).unwrap();
        assert_eq!((root.get(PERSONAL, "AppsUseLightTheme"), root.get(PERSONAL, "SystemUsesLightTheme")), (Some(number(1)), None));
        assert_eq!((root.get(CURSORS, "Arrow"), root.get(CURSORS, "Hand"), root.get(DWM, "AccentColor")), (old, None, Some(number(7))));
        assert_eq!(Debt::load(&home), Debt::default());
        RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(base).unwrap();
        std::fs::remove_dir_all(d).unwrap();
    }
}
