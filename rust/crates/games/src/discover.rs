//! Installed games of Steam, Epic, GOG, Xbox and Riot, read from the files and registry those launchers keep. Read-only.
use crate::fsx::{self, is_link};
use crate::steam;
use dh_core::settings;
use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use winreg::RegKey;
use winreg::enums::*;

pub const STORES: [&str; 5] = ["Steam", "Epic", "GOG", "Xbox", "Riot"];
/// Its own name, or serde would want to borrow it from the file.
type Store = &'static str;
fn store<'d, D: Deserializer<'d>>(d: D) -> Result<Store, D::Error> {
    let s = String::deserialize(d)?;
    Ok(STORES.into_iter().find(|x| *x == s).unwrap_or(""))
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Found {
    pub name: String,
    #[serde(deserialize_with = "store")]
    pub store: Store,
    /// What the store calls it, enough to ask the store to open it.
    pub id: String,
    /// Number on Steam, for pictures and saves. Empty for the other stores.
    pub app_id: String,
    pub dir: PathBuf,
    pub exe: Option<PathBuf>,
    /// Bytes on the disk. 0: not known.
    pub size: u64,
    /// Played, as the store counts: seconds, when (milliseconds since 1970), and whether with another account of this PC.
    pub seconds: u64,
    pub last: i64,
    pub other: bool,
    /// Official icon, when the store leaves one here.
    pub icon: Option<PathBuf>,
    /// Changes when the store installs or updates it: only then its program is looked for again.
    pub stamp: u64,
}

/// When a file was last written, in seconds.
fn stamp(f: &Path) -> u64 {
    std::fs::metadata(f).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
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
        let f = steam::Node::parse(&std::fs::read_to_string(e.path()).ok()?);
        let f = f.at(&["AppState"])?;
        let (id, name, sub) = (f.text("appid"), f.text("name"), f.text("installdir"));
        if id.is_empty() || name.is_empty() || sub.is_empty() || sub.contains(['\\', '/', ':']) || sub.starts_with("..") || NOT_GAMES.contains(&id) {
            return None;
        }
        // bit 4: it is all there, even when an update waits. Until then Steam is still bringing it
        if f.num("StateFlags") & 4 == 0 {
            return None;
        }
        let dir = apps.join("common").join(sub);
        dir.is_dir().then(|| Found { name: name.into(), store: "Steam", id: id.into(), app_id: id.into(), size: f.num("SizeOnDisk"), stamp: f.num("LastUpdated"), last: f.num("LastPlayed") as i64 * 1000, dir, ..Default::default() })
    }).collect()
}

/// Steam games without looking for their programs: fast.
pub fn steam() -> Vec<Found> {
    let mut v: Vec<Found> = steam::libraries().iter().flat_map(|l| steam_in(l)).collect();
    if !v.is_empty() {
        let played = steam::played();
        for f in &mut v {
            if let Some(p) = played.get(&f.app_id) {
                (f.seconds, f.last, f.other) = (p.seconds, p.last.max(f.last), p.other);
            }
        }
    }
    v
}

pub fn epic_item(v: &Value) -> Option<Found> {
    let s = |k: &str| v[k].as_str().unwrap_or("").trim().to_string();
    if v["bIsIncompleteInstall"] == true || s("InstallLocation").is_empty() || s("LaunchExecutable").is_empty() {
        return None; // DLC and half-finished installs have no program
    }
    let dir = PathBuf::from(s("InstallLocation").replace('/', "\\"));
    let exe = dir.join(s("LaunchExecutable").replace('/', "\\"));
    let name = if s("DisplayName").is_empty() { s("AppName") } else { s("DisplayName") };
    // with the three parts Epic opens this one and no other; older installs only have the last
    let parts = [s("CatalogNamespace"), s("CatalogItemId"), s("AppName")];
    let id = if parts.iter().any(String::is_empty) { s("AppName") } else { parts.join(":") };
    (fsx::inside(&exe, &dir) && !name.is_empty()).then(|| Found { name, store: "Epic", id, dir, exe: Some(exe), size: v["InstallSize"].as_u64().unwrap_or(0), ..Default::default() })
}

fn epic() -> Vec<Found> {
    let dir = PathBuf::from(std::env::var_os("ProgramData").unwrap_or_default()).join(r"Epic\EpicGamesLauncher\Data\Manifests");
    let Ok(d) = std::fs::read_dir(dir) else { return vec![] };
    d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "item")).filter_map(|e| epic_item(&serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?)).filter(|f| f.exe.as_ref().is_some_and(|e| e.is_file())).collect()
}

/// Main program named by GOG's own `goggame-<id>.info`.
pub fn gog_exe(dir: &Path, info: &Value) -> Option<PathBuf> {
    let tasks = info["playTasks"].as_array()?;
    let p = tasks.iter().find(|t| t["isPrimary"] == true)?["path"].as_str()?.replace('/', "\\");
    let f = dir.join(p);
    (f.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && fsx::inside(&f, dir)).then_some(f)
}
/// The game in a folder of GOG, also without its launcher: `goggame-<id>.info` stays with it.
fn gog_in(dir: &Path) -> Option<Found> {
    let files = std::fs::read_dir(dir).ok()?.flatten().filter(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n.starts_with("goggame-") && n.ends_with(".info")
    });
    files.filter_map(|e| {
        let v: Value = serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?;
        let (id, name) = (v["gameId"].as_str()?.to_string(), v["name"].as_str()?.trim().to_string());
        // add-ons have a file of their own beside the game's
        (!name.is_empty() && v["rootGameId"].as_str().is_none_or(|r| r == id)).then(|| Found { name, store: "GOG", id, exe: gog_exe(dir, &v).filter(|e| e.is_file()), dir: dir.into(), stamp: stamp(&e.path()), ..Default::default() })
    }).next()
}
fn gog() -> Vec<Found> {
    let mut v: Vec<Found> = vec![];
    if let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\WOW6432Node\GOG.com\Games") {
        for id in k.enum_keys().flatten() {
            let Ok(g) = k.open_subkey(&id) else { continue };
            let s = |n: &str| g.get_value::<String, _>(n).unwrap_or_default();
            let dir = PathBuf::from(s("path"));
            if !s("dependsOn").is_empty() || s("gameName").is_empty() || !dir.is_dir() {
                continue; // add-on content
            }
            v.push(gog_in(&dir).filter(|f| f.id == id).unwrap_or_else(|| Found { name: s("gameName"), store: "GOG", id, dir, ..Default::default() }));
        }
    }
    for d in drives().into_iter().flat_map(|c| [format!(r"{c}:\GOG Games"), format!(r"{c}:\Program Files (x86)\GOG Galaxy\Games")]) {
        for f in std::fs::read_dir(d).into_iter().flatten().flatten().filter_map(|e| gog_in(&e.path())) {
            if !v.iter().any(|x| x.id == f.id) {
                v.push(f);
            }
        }
    }
    v
}

/// Letters of the disks in this PC: asking a network or optical drive can stop for many seconds.
fn drives() -> Vec<char> {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    ('C'..='Z').filter(|c| unsafe { GetDriveTypeW(&windows::core::HSTRING::from(format!(r"{c}:\"))) } == 3).collect()
}

/// Name and program that the game itself declares to Xbox.
fn xbox_config(text: &str) -> (Option<String>, Option<String>) {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"DefaultDisplayName\s*=\s*"([^"]*)""#).expect("fixed pattern"));
    static EXE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<Executable\b[^>]*?\bName\s*=\s*"([^"]+)""#).expect("fixed pattern"));
    let get = |r: &Regex| r.captures(text).map(|c| c[1].trim().replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\""));
    (get(&NAME).filter(|n| !n.is_empty() && !n.starts_with("ms-resource:")), get(&EXE))
}
fn xbox_in(folder: &Path) -> Option<Found> {
    let dir = folder.join("Content");
    if !dir.is_dir() {
        return None;
    }
    let id = folder.file_name()?.to_string_lossy().into_owned();
    let file = dir.join("MicrosoftGame.config");
    let (name, exe) = xbox_config(&String::from_utf8_lossy(&std::fs::read(&file).unwrap_or_default()));
    let exe = exe.map(|e| dir.join(e.replace('/', "\\"))).filter(|e| fsx::inside(e, &dir) && e.is_file());
    Some(Found { name: name.unwrap_or_else(|| id.clone()), store: "Xbox", id, exe, stamp: stamp(&file), dir, ..Default::default() })
}
/// The folders of a disk where the person told Xbox to install: `.GamingRoot`, a mark, how many, and each one from the root.
fn xbox_roots(b: &[u8]) -> Vec<String> {
    let Some(names) = b.strip_prefix(b"RGBX").and_then(|b| b.get(4..)) else { return vec![] };
    let w: Vec<u16> = names.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    w.split(|c| *c == 0).map(|n| String::from_utf16_lossy(n).replace('/', "\\")).map(|n| n.trim_matches('\\').to_string()).filter(|n| !n.is_empty() && !n.contains(':') && n.split('\\').all(|p| !p.is_empty() && p != ".." && p != ".")).collect()
}
fn xbox() -> Vec<Found> {
    let folders = drives().into_iter().flat_map(|c| {
        let mut l = vec!["XboxGames".to_string()];
        for n in xbox_roots(&std::fs::read(format!(r"{c}:\.GamingRoot")).unwrap_or_default()) {
            if !l.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                l.push(n);
            }
        }
        l.into_iter().map(move |n| format!(r"{c}:\{n}"))
    });
    folders.filter_map(|d| std::fs::read_dir(d).ok()).flat_map(|d| d.flatten()).filter_map(|e| xbox_in(&e.path())).collect()
}

/// `<product>.<line>.product_settings.yaml`, which Riot's installer keeps for each game.
fn riot_settings(product: &str, text: &str) -> Option<Found> {
    let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).ok()?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let dir = PathBuf::from(s("product_install_full_path").replace('/', "\\"));
    let name = Some(s("shortcut_name")).map(|n| n.strip_suffix(".lnk").map(String::from).unwrap_or(n)).filter(|n| !n.is_empty())?;
    (dir.is_absolute() && !name.eq_ignore_ascii_case("Riot Client")).then(|| Found { name, store: "Riot", id: product.into(), dir, ..Default::default() })
}
/// Folder where Riot's installer notes its games.
fn riot_notes() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramData").unwrap_or_default()).join("Riot Games")
}
fn riot() -> Vec<Found> {
    let Ok(d) = std::fs::read_dir(riot_notes().join("Metadata")) else { return vec![] };
    d.flatten().filter_map(|e| {
        let id = e.file_name().to_string_lossy().into_owned();
        let file = e.path().join(format!("{id}.product_settings.yaml"));
        let mut f = riot_settings(&id, &std::fs::read_to_string(&file).ok()?).filter(|f| f.dir.is_dir())?;
        f.icon = Some(e.path().join(format!("{id}.ico"))).filter(|i| i.is_file());
        f.stamp = stamp(&e.path().join(format!("{id}.manifest")));
        Some(f)
    }).collect()
}
/// The folder is of a game of Riot. All of them run under Vanguard, which lives in a folder of its own, far from the game.
pub fn of_riot(dir: &Path) -> bool {
    riot().iter().any(|f| riots(&f.dir, dir))
}
fn riots(game: &Path, dir: &Path) -> bool {
    // the game is in `VALORANT\live`, and the folder over it is of the same game
    let top = game.parent().filter(|_| game.file_name().is_some_and(|n| n.eq_ignore_ascii_case("live"))).unwrap_or(game);
    fsx::key(dir) == fsx::key(top) || fsx::inside(dir, top)
}
/// Riot's program that opens the game in this folder, from its `RiotClientInstalls.json`.
fn riot_client_in(v: &Value, dir: &Path) -> Option<PathBuf> {
    let near = v["associated_client"].as_object().and_then(|o| o.iter().find(|(k, _)| fsx::key(k.trim_end_matches('/')) == fsx::key(dir)).map(|x| x.1));
    [near, v.get("rc_live"), v.get("rc_default")].into_iter().flatten().filter_map(|p| p.as_str()).map(|p| PathBuf::from(p.replace('/', "\\"))).find(|p| p.is_absolute() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")))
}
pub fn riot_client(dir: &Path) -> Option<PathBuf> {
    riot_client_in(&serde_json::from_slice(&std::fs::read(riot_notes().join("RiotClientInstalls.json")).ok()?).ok()?, dir).filter(|p| p.is_file())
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

/// What the stores say, without looking inside the folders of the games.
fn stores() -> Vec<Found> {
    let mut v = [steam(), epic(), gog(), xbox(), riot()].concat();
    v.iter_mut().for_each(|f| f.name = crate::upscale::legible(&f.name));
    v.sort_by_key(|f| f.name.to_lowercase());
    v
}

/// The programs already found, so that each folder is walked once.
fn file() -> PathBuf {
    if cfg!(test) { std::env::temp_dir().join(format!("dh-games-index-{}.json", std::process::id())) } else { settings::data_dir().join("games-index.json") }
}
fn saved() -> Vec<Found> {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
/// The same game, which did not change since.
fn before<'a>(f: &Found, list: &'a [Found]) -> Option<&'a Found> {
    list.iter().find(|b| (b.store, &b.id, b.stamp) == (f.store, &f.id, f.stamp) && fsx::key(&b.dir) == fsx::key(&f.dir))
}
/// What the last walk found.
fn known_before(now: &mut [Found], list: &[Found]) {
    for f in now.iter_mut() {
        if let Some(b) = before(f, list) {
            f.exe = f.exe.take().or_else(|| b.exe.clone().filter(|e| e.is_file()));
            f.size = f.size.max(b.size);
        }
    }
}
/// Its folder was not walked yet, or its program is not there any more. One that had none is only walked again when the
/// store changes it.
fn to_walk(f: &Found, list: &[Found]) -> bool {
    f.exe.is_none() && (f.stamp == 0 || before(f, list).is_none_or(|b| b.exe.is_some()))
}

/// Every store, with the program of each game (none when there is no program to be found). `tell` gets what is known at once
/// and then again as the folders of new games are walked, which takes seconds on a slow disk. `all`: also the folders where
/// there was none before. Run in a thread.
pub fn look(all: bool, mut tell: impl FnMut(&[Found])) -> Vec<Found> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (mut v, last) = (stores(), saved());
    known_before(&mut v, &last);
    tell(&v);
    let mut told = Instant::now();
    for i in 0..v.len() {
        if all && v[i].exe.is_none() || to_walk(&v[i], &last) {
            v[i].exe = main_exe(&v[i].dir);
            if told.elapsed() > Duration::from_millis(400) {
                tell(&v);
                told = Instant::now();
            }
        }
    }
    tell(&v);
    for f in v.iter_mut().filter(|f| f.size == 0 && f.exe.is_some()) {
        f.size = folder_size(&f.dir);
    }
    if v != last {
        // not written: the folders are walked again next time
        let _ = settings::write_atomic(&file(), &serde_json::to_vec(&v).unwrap_or_default());
    }
    v
}

/// Installed games plus the ones in the user's library: what the save backup and DLSS screens work on.
pub fn known() -> Vec<Found> {
    let mut v = stores();
    known_before(&mut v, &saved());
    for g in crate::library::all().games {
        // its program may be deep inside: the places of its saves count from the top
        // from the program, and not from the folder it is told to work in, which may be any other
        let dir = crate::optiscaler::root_of(Path::new(&g.exe_path).parent().unwrap_or(Path::new("")));
        if !v.iter().any(|f| fsx::key(&f.dir) == fsx::key(&dir) || fsx::inside(Path::new(&g.exe_path), &f.dir)) {
            v.push(Found { name: g.name.clone(), app_id: g.steam_app_id.clone(), dir, exe: Some(g.exe_path.into()), ..Default::default() });
        }
    }
    v
}

/// Bytes of a folder; stops counting at two hundred thousand files.
pub fn folder_size(root: &Path) -> u64 {
    let (mut dirs, mut left, mut sum) = (vec![root.to_path_buf()], 200_000u32, 0);
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_file() {
                sum += m.len();
            } else if m.is_dir() && !is_link(&m) {
                dirs.push(e.path());
            }
            left -= 1;
            if left == 0 {
                return sum;
            }
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;
    #[test]
    fn steam_manifests() {
        let d = temp("steam");
        let apps = d.join("steamapps");
        for g in ["Portal 2", "Half"] {
            std::fs::create_dir_all(apps.join("common").join(g)).unwrap();
        }
        let acf = |id: &str, name: &str, dir: &str, flags: u32| std::fs::write(apps.join(format!("appmanifest_{id}.acf")), format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"Universe\"\t\t\"1\"\n\t\"LauncherPath\"\t\t\"C:\\\\Steam\\\\steam.exe\"\n\t\"name\"\t\t\"{name}\"\n\t\"StateFlags\"\t\t\"{flags}\"\n\t\"installdir\"\t\t\"{dir}\"\n\t\"LastUpdated\"\t\t\"1796993742\"\n\t\"LastPlayed\"\t\t\"1797084626\"\n\t\"SizeOnDisk\"\t\t\"12884901888\"\n\t\"InstalledDepots\"\n\t{{\n\t\t\"621\"\n\t\t{{\n\t\t\t\"size\"\t\t\"5\"\n\t\t}}\n\t}}\n}}")).unwrap();
        acf("620", "Portal \\\"2\\\"", "Portal 2", 6);
        acf("7", "Half", "Half", 1026); // still downloading
        acf("1", "Evil", "..\\\\..\\\\x", 4);
        acf("228980", "Steamworks Common Redistributables", "Portal 2", 4);
        let g = steam_in(&d);
        assert_eq!(g.len(), 1);
        assert_eq!((g[0].app_id.as_str(), g[0].name.as_str(), g[0].size, g[0].last), ("620", "Portal \"2\"", 12 << 30, 1_797_084_626_000));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn epic_items() {
        let ok = serde_json::json!({"FormatVersion":0,"bIsIncompleteInstall":false,"LaunchCommand":"","LaunchExecutable":"Bin/G.exe","bIsApplication":true,"DisplayName":"G","InstallationGuid":"5E1","InstallLocation":"C:/Epic/G","AppCategories":["public","games","applications"],"InstallSize":5368709120u64,"CatalogNamespace":"ns","CatalogItemId":"item","AppName":"Fortnite"});
        let f = epic_item(&ok).unwrap();
        assert_eq!((f.exe.as_deref(), f.id.as_str(), f.size), (Some(Path::new(r"C:\Epic\G\Bin\G.exe")), "ns:item:Fortnite", 5 << 30));
        let with = |k: &str, v: Value| { let mut x = ok.clone(); x[k] = v; epic_item(&x) };
        assert_eq!(with("CatalogItemId", "".into()).unwrap().id, "Fortnite");
        assert!(with("LaunchExecutable", "../../x.exe".into()).is_none() && with("LaunchExecutable", "".into()).is_none() && with("bIsIncompleteInstall", true.into()).is_none());
    }
    #[test]
    fn gog_folders() {
        let d = temp("gog").join("Game");
        std::fs::create_dir_all(d.join("bin")).unwrap();
        std::fs::write(d.join(r"bin\g.exe"), b"x").unwrap();
        std::fs::write(d.join("goggame-1207658.info"), r#"{"buildId":"5","clientId":"4","gameId":"1207658","rootGameId":"1207658","name":"The Game","playTasks":[{"category":"tool","path":"cfg.exe","type":"FileTask"},{"category":"game","isPrimary":true,"path":"bin/g.exe","type":"FileTask"}],"version":1}"#).unwrap();
        std::fs::write(d.join("goggame-1000000.info"), r#"{"gameId":"1000000","rootGameId":"1207658","name":"The Add-on","playTasks":[]}"#).unwrap();
        let f = gog_in(&d).unwrap();
        assert_eq!((f.name.as_str(), f.id.as_str(), f.exe.unwrap()), ("The Game", "1207658", d.join(r"bin\g.exe")));
        let out = serde_json::json!({"playTasks":[{"path":"..\\x.exe","isPrimary":true}]});
        assert!(gog_exe(&d, &out).is_none());
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
    }
    #[test]
    fn xbox_folders() {
        let text = r#"<?xml version="1.0" encoding="utf-8"?>
<Game configVersion="1">
  <Identity Name="Maker.Game" Publisher="CN=Maker" Version="1.2.0.0"/>
  <ExecutableList>
    <Executable Name="Bin/Game.exe" TargetDeviceFamily="PC" Id="Game" />
  </ExecutableList>
  <ShellVisuals DefaultDisplayName="Fire &amp; Ash" PublisherDisplayName="Maker" StoreLogo="StoreLogo.png"/>
</Game>"#;
        assert_eq!(xbox_config(text), (Some("Fire & Ash".into()), Some("Bin/Game.exe".into())));
        assert_eq!(xbox_config(r#"<ShellVisuals DefaultDisplayName="ms-resource:ApplicationDisplayName"/>"#), (None, None));
        let d = temp("xbox").join("Fire and Ash");
        std::fs::create_dir_all(d.join(r"Content\Bin")).unwrap();
        assert_eq!(xbox_in(&d).unwrap().name, "Fire and Ash");
        std::fs::write(d.join(r"Content\MicrosoftGame.config"), text).unwrap();
        std::fs::write(d.join(r"Content\Bin\Game.exe"), b"x").unwrap();
        let f = xbox_in(&d).unwrap();
        assert_eq!((f.name.as_str(), f.exe.unwrap()), ("Fire & Ash", d.join(r"Content\Bin\Game.exe")));
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
    }
    #[test]
    fn the_folders_where_xbox_installs() {
        let root = |names: &[&str]| [b"RGBX".to_vec(), (names.len() as u32).to_le_bytes().to_vec(), names.iter().flat_map(|n| n.encode_utf16().chain([0])).flat_map(u16::to_le_bytes).collect()].concat();
        assert_eq!(xbox_roots(&root(&["XboxGames"])), ["XboxGames"]);
        assert_eq!(xbox_roots(&root(&[r"\Jogos\Coleção", "B"])), [r"Jogos\Coleção", "B"]);
        assert!(xbox_roots(&root(&[r"..\x", r"C:\x", ""])).is_empty() && xbox_roots(b"RGBX").is_empty() && xbox_roots(b"nothing at all").is_empty());
    }
    #[test]
    fn riot_products() {
        let text = "auto_patching_enabled_by_player: false\ndependencies:\n  Direct X 9:\n    hash: \"x\"\nlocale_data:\n  available_locales:\n  - \"pt_BR\"\n  default_locale: \"en_US\"\npatching_policy: \"manual\"\nproduct_install_full_path: \"C:/Riot Games/VALORANT/live\"\nproduct_install_root: \"C:/Riot Games\"\nsettings:\n  create_shortcut: false\n  locale: \"pt_BR\"\nshortcut_name: \"VALORANT.lnk\"\nshould_repair: false\n";
        let f = riot_settings("valorant.live", text).unwrap();
        assert_eq!((f.name.as_str(), f.id.as_str(), f.dir.as_path()), ("VALORANT", "valorant.live", Path::new(r"C:\Riot Games\VALORANT\live")));
        assert!(riot_settings("riot_client.", &text.replace("VALORANT.lnk", "Riot Client.lnk")).is_none() && riot_settings("x", ": : [").is_none());
        let v = serde_json::json!({"associated_client":{"C:/Riot Games/VALORANT/live/":"D:/Riot Client/RiotClientServices.exe"},"rc_default":"C:/Riot Games/Riot Client/RiotClientServices.exe","rc_live":"C:/Riot Games/Riot Client/RiotClientServices.exe"});
        assert_eq!(riot_client_in(&v, &f.dir).unwrap(), Path::new(r"D:\Riot Client\RiotClientServices.exe"));
        assert_eq!(riot_client_in(&v, Path::new(r"C:\other")).unwrap(), Path::new(r"C:\Riot Games\Riot Client\RiotClientServices.exe"));
        assert!(riot_client_in(&serde_json::json!({}), &f.dir).is_none());
        let of = |d: &str| riots(&f.dir, Path::new(d));
        assert!(of(r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64") && of(r"c:\riot games\valorant") && !of(r"C:\Riot Games") && !of(r"C:\Riot Games\VALORANT 2"));
    }
    #[test]
    fn a_folder_is_walked_only_once() {
        let d = temp("index");
        let exe = d.join("g.exe");
        std::fs::write(&exe, b"x").unwrap();
        let f = Found { name: "G".into(), store: "GOG", id: "1".into(), dir: d.clone(), stamp: 5, ..Default::default() };
        let before = vec![Found { exe: Some(exe.clone()), size: 9, ..f.clone() }];
        // as written and read back
        let before: Vec<Found> = serde_json::from_slice(&serde_json::to_vec(&before).unwrap()).unwrap();
        let mut now = [f.clone(), Found { stamp: 6, ..f.clone() }, Found { store: "Epic", ..f.clone() }];
        known_before(&mut now, &before);
        assert_eq!(now.each_ref().map(|f| (f.exe.is_some(), f.size, to_walk(f, &before))), [(true, 9, false), (false, 0, true), (false, 0, true)]);
        std::fs::remove_file(&exe).unwrap();
        let mut now = [f.clone()];
        known_before(&mut now, &before);
        assert!(now[0].exe.is_none() && to_walk(&now[0], &before));
        // no program was found: not looked for again, unless nothing says when the store changed it
        assert!(!to_walk(&f, &[f.clone()]) && to_walk(&Found { stamp: 0, ..f.clone() }, &[Found { stamp: 0, ..f.clone() }]));
        std::fs::write(d.join("a.bin"), vec![0; 100]).unwrap();
        assert_eq!(folder_size(&d), 100);
        std::fs::remove_dir_all(d).unwrap();
    }
    /// The folder of a game added by hand is the one of its program, whatever folder it is told to work in.
    #[test]
    fn a_game_of_the_library_is_where_its_program_is() {
        let _one = crate::testing::ONE_GAME.lock().unwrap_or_else(|e| e.into_inner());
        let top = temp("known ação 🎮");
        let bin = top.join(r"Jogo\Binaries\Win64");
        std::fs::create_dir_all(top.join("Engine")).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let exe = bin.join("Jogo-Win64-Shipping.exe");
        std::fs::write(&exe, b"MZ").unwrap();
        let g = crate::library::Game { working_dir: r"C:\Windows".into(), ..crate::library::Game::from_exe("Jogo 7731", &exe) };
        let id = crate::library::change(|l| l.upsert(g)).unwrap();
        let found = known().into_iter().find(|f| f.name == "Jogo 7731");
        crate::library::change(|l| {
            l.remove(&id);
            Ok(())
        }).unwrap();
        std::fs::remove_dir_all(&top).unwrap();
        let f = found.unwrap();
        assert_eq!((f.dir, f.exe), (top, Some(exe)));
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
