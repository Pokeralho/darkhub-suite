//! The games of the library, read from its file and never written: the page of games is the one that changes it.
use dh_core::settings;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Game {
    pub name: String,
    pub exe: String,
    /// Where the store put it: the program that really runs may be another one below. Empty: only `exe`.
    pub dir: String,
    /// Has an anti-cheat: nothing touches its process. `None`: not looked at yet.
    #[serde(skip)]
    pub guarded: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Entry {
    name: String,
    exe_path: String,
    install_dir: String,
    last_played_at: i64,
    hidden: bool,
    shop: Shop,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Shop {
    last: i64,
    gone: bool,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Library {
    games: Vec<Entry>,
}

/// The last one played first.
fn parse(b: &[u8]) -> Vec<Game> {
    let mut l = serde_json::from_slice::<Library>(settings::no_bom(b)).unwrap_or_default().games;
    l.retain(|g| !g.hidden && !g.shop.gone && refused(&g.exe_path).is_none());
    l.sort_by_key(|g| std::cmp::Reverse(g.last_played_at.max(g.shop.last)));
    let mut seen = std::collections::HashSet::new();
    l.into_iter().filter(|g| seen.insert(g.exe_path.to_lowercase())).map(|g| Game { name: g.name, exe: g.exe_path.replace('/', "\\"), dir: g.install_dir.replace('/', "\\"), guarded: None }).collect()
}
/// Not from `show`: it reads the disk.
pub fn library() -> Vec<Game> {
    settings::read(&settings::data_dir().join("library.json")).ok().flatten().map(|b| parse(&b)).unwrap_or_default()
}
pub fn guarded(exe: &str) -> bool {
    Path::new(exe).parent().is_none_or(dh_optimizer::anticheat::near)
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum No {
    /// Not the full path of a program.
    NotAProgram,
    /// Part of Windows, or with the name of one: the priority kept by Windows goes by the name alone.
    Windows,
}
/// Names that Windows starts by itself, wherever they are.
const OF_WINDOWS: [&str; 40] = [
    "applicationframehost", "audiodg", "cmd", "conhost", "consent", "csrss", "ctfmon", "dllhost", "dwm", "explorer", "fontdrvhost", "lsaiso", "lsass", "logonui", "mmc", "msiexec", "powershell", "regedit", "registry", "rundll32", "runtimebroker",
    "searchhost", "searchindexer", "services", "shellexperiencehost", "sihost", "smartscreen", "smss", "spoolsv", "startmenuexperiencehost", "svchost", "system", "taskhostw", "taskmgr", "textinputhost", "userinit", "wininit", "winlogon", "wmiprvse", "wudfhost",
];
pub fn refused(exe: &str) -> Option<No> {
    let p = Path::new(exe);
    let name = file_name(exe).to_lowercase();
    let odd = |c: char| c.is_control() || "<>:\"|?*/".contains(c);
    if !p.is_absolute() || !name.ends_with(".exe") || name.len() < 5 || name.contains(odd) || p.components().any(|c| c.as_os_str() == "..") {
        return Some(No::NotAProgram);
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase() + "\\";
    let own = name.starts_with("darkhub");
    (own || OF_WINDOWS.contains(&name.trim_end_matches(".exe")) || exe.to_lowercase().replace('/', "\\").starts_with(&root)).then_some(No::Windows)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_library_of_the_other_page() {
        let b = br#"{"games":[
            {"name":"Old","exePath":"D:\\G\\old.exe","lastPlayedAt":5},
            {"name":"New","exePath":"D:/G/New/bin/new.exe","installDir":"D:/G/New","shop":{"last":9,"seconds":1}},
            {"name":"Twice","exePath":"d:\\g\\OLD.exe"},
            {"name":"Gone","exePath":"D:\\G\\gone.exe","shop":{"gone":true}},
            {"name":"Hidden","exePath":"D:\\G\\h.exe","hidden":true},
            {"name":"By the store","exePath":""}],"imported":true}"#;
        let l = parse(b);
        assert_eq!(l.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["New", "Old"]);
        assert_eq!((l[0].exe.as_str(), l[0].dir.as_str()), (r"D:\G\New\bin\new.exe", r"D:\G\New"));
        assert!(parse(b"").is_empty() && parse(b"[1]").is_empty());
    }
    #[test]
    fn parts_of_windows_are_refused() {
        for p in [r"C:\Windows\System32\notepad.exe", r"D:\x\svchost.exe", r"D:\x\Explorer.EXE", r"D:\x\DarkHub.exe"] {
            assert_eq!(refused(p), Some(No::Windows), "{p}");
        }
        for p in ["game.exe", r"D:\x\game.dll", r"D:\x\..\game.exe", r"D:\x\.exe", ""] {
            assert_eq!(refused(p), Some(No::NotAProgram), "{p}");
        }
        assert_eq!(refused(r"D:\Jogos\Ação\jogo.exe"), None);
    }
}
