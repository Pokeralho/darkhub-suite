//! Installed games of Steam, Epic, GOG, Xbox, Riot, Ubisoft Connect, EA App and Battle.net, read from the files and
//! registry those launchers keep. Read-only.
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

pub const STORES: [&str; 8] = ["Steam", "Epic", "GOG", "Xbox", "Riot", "Ubisoft", "EA", "Battle.net"];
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

fn unxml(s: &str) -> String {
    s.trim().replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\"")
}

/// Name and program that the game itself declares to Xbox.
fn xbox_config(text: &str) -> (Option<String>, Option<String>) {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"DefaultDisplayName\s*=\s*"([^"]*)""#).expect("fixed pattern"));
    static EXE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<Executable\b[^>]*?\bName\s*=\s*"([^"]+)""#).expect("fixed pattern"));
    let get = |r: &Regex| r.captures(text).map(|c| unxml(&c[1]));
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

// ------------------------------------------------ Ubisoft Connect, EA App and Battle.net

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// A folder as the registry or a file of a store writes it: on a disk of this PC, not the disk itself, without `..`.
fn folder_of(s: &str) -> Option<PathBuf> {
    let s = s.trim().trim_matches('"').replace('/', "\\");
    let p = PathBuf::from(s.trim_end_matches('\\'));
    (s.as_bytes().get(1) == Some(&b':') && p.is_absolute() && p.parent().is_some() && !p.components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::CurDir))).then_some(p)
}

/// What Windows lists in "installed apps", as far as these stores need it.
#[derive(Default)]
struct Uninstall {
    key: String,
    name: String,
    publisher: String,
    command: String,
    location: String,
    icon: String,
    kb: u64,
}
fn uninstalls() -> Vec<Uninstall> {
    let mut v = vec![];
    for root in [r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall", r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"] {
        let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(root) else { continue };
        for key in k.enum_keys().flatten() {
            let Ok(e) = k.open_subkey(&key) else { continue };
            let s = |n: &str| e.get_value::<String, _>(n).unwrap_or_default();
            v.push(Uninstall { name: s("DisplayName").trim().into(), publisher: s("Publisher"), command: s("UninstallString"), location: s("InstallLocation"), icon: s("DisplayIcon"), kb: e.get_value::<u32, _>("EstimatedSize").unwrap_or(0).into(), key });
        }
    }
    v
}

/// The icon that "installed apps" shows, when it is an icon file or a program of the game (never the uninstaller of the store).
fn shown_icon(s: &str, dir: &Path) -> Option<PathBuf> {
    let s = s.trim();
    let s = s.rsplit_once(',').filter(|(_, n)| n.trim().parse::<i32>().is_ok()).map_or(s, |x| x.0);
    let p = PathBuf::from(s.trim().trim_matches('"').replace('/', "\\"));
    let is = |x: &str| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(x));
    (p.is_absolute() && (is("ico") || is("exe") && fsx::inside(&p, dir))).then_some(p)
}

/// One entry of `Ubisoft\Launcher\Installs`, with what "installed apps" says of it (empty when it has no entry there).
fn ubisoft_found(id: &str, install_dir: &str, app: &Uninstall) -> Option<Found> {
    if !digits(id) || id.len() > 12 {
        return None;
    }
    let dir = folder_of(install_dir)?;
    let name = if app.name.is_empty() { dir.file_name()?.to_string_lossy().into_owned() } else { app.name.clone() };
    Some(Found { name, store: "Ubisoft", id: id.into(), size: app.kb * 1024, icon: shown_icon(&app.icon, &dir), dir, ..Default::default() })
}
fn ubisoft() -> Vec<Found> {
    let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs") else { return vec![] };
    let apps = uninstalls();
    let none = Uninstall::default();
    k.enum_keys().flatten().filter_map(|id| {
        let at: String = k.open_subkey(&id).ok()?.get_value("InstallDir").ok()?;
        let key = format!("Uplay Install {id}");
        let mut f = ubisoft_found(&id, &at, apps.iter().find(|a| a.key.eq_ignore_ascii_case(&key)).unwrap_or(&none)).filter(|f| f.dir.is_dir())?;
        f.icon = f.icon.filter(|i| i.is_file());
        f.stamp = stamp(&f.dir);
        Some(f)
    }).collect()
}

/// Text of a file that may be UTF-8 or UTF-16, as its first bytes say.
fn text_of(b: &[u8]) -> String {
    let wide = |b: &[u8], f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>());
    match b {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ => String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)).into_owned(),
    }
}
/// Title, content id and programs of the full game in `__Installer\installerdata.xml`. A program is written as
/// `[HKEY_...\Install Dir]folder\game.exe`: the key in brackets names the folder the file is already in.
fn installer_data(text: &str) -> (Option<String>, Option<String>, Vec<String>) {
    static TITLE: LazyLock<[Regex; 3]> = LazyLock::new(|| [r#"<gameTitle\b[^>]*\blocale="en_US"[^>]*>([^<]*)<"#, r"<gameTitle\b[^>]*>([^<]*)<", r"<title>([^<]*)<"].map(|p| Regex::new(p).expect("fixed pattern")));
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<contentID>\s*([A-Za-z0-9_.:\-]{1,80})\s*</contentID>").expect("fixed pattern"));
    static LAUNCHER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<launcher\b[^>]*>(.*?)</launcher>").expect("fixed pattern"));
    static PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<filePath>\s*(?:\[[^\]<]*\])?[\\/]*([^<\[\]]+?)\s*</filePath>").expect("fixed pattern"));
    static TRIAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<trial>\s*(1|true)\s*</trial>").expect("fixed pattern"));
    let title = TITLE.iter().find_map(|r| r.captures(text).map(|c| unxml(&c[1])).filter(|t| !t.is_empty()));
    let id = ID.captures(text).map(|c| c[1].to_string());
    let programs = LAUNCHER.captures_iter(text).take(20).filter(|c| !TRIAL.is_match(&c[1])).filter_map(|c| PATH.captures(&c[1]).map(|p| unxml(&p[1]).replace('/', "\\"))).filter(|p| p.to_lowercase().ends_with(".exe")).collect();
    (title, id, programs)
}
/// A game of EA is a folder with its installer data: the launcher and other folders of EA have none.
fn ea_in(dir: &Path) -> Option<Found> {
    use std::io::Read;
    let file = dir.join(r"__Installer\installerdata.xml");
    let mut b = vec![];
    std::fs::File::open(&file).ok()?.take(1 << 20).read_to_end(&mut b).ok()?;
    let (title, id, programs) = installer_data(&text_of(&b));
    let folder = dir.file_name()?.to_string_lossy().into_owned();
    let exe = programs.iter().map(|p| dir.join(p)).find(|e| fsx::inside(e, dir) && e.is_file());
    Some(Found { name: title.unwrap_or_else(|| folder.clone()), store: "EA", id: id.unwrap_or(folder), exe, stamp: stamp(&file), dir: dir.into(), ..Default::default() })
}
fn ea() -> Vec<Found> {
    let mut dirs: Vec<PathBuf> = vec![];
    if let Ok(k) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\WOW6432Node\EA Games") {
        dirs.extend(k.enum_keys().flatten().filter_map(|n| folder_of(&k.open_subkey(n).ok()?.get_value::<String, _>("Install Dir").ok()?)));
    }
    dirs.extend(uninstalls().iter().filter(|a| a.publisher.to_lowercase().contains("electronic arts")).filter_map(|a| folder_of(&a.location)));
    for c in drives() {
        for d in [r"Program Files\EA Games", r"Program Files (x86)\Origin Games", r"EA Games", r"Origin Games"] {
            dirs.extend(std::fs::read_dir(format!(r"{c}:\{d}")).into_iter().flatten().flatten().map(|e| e.path()));
        }
    }
    let mut seen = std::collections::HashSet::new();
    dirs.into_iter().filter(|d| seen.insert(fsx::key(d))).filter_map(|d| ea_in(&d)).collect()
}

/// Battle.net's name of a game and the code that `Battle.net.exe --exec="launch CODE"` takes (case matters). Only codes
/// that open-source launchers agree on; the others open by their program.
const BATTLENET: [(&str, &str); 19] = [
    ("wow", "WoW"), ("fenris", "Fen"), ("diablo3", "D3"), ("osi", "OSI"), ("prometheus", "Pro"), ("hs_beta", "WTCG"), ("heroes", "Hero"),
    ("s1", "S1"), ("s2", "S2"), ("w3", "W3"), ("anbs", "ANBS"), ("viper", "VIPR"), ("odin", "ODIN"), ("lazarus", "LAZR"), ("zeus", "ZEUS"),
    ("fore", "FORE"), ("auks", "AUKS"), ("wlby", "WLBY"), ("rtro", "RTRO"),
];
/// Place in the table. Older installs add the language to the name (`s2_enus`).
fn blizzard(uid: &str) -> Option<usize> {
    let at = |u: &str| BATTLENET.iter().position(|(k, _)| *k == u);
    const LANGUAGES: [&str; 18] = ["enus", "engb", "frfr", "dede", "eses", "esmx", "itit", "kokr", "plpl", "ptbr", "ruru", "zhcn", "zhtw", "jajp", "thth", "trtr", "ptpt", "arsa"];
    at(uid).or_else(|| uid.rsplit_once('_').filter(|(_, l)| LANGUAGES.contains(l)).and_then(|(u, _)| at(u)))
}
pub fn battlenet_code(uid: &str) -> Option<&'static str> {
    blizzard(uid).map(|i| BATTLENET[i].1)
}
/// The store has an address or an order that opens this very game.
pub fn opens(store: &str, id: &str) -> bool {
    match store {
        "Steam" | "Epic" | "Riot" => !id.is_empty(),
        "Ubisoft" => digits(id),
        "Battle.net" => battlenet_code(id).is_some(),
        _ => false,
    }
}

fn varint(b: &mut &[u8]) -> Option<u64> {
    let mut v = 0;
    for shift in (0..64).step_by(7) {
        let (&x, rest) = b.split_first()?;
        *b = rest;
        v |= u64::from(x & 0x7F) << shift;
        if x < 0x80 {
            return Some(v);
        }
    }
    None
}
/// The fields of a protobuf message that carry bytes (texts and messages), by number. Stops at what it cannot read.
fn fields(mut b: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    std::iter::from_fn(move || loop {
        let tag = varint(&mut b)?;
        let skip = match tag & 7 {
            0 => {
                varint(&mut b)?;
                continue;
            }
            1 => 8,
            2 => usize::try_from(varint(&mut b)?).ok()?,
            5 => 4,
            _ => return None,
        };
        let (v, rest) = (b.get(..skip)?, b.get(skip..)?);
        b = rest;
        if tag & 7 == 2 {
            return Some((tag >> 3, v));
        }
    })
}
fn field(b: &[u8], n: u64) -> Option<&[u8]> {
    fields(b).find(|f| f.0 == n).map(|f| f.1)
}
/// Name and folder of each install in the Agent's `product.db`: installs are field 1, each with its name in 1 and, in 3,
/// settings that begin with the folder.
fn product_db(b: &[u8]) -> Vec<(String, String)> {
    let text = |v: Option<&[u8]>| v.and_then(|v| std::str::from_utf8(v).ok()).unwrap_or("").to_string();
    fields(b).filter(|f| f.0 == 1).take(200).map(|(_, p)| (text(field(p, 1)), text(field(p, 3).and_then(|s| field(s, 1))))).filter(|(uid, path)| !uid.is_empty() && !path.is_empty()).collect()
}
/// `--uid=` of Blizzard's uninstaller.
fn blizzard_uid(command: &str) -> Option<&str> {
    if !command.to_ascii_lowercase().contains("battle.net") {
        return None;
    }
    let rest = &command[command.find("--uid=")? + 6..];
    rest.split(|c: char| c.is_whitespace() || c == '"').next().filter(|u| !u.is_empty())
}
/// The Battle.net app and its agent are in both lists too.
fn client_part(uid: &str) -> bool {
    uid == "bna" || uid.starts_with("agent") || uid.starts_with("battle.net")
}
/// The games of both lists. Several may share a folder (the kinds of World of Warcraft): the known ones come first, so
/// that `add_once` keeps the main one.
fn battlenet_games(db: &[(String, String)], apps: &[Uninstall]) -> Vec<Found> {
    let listed = apps.iter().filter_map(|a| Some((blizzard_uid(&a.command)?, a.location.as_str())));
    let all = listed.chain(db.iter().map(|(u, p)| (u.as_str(), p.as_str())));
    let mut v: Vec<Found> = vec![];
    for (uid, path) in all.filter(|(u, _)| !client_part(u) && u.len() <= 40 && u.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))) {
        let Some(dir) = folder_of(path) else { continue };
        if v.iter().any(|f| f.id == uid) {
            continue;
        }
        let app = apps.iter().find(|a| blizzard_uid(&a.command) == Some(uid));
        let Some(name) = app.map(|a| a.name.clone()).filter(|n| !n.is_empty()).or_else(|| dir.file_name().map(|n| n.to_string_lossy().into_owned())) else { continue };
        v.push(Found { name, store: "Battle.net", id: uid.into(), size: app.map_or(0, |a| a.kb * 1024), icon: app.and_then(|a| shown_icon(&a.icon, &dir)), dir, ..Default::default() });
    }
    v.sort_by_key(|f| blizzard(&f.id).unwrap_or(usize::MAX));
    v
}
fn battlenet() -> Vec<Found> {
    use std::io::Read;
    let file = PathBuf::from(std::env::var_os("ProgramData").unwrap_or_default()).join(r"Battle.net\Agent\product.db");
    let mut b = vec![];
    if let Ok(f) = std::fs::File::open(file) {
        // a cut or half read file only gives fewer games
        let _ = f.take(4 << 20).read_to_end(&mut b);
    }
    let mut v = battlenet_games(&product_db(&b), &uninstalls());
    v.retain_mut(|f| {
        f.icon = f.icon.take().filter(|i| i.is_file());
        // `.build.info` is rewritten by each update
        f.stamp = Some(stamp(&f.dir.join(".build.info"))).filter(|s| *s > 0).unwrap_or_else(|| stamp(&f.dir));
        f.dir.is_dir()
    });
    v
}
/// Battle.net itself, to give it orders.
pub fn battlenet_client() -> Option<PathBuf> {
    uninstalls().iter().filter(|a| blizzard_uid(&a.command).is_some_and(|u| u == "battle.net")).filter_map(|a| folder_of(&a.location)).map(|d| d.join("Battle.net.exe")).find(|p| p.is_file())
}

/// The program of a store's own launcher is right in this folder.
fn is_launcher(dir: &Path) -> bool {
    ["UbisoftConnect.exe", "upc.exe", "EADesktop.exe", "Origin.exe", "Battle.net.exe"].iter().any(|x| dir.join(x).is_file())
}
/// A game of Steam or Epic that needs the launcher of its maker is registered there too: it is one game, of the store
/// where it was found first.
fn add_once(v: &mut Vec<Found>, more: Vec<Found>) {
    for f in more {
        if !v.iter().any(|x| fsx::key(&x.dir) == fsx::key(&f.dir) || fsx::inside(&x.dir, &f.dir) || fsx::inside(&f.dir, &x.dir)) {
            v.push(f);
        }
    }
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
    for mut more in [ubisoft(), ea(), battlenet()] {
        more.retain(|f| !is_launcher(&f.dir));
        add_once(&mut v, more);
    }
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
    fn ubisoft_installs() {
        let app = Uninstall { name: "Far Cry 5".into(), icon: r"C:\Ubisoft\Ubisoft Game Launcher\data\games\0a1b.ico".into(), kb: 2048, ..Default::default() };
        let f = ubisoft_found("1803", "D:/Ubisoft/FarCry5/", &app).unwrap();
        assert_eq!((f.name.as_str(), f.store, f.id.as_str(), f.dir.as_path(), f.size), ("Far Cry 5", "Ubisoft", "1803", Path::new(r"D:\Ubisoft\FarCry5"), 2 << 20));
        assert_eq!(f.icon.unwrap(), Path::new(&app.icon));
        assert_eq!(ubisoft_found("1803", "D:/Ubisoft/FarCry5/", &Uninstall::default()).unwrap().name, "FarCry5");
        for (id, dir) in [("x&y", r"D:\G"), ("", r"D:\G"), ("1", ""), ("1", r"D:\"), ("1", "G"), ("1", r"\\server\share\G"), ("1", r"D:\a\..\b")] {
            assert!(ubisoft_found(id, dir, &app).is_none(), "{id} {dir}");
        }
        // the icon may be of a program of the game, never of something outside it
        let game = Path::new(r"D:\G");
        assert_eq!(shown_icon(r#""D:\G\g.exe",0"#, game).unwrap(), Path::new(r"D:\G\g.exe"));
        assert!(shown_icon(r"C:\Ubisoft\uninstaller.exe,0", game).is_none() && shown_icon("", game).is_none() && shown_icon("g.ico", game).is_none());
    }
    const INSTALLER_DATA: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<DiPManifest version="4.0">
  <contentIDs><contentID>Origin.OFR.50.0000001</contentID><contentID>1026023</contentID></contentIDs>
  <gameTitles>
    <gameTitle locale="fr_FR">Le Jeu</gameTitle>
    <gameTitle locale="en_US">Fire &amp; Ash</gameTitle>
  </gameTitles>
  <runtime>
    <launcher uid="1">
      <name locale="en_US">Trial</name>
      <filePath>[HKEY_LOCAL_MACHINE\SOFTWARE\Maker\Fire\Install Dir]Game_trial.exe</filePath>
      <trial>1</trial>
    </launcher>
    <launcher uid="2">
      <name locale="en_US">Fire &amp; Ash</name>
      <filePath>[HKEY_LOCAL_MACHINE\SOFTWARE\Maker\Fire\Install Dir]Bin\Game.exe</filePath>
      <trial>0</trial>
    </launcher>
  </runtime>
</DiPManifest>"#;
    #[test]
    fn ea_installer_data() {
        assert_eq!(installer_data(INSTALLER_DATA), (Some("Fire & Ash".into()), Some("Origin.OFR.50.0000001".into()), vec![r"Bin\Game.exe".into()]));
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain(INSTALLER_DATA.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(installer_data(&text_of(&wide)), installer_data(INSTALLER_DATA));
        let old = "<game><metadata><localeInfo locale=\"en_US\"><title>Old One</title></localeInfo></metadata></game>";
        assert_eq!(installer_data(old), (Some("Old One".into()), None, vec![]));
        let d = temp("ea").join("Fire and Ash");
        std::fs::create_dir_all(d.join("__Installer")).unwrap();
        std::fs::create_dir_all(d.join("Bin")).unwrap();
        assert!(ea_in(&d).is_none(), "no installer data: not a game");
        std::fs::write(d.join(r"__Installer\installerdata.xml"), INSTALLER_DATA).unwrap();
        std::fs::write(d.join(r"Bin\Game.exe"), b"x").unwrap();
        let f = ea_in(&d).unwrap();
        assert_eq!((f.name.as_str(), f.store, f.id.as_str(), f.exe.unwrap()), ("Fire & Ash", "EA", "Origin.OFR.50.0000001", d.join(r"Bin\Game.exe")));
        // a program outside the folder is not taken, and the folder names what has no title
        std::fs::write(d.join(r"__Installer\installerdata.xml"), r"<DiPManifest><launcher><filePath>[K]..\x.exe</filePath></launcher><launcher><filePath>C:\Windows\notepad.exe</filePath></launcher></DiPManifest>").unwrap();
        let f = ea_in(&d).unwrap();
        assert_eq!((f.name.as_str(), f.id.as_str(), f.exe), ("Fire and Ash", "Fire and Ash", None));
        std::fs::remove_dir_all(d.parent().unwrap()).unwrap();
    }
    /// A protobuf field that carries bytes.
    fn part(n: u8, v: &[u8]) -> Vec<u8> {
        assert!(n < 16 && v.len() < 128);
        [&[n << 3 | 2, v.len() as u8][..], v].concat()
    }
    fn install(uid: &str, path: &str) -> Vec<u8> {
        let settings = [part(1, path.as_bytes()), part(2, b"us")].concat();
        // field 4 holds the state; field 5, a number, is only there to be skipped
        part(1, &[part(1, uid.as_bytes()), part(2, b"code"), part(3, &settings), part(4, &part(1, &[8, 1, 16, 1])), vec![40, 0xAC, 2]].concat())
    }
    #[test]
    fn battlenet_lists() {
        let db = [install("agent", "C:/ProgramData/Battle.net/Agent"), install("battle.net", "C:/Program Files (x86)/Battle.net"), install("wow_classic", "D:/WoW"), install("wow", "D:/WoW"), install("fenris", "D:/Diablo IV")].concat();
        let read = product_db(&db);
        assert_eq!(read.len(), 5);
        assert_eq!(read[4], ("fenris".into(), "D:/Diablo IV".into()));
        let command = r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --lang=enUS --uid=hs_beta --displayname="Hearthstone""#;
        let apps = [
            Uninstall { name: "Hearthstone".into(), command: command.into(), location: r"D:\Hearthstone".into(), kb: 1, ..Default::default() },
            Uninstall { name: "Battle.net".into(), command: command.replace("hs_beta", "battle.net"), location: r"C:\Battle.net".into(), ..Default::default() },
            Uninstall { name: "Other".into(), command: r"C:\x\unins.exe --uid=zz".into(), location: r"D:\Other".into(), ..Default::default() },
        ];
        let v = battlenet_games(&read, &apps);
        assert_eq!(v.iter().map(|f| (f.id.as_str(), f.name.as_str(), f.size)).collect::<Vec<_>>(), [("wow", "WoW", 0), ("fenris", "Diablo IV", 0), ("hs_beta", "Hearthstone", 1024), ("wow_classic", "WoW", 0)]);
        // the two kinds of one folder are one game, the main one
        let mut once = vec![];
        add_once(&mut once, v);
        assert_eq!(once.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["wow", "fenris", "hs_beta"]);
        assert_eq!([battlenet_code("hs_beta"), battlenet_code("s2_enus"), battlenet_code("fenris"), battlenet_code("wow_classic"), battlenet_code("")], [Some("WTCG"), Some("S2"), Some("Fen"), None, None]);
    }
    #[test]
    fn garbage_is_read_without_harm() {
        let whole = install("fenris", "D:/Diablo IV");
        for n in 0..whole.len() {
            product_db(&whole[..n]);
        }
        for n in [0, 1, 7, 100, 5000] {
            for _ in 0..50 {
                let mut b = vec![0; n];
                getrandom::fill(&mut b).unwrap();
                product_db(&b);
                installer_data(&text_of(&b));
            }
        }
        // a length far past the end, and a number that never ends
        assert!(product_db(&[10, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 1]).is_empty() && product_db(&[0xFF; 30]).is_empty());
        for n in (0..INSTALLER_DATA.len()).step_by(7) {
            installer_data(&text_of(&INSTALLER_DATA.as_bytes()[..n]));
        }
        assert!(blizzard_uid("battle.net --uid=").is_none() && blizzard_uid("ação battle.net --uid=x é").is_some());
    }
    #[test]
    fn a_game_of_two_stores_is_listed_once() {
        let at = |store: &'static str, dir: &str| Found { store, dir: dir.into(), ..Default::default() };
        let mut v = vec![at("Steam", r"D:\Steam\steamapps\common\Anno"), at("Epic", r"E:\Epic\FarCry\game")];
        add_once(&mut v, vec![at("Ubisoft", r"d:\steam\steamapps\common\anno"), at("Ubisoft", r"E:\Epic\FarCry"), at("EA", r"D:\Steam\steamapps\common\Anno\sub"), at("EA", r"D:\Steam\steamapps\common\Anno 2"), at("Battle.net", r"D:\Diablo IV")]);
        assert_eq!(v.iter().map(|f| f.store).collect::<Vec<_>>(), ["Steam", "Epic", "EA", "Battle.net"]);
        let d = temp("launcher");
        assert!(!is_launcher(&d));
        std::fs::write(d.join("UbisoftConnect.exe"), b"x").unwrap();
        assert!(is_launcher(&d));
        std::fs::remove_dir_all(d).unwrap();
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
