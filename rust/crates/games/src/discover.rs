//! Installed games of Steam, Epic, GOG and Xbox, read from the files and registry those launchers keep. Read-only.
use crate::fsx::{self, is_link};
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use winreg::RegKey;
use winreg::enums::*;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Found {
    pub name: String,
    pub store: &'static str,
    pub app_id: String,
    pub dir: PathBuf,
    pub exe: Option<PathBuf>,
}

/// `"key" "value"` pairs of a Valve text file, in order.
fn vdf(text: &str) -> Vec<(String, String)> {
    static R: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""((?:[^"\\]|\\.)*)"[ \t]+"((?:[^"\\]|\\.)*)""#).expect("fixed pattern"));
    let un = |s: &str| s.replace(r"\\", "\\").replace("\\\"", "\"");
    R.captures_iter(text).map(|c| (un(&c[1]).to_lowercase(), un(&c[2]))).collect()
}

pub fn steam_libraries() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = vec![];
    let mut add = |p: PathBuf| {
        if p.is_absolute() && p.join("steamapps").is_dir() && !v.iter().any(|x| fsx::key(x) == fsx::key(&p)) {
            v.push(p);
        }
    };
    let reg = |root, k: &str, n: &str| RegKey::predef(root).open_subkey(k).ok()?.get_value::<String, _>(n).ok();
    let main = [reg(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath"), reg(HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath"), Some(r"C:\Program Files (x86)\Steam".into())];
    for m in main.into_iter().flatten().map(|m| PathBuf::from(m.replace('/', "\\"))) {
        let f = std::fs::read_to_string(m.join(r"steamapps\libraryfolders.vdf")).unwrap_or_default();
        add(m);
        for (k, p) in vdf(&f) {
            if k == "path" {
                add(p.into());
            }
        }
    }
    v
}

/// Redistributables, SteamVR, Proton and the like: not games.
const NOT_GAMES: [&str; 8] = ["228980", "431960", "966610", "1391110", "1070560", "1628350", "1493710", "250820"];

pub fn steam_in(library: &Path) -> Vec<Found> {
    let apps = library.join("steamapps");
    let Ok(d) = std::fs::read_dir(&apps) else { return vec![] };
    d.flatten().filter_map(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        if !(n.starts_with("appmanifest_") && n.ends_with(".acf")) {
            return None;
        }
        let kv = vdf(&std::fs::read_to_string(e.path()).ok()?);
        let get = |k: &str| kv.iter().find(|x| x.0 == k).map(|x| x.1.clone()).unwrap_or_default();
        let (id, name, sub) = (get("appid"), get("name"), get("installdir"));
        if name.is_empty() || sub.is_empty() || sub.contains(['\\', '/', ':']) || sub.starts_with("..") || NOT_GAMES.contains(&id.as_str()) {
            return None;
        }
        let dir = apps.join("common").join(sub);
        dir.is_dir().then_some(Found { name, store: "Steam", app_id: id, dir, exe: None })
    }).collect()
}

/// Steam games without looking for their programs: fast.
pub fn steam() -> Vec<Found> {
    steam_libraries().iter().flat_map(|l| steam_in(l)).collect()
}

pub fn epic_item(v: &serde_json::Value) -> Option<Found> {
    let s = |k: &str| v[k].as_str().unwrap_or("").trim().to_string();
    if v["bIsIncompleteInstall"] == true || s("InstallLocation").is_empty() || s("LaunchExecutable").is_empty() {
        return None; // DLC and half-finished installs have no program
    }
    let dir = PathBuf::from(s("InstallLocation").replace('/', "\\"));
    let exe = dir.join(s("LaunchExecutable").replace('/', "\\"));
    let name = if s("DisplayName").is_empty() { s("AppName") } else { s("DisplayName") };
    (fsx::inside(&exe, &dir) && !name.is_empty()).then_some(Found { name, store: "Epic", app_id: String::new(), dir, exe: Some(exe) })
}

fn epic() -> Vec<Found> {
    let dir = PathBuf::from(std::env::var_os("ProgramData").unwrap_or_default()).join(r"Epic\EpicGamesLauncher\Data\Manifests");
    let Ok(d) = std::fs::read_dir(dir) else { return vec![] };
    d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "item")).filter_map(|e| epic_item(&serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?)).filter(|f| f.exe.as_ref().is_some_and(|e| e.is_file())).collect()
}

/// Main program named by GOG's own `goggame-<id>.info`.
pub fn gog_exe(dir: &Path, info: &serde_json::Value) -> Option<PathBuf> {
    let tasks = info["playTasks"].as_array()?;
    let p = tasks.iter().find(|t| t["isPrimary"] == true)?["path"].as_str()?.replace('/', "\\");
    let f = dir.join(p);
    (f.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && fsx::inside(&f, dir)).then_some(f)
}

fn gog() -> Vec<Found> {
    let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\WOW6432Node\GOG.com\Games") else { return vec![] };
    k.enum_keys().flatten().filter_map(|id| {
        let g = k.open_subkey(&id).ok()?;
        let s = |n: &str| g.get_value::<String, _>(n).unwrap_or_default();
        if !s("dependsOn").is_empty() {
            return None; // add-on content
        }
        let dir = PathBuf::from(s("path"));
        let exe = std::fs::read(dir.join(format!("goggame-{id}.info"))).ok().and_then(|b| serde_json::from_slice(&b).ok()).and_then(|v| gog_exe(&dir, &v)).filter(|e| e.is_file());
        (dir.is_dir() && !s("gameName").is_empty()).then(|| Found { name: s("gameName"), store: "GOG", app_id: String::new(), dir, exe })
    }).collect()
}

fn xbox() -> Vec<Found> {
    ('C'..='Z').map(|c| PathBuf::from(format!(r"{c}:\XboxGames"))).filter_map(|d| std::fs::read_dir(d).ok()).flat_map(|d| d.flatten()).filter_map(|e| {
        let dir = e.path().join("Content");
        dir.is_dir().then(|| Found { name: e.file_name().to_string_lossy().into(), store: "Xbox", app_id: String::new(), dir, exe: None })
    }).collect()
}

fn alnum(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Installers, crash reporters, launchers: never the game itself.
pub fn helper_exe(name: &str) -> bool {
    static R: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)setup|install|update|uninst|crash|reporter|helper|bootstrapper|launcher|vconsole|editor|server|dedicated|redist|prereq|anticheat|battleye|easyanticheat|cefprocess|webhelper|benchmark|vc_?redist|dxsetup|^ndp\d").expect("fixed pattern"));
    R.is_match(name)
}

fn score(exe: &Path, size: u64, root: &Path, siblings: &[String]) -> i32 {
    let stem = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut s = 50;
    if helper_exe(&stem) {
        s -= 100;
    }
    let (e, d) = (alnum(&stem), alnum(&root.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()));
    if e.len() >= 3 && !d.is_empty() && (e.starts_with(&d) || d.starts_with(&e)) {
        s += 80;
    }
    if size < 2 << 20 {
        s -= 20;
    } else if size > 10 << 20 {
        s += 20;
    }
    let has = |f: &dyn Fn(&str) -> bool| siblings.iter().any(|x| f(x));
    if has(&|x| x == "unityplayer.dll" || x.ends_with("_data")) || has(&|x| x == "crysystem.dll") {
        s += 50;
    }
    if stem.to_lowercase().ends_with("win64-shipping") || siblings.iter().any(|x| x == "engine") {
        s += 50;
    }
    if has(&|x| x.starts_with("d3d") || x.starts_with("dxgi") || x.starts_with("vulkan") || x.starts_with("steam_api")) {
        s += 10;
    }
    s
}

/// Most likely game program of a folder, up to four folders deep (Unreal keeps it in Game\Binaries\Win64).
pub fn main_exe(root: &Path) -> Option<PathBuf> {
    fn walk(root: &Path, dir: &Path, depth: u8, left: &mut u32, best: &mut Option<(i32, PathBuf)>) {
        let Ok(d) = std::fs::read_dir(dir) else { return };
        let (mut names, mut exes, mut dirs) = (vec![], vec![], vec![]);
        for e in d.flatten() {
            if *left == 0 {
                return;
            }
            *left -= 1;
            let n = e.file_name().to_string_lossy().to_lowercase();
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() && !is_link(&m) && !["content", "movies", "_commonredist", "redist", "__installer", "optiscaler_backups"].contains(&n.as_str()) {
                dirs.push(e.path());
            } else if m.is_file() && n.ends_with(".exe") {
                exes.push((e.path(), m.len()));
            }
            names.push(n);
        }
        for (p, size) in exes {
            let s = score(&p, size, root, &names) - depth as i32;
            if s > 0 && best.as_ref().is_none_or(|b| s > b.0) {
                *best = Some((s, p));
            }
        }
        if depth < 4 {
            dirs.iter().for_each(|d| walk(root, d, depth + 1, left, best));
        }
    }
    let mut best = None;
    walk(root, root, 0, &mut 40_000, &mut best);
    best.map(|b| b.1)
}

/// Every store, with the program of each game. Several seconds on a slow disk: run in a thread.
pub fn all() -> Vec<Found> {
    let mut v = [steam(), epic(), gog(), xbox()].concat();
    for f in &mut v {
        if f.exe.is_none() {
            f.exe = main_exe(&f.dir);
        }
    }
    v.retain(|f| f.exe.is_some());
    v.sort_by_key(|f| f.name.to_lowercase());
    v.dedup_by_key(|f| fsx::key(f.exe.as_ref().expect("kept above")));
    v
}

/// Installed games plus the ones in the user's library: what the save backup and DLSS screens work on.
pub fn known() -> Vec<Found> {
    let mut v = [steam(), epic(), gog(), xbox()].concat();
    for g in crate::library::all().games {
        if !v.iter().any(|f| fsx::key(&f.dir) == fsx::key(g.dir()) || fsx::inside(Path::new(&g.exe_path), &f.dir)) {
            v.push(Found { name: g.name.clone(), store: "", app_id: g.steam_app_id.clone(), dir: g.dir(), exe: Some(g.exe_path.into()) });
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;
    #[test]
    fn steam_manifests() {
        let d = temp("steam");
        let apps = d.join("steamapps");
        std::fs::create_dir_all(apps.join(r"common\Portal 2")).unwrap();
        std::fs::write(apps.join("appmanifest_620.acf"), "\"AppState\"\n{\n\t\"appid\"\t\t\"620\"\n\t\"name\"\t\t\"Portal \\\"2\\\"\"\n\t\"installdir\"\t\t\"Portal 2\"\n}").unwrap();
        std::fs::write(apps.join("appmanifest_1.acf"), "\"appid\" \"1\"\n\"name\" \"Evil\"\n\"installdir\" \"..\\\\..\\\\x\"").unwrap();
        let g = steam_in(&d);
        assert_eq!(g.len(), 1);
        assert_eq!((g[0].app_id.as_str(), g[0].name.as_str()), ("620", "Portal \"2\""));
        assert_eq!(vdf(r#""path"		"D:\\SteamLibrary""#), [("path".to_string(), r"D:\SteamLibrary".to_string())]);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn epic_and_gog_files() {
        let ok = serde_json::json!({"InstallLocation":"C:/Epic/G","LaunchExecutable":"Bin/G.exe","DisplayName":"G"});
        assert_eq!(epic_item(&ok).unwrap().exe.unwrap(), Path::new(r"C:\Epic\G\Bin\G.exe"));
        assert!(epic_item(&serde_json::json!({"InstallLocation":"C:/E","LaunchExecutable":"../../x.exe","DisplayName":"G"})).is_none());
        assert!(epic_item(&serde_json::json!({"InstallLocation":"C:/E","LaunchExecutable":"","DisplayName":"DLC"})).is_none());
        let i = serde_json::json!({"playTasks":[{"path":"cfg.exe"},{"path":"bin/g.exe","isPrimary":true}]});
        assert_eq!(gog_exe(Path::new(r"C:\GOG\g"), &i).unwrap(), Path::new(r"C:\GOG\g\bin\g.exe"));
    }
    #[test]
    fn the_game_is_told_from_its_helpers() {
        let d = temp("exe").join("My Game");
        let bin = d.join(r"MyGame\Binaries\Win64");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(d.join("UnityCrashHandler64.exe"), vec![0; 100]).unwrap();
        std::fs::write(d.join("Setup.exe"), vec![0; 100]).unwrap();
        assert_eq!(main_exe(&d), None);
        std::fs::write(bin.join("MyGame-Win64-Shipping.exe"), vec![0; 3 << 20]).unwrap();
        std::fs::write(bin.join("tool.exe"), vec![0; 3 << 20]).unwrap();
        assert_eq!(main_exe(&d).unwrap(), bin.join("MyGame-Win64-Shipping.exe"));
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
    }
}
